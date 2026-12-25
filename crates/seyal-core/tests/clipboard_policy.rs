//! F09 step 3: clipboard access is off for any grant unless its issuer enabled a direction; the
//! two directions are separate; text a grant reads is redacted; nothing logs the text.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let sock = common::unique_socket("clip");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

/// A token from the mcp profile with the given clipboard directions, through the reviewed
/// preview-then-confirm flow.
fn grant(rt: &Arc<Runtime>, clipboard: &[&str]) -> String {
    let mut p = json!({"label": "c", "kind": "agent", "subject": format!("c{}", clipboard.join("")), "ttl_secs": 600, "profile": "mcp"});
    if !clipboard.is_empty() {
        p["clipboard"] = json!(clipboard);
    }
    let preview = rt.call("token.issue", p.clone()).unwrap();
    p["confirm"] = json!(true);
    p["digest"] = preview["digest"].clone();
    rt.call("token.issue", p).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string()
}

fn client(sock: &Path, token: Option<&str>) -> Client {
    let mut c = Client::connect(sock).unwrap();
    if let Some(t) = token {
        c.call("core.auth", json!({"token": t})).unwrap();
    }
    c
}

fn code(c: &mut Client, m: &str, p: Value) -> String {
    match c.call(m, p) {
        Ok(_) => "ok".into(),
        Err(e) => e.to_string().split(':').next().unwrap_or("").to_string(),
    }
}

const SECRET: &str = "SENTINEL-clip-7c41e9";

fn setup() -> (Arc<Runtime>, PathBuf) {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    rt.call("privacy.config", json!({"redact": [SECRET]}))
        .unwrap();
    // Both directions allowed by policy for the host: only the grant decides who may use them.
    rt.call(
        "clipboard.policy",
        json!({"set": {"hosts": {"h1": {"read": "allow", "write": "allow"}}}}),
    )
    .unwrap();
    rt.call(
        "clipboard.write",
        json!({"text": format!("pw={SECRET} and more")}),
    )
    .unwrap();
    (rt, sock)
}

fn req(dir: &str, origin: &str) -> Value {
    json!({"host": "h1", "direction": dir, "origin": origin, "text": format!("from remote {SECRET}")})
}

#[test]
fn a_grant_has_no_clipboard_until_its_issuer_enables_a_direction() {
    let (rt, sock) = setup();
    // A plain scoped token (input scope) and a profile grant without a clipboard choice: denied
    // in both directions and for the direct write too.
    let plain = rt
        .call(
            "token.issue",
            json!({"label": "p", "kind": "agent", "subject": "plain", "scopes": ["read", "input"], "ttl_secs": 60}),
        )
        .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    for t in [plain, grant(&rt, &[])] {
        let mut c = client(&sock, Some(&t));
        for dir in ["read", "write"] {
            assert_eq!(
                code(&mut c, "clipboard.request", req(dir, "explicit")),
                "denied",
                "{dir}"
            );
        }
        assert_eq!(
            code(&mut c, "clipboard.write", json!({"text": "x"})),
            "denied"
        );
    }
    // The person (no grant) is governed by the host policy alone.
    let mut me = client(&sock, None);
    assert_eq!(
        code(&mut me, "clipboard.request", req("read", "explicit")),
        "ok"
    );
    assert_eq!(
        code(&mut me, "clipboard.request", req("write", "explicit")),
        "ok"
    );
}

#[test]
fn directions_are_enabled_separately_and_a_terminal_escape_still_never_reads() {
    let (rt, sock) = setup();
    let mut w = client(&sock, Some(&grant(&rt, &["write"])));
    assert_eq!(
        code(&mut w, "clipboard.request", req("write", "explicit")),
        "ok",
        "remote to local"
    );
    assert_eq!(
        code(&mut w, "clipboard.request", req("read", "explicit")),
        "denied",
        "local to remote"
    );
    let mut r = client(&sock, Some(&grant(&rt, &["read"])));
    assert_eq!(
        code(&mut r, "clipboard.request", req("read", "explicit")),
        "ok"
    );
    assert_eq!(
        code(&mut r, "clipboard.request", req("write", "explicit")),
        "denied"
    );
    assert_eq!(
        code(&mut r, "clipboard.write", json!({"text": "x"})),
        "denied"
    );
    // Even an enabled read cannot be triggered by a terminal escape.
    let v = r.call("clipboard.request", req("read", "osc")).unwrap();
    assert_eq!(v["decision"], "deny");
    // The grant is the ceiling, the host policy still applies inside it.
    rt.call(
        "clipboard.policy",
        json!({"set": {"hosts": {"h1": {"read": "deny", "write": "allow"}}}}),
    )
    .unwrap();
    assert_eq!(
        r.call("clipboard.request", req("read", "explicit"))
            .unwrap()["decision"],
        "deny"
    );
}

#[test]
fn what_a_grant_reads_is_redacted_and_no_event_carries_the_text() {
    let (rt, sock) = setup();
    let mut r = client(&sock, Some(&grant(&rt, &["read", "write"])));
    let v = r
        .call("clipboard.request", req("read", "explicit"))
        .unwrap();
    let text = v["text"].as_str().unwrap();
    assert!(!text.contains(SECRET), "{v}");
    assert_eq!(v["redacted"], true);
    // The person sees what is really there.
    let mut me = client(&sock, None);
    let v = me
        .call("clipboard.request", req("read", "explicit"))
        .unwrap();
    assert!(v["text"].as_str().unwrap().contains(SECRET));
    assert_eq!(v["redacted"], false);
    // A write of a secret-bearing text leaves no trace of it in events.
    r.call("clipboard.request", req("write", "explicit"))
        .unwrap();
    let all = serde_json::to_string(&rt.events_after(0, std::time::Duration::ZERO)).unwrap();
    assert!(!all.contains(SECRET), "an event carried the clipboard text");
    assert!(
        all.contains("clipboard.written"),
        "the write is announced without its text"
    );
}

#[test]
fn only_the_mcp_profile_can_carry_a_clipboard_choice() {
    let rt = Runtime::new();
    for profile in ["plugin", "agent_hook"] {
        let e = rt
            .call(
                "token.issue",
                json!({"label": "c", "kind": "agent", "subject": "c", "ttl_secs": 60, "profile": profile, "sessions": ["s1"], "clipboard": ["read"]}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{profile}");
    }
    let e = rt
        .call(
            "token.issue",
            json!({"label": "c", "kind": "agent", "subject": "c", "ttl_secs": 60, "profile": "mcp", "clipboard": ["everything"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    // The default of the policy itself: reads off, writes ask.
    let pol = rt.call("clipboard.policy", json!({})).unwrap();
    assert_eq!(pol["default"]["read"], "deny");
    assert_eq!(pol["default"]["write"], "ask");
}

#[test]
fn every_path_that_writes_the_clipboard_checks_the_grant() {
    let (rt, sock) = setup();
    let made = rt
        .call(
            "pane.new",
            json!({"argv": ["/bin/sh", "-c", "echo HELLO9COPY; sleep 30"]}),
        )
        .unwrap();
    let sid = made["session"].as_str().unwrap().to_string();
    rt.call(
        "pane.multifocus",
        json!({"pane": made["pane"], "selected": true}),
    )
    .unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !rt.call("session.read", json!({"session": sid})).unwrap()["text"]
        .as_str()
        .unwrap_or("")
        .contains("HELLO9COPY")
    {
        assert!(std::time::Instant::now() < end, "no screen text");
        thread::sleep(std::time::Duration::from_millis(20));
    }
    let copy = json!({"query": "HELLO9COPY", "copy": true});
    // No clipboard choice, or only the read direction: the copy is refused, the search is not.
    for dirs in [vec![], vec!["read"]] {
        let mut c = client(&sock, Some(&grant(&rt, &dirs)));
        assert_eq!(
            code(&mut c, "pane.multi_copy", copy.clone()),
            "denied",
            "{dirs:?}"
        );
        assert_eq!(
            code(&mut c, "pane.multi_copy", json!({"query": "HELLO9COPY"})),
            "ok",
            "{dirs:?}: searching without copying is not a clipboard write"
        );
    }
    // The write direction allows it, and a direct write claiming a local origin is still held to
    // the remote-origin rule (clipboard.remote_write is off).
    let mut w = client(&sock, Some(&grant(&rt, &["write"])));
    assert_eq!(code(&mut w, "pane.multi_copy", copy), "ok");
    assert_eq!(
        code(
            &mut w,
            "clipboard.write",
            json!({"text": "x", "origin": "local"})
        ),
        "denied"
    );
    // The person is not a grant: their direct write is theirs.
    let mut me = client(&sock, None);
    assert_eq!(
        code(
            &mut me,
            "clipboard.write",
            json!({"text": "mine", "origin": "local"})
        ),
        "ok"
    );
}

#[test]
fn only_the_person_reads_the_latest_text_to_place_it_on_the_system_clipboard() {
    let (rt, sock) = setup();
    // The person's own client gets what was written, whole; the event never carries it.
    let mut me = client(&sock, None);
    let latest = me.call("clipboard.latest", json!({})).unwrap();
    assert_eq!(latest["text"], format!("pw={SECRET} and more"));
    assert_eq!(latest["bytes"], latest["text"].as_str().unwrap().len());
    // Every kind of grant is refused, whatever clipboard direction it holds.
    for dirs in [vec![], vec!["read"], vec!["write"], vec!["read", "write"]] {
        let mut c = client(&sock, Some(&grant(&rt, &dirs)));
        assert_eq!(
            code(&mut c, "clipboard.latest", json!({})),
            "denied",
            "{dirs:?}"
        );
    }
}
