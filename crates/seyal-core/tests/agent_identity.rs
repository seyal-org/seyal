//! Who may say what an agent is doing, and what a screen-only prompt waits for.
//! FXR-06 / HNB-10 (report source and `seq` bounds), FXR-07 (screen prompts declare a kind).
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

fn start(rt: &Arc<Runtime>, name: &str, script: &str) -> Value {
    rt.call(
        "agent.start",
        json!({"name": name, "kind": "generic", "placement": "tab", "argv": ["/bin/sh", "-c", script]}),
    )
    .unwrap()
}

/// The agent's own token, which only its process (its environment) knows.
fn token_of(rt: &Arc<Runtime>, name: &str, file: &std::path::Path) -> String {
    let _ = rt;
    let _ = name;
    until("the agent to write its token", || file.exists());
    std::fs::read_to_string(file).unwrap().trim().to_string()
}

fn tmp_sock(rt: Arc<Runtime>) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aid{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let s2 = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

/// A client that authenticated with `token` (a pane token or one a person issued).
fn client_with(sock: &std::path::Path, token: &str) -> Client {
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}

/// A control caller that is not the agent and not a person: it may use `agent.report` but
/// holds neither the agent's pane nor every scope (an MCP client, a plugin).
fn outsider() -> seyal_core::access::Caller {
    seyal_core::access::Caller {
        scopes: ["read", "input", "task", "control"]
            .map(String::from)
            .to_vec(),
        ..seyal_core::access::Caller::full()
    }
}

#[test]
fn a_report_needs_the_agents_token_or_its_own_pane_or_a_person() {
    let rt = Runtime::new();
    let file = std::env::temp_dir().join(format!("ident-{}.tok", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let pane_file = file.with_extension("pane");
    let _ = std::fs::remove_file(&pane_file);
    let started = start(
        &rt,
        "rep",
        &format!(
            "printf %s \"$SEYAL_PANE_TOKEN\" > {}; printf %s \"$SEYAL_AGENT_TOKEN\" > {}; sleep 120",
            pane_file.display(),
            file.display()
        ),
    );
    let as_outsider =
        |p: Value| seyal_core::access::with_caller(Some(outsider()), || rt.call("agent.report", p));
    // A control caller with neither is refused, with or without a seq (FXR-06).
    for seq in [0u64, 1, u64::MAX] {
        let e = as_outsider(json!({"agent": "rep", "state": "working", "seq": seq})).unwrap_err();
        assert_eq!(e.code, "denied", "seq {seq}: {} {}", e.code, e.message);
        assert!(e.message.contains("agent_token"), "{}", e.message);
    }
    let got = rt.call("agent.get", json!({"agent": "rep"})).unwrap();
    assert!(
        got["report"].is_null(),
        "a refused report changed nothing: {got}"
    );
    // A wrong token is refused too.
    let wrong =
        as_outsider(json!({"agent": "rep", "state": "working", "seq": 1, "agent_token": "nope"}))
            .unwrap_err();
    assert_eq!(wrong.code, "denied");
    // The agent's own pane (a pane token for its session) reports freely, as its hooks do:
    // `pane.report` is its door, and a far seq is not bounded there.
    let sock = tmp_sock(rt.clone());
    let pane_token = {
        until("the pane token", || pane_file.exists());
        std::fs::read_to_string(&pane_file)
            .unwrap()
            .trim()
            .to_string()
    };
    let mut pane_caller = client_with(&sock, &pane_token);
    let r = pane_caller.call(
        "pane.report",
        json!({"pane": started["pane"], "state": "working", "seq": 5000000}),
    );
    assert!(r.is_ok(), "{r:?}");
    let got = rt.call("agent.get", json!({"agent": "rep"})).unwrap();
    assert_eq!(got["report"]["via"], "pane", "{got}");
    // pane.report from a caller that is neither that pane nor a person is refused as well.
    let e = seyal_core::access::with_caller(Some(outsider()), || {
        rt.call(
            "pane.report",
            json!({"pane": started["pane"], "state": "idle"}),
        )
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{} {}", e.code, e.message);
    // A person (the window) reports as control; a counter pushed to the top is still refused.
    let far = rt
        .call(
            "agent.report",
            json!({"agent": "rep", "state": "working", "seq": u64::MAX}),
        )
        .unwrap_err();
    assert_eq!(far.code, "invalid_params");
    rt.call(
        "agent.report",
        json!({"agent": "rep", "state": "idle", "seq": 5000001}),
    )
    .unwrap();
    // The agent's own token vouches for the report, even from an outsider connection.
    let token = token_of(&rt, "rep", &file);
    let r = as_outsider(
        json!({"agent": "rep", "state": "blocked", "seq": 9000000, "agent_token": token}),
    );
    assert!(r.is_ok(), "{r:?}");
    let got = rt.call("agent.get", json!({"agent": "rep"})).unwrap();
    assert_eq!(got["report"]["via"], "token", "{got}");
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_file(&pane_file);
}

#[test]
fn a_session_limited_token_a_person_issued_is_not_the_agents_pane() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let a = start(&rt, "pa", "sleep 120");
    let b = start(&rt, "pb", "sleep 120");
    let sessions: Vec<String> = ["pa", "pb"]
        .iter()
        .map(|n| {
            rt.call("agent.describe", json!({"agent": n})).unwrap()["session"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    let issued = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600,
                   "scopes": ["read", "input", "task", "control"], "sessions": sessions,
                   "panes": [a["pane"], b["pane"]]}),
        )
        .unwrap();
    let mut c = client_with(&sock, issued["token"].as_str().unwrap());
    for (agent, pane) in [("pa", &a["pane"]), ("pb", &b["pane"])] {
        let e = c
            .call(
                "pane.report",
                json!({"pane": pane, "state": "working", "seq": 5000000}),
            )
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("denied"), "{agent}: {e}");
        let e = c
            .call(
                "agent.report",
                json!({"agent": agent, "state": "working", "seq": 1}),
            )
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("denied"), "{agent}: {e}");
        let got = rt.call("agent.get", json!({"agent": agent})).unwrap();
        assert!(
            got["report"].is_null(),
            "refused reports changed nothing: {got}"
        );
    }
}

#[test]
fn a_caller_placed_in_the_pane_by_ancestry_reports_but_a_wider_one_does_not() {
    let rt = Runtime::new();
    let a = start(&rt, "an", "sleep 120");
    let session = rt.call("agent.describe", json!({"agent": "an"})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let report = |c: seyal_core::access::Caller| {
        seyal_core::access::with_caller(Some(c), || {
            rt.call(
                "pane.report",
                json!({"pane": a["pane"], "state": "working", "seq": 5000000}),
            )
        })
    };
    // What the server builds for a program inside the pane: no token, read and input, one session.
    let mut inside = seyal_core::access::Caller::full();
    inside.scopes = ["read", "input"].map(String::from).to_vec();
    inside.sessions = Some(vec![session.clone()]);
    inside.panes = Some(vec![a["pane"].as_str().unwrap().to_string()]);
    inside.hosts = Some(vec![]);
    assert!(report(inside.clone()).is_ok());
    // The same session list with control is not the pane.
    let mut wider = inside.clone();
    wider.scopes.push("control".into());
    assert_eq!(report(wider).unwrap_err().code, "denied");
}

#[test]
fn agent_meta_seq_cannot_be_pushed_to_the_top() {
    let rt = Runtime::new();
    start(&rt, "meta", "sleep 120");
    let e = rt
        .call(
            "agent.meta",
            json!({"agent": "meta", "set": {"k": "v"}, "seq": u64::MAX}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{} {}", e.code, e.message);
}

fn wait_kind(rt: &Arc<Runtime>, name: &str) -> Value {
    let mut last = Value::Null;
    until("a blocked screen", || {
        last = rt.call("agent.get", json!({"agent": name})).unwrap();
        last["state"] == "blocked"
    });
    last["wait"]["kind"].clone()
}

#[test]
fn a_screen_prompt_is_an_approval_unless_its_rule_declares_input() {
    let rt = Runtime::new();
    // `permission to` is a rule with answer keys and no declared kind: an approval.
    start(
        &rt,
        "ask",
        "printf 'The tool asks permission to run rm\\n'; sleep 120",
    );
    assert_eq!(wait_kind(&rt, "ask"), "approval");
    // A password prompt declares `input` in the profile.
    start(&rt, "pw", "printf 'password: '; sleep 120");
    assert_eq!(wait_kind(&rt, "pw"), "input");
}

#[test]
fn screen_text_in_get_recap_and_pack_is_masked_and_withheld_when_private() {
    let rt = Runtime::new();
    start(
        &rt,
        "scr",
        "printf 'password=hunter2hunter2\\nvisible line\\n'; sleep 120",
    );
    let text_of = |rt: &Arc<Runtime>| -> String {
        let mut last = String::new();
        until("the screen text", || {
            last = rt.call("agent.get", json!({"agent": "scr"})).unwrap()["text"]
                .as_str()
                .unwrap_or("")
                .to_string();
            last.contains("visible line")
        });
        last
    };
    let shown = text_of(&rt);
    assert!(!shown.contains("hunter2hunter2"), "{shown}");
    let recap = rt.call("thread.recap", json!({"agent": "scr"})).unwrap();
    assert!(!recap["text"].as_str().unwrap().contains("hunter2hunter2"));
    rt.call("agent.label", json!({"agent": "scr", "private": true}))
        .unwrap();
    let got = rt.call("agent.get", json!({"agent": "scr"})).unwrap();
    assert!(got.get("text").is_none(), "{got}");
    assert_eq!(got["text_withheld"], "private");
    assert_eq!(
        rt.call("thread.recap", json!({"agent": "scr"}))
            .unwrap_err()
            .code,
        "private"
    );
    let pack = rt
        .call(
            "context.pack",
            json!({"to": "scr", "from": "scr", "notes": "n", "include_recap": true}),
        )
        .unwrap_err();
    assert_eq!(pack.code, "private");
}

#[test]
fn a_read_caller_never_runs_an_installed_program_and_gets_the_kept_answer() {
    use seyal_core::access::{Caller, with_caller};
    use std::os::unix::fs::PermissionsExt;
    let rt = Runtime::new();
    let dir = std::env::temp_dir().join(format!("ident-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("ran");
    let prog = dir.join("probe-agent");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\ntouch '{}'\necho 'probe-agent 1.2.3 --model --effort and a help text long enough to count'\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let m = json!({"version": 1, "kinds": {"probe": {"command": [prog.to_str().unwrap()]}}});
    rt.call("agent.manifest_load", json!({"json": m.to_string()}))
        .unwrap();
    let mut reader = Caller::full();
    reader.scopes = vec!["read".to_string()];
    let as_reader =
        |method: &str, p: Value| with_caller(Some(reader.clone()), || rt.call(method, p));
    // HND-05: a read caller asking to verify runs nothing and learns nothing it was not kept.
    let kind_of = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .find(|k| k["kind"] == "probe")
            .cloned()
            .unwrap()
    };
    let cold = kind_of(&as_reader("agent.presets", json!({"verify": true})).unwrap());
    assert!(!marker.exists(), "a read caller ran a manifest program");
    assert_eq!(cold["verified_against"], false, "{cold}");
    // A caller with control runs it, and what it saw is kept for the readers.
    rt.call("agent.presets", json!({"verify": true})).unwrap();
    assert!(marker.exists());
    std::fs::remove_file(&marker).unwrap();
    let kept = kind_of(&as_reader("agent.presets", json!({"verify": true})).unwrap());
    assert!(!marker.exists(), "the reader ran it again");
    assert_eq!(kept["verified_against"], true, "{kept}");
    let _ = std::fs::remove_dir_all(&dir);
}
