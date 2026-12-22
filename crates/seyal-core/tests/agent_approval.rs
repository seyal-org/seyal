//! AGT-069: a child agent's approval prompt becomes one Core request, decided by a user rule, a
//! person's grant to an ancestor, or a person; orchestrators cannot answer; every decision is
//! recorded. Stand-in agents of several kinds, driven by a pane token the way an orchestrator is.
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

/// Every kind the product ships a profile for, plus one that exists only as loaded manifest data.
const KINDS: [&str; 10] = [
    "claude", "codex", "gemini", "opencode", "amp", "pi", "droid", "copilot", "bob", "zeta",
];
const ASK: &str = "printf 'Do you want to proceed? (y/n) '; read a; echo GOT:$a; sleep 120";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn tmp_sock(rt: Arc<Runtime>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "saa{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt, sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}
fn zeta(rt: &Arc<Runtime>) {
    let m = json!({"version": 1, "kinds": {"zeta": {"command": ["zeta-not-installed"]}}});
    ok(rt, "agent.manifest_load", json!({"json": m.to_string()}));
}

fn roomy(rt: &Arc<Runtime>) {
    ok(
        rt,
        "settings.set",
        json!({"key": "agents.spawn_max_children", "value": 64}),
    );
}

/// A plain shell pane and a client holding only its pane token: an orchestrator.
fn orchestrator(rt: &Arc<Runtime>, sock: &std::path::Path) -> (Value, Client) {
    let pane = ok(
        rt,
        "pane.new",
        json!({"argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 600"]}),
    );
    let token = until("token printed", || {
        let t = ok(rt, "session.read", json!({"session": pane["session"]}));
        t["text"]
            .as_str()?
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    });
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    (pane, c)
}
fn start_child(c: &mut Client, name: &str, kind: &str, script: &str) {
    c.call(
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["/bin/sh", "-c", script],
            "placement": "split", "focus": false}),
    )
    .unwrap_or_else(|e| panic!("start {name}: {e}"));
}
fn screen(rt: &Arc<Runtime>, name: &str) -> String {
    ok(rt, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
fn wait_text(rt: &Arc<Runtime>, name: &str, needle: &str) {
    until(&format!("{name} shows {needle}"), || {
        screen(rt, name).contains(needle).then_some(())
    });
}
fn pending_for(rt: &Arc<Runtime>, name: &str) -> Vec<Value> {
    let l = ok(rt, "request.list", json!({"status": "pending"}));
    l["items"]
        .as_array()
        .or_else(|| l.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r["agent"] == name)
        .collect()
}
fn decisions(rt: &Arc<Runtime>, name: &str) -> Vec<Value> {
    ok(rt, "agent.approvals", json!({"limit": 16}))["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["agent"] == name)
        .cloned()
        .collect()
}
fn set_rules(rt: &Arc<Runtime>, rules: Value) {
    ok(
        rt,
        "settings.set",
        json!({"key": "agents.approval_rules", "value": rules.to_string()}),
    );
}

#[test]
fn a_childs_prompt_is_one_request_and_only_a_person_answers_it() {
    let rt = Runtime::new();
    roomy(&rt);
    zeta(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    for kind in KINDS {
        let name = format!("kid-{kind}");
        start_child(&mut c, &name, kind, ASK);
        let req = until("one request", || pending_for(&rt, &name).pop());
        thread::sleep(Duration::from_millis(1200));
        let all = pending_for(&rt, &name);
        assert_eq!(all.len(), 1, "{kind}: one request per prompt: {all:?}");
        assert_eq!(all[0]["id"], req["id"]);
        assert_eq!(req["review"]["rule"], "yn-prompt");
        assert!(req["detail"].as_str().unwrap().contains("proceed?"));
        // The orchestrator can neither answer nor grant nor change the rules.
        for (m, p) in [
            ("request.answer", json!({"id": req["id"], "approve": true})),
            (
                "agent.answer",
                json!({"agent": name, "fingerprint": "x", "choice": "approve"}),
            ),
            (
                "agent.grant",
                json!({"agent": name, "rules": ["yn-prompt"], "expires_secs": 60}),
            ),
            (
                "settings.set",
                json!({"key": "agents.approval_rules", "value": "[]"}),
            ),
        ] {
            let e = c.call(m, p).unwrap_err().to_string();
            assert!(e.contains("denied"), "{kind} {m}: {e}");
        }
        assert!(
            !screen(&rt, &name).contains("GOT:"),
            "{kind}: never self-answered"
        );
        // A person says yes, once.
        ok(
            &rt,
            "request.answer",
            json!({"id": req["id"], "approve": true, "client": "alice"}),
        );
        wait_text(&rt, &name, "GOT:y");
        let d = until("decision", || decisions(&rt, &name).pop());
        assert_eq!(d["decider"]["type"], "person");
        assert_eq!(d["decider"]["by"], "alice");
        assert_eq!(d["request"], req["id"]);
        assert_eq!(d["choice"], "approve");
        assert!(
            d["prompt"].to_string().contains("proceed?"),
            "the shown prompt is kept"
        );
        assert!(d["at_ms"].as_u64().unwrap() > 0);
        assert!(
            rt.call("request.answer", json!({"id": req["id"], "approve": true}))
                .is_err()
        );
        thread::sleep(Duration::from_millis(700));
        assert_eq!(
            decisions(&rt, &name).len(),
            1,
            "{kind}: answered exactly once"
        );
    }
}

#[test]
fn a_no_types_the_deny_keys_and_a_direct_answer_closes_the_request() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(&mut c, "no", "codex", ASK);
    let req = until("request", || pending_for(&rt, "no").pop());
    ok(
        &rt,
        "request.answer",
        json!({"id": req["id"], "approve": false}),
    );
    wait_text(&rt, "no", "GOT:n");
    assert_eq!(decisions(&rt, "no")[0]["choice"], "deny");

    start_child(&mut c, "direct", "amp", ASK);
    let req = until("request", || pending_for(&rt, "direct").pop());
    let fp = ok(&rt, "agent.blocked", json!({"agent": "direct"}))["fingerprint"].clone();
    ok(
        &rt,
        "agent.answer",
        json!({"agent": "direct", "fingerprint": fp, "choice": "approve", "by": "bob"}),
    );
    wait_text(&rt, "direct", "GOT:y");
    until("the request is closed", || {
        pending_for(&rt, "direct").is_empty().then_some(())
    });
    let r = ok(&rt, "request.list", json!({}));
    let items = r["items"]
        .as_array()
        .or_else(|| r.as_array())
        .unwrap()
        .clone();
    let closed = items.iter().find(|x| x["id"] == req["id"]).unwrap();
    assert_eq!(closed["status"], "cancelled");
    let d = decisions(&rt, "direct");
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0]["decider"]["by"], "bob");
}

/// A prompt whose author opted in to unattended answers: anchored on the last line, own words.
const AUTO_ASK: &str =
    "printf 'Bash: cat README\\nAllow? (yes/no)\\n'; read a; echo GOT:$a; sleep 120";

/// Loads the opt-in rule for every kind and returns its digest, as `agent.blocked` shows it.
fn load_auto_rule(rt: &Arc<Runtime>) -> String {
    let m = json!({"version": 1, "kinds": {"generic": {"rules": [{
        "id": "auto-ask", "state": "blocked", "contains": ["(yes/no)"],
        "last_line": ["allow? (yes/no)"], "approve_keys": ["y", "Enter"],
        "deny_keys": ["n", "Enter"], "auto": true}]}}});
    ok(rt, "agent.manifest_load", json!({"json": m.to_string()}));
    ok(
        rt,
        "agent.start",
        json!({"name": "probe", "kind": "pi", "argv": ["/bin/sh", "-c", AUTO_ASK]}),
    );
    until("the probe blocks", || {
        let b = ok(rt, "agent.blocked", json!({"agent": "probe"}));
        (b["rule"]["id"] == "auto-ask").then(|| b["rule"]["digest"].as_str().unwrap().to_string())
    })
}

#[test]
fn a_user_rule_decides_without_a_person_and_is_recorded() {
    let rt = Runtime::new();
    roomy(&rt);
    zeta(&rt);
    let digest = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    for kind in KINDS {
        set_rules(
            &rt,
            json!([{"id": "ok-ask", "rule": "auto-ask", "digest": digest, "kind": kind, "decision": "approve"}]),
        );
        let name = format!("rule-{kind}");
        start_child(&mut c, &name, kind, AUTO_ASK);
        wait_text(&rt, &name, "GOT:y");
        assert!(
            pending_for(&rt, &name).is_empty(),
            "{kind}: a rule asks nobody"
        );
        let d = decisions(&rt, &name);
        assert_eq!(d.len(), 1, "{kind}: {d:?}");
        assert_eq!(d[0]["decider"], json!({"type": "rule", "rule": "ok-ask"}));
        assert!(
            d[0]["prompt"].to_string().contains("cat README"),
            "the command shown is kept: {}",
            d[0]
        );
        // The same rule does not cover another kind: a person is asked.
        let other = KINDS[(KINDS.iter().position(|k| *k == kind).unwrap() + 1) % KINDS.len()];
        let name = format!("other-{kind}");
        start_child(&mut c, &name, other, AUTO_ASK);
        until("asked", || pending_for(&rt, &name).pop());
        assert!(!screen(&rt, &name).contains("GOT:"));
    }
}

#[test]
fn nothing_is_automated_without_opt_in_anchor_digest_and_a_single_matching_rule() {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    set_rules(
        &rt,
        json!([{"rule": "auto-ask", "digest": digest, "decision": "approve"}]),
    );
    // The built-in yes/no rule also matches this screen: ambiguous, so a person decides.
    start_child(
        &mut c,
        "amb",
        "pi",
        "printf 'Allow? (y/n)\\nAllow? (yes/no)\\n'; read a; echo GOT:$a; sleep 120",
    );
    until("asked", || pending_for(&rt, "amb").pop());
    thread::sleep(Duration::from_millis(800));
    assert!(!screen(&rt, "amb").contains("GOT:"));
    // A built-in rule has not opted in (`auto` is false): it cannot be automated by any rule.
    let b = ok(&rt, "agent.blocked", json!({"agent": "probe"}));
    assert_eq!(b["rule"]["auto"], true, "only the loaded rule opted in");
    // A rule with another digest (the rule was redefined) matches nothing.
    set_rules(
        &rt,
        json!([{"rule": "auto-ask", "digest": "0000000000000000", "decision": "approve"}]),
    );
    start_child(&mut c, "moved", "pi", AUTO_ASK);
    until("asked", || pending_for(&rt, "moved").pop());
    assert!(!screen(&rt, "moved").contains("GOT:"));
    // A caller that holds only `control` cannot load an opt-in rule or redefine one.
    let mut caller = seyal_core::access::Caller::full();
    caller.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    let bad = json!({"version": 1, "kinds": {"generic": {"rules": [{
        "id": "yn-prompt", "state": "blocked", "contains": ["x"],
        "last_line": ["x"], "approve_keys": ["y"], "auto": true}]}}});
    let r = seyal_core::access::with_caller(Some(caller), || {
        rt.call("agent.manifest_load", json!({"json": bad.to_string()}))
    });
    assert_eq!(r.unwrap_err().code, "denied");
}

#[test]
fn a_rule_that_denies_and_a_rule_that_is_invalid() {
    let rt = Runtime::new();
    roomy(&rt);
    let _ = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    set_rules(&rt, json!([{"decision": "deny"}]));
    start_child(&mut c, "d", "claude", AUTO_ASK);
    wait_text(&rt, "d", "GOT:n");
    // A blanket approve is refused as a whole: nobody is approved, a person is asked.
    ok(
        &rt,
        "settings.set",
        json!({"key": "agents.approval_rules", "value": r#"[{"decision":"approve"}]"#}),
    );
    start_child(&mut c, "blanket", "claude", AUTO_ASK);
    until("asked", || pending_for(&rt, "blanket").pop());
    assert!(!screen(&rt, "blanket").contains("GOT:"));
    let a = ok(&rt, "agent.approvals", json!({}));
    assert!(a["rules"]["error"].is_string(), "{a}");
}

#[test]
fn a_grant_to_an_ancestor_is_scoped_expiring_and_revocable() {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (pane, mut c) = orchestrator(&rt, &sock);
    let (_other_pane, mut other) = orchestrator(&rt, &sock);
    let rule = format!("auto-ask:{digest}");
    let g = ok(
        &rt,
        "agent.grant",
        json!({"session": pane["session"], "rules": [rule], "kinds": ["codex", "pi"],
            "expires_secs": 60, "max_uses": 1}),
    );
    assert_eq!(g["scope"], "subtree");
    start_child(&mut c, "g1", "codex", AUTO_ASK);
    wait_text(&rt, "g1", "GOT:y");
    let d = decisions(&rt, "g1");
    assert_eq!(
        d[0]["decider"],
        json!({"type": "grant", "grant": g["grant"]})
    );
    // One use only: the next prompt is a person's.
    start_child(&mut c, "g2", "codex", AUTO_ASK);
    until("asked", || pending_for(&rt, "g2").pop());
    // Another orchestrator's child, and another kind, are not covered.
    let g = ok(
        &rt,
        "agent.grant",
        json!({"session": pane["session"], "rules": [rule], "kinds": ["pi"], "expires_secs": 60}),
    );
    start_child(&mut other, "g3", "pi", AUTO_ASK);
    until("asked", || pending_for(&rt, "g3").pop());
    start_child(&mut c, "g4", "claude", AUTO_ASK);
    until("asked", || pending_for(&rt, "g4").pop());
    // Revoked: a person is asked again.
    ok(&rt, "agent.grant", json!({"revoke": g["grant"]}));
    start_child(&mut c, "g5", "pi", AUTO_ASK);
    until("asked", || pending_for(&rt, "g5").pop());
    // A grant must expire, name its prompts with their digest.
    for p in [
        json!({"session": pane["session"], "rules": [rule]}),
        json!({"session": pane["session"], "expires_secs": 60}),
        json!({"session": pane["session"], "rules": ["auto-ask"], "expires_secs": 60}),
        json!({"session": pane["session"], "rules": [rule], "expires_secs": 999999}),
        json!({"rules": [rule], "expires_secs": 60}),
    ] {
        assert_eq!(
            rt.call("agent.grant", p).unwrap_err().code,
            "invalid_params"
        );
    }
}

#[test]
fn a_new_prompt_withdraws_the_stale_request() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(
        &mut c,
        "moving",
        "gemini",
        "printf 'Run tool A? (y/n) '; sleep 2; printf '\\nRun tool B? (y/n) '; read a; echo GOT:$a; sleep 120",
    );
    let first = until("first request", || pending_for(&rt, "moving").pop());
    let second = until("second request", || {
        pending_for(&rt, "moving")
            .pop()
            .filter(|r| r["id"] != first["id"])
    });
    assert!(second["detail"].as_str().unwrap().contains("tool B"));
    let l = ok(&rt, "request.list", json!({}));
    let items = l["items"]
        .as_array()
        .or_else(|| l.as_array())
        .unwrap()
        .clone();
    let old = items.iter().find(|x| x["id"] == first["id"]).unwrap();
    assert_eq!(old["status"], "cancelled", "{old}");
    // The person's answer to the old request cannot type into the new prompt.
    assert!(
        rt.call(
            "request.answer",
            json!({"id": first["id"], "approve": true})
        )
        .is_err()
    );
    assert!(!screen(&rt, "moving").contains("GOT:"));
}

#[test]
fn a_top_level_agent_and_a_prompt_without_keys_get_no_request() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    // Started by the person, not below anything: not routed.
    ok(
        &rt,
        "agent.start",
        json!({"name": "top", "kind": "pi", "argv": ["/bin/sh", "-c", ASK]}),
    );
    // A sign-in screen has no keys: attention only, never typed.
    start_child(
        &mut c,
        "signin",
        "pi",
        "printf 'Please authenticate: '; sleep 120",
    );
    thread::sleep(Duration::from_millis(2500));
    assert!(pending_for(&rt, "top").is_empty());
    assert!(pending_for(&rt, "signin").is_empty());
    assert!(decisions(&rt, "signin").is_empty());
}
