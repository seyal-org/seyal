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
    "claude", "codex", "gemini", "opencode", "copilot", "bob", "customx",
];
const CUSTOM: &str = r#"{"version":1,"kinds":{"customx":{"command":["sh"],"process_names":["customx"],"identify":["customx"]}}}"#;

#[test]
fn every_kind_follows_the_same_lifecycle_approval_and_exit_rules() {
    let r = Runtime::new();
    let mut fixture: Value = serde_json::from_str(CUSTOM).unwrap();
    let stock = seyal_core::agents::manifest::Manifest::builtin();
    for kind in ["claude", "codex", "opencode", "bob"] {
        let mut entry = serde_json::to_value(&stock.kinds[kind]).unwrap();
        entry["rules"].as_array_mut().unwrap().push(json!({
            "id":"fixture-yn","state":"blocked","wait":"approval",
            "last_line":["do you want to proceed? (y/n)"],
            "approve_keys":["y","Enter"],"deny_keys":["n","Enter"]
        }));
        fixture["kinds"][kind] = entry;
    }
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": fixture.to_string()}),
    );
    for kind in KINDS {
        let n = format!("c-{kind}");
        // Approval: detected as blocked, never answered by itself, a prompt is refused, and only
        // an explicit answer bound to the shown prompt gets through.
        let (prompt, response) = match *kind {
            "copilot" => (
                include_str!("fixtures/screens/copilot-1.0.129-approval.txt"),
                "GOT:",
            ),
            "gemini" => (
                include_str!("fixtures/screens/gemini-0.74.1-approval.txt"),
                "GOT:",
            ),
            _ => ("Do you want to proceed? (y/n)", "GOT:y"),
        };
        let script = format!("cat <<'PROMPT'\n{prompt}\nPROMPT\nread a; echo GOT:$a; sleep 60");
        start(&r, &n, kind, &script);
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
                .contains(response)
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
    ok(&r, "agent.manifest_load", json!({"json": CUSTOM}));
    let after = rows(&ok(&r, "integration.inventory", json!({})));
    let custom = after
        .iter()
        .find(|h| h["kind"] == "customx")
        .expect("customx listed");
    assert_eq!(custom["installed"], true, "sh is on PATH: {custom}");
    assert_eq!(custom["source"], "manifest", "{custom}");
    let bob = after
        .iter()
        .find(|h| h["kind"] == "bob")
        .expect("bob listed");
    assert!(bob["installed"].is_boolean(), "{bob}");
    assert_eq!(bob["source"], "builtin", "{bob}");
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
fn a_manifest_resume_form_is_validated_listed_and_used() {
    let r = Runtime::new();
    let bad = r#"{"version":1,"kinds":{"customx":{"resume":["sh","-c","echo {}"]}}}"#;
    assert_eq!(
        code(&r, "agent.manifest_load", json!({"json": bad})),
        "invalid_manifest"
    );
    let m = r#"{"version":1,"kinds":{"customx":{"command":["sh"],"resume":["sh","-c","echo resumed-$0; sleep 60"]}}}"#;
    ok(&r, "agent.manifest_load", json!({"json": m}));
    let inv = ok(&r, "integration.inventory", json!({}));
    let row = inv["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["kind"] == "customx")
        .unwrap()
        .clone();
    assert_eq!(row["resume"], true, "{row}");
    assert_eq!(
        code(
            &r,
            "agent.start",
            json!({"name": "rz", "kind": "customx", "resume": "--evil"})
        ),
        "unsupported",
        "an id that is an option is refused"
    );
    ok(
        &r,
        "agent.start",
        json!({"name": "rs", "kind": "customx", "resume": "abc-1"}),
    );
    until("resumed", 15, || {
        let t = ok(&r, "agent.read", json!({"agent": "rs", "redact": false}));
        t["text"]
            .as_str()
            .unwrap_or("")
            .contains("resumed-abc-1")
            .then_some(())
    });
    ok(&r, "agent.close", json!({"agent": "rs"}));
}
