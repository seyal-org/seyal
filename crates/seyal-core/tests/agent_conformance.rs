//! Provider-neutral conformance matrix (#88). One table, one runtime path: every kind, built in or
//! defined by a manifest, must behave the same through the same actions. These rows run stand-in
//! processes, so they prove the runtime has no provider-specific branch; they say nothing about a
//! real CLI. Real-client qualification is separate and recorded in docs/agent-conformance.md.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).err().map(|e| e.code).unwrap_or_default()
}
fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    // The deadline only bounds a failure: under a loaded host spawning and observing is slow.
    let end = Instant::now() + Duration::from_secs(secs.max(60));
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn state(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.get", json!({"agent": name}))["state"]
        .as_str()
        .unwrap_or("")
        .to_string()
}
fn start(r: &Arc<Runtime>, name: &str, kind: &str, script: &str) {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["sh", "-c", script]}),
    );
}

/// Built-in kinds plus one agent defined only by a manifest.
const KINDS: &[&str] = &[
    "claude", "codex", "gemini", "opencode", "amp", "pi", "droid", "copilot", "bob", "customx",
];
const CUSTOM: &str = r#"{"version":1,"kinds":{"customx":{"command":["sh"],"process_names":["customx"],"identify":["customx"]}}}"#;

#[test]
fn every_kind_follows_the_same_lifecycle_approval_and_exit_rules() {
    let r = Runtime::new();
    ok(&r, "agent.manifest_load", json!({"json": CUSTOM}));
    for kind in KINDS {
        let n = format!("c-{kind}");
        // Approval: detected as blocked, never answered by itself, a prompt is refused, and only
        // an explicit answer bound to the shown prompt gets through.
        start(
            &r,
            &n,
            kind,
            "printf 'Do you want to proceed? (y/n) '; read a; echo GOT:$a; sleep 60",
        );
        until(&format!("{kind} blocked"), 15, || {
            (state(&r, &n) == "blocked").then_some(())
        });
        assert_eq!(
            code(&r, "agent.prompt", json!({"agent": n, "text": "hi"})),
            "blocked",
            "{kind}: a prompt must not reach an approval"
        );
        let fp = ok(&r, "agent.blocked", json!({"agent": n}))["fingerprint"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            code(
                &r,
                "agent.answer",
                json!({"agent": n, "fingerprint": "0000", "choice": "approve"})
            ),
            "stale_prompt",
            "{kind}"
        );
        ok(
            &r,
            "agent.answer",
            json!({"agent": n, "fingerprint": fp, "choice": "approve"}),
        );
        until(&format!("{kind} answered"), 15, || {
            let t = ok(&r, "agent.read", json!({"agent": n, "redact": false}));
            t["text"]
                .as_str()
                .unwrap_or("")
                .contains("GOT:y")
                .then_some(())
        });
        ok(&r, "agent.close", json!({"agent": n}));

        // Exit: a process that ends is reported as ended, not as working or idle.
        let e = format!("e-{kind}");
        start(&r, &e, kind, "echo finished");
        let end = until(&format!("{kind} exit"), 15, || {
            let s = state(&r, &e);
            matches!(s.as_str(), "done" | "failed").then_some(s)
        });
        assert_eq!(end, "done", "{kind}: a clean exit is done");
        eprintln!("conformance kind={kind} class=fixture approval=ok exit=ok");
    }
}

#[test]
fn inventory_lists_manifest_defined_agents_and_bob_without_claiming_qualification() {
    let r = Runtime::new();
    let before = ok(&r, "integration.inventory", json!({}));
    let rows = |v: &Value| v["harnesses"].as_array().unwrap().clone();
    assert!(
        !rows(&before).iter().any(|h| h["kind"] == "customx"),
        "a manifest kind is not listed before it is loaded"
    );
    for h in rows(&before) {
        assert_eq!(h["source"], "builtin", "{h}");
    }
    ok(&r, "agent.manifest_load", json!({"json": CUSTOM}));
    let after = rows(&ok(&r, "integration.inventory", json!({})));
    let custom = after
        .iter()
        .find(|h| h["kind"] == "customx")
        .expect("customx listed");
    assert_eq!(custom["source"], "manifest");
    assert_eq!(custom["installed"], true, "sh is on PATH: {custom}");
    let bob = after
        .iter()
        .find(|h| h["kind"] == "bob")
        .expect("bob listed");
    assert_eq!(bob["source"], "builtin");
    assert!(
        after.iter().all(|h| h["qualified"] == false),
        "no kind is qualified by an inventory"
    );
}

#[test]
fn a_manifest_defined_agent_starts_from_its_command_without_argv() {
    let r = Runtime::new();
    assert_eq!(
        code(&r, "agent.start", json!({"name": "m0", "kind": "customx"})),
        "invalid_params",
        "an unknown kind needs an argv until a manifest names its command"
    );
    ok(&r, "agent.manifest_load", json!({"json": CUSTOM}));
    ok(&r, "agent.start", json!({"name": "m1", "kind": "customx"}));
    until("customx is running", 15, || {
        (state(&r, "m1") != "done").then_some(())
    });
    ok(&r, "agent.close", json!({"agent": "m1"}));
}

#[test]
fn a_manifest_override_of_a_built_in_command_is_honoured_by_start_fan_out_and_inventory() {
    const GONE: &str = "seyal-test-no-such-program-conformance";
    let r = Runtime::new();
    let row = |r: &Arc<Runtime>, kind: &str| {
        ok(r, "integration.inventory", json!({}))["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["kind"] == kind)
            .cloned()
            .unwrap_or_else(|| panic!("{kind} not listed"))
    };
    assert_eq!(row(&r, "bob")["source"], "builtin");
    let m = json!({"version": 1, "kinds": {"bob": {"command": [GONE]}}});
    ok(&r, "agent.manifest_load", json!({"json": m.to_string()}));
    let bob = row(&r, "bob");
    assert_eq!(bob["source"], "manifest", "{bob}");
    assert_eq!(bob["installed"], false, "{bob}");
    // Start and fan-out resolve the overriding command, find it missing, and start nothing.
    assert_eq!(
        code(&r, "agent.start", json!({"name": "o1", "kind": "bob"})),
        "not_installed"
    );
    assert_eq!(
        code(
            &r,
            "fan.start",
            json!({"id": "fo", "repo": "/nonexistent-conformance-repo", "prompt": "p",
                "attempts": [{"kind": "bob"}]})
        ),
        "not_installed"
    );
    assert_eq!(
        ok(&r, "agent.list", json!({})).as_array().map(Vec::len),
        Some(0)
    );
    // Another kind keeps its shipped command.
    assert_eq!(row(&r, "gemini")["source"], "builtin");
}
