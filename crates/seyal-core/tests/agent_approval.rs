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

// These stand-ins use generic y/n approval rules. The dedicated Copilot and Gemini menus
// have independent fixtures in agent_screens.
const KINDS: [&str; 7] = ["claude", "codex", "standin", "amp", "droid", "bob", "zeta"];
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
/// Give the fake shell dialogs explicit rules while retaining each kind's routing identity.
fn install_approval_fixtures(rt: &Arc<Runtime>, auto: bool) {
    use seyal_core::agents::manifest::Manifest;

    let mut manifest = Manifest::builtin();
    let confirm = manifest.kinds["generic"]
        .rules
        .iter()
        .find(|rule| rule.id == "yn-prompt")
        .unwrap()
        .clone();
    let auto_rule: Option<seyal_core::agents::manifest::Rule> = auto.then(|| {
        serde_json::from_value(json!({
            "id": "auto-ask", "state": "blocked", "contains": ["(yes/no)"],
            "wait": "approval", "last_line": ["allow? (yes/no)"], "approve_keys": ["y", "Enter"],
            "deny_keys": ["n", "Enter"], "auto": true
        }))
        .unwrap()
    });
    for kind in KINDS.into_iter().chain(["generic", "pi"]) {
        let entry = manifest.kinds.entry(kind.to_owned()).or_default();
        entry.rules.retain(|rule| rule.id != confirm.id);
        entry.rules.insert(0, confirm.clone());
        if let Some(rule) = &auto_rule {
            entry.rules.insert(0, rule.clone());
        }
    }
    ok(
        rt,
        "agent.manifest_load",
        json!({"json": serde_json::to_string(&manifest).unwrap()}),
    );
}

fn roomy(rt: &Arc<Runtime>) {
    install_approval_fixtures(rt, false);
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
fn refuse_the_caller_pane_name(handover: bool) {
    let rt = Runtime::new();
    let socket = tmp_sock(rt.clone());
    let (pane, mut orchestrator) = orchestrator(&rt, &socket);
    let pane_name = format!("pane-{}", pane["pane"].as_str().unwrap());
    let child = json!({"name": pane_name, "kind": "standin", "placement": "split",
        "argv": ["/bin/sh", "-c", "sleep 600"], "focus": false});
    let (action, params) = if handover {
        (
            "agent.handover",
            json!({"new": child, "task": "Inspect this", "access": "read"}),
        )
    } else {
        ("agent.start", child)
    };

    let sessions = || {
        ok(&rt, "session.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .map(|session| session["session"].clone())
            .collect::<Vec<_>>()
    };
    let before = sessions();
    let refusal = orchestrator.call(action, params).expect_err(action);
    assert_eq!(refusal.kind().unwrap().as_str(), "conflict", "{refusal}");
    assert_eq!(sessions(), before);
    if !handover {
        let automatic = orchestrator
            .call(
                "agent.start",
                json!({"kind": pane_name, "argv": ["/bin/sh", "-c", "sleep 600"],
                    "placement": "split", "focus": false}),
            )
            .unwrap();
        assert_eq!(automatic["agent"], format!("{pane_name}-2"));
        assert_eq!(automatic["parent"], pane_name);
    }
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn direct_start_cannot_take_the_name_of_the_caller_pane() {
    refuse_the_caller_pane_name(false);
}

#[test]
fn handover_cannot_take_the_name_of_the_caller_pane() {
    refuse_the_caller_pane_name(true);
}

#[test]
fn handover_uses_the_explicit_name_instead_of_the_alias() {
    let rt = Runtime::new();
    let socket = tmp_sock(rt.clone());
    let (pane, mut orchestrator) = orchestrator(&rt, &socket);
    let pane_name = format!("pane-{}", pane["pane"].as_str().unwrap());
    let handover = |name: &str, alias: &str| {
        json!({"task": "Inspect this", "access": "read",
            "new": {"name": name, "agent_name": alias, "kind": "standin", "placement": "split",
                "argv": ["/bin/sh", "-c", "printf 'NAME:%s\n' \"$SEYAL_AGENT_NAME\"; sleep 600"],
                "focus": false}})
    };
    let refusal = orchestrator
        .call("agent.handover", handover(&pane_name, "child"))
        .expect_err("the explicit name is already reserved");
    assert_eq!(refusal.kind().unwrap().as_str(), "conflict", "{refusal}");

    let started = orchestrator
        .call("agent.handover", handover("child", &pane_name))
        .unwrap();
    assert_eq!(started["to"], "child");
    assert_eq!(started["from"], pane_name);
    wait_text(&rt, "child", "NAME:child");
    let _ = rt.shutdown(Duration::from_secs(1));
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
        // The orchestrator, which cannot call agent.approvals, is told which request to point at.
        let got = c.call("agent.get", json!({"agent": name})).unwrap();
        assert_eq!(got["blocked_request"], req["id"], "{kind}: {got}");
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
    start_child(&mut c, "no", "generic", ASK);
    let req = until("request", || pending_for(&rt, "no").pop());
    ok(
        &rt,
        "request.answer",
        json!({"id": req["id"], "approve": false}),
    );
    wait_text(&rt, "no", "GOT:n");
    assert_eq!(decisions(&rt, "no")[0]["choice"], "deny");

    start_child(&mut c, "direct", "generic", ASK);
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
    install_approval_fixtures(rt, true);
    ok(
        rt,
        "agent.start",
        json!({"name": "probe", "kind": "generic", "argv": ["/bin/sh", "-c", AUTO_ASK]}),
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
        "droid",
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
    start_child(&mut c, "moved", "droid", AUTO_ASK);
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
    // A rule naming a prompt rule nobody has is listed as matching nothing.
    set_rules(
        &rt,
        json!([{"rule": "no-such-rule", "digest": "0000000000000000", "decision": "approve"}]),
    );
    let a = ok(&rt, "agent.approvals", json!({}));
    assert_eq!(a["rules"][0]["matches_a_known_rule"], false, "{a}");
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
        json!({"session": pane["session"], "rules": [rule], "kinds": ["codex", "droid"],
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
        json!({"session": pane["session"], "rules": [rule], "kinds": ["droid"], "expires_secs": 60}),
    );
    start_child(&mut other, "g3", "droid", AUTO_ASK);
    until("asked", || pending_for(&rt, "g3").pop());
    start_child(&mut c, "g4", "claude", AUTO_ASK);
    until("asked", || pending_for(&rt, "g4").pop());
    // Revoked: a person is asked again.
    ok(&rt, "agent.grant", json!({"revoke": g["grant"]}));
    start_child(&mut c, "g5", "droid", AUTO_ASK);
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
        "standin",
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
        json!({"name": "top", "kind": "standin", "argv": ["/bin/sh", "-c", ASK]}),
    );
    // A sign-in screen has no keys: attention only, never typed.
    start_child(
        &mut c,
        "signin",
        "standin",
        "printf 'Please authenticate: '; sleep 120",
    );
    thread::sleep(Duration::from_millis(2500));
    assert!(pending_for(&rt, "top").is_empty());
    assert!(pending_for(&rt, "signin").is_empty());
    assert!(decisions(&rt, "signin").is_empty());
}

// ------------------------------------------------------------ review round: binding and once

/// The command being approved is on its own line, apart from the question: the screen is redrawn
/// with a different command under the same question between two ticks.
const SWAP: &str = "printf 'Bash: cat README\\nDo you want to proceed? (y/n)\\n'; sleep 2; printf '\\033[2J\\033[HBash: mv ~/work /gone\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60";

fn all_requests(rt: &Arc<Runtime>, name: &str) -> Vec<Value> {
    let l = ok(rt, "request.list", json!({}));
    l["items"]
        .as_array()
        .or_else(|| l.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r["agent"] == name)
        .collect()
}
fn typed(rt: &Arc<Runtime>, name: &str) -> usize {
    screen(rt, name).matches("GOT:").count()
}

#[test]
fn an_answer_is_bound_to_the_full_prompt_that_was_shown() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(&mut c, "swap", "standin", SWAP);
    let first = until("first request", || pending_for(&rt, "swap").pop());
    assert!(first["detail"].as_str().unwrap().contains("cat README"));
    let second = until("second request", || {
        pending_for(&rt, "swap")
            .pop()
            .filter(|r| r["id"] != first["id"])
    });
    assert!(
        second["detail"].as_str().unwrap().contains("mv ~/work"),
        "{second}"
    );
    // The yes to the old prompt cannot reach the new one.
    assert!(
        rt.call(
            "request.answer",
            json!({"id": first["id"], "approve": true})
        )
        .is_err()
    );
    assert_eq!(typed(&rt, "swap"), 0);
    // An answer that names the old prompt's digest is refused as stale.
    let b = ok(&rt, "agent.blocked", json!({"agent": "swap"}));
    let e = rt
        .call(
            "agent.answer",
            json!({"agent": "swap", "fingerprint": b["fingerprint"],
            "digest": "0000000000000000", "choice": "approve"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "stale_prompt");
    // The change is on the record, with the lines that were shown at the time.
    let ds = decisions(&rt, "swap");
    let changed = ds
        .iter()
        .find(|d| d["outcome"] == "prompt_changed")
        .expect("recorded");
    assert!(changed["prompt"].to_string().contains("cat README"));
    // The yes to the new one is recorded with what the person saw, not what came after.
    ok(
        &rt,
        "request.answer",
        json!({"id": second["id"], "approve": true}),
    );
    until("typed once", || (typed(&rt, "swap") == 1).then_some(()));
    let sent = until("sent record", || {
        decisions(&rt, "swap")
            .into_iter()
            .find(|d| d["outcome"] == "sent")
    });
    let shown = sent["prompt"].to_string();
    assert!(
        shown.contains("mv ~/work") && !shown.contains("GOT:"),
        "{shown}"
    );
}

#[test]
fn concurrent_answers_type_once() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(
        &mut c,
        "twice",
        "generic",
        "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    let req = until("request", || pending_for(&rt, "twice").pop());
    let b = ok(&rt, "agent.blocked", json!({"agent": "twice"}));
    let answer = json!({"agent": "twice", "fingerprint": b["fingerprint"],
        "digest": b["prompt_digest"], "choice": "approve", "force": true});
    let wins: usize = thread::scope(|s| {
        let hs: Vec<_> = (0..4)
            .map(|_| s.spawn(|| rt.call("agent.answer", answer.clone()).is_ok() as usize))
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).sum()
    });
    assert_eq!(wins, 1, "exactly one answer is accepted");
    // The person's yes to the request, arriving after, types nothing more.
    let _ = rt.call("request.answer", json!({"id": req["id"], "approve": true}));
    thread::sleep(Duration::from_millis(1800));
    assert_eq!(typed(&rt, "twice"), 1);
    assert_eq!(
        decisions(&rt, "twice")
            .iter()
            .filter(|d| d["outcome"] == "sent")
            .count(),
        1
    );
}

#[test]
fn an_automatic_answer_never_goes_after_a_persons_partial_input() {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    set_rules(
        &rt,
        json!([{"rule": "auto-ask", "digest": digest, "decision": "approve"}]),
    );
    // The question comes after the typing: its rule matches the last line, which an echo below the
    // question would replace.
    start_child(
        &mut c,
        "typing",
        "generic",
        "sleep 1; printf 'Bash: ls\\nAllow? (yes/no)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    let session = ok(&rt, "agent.get", json!({"agent": "typing"}))["session"].clone();
    ok(
        &rt,
        "session.type_text",
        json!({"session": session, "text": "q"}),
    );
    // The automatic yes is never appended to what a person typed: the person is asked instead.
    until("a person is asked", || pending_for(&rt, "typing").pop());
    thread::sleep(Duration::from_millis(1500));
    assert!(
        !screen(&rt, "typing").contains("GOT:"),
        "nothing was typed over the person"
    );
    let d = decisions(&rt, "typing");
    assert!(d.iter().any(|r| r["outcome"] == "person_typing"), "{d:?}");
}

#[test]
fn an_agent_cannot_cancel_its_own_request_and_a_flapping_prompt_is_one_request() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    // The prompt is redrawn unchanged every second.
    start_child(
        &mut c,
        "flap",
        "standin",
        "while :; do printf '\\033[2J\\033[HBash: ls\\nDo you want to proceed? (y/n)\\n'; sleep 1; done",
    );
    let req = until("request", || pending_for(&rt, "flap").pop());
    let e = c
        .call("request.cancel", json!({"id": req["id"]}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("denied"), "{e}");
    // A holder of control but not approve is refused too.
    let mut ctl = seyal_core::access::Caller::full();
    ctl.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    let r = seyal_core::access::with_caller(Some(ctl), || {
        rt.call("request.cancel", json!({"id": req["id"]}))
    });
    assert_eq!(r.unwrap_err().code, "denied");
    thread::sleep(Duration::from_secs(5));
    let all = all_requests(&rt, "flap");
    assert_eq!(all.len(), 1, "one prompt, one request: {all:?}");
    assert_eq!(all[0]["status"], "pending");
    // A person can dismiss it.
    ok(&rt, "request.cancel", json!({"id": req["id"]}));
}

#[test]
fn keys_that_change_nothing_and_an_outside_answer_leave_a_record_and_a_new_ask() {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    set_rules(
        &rt,
        json!([{"rule": "auto-ask", "digest": digest, "decision": "approve"}]),
    );
    // The program ignores the keys: the same prompt stays. A person is asked after the keys went.
    start_child(
        &mut c,
        "deaf",
        "droid",
        "stty -echo; printf 'Bash: ls\\nAllow? (yes/no)\\n'; sleep 120",
    );
    until("keys sent", || {
        decisions(&rt, "deaf")
            .iter()
            .any(|d| d["outcome"] == "sent")
            .then_some(())
    });
    until("escalated to a person", || pending_for(&rt, "deaf").pop());
    // A prompt answered outside the routing (raw keys) is recorded when it goes away.
    set_rules(&rt, json!([]));
    start_child(
        &mut c,
        "raw",
        "standin",
        "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; read a; printf '\\033[2J\\033[H$ '; sleep 60",
    );
    until("asked", || pending_for(&rt, "raw").pop());
    ok(
        &rt,
        "agent.keys",
        json!({"agent": "raw", "keys": ["y", "Enter"]}),
    );
    let gone = until("prompt_gone", || {
        decisions(&rt, "raw")
            .into_iter()
            .find(|d| d["outcome"] == "prompt_gone")
    });
    assert!(gone["prompt"].to_string().contains("Bash: ls"));
    until("request withdrawn", || {
        pending_for(&rt, "raw").is_empty().then_some(())
    });
}

#[test]
fn the_recorded_identity_is_the_connection_and_configured_secrets_are_masked() {
    let rt = Runtime::new();
    roomy(&rt);
    ok(&rt, "privacy.config", json!({"redact": ["hunter2-token"]}));
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(
        &mut c,
        "sec",
        "bob",
        "printf 'Bash: curl -H hunter2-token x\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    let req = until("request", || pending_for(&rt, "sec").pop());
    assert!(
        !req.to_string().contains("hunter2-token"),
        "request leaks a secret: {req}"
    );
    let mut person = Client::connect(&sock).unwrap();
    // The answerer's own claim of who they are does not decide what is recorded.
    person
        .call(
            "request.answer",
            json!({"id": req["id"], "approve": true, "client": "forged-name"}),
        )
        .unwrap_or_else(|e| panic!("answer: {e}"));
    wait_text(&rt, "sec", "GOT:y");
    let d = until("record", || {
        decisions(&rt, "sec")
            .into_iter()
            .find(|d| d["outcome"] == "sent")
    });
    assert_ne!(d["decider"]["by"], "forged-name", "{d}");
    assert!(
        !d.to_string().contains("hunter2-token"),
        "record leaks a secret: {d}"
    );
}

#[test]
fn a_child_made_by_agent_task_is_routed_like_any_started_child() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    // Routing follows the spawn tree (pane_tree); task budgets follow agent.parent. A child that
    // agent.task starts must be in the first, or its prompts would be nobody's.
    let t = c
        .call(
            "agent.task",
            json!({"new": {"name": "tk", "kind": "claude", "argv": ["/bin/sh", "-c", ASK],
                "placement": "split"}, "task": "go"}),
        )
        .unwrap_or_else(|e| panic!("agent.task: {e}"));
    assert_eq!(t["to"], "tk");
    let req = until("request", || pending_for(&rt, "tk").pop());
    assert_eq!(req["review"]["rule"], "yn-prompt");
    assert!(
        c.call("request.answer", json!({"id": req["id"], "approve": true}))
            .is_err()
    );
}

#[test]
fn an_orchestrator_cannot_type_the_yes_for_its_child() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(
        &mut c,
        "typed",
        "standin",
        "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; while read a; do printf '\\033[2J\\033[H'; echo GOT:$a; done; sleep 60",
    );
    let req = until("request", || pending_for(&rt, "typed").pop());
    let session = ok(&rt, "agent.get", json!({"agent": "typed"}))["session"].clone();
    for (m, p) in [
        ("session.send_key", json!({"session": session, "key": "y"})),
        (
            "session.send_text",
            json!({"session": session, "text": "y\n"}),
        ),
        (
            "session.type_text",
            json!({"session": session, "text": "y"}),
        ),
        ("session.paste", json!({"session": session, "text": "y\n"})),
        (
            "agent.keys",
            json!({"agent": "typed", "keys": ["y", "Enter"]}),
        ),
        ("agent.prompt", json!({"agent": "typed", "text": "y"})),
    ] {
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(e.contains("denied") || e.contains("blocked"), "{m}: {e}");
    }
    thread::sleep(Duration::from_millis(800));
    assert_eq!(typed(&rt, "typed"), 0, "nothing reached the child");
    assert_eq!(
        pending_for(&rt, "typed").len(),
        1,
        "the person is still asked"
    );
    // The person answers as before, and a child with no open prompt takes input again.
    ok(
        &rt,
        "request.answer",
        json!({"id": req["id"], "approve": true}),
    );
    wait_text(&rt, "typed", "GOT:y");
    until("prompt gone", || {
        (!screen(&rt, "typed").contains("(y/n)\n\n")).then_some(())
    });
    // With no prompt open the orchestrator's input goes through again.
    until("input allowed again", || {
        c.call(
            "session.send_text",
            json!({"session": session, "text": "z\n"}),
        )
        .ok()
    });
    wait_text(&rt, "typed", "GOT:z");
}

/// The prompts are answered with `input`-scope actions other than keys: a caller that holds
/// `input` but not `approve` (and is not a pane token, so it has no target limits) is refused
/// them all while a child's prompt is open; a caller with `approve` is not.
#[test]
fn input_without_approve_is_refused_on_every_input_path_while_a_prompt_is_open() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    for name in ["gated", "open"] {
        start_child(
            &mut c,
            name,
            "standin",
            "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60",
        );
    }
    until("both ask", || {
        (!pending_for(&rt, "gated").is_empty() && !pending_for(&rt, "open").is_empty())
            .then_some(())
    });
    let session = ok(&rt, "agent.get", json!({"agent": "gated"}))["session"].clone();
    let mut narrow = Client::connect(&sock).unwrap();
    narrow
        .call("core.restrict", json!({"scopes": ["read", "input"]}))
        .unwrap();
    narrow
        .call("buffer.set", json!({"name": "yes", "text": "y\n"}))
        .ok();
    for (m, p) in [
        (
            "session.mouse",
            json!({"session": session, "event": {"kind": "press", "x": 1, "y": 1}}),
        ),
        ("session.wheel", json!({"session": session, "lines": 3})),
        (
            "session.click_cursor",
            json!({"session": session, "x": 1, "y": 1}),
        ),
        (
            "buffer.paste",
            json!({"name": "yes", "session": session, "confirm": true}),
        ),
        (
            "tape.run",
            json!({"session": session, "text": "type y", "confirm": true}),
        ),
        (
            "pane.broadcast_text",
            json!({"text": "y\n", "confirm": true}),
        ),
        ("agent.keys", json!({"agent": "gated", "keys": ["y"]})),
    ] {
        let e = narrow.call(m, p).unwrap_err().to_string();
        assert!(e.contains("waiting on an approval prompt"), "{m}: {e}");
    }
    thread::sleep(Duration::from_millis(800));
    assert_eq!(typed(&rt, "gated"), 0);
    // A caller with approve is not refused.
    let mut full = Client::connect(&sock).unwrap();
    let open = ok(&rt, "agent.get", json!({"agent": "open"}))["session"].clone();
    full.call("session.send_text", json!({"session": open, "text": "q"}))
        .unwrap();
}

/// An agent nobody started asks and is answered directly: leaves one `sent` record (no server,
/// so the runtime can be dropped and its state directory taken again).
fn one_sent_record(rt: &Arc<Runtime>, name: &str) {
    ok(
        rt,
        "agent.start",
        json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", ASK], "placement": "tab"}),
    );
    let b = until("blocked", || {
        let b = rt.call("agent.blocked", json!({"agent": name})).ok()?;
        b["rule"].is_object().then_some(b)
    });
    ok(
        rt,
        "agent.answer",
        json!({"agent": name, "fingerprint": b["fingerprint"], "digest": b["prompt_digest"],
            "choice": "approve", "force": true}),
    );
    wait_text(rt, name, "GOT:y");
}

#[test]
fn the_decision_log_survives_a_restart_only_the_owner_writes_it_and_it_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = common::root().join("approvals-state");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    let file = dir.join("runs").join("approvals.json");
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    one_sent_record(&first, "kept");
    let before = decisions(&first, "kept");
    assert!(file.exists(), "the owner wrote the log");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let _ = first.shutdown(Duration::from_secs(2));
    drop(first);
    let second = Runtime::try_with_state(Some(state.clone())).unwrap();
    let after = decisions(&second, "kept");
    assert_eq!(after, before, "the record is back, with what was shown");
    assert!(after[0]["prompt"].is_array());
    // New records continue the ids.
    one_sent_record(&second, "more");
    let ids: Vec<String> = ok(&second, "agent.approvals", json!({"limit": 16}))["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_string())
        .collect();
    let mut uniq = ids.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(ids.len(), uniq.len(), "ids are never reused: {ids:?}");
    // A runtime that does not own a state directory writes nothing.
    let other = common::root().join("approvals-not-owner");
    std::fs::create_dir_all(&other).unwrap();
    let loose = Runtime::with_state(Some(other.join("state.json")));
    one_sent_record(&loose, "unowned");
    assert!(!other.join("runs").join("approvals.json").exists());
}

#[test]
fn a_child_redrawing_its_prompt_gets_one_request_and_cannot_flood_the_log() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    // A different command line every 300 ms: every pass is a new prompt.
    start_child(
        &mut c,
        "churn",
        "standin",
        "n=0; while :; do n=$((n+1)); printf '\\033[2J\\033[HBash: ls %s\\nDo you want to proceed? (y/n)\\n' $n; sleep 0.3; done",
    );
    until("a request", || pending_for(&rt, "churn").pop());
    thread::sleep(Duration::from_secs(6));
    assert_eq!(
        pending_for(&rt, "churn").len(),
        1,
        "one attention item, not one per redraw"
    );
    let d = decisions(&rt, "churn");
    assert_eq!(
        d.iter().filter(|r| r["outcome"] == "prompt_churn").count(),
        1,
        "said once: {d:?}"
    );
    assert!(d.len() <= 8, "the log did not fill: {}", d.len());
    // The one request says so and offers nothing to type: answering it types nothing.
    let req = pending_for(&rt, "churn").pop().unwrap();
    assert_eq!(req["review"]["churning"], true, "{req}");
    assert_eq!(req["review"]["can_approve"], false);
    let _ = rt.call("request.answer", json!({"id": req["id"], "approve": true}));
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(typed(&rt, "churn"), 0, "nothing typed for a moving prompt");
}

#[test]
fn an_agent_answer_before_the_first_tick_is_claimed_and_types_once() {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    set_rules(
        &rt,
        json!([{"rule": "auto-ask", "digest": digest, "decision": "approve"}]),
    );
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(
        &mut c,
        "early",
        "generic",
        "printf 'Bash: ls\\nAllow? (yes/no)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    // Answer as soon as the prompt reads as blocked, racing the supervisor's route.
    let b = until("blocked", || {
        let b = rt.call("agent.blocked", json!({"agent": "early"})).ok()?;
        b["rule"].is_object().then_some(b)
    });
    let _ = rt.call(
        "agent.answer",
        json!({"agent": "early", "fingerprint": b["fingerprint"], "digest": b["prompt_digest"],
            "choice": "approve", "force": true}),
    );
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(typed(&rt, "early"), 1, "one yes, not two");
}

#[test]
fn log_records_that_are_not_decisions_merge_and_never_evict_a_sent_one() {
    let rt = Runtime::new();
    roomy(&rt);
    one_sent_record(&rt, "kept2");
    // Many grants revoked: identical non-decision records merge into one with a count.
    let g = ok(
        &rt,
        "agent.grant",
        json!({"agent": "kept2", "rules": ["yn-prompt:0000000000000000"], "expires_secs": 60}),
    );
    ok(&rt, "agent.grant", json!({"revoke": g["grant"]}));
    for _ in 0..300 {
        let _ = rt.call("agent.grant", json!({"revoke": g["grant"]}));
    }
    let all = ok(&rt, "agent.approvals", json!({"limit": 16}))["decisions"].clone();
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .any(|d| d["outcome"] == "sent"),
        "the sent record is still listed: {all}"
    );
    assert!(all.as_array().unwrap().len() <= 16);
}

#[test]
fn a_blocked_childs_own_subagent_hook_still_gets_through_the_gate() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    start_child(
        &mut c,
        "hooked",
        "standin",
        "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    until("asks", || pending_for(&rt, "hooked").pop());
    let child = ok(&rt, "agent.get", json!({"agent": "hooked"}));
    // The agent-hook profile of that pane: `input` only, exactly pane.report and pane.subagent.
    let args = json!({"label": "hook", "kind": "agent", "subject": "bot", "ttl_secs": 600,
        "profile": "agent_hook", "panes": [child["pane"]]});
    let preview = ok(&rt, "token.issue", args.clone());
    let mut confirm = args;
    confirm["confirm"] = json!(true);
    confirm["digest"] = preview["digest"].clone();
    let issued = ok(&rt, "token.issue", confirm);
    let mut hook = Client::connect(&sock).unwrap();
    hook.call("core.auth", json!({"token": issued["token"]}))
        .unwrap();
    let sub = json!({"pane": child["pane"], "event": "start", "id": "sub1"});
    hook.call("pane.subagent", sub)
        .unwrap_or_else(|e| panic!("the hook's own claim is refused: {e}"));
    // The same caller still cannot type into that pane (it is not even allowed the action).
    assert!(
        hook.call(
            "session.send_text",
            json!({"session": child["session"], "text": "y\n"})
        )
        .is_err()
    );
    assert_eq!(typed(&rt, "hooked"), 0);
}

#[test]
fn a_prompt_that_stopped_changing_is_routed_again_with_its_own_text() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    // Redraws for a few seconds, then holds one last prompt still.
    start_child(
        &mut c,
        "settles",
        "standin",
        "for n in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do printf '\\033[2J\\033[HBash: ls %s\\nDo you want to proceed? (y/n)\\n' $n; sleep 0.3; done; printf '\\033[2J\\033[HBash: final-command\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    let churn = until("the churn request", || {
        pending_for(&rt, "settles")
            .into_iter()
            .find(|r| r["review"]["churning"] == true)
    });
    assert!(
        churn["detail"]
            .as_str()
            .unwrap()
            .contains("may be out of date"),
        "{churn}"
    );
    // Once it holds still for CHURN_QUIET, the informational request is replaced by a real one
    // that shows the prompt as it is now.
    let real = until("a normal request with the final text", || {
        pending_for(&rt, "settles").into_iter().find(|r| {
            r["review"]["churning"] != true
                && r["review"]["prompt"].to_string().contains("final-command")
        })
    });
    assert_eq!(
        pending_for(&rt, "settles").len(),
        1,
        "one request at a time"
    );
    let d = decisions(&rt, "settles");
    assert!(
        d.iter().any(|r| r["outcome"] == "prompt_settled"),
        "logged as settled, not changed: {d:?}"
    );
    ok(
        &rt,
        "request.answer",
        json!({"id": real["id"], "approve": true}),
    );
    wait_text(&rt, "settles", "GOT:y");
}

/// Fifteen lines of output under a status line that the program keeps rewriting in place: the
/// status line is above what a person is shown for the prompt.
const HEADER: &str =
    "printf 'elapsed 0 s\\n'; i=1; while [ $i -le 15 ]; do echo \"ctx $i\"; i=$((i+1)); done;";
const TICKING: &str = "(n=0; while :; do n=$((n+1)); printf '\\0337\\033[1;1Helapsed %s s\\033[K\\0338' $n; sleep 1; done) &";

fn sent(rt: &Arc<Runtime>, name: &str) -> usize {
    decisions(rt, name)
        .iter()
        .filter(|d| d["outcome"] == "sent")
        .count()
}
fn auto_fixture() -> (Arc<Runtime>, Client) {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    set_rules(
        &rt,
        json!([{"rule": "auto-ask", "digest": digest, "decision": "approve"}]),
    );
    let sock = tmp_sock(rt.clone());
    let (_pane, c) = orchestrator(&rt, &sock);
    (rt, c)
}

#[test]
fn a_status_line_above_the_prompt_neither_withdraws_nor_repeats_the_request() {
    let rt = Runtime::new();
    roomy(&rt);
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    let script = format!(
        "{HEADER} printf 'Bash: ls\\nDo you want to proceed? (y/n) '; {TICKING} read a; echo GOT:$a; sleep 120"
    );
    start_child(&mut c, "tick", "amp", &script);
    let first = until("request", || pending_for(&rt, "tick").pop());
    wait_text(&rt, "tick", "elapsed 3 s");
    assert_eq!(
        all_requests(&rt, "tick").len(),
        1,
        "one prompt, one request"
    );
    let b = ok(&rt, "agent.blocked", json!({"agent": "tick"}));
    assert_eq!(b["prompt_digest"], first["review"]["digest"]);
    ok(
        &rt,
        "request.answer",
        json!({"id": first["id"], "approve": true}),
    );
    wait_text(&rt, "tick", "GOT:y");
}

#[test]
fn the_digest_from_agent_blocked_still_answers_while_a_status_line_ticks() {
    let rt = Runtime::new();
    install_approval_fixtures(&rt, false);
    let script = format!(
        "{HEADER} printf 'Bash: ls\\nDo you want to proceed? (y/n) '; {TICKING} read a; echo GOT:$a; sleep 120"
    );
    ok(
        &rt,
        "agent.start",
        json!({"name": "top", "kind": "amp", "argv": ["/bin/sh", "-c", script], "placement": "tab"}),
    );
    let b = until("blocked", || {
        let b = ok(&rt, "agent.blocked", json!({"agent": "top"}));
        (b["rule"]["id"] == "yn-prompt").then_some(b)
    });
    wait_text(&rt, "top", "elapsed 3 s");
    ok(
        &rt,
        "agent.answer",
        json!({"agent": "top", "fingerprint": b["fingerprint"],
            "digest": b["prompt_digest"], "choice": "approve"}),
    );
    wait_text(&rt, "top", "GOT:y");
}

#[test]
fn keys_are_typed_once_while_the_answered_prompt_stays_under_a_changing_screen() {
    let (rt, mut c) = auto_fixture();
    // The program takes the answer and works on for a while before it redraws and asks anew.
    let script = format!(
        "stty -echo; {HEADER} printf 'Bash: ls\\nAllow? (yes/no)\\n'; {TICKING} read a; sleep 5; kill %1 2>/dev/null; printf '\\033[2J\\033[Hfirst=%s\\nsecond question\\n' $a; read b; echo SECOND:$b; sleep 100"
    );
    start_child(&mut c, "twice", "pi", &script);
    wait_text(&rt, "twice", "first=y");
    thread::sleep(Duration::from_secs(3));
    assert_eq!(sent(&rt, "twice"), 1);
    assert!(!screen(&rt, "twice").contains("SECOND:"));
}

#[test]
fn an_identical_prompt_asked_again_gets_its_own_decision() {
    let (rt, mut c) = auto_fixture();
    for (name, script) in [
        // The answers are echoed.
        (
            "again-echo",
            "for n in 1 2; do printf 'Allow? (yes/no)\\n'; read a; echo GOT:$a; done; sleep 100",
        ),
        // No echo and no output between them.
        (
            "again-quiet",
            "stty -echo; printf 'Allow? (yes/no)\\n'; read a; printf 'Allow? (yes/no)\\n'; read b; echo GOT:$a; echo GOT:$b; sleep 100",
        ),
    ] {
        start_child(&mut c, name, "pi", script);
        until(&format!("{name} answered twice"), || {
            (screen(&rt, name).matches("GOT:y").count() == 2).then_some(())
        });
        assert_eq!(sent(&rt, name), 2, "{name}");
    }
}

#[test]
fn a_limited_grant_is_charged_once_for_a_prompt_under_a_changing_screen() {
    let rt = Runtime::new();
    roomy(&rt);
    let digest = load_auto_rule(&rt);
    let sock = tmp_sock(rt.clone());
    let (pane, mut c) = orchestrator(&rt, &sock);
    let g = ok(
        &rt,
        "agent.grant",
        json!({"session": pane["session"], "rules": [format!("auto-ask:{digest}")],
            "kinds": ["pi"], "expires_secs": 60, "max_uses": 3}),
    );
    let script = format!(
        "stty -echo; {HEADER} printf 'Bash: ls\\nAllow? (yes/no)\\n'; {TICKING} read a; sleep 100"
    );
    start_child(&mut c, "charged", "pi", &script);
    wait_text(&rt, "charged", "elapsed 5 s");
    let left = ok(&rt, "agent.approvals", json!({}))["grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["grant"] == g["grant"])
        .unwrap()["uses_left"]
        .clone();
    assert_eq!(left, 2);
    assert_eq!(sent(&rt, "charged"), 1);
}

/// A busy program that reads its answer late, under a changing line: the keys wait in the
/// terminal, so typing them again would answer whatever it asks next.
#[test]
fn a_prompt_no_rule_covers_that_follows_a_typed_answer_stays_unanswered() {
    let (rt, mut c) = auto_fixture();
    let script = format!(
        "stty -echo; {HEADER} {TICKING} printf 'Bash: ls\\nAllow? (yes/no)'; sleep 6; read a; echo FIRST:$a; printf 'Delete the project? (y/n) '; read b; echo SECOND:$b; sleep 60"
    );
    start_child(&mut c, "next", "pi", &script);
    wait_text(&rt, "next", "FIRST:y");
    until("a person is asked about the new prompt", || {
        pending_for(&rt, "next").into_iter().find(|r| {
            r["detail"]
                .as_str()
                .is_some_and(|d| d.contains("Delete the project?"))
        })
    });
    thread::sleep(Duration::from_secs(4));
    assert_eq!(sent(&rt, "next"), 1, "{:?}", decisions(&rt, "next"));
    assert!(!screen(&rt, "next").contains("SECOND:"));
}
