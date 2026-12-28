//! Agent orchestration actions (agents_ext) through `Runtime::call`, against real PTY children.
mod common;

use std::{
    path::PathBuf,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::{ACTIONS, Runtime};

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    common::code(r.call(m, p).expect_err(m))
}
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syext-it-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    // The deadline only bounds a failure: under a loaded host spawning and observing agents is slow.
    let end = Instant::now() + Duration::from_secs(secs.max(60));
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn start(r: &Arc<Runtime>, name: &str, kind: &str, script: &str) -> Value {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["sh", "-c", script]}),
    )
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}
fn wait_text(r: &Arc<Runtime>, name: &str, needle: &str) {
    until(&format!("{name} shows {needle}"), 10, || {
        screen(r, name).contains(needle).then_some(())
    });
}
fn state(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.get", json!({"agent": name}))["state"]
        .as_str()
        .unwrap()
        .to_string()
}
/// The token an agent got in its environment, read off its own screen.
fn token(r: &Arc<Runtime>, name: &str) -> String {
    // Poll for the output line itself: "TOK=" alone can first match other text on the screen
    // (the command line, a partial write), which made this fail under load.
    until(&format!("{name} prints its token"), 10, || {
        screen(r, name)
            .lines()
            .find_map(|l| l.strip_prefix("TOK="))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    })
}
const TOK: &str = "echo TOK=$SEYAL_AGENT_TOKEN; echo '> '; sleep 60";

#[test]
fn every_action_is_registered_with_a_scope() {
    let names = [
        "agent.label",
        "agent.rename",
        "agent.describe",
        "agent.meta",
        "agent.read",
        "agent.keys",
        "agent.blocked",
        "agent.answer",
        "agent.attach",
        "agent.release",
        "agent.focus",
        "agent.manifest",
        "agent.manifest_load",
        "agent.manifest_rollback",
        "agent.explain",
        "agent.discover",
        "agent.presets",
        "agent.start_preset",
        "agent.delegate",
        "agent.delegation",
        "agent.delegation_result",
        "agent.cancel",
        "agent.children",
        "agent.rollup",
        "agent.inbox",
        "agent.settle",
        "agent.mark_unread",
        "agent.snooze",
        "agent.queue_reply",
        "agent.queue_list",
        "agent.mail_send",
        "agent.mail_read",
        "agent.mail_ack",
        "agent.mail_policy",
        "agent.mail_grant",
        "fan.start",
        "fan.status",
        "fan.compare",
        "fan.select",
        "review.comment",
        "review.list",
        "review.send",
        "ship.preview",
        "ship.commit",
        "ship.push",
        "ship.pr",
        "ship.merge_check",
    ];
    for n in names {
        let a = ACTIONS
            .iter()
            .find(|a| a.name == n)
            .unwrap_or_else(|| panic!("{n}"));
        assert!(
            ["read", "input", "control", "approve"].contains(&a.scope),
            "{n}"
        );
    }
    for n in ["agent.answer", "ship.commit", "ship.push", "ship.pr"] {
        assert_eq!(
            ACTIONS.iter().find(|a| a.name == n).unwrap().scope,
            "approve"
        );
    }
}

// ---------------------------------------------------------------- AGT-004

#[test]
fn labels_alias_rename_and_identity_expiry() {
    let r = rt();
    start(&r, "a1", "fake", "sleep 60");
    start(&r, "a2", "fake", "sleep 60");
    ok(
        &r,
        "agent.label",
        json!({"agent": "a1", "alias": "Reviewer", "labels": {"team": "x", "tier": "1"}}),
    );
    ok(
        &r,
        "agent.label",
        json!({"agent": "a1", "labels": {"tier": null}}),
    );
    let d = ok(&r, "agent.describe", json!({"agent": "a1"}));
    assert_eq!(d["alias"], "Reviewer");
    assert_eq!(d["labels"], json!({"team": "x"}));
    assert_eq!(
        code(
            &r,
            "agent.label",
            json!({"agent": "a1", "labels": {"Bad Key": "x"}})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "agent.rename", json!({"agent": "a1", "to": "a2"})),
        "conflict"
    );
    assert_eq!(
        code(&r, "agent.rename", json!({"agent": "a1", "to": "Bad"})),
        "invalid_params"
    );
    ok(&r, "agent.rename", json!({"agent": "a1", "to": "rev"}));
    assert_eq!(code(&r, "agent.get", json!({"agent": "a1"})), "not_found");
    assert_eq!(
        ok(&r, "agent.describe", json!({"agent": "rev"}))["labels"]["team"],
        "x"
    );
    // The name expires with its occupant: a new agent under the same name starts clean.
    ok(&r, "agent.close", json!({"agent": "rev"}));
    start(&r, "rev", "fake", "sleep 60");
    let d = ok(&r, "agent.describe", json!({"agent": "rev"}));
    assert_eq!(d["labels"], json!({}));
    assert!(d["alias"].is_null());
}

// ---------------------------------------------------------------- AGT-005

#[test]
fn read_is_bounded_plain_redacted_and_respects_private() {
    let r = rt();
    start(
        &r,
        "rd",
        "fake",
        "for i in 1 2 3 4 5 6; do echo line$i; done; echo token=hunter2value; echo key sk-abcdefghijklmnop123456; sleep 60",
    );
    wait_text(&r, "rd", "sk-abc");
    let v = ok(&r, "agent.read", json!({"agent": "rd", "lines": 3}));
    assert_eq!(v["lines"], 3);
    assert_eq!(v["source"], "observed");
    assert_eq!(v["format"], "plain");
    let t = v["text"].as_str().unwrap();
    assert!(
        t.contains("[redacted]") && !t.contains("hunter2") && !t.contains("sk-abcdef"),
        "{t}"
    );
    assert!(!t.contains("line1"), "bounded to the tail: {t}");
    assert_eq!(v["redacted"], true);
    assert_eq!(
        code(&r, "agent.read", json!({"agent": "rd", "format": "html"})),
        "unsupported"
    );
    // styled output that contained a secret is downgraded to redacted plain text
    let v = ok(
        &r,
        "agent.read",
        json!({"agent": "rd", "format": "ansi", "lines": 3}),
    );
    assert_eq!(v["format"], "plain");
    assert_eq!(v["format_downgraded"], true);
    ok(&r, "agent.label", json!({"agent": "rd", "private": true}));
    assert_eq!(code(&r, "agent.read", json!({"agent": "rd"})), "private");
}

// ---------------------------------------------------------------- AGT-006

#[test]
fn keys_are_queued_not_executed_and_validated() {
    let r = rt();
    start(&r, "k", "fake", "read a; echo GOT-$a; sleep 60");
    let v = ok(
        &r,
        "agent.keys",
        json!({"agent": "k", "keys": ["h", "i", "Enter"]}),
    );
    assert_eq!(v["queued"], 3);
    assert_eq!(
        v["executed"], false,
        "queued input is not an executed action"
    );
    wait_text(&r, "k", "GOT-hi");
    assert_eq!(
        code(
            &r,
            "agent.keys",
            json!({"agent": "k", "keys": ["NoSuchKey"]})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "agent.keys", json!({"agent": "k", "keys": []})),
        "invalid_params"
    );
    ok(
        &r,
        "agent.keys",
        json!({"agent": "k", "keys": ["ctrl+c", "C-d", "alt+x", "shift+Tab", "F5", "Escape"]}),
    );
}

// ---------------------------------------------------------------- AGT-010

#[test]
fn blocked_prompt_is_answered_only_by_explicit_matching_action() {
    let r = rt();
    start(
        &r,
        "b",
        "fake",
        "printf 'Do you want to proceed? (y/n) '; read a; echo GOT:$a; sleep 60",
    );
    until("blocked", 10, || {
        (state(&r, "b") == "blocked").then_some(())
    });
    // A new prompt must not be injected into the approval.
    assert_eq!(
        code(&r, "agent.prompt", json!({"agent": "b", "text": "hello"})),
        "blocked"
    );
    let info = ok(&r, "agent.blocked", json!({"agent": "b"}));
    assert_eq!(info["blocked"], true);
    assert_eq!(info["source"], "observed");
    assert_eq!(info["inferred"], true);
    // native-screen routing names the exact session/pane and the actions to reach it
    let nat = &info["native_screen"];
    assert_eq!(nat["focus"]["action"], "agent.focus");
    assert_eq!(nat["focus"]["params"]["agent"], "b");
    assert_eq!(nat["takeover"]["action"], "agent.attach");
    assert_eq!(
        nat["session"],
        ok(&r, "agent.get", json!({"agent": "b"}))["session"]
    );
    let fp = info["fingerprint"].as_str().unwrap().to_string();
    // Never answered on its own.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(state(&r, "b"), "blocked");
    assert!(!screen(&r, "b").contains("GOT:"));
    assert_eq!(
        code(
            &r,
            "agent.answer",
            json!({"agent": "b", "fingerprint": "0000", "choice": "approve"})
        ),
        "stale_prompt"
    );
    assert_eq!(
        code(
            &r,
            "agent.answer",
            json!({"agent": "b", "fingerprint": fp, "choice": "maybe"})
        ),
        "invalid_params"
    );
    let a = ok(
        &r,
        "agent.answer",
        json!({"agent": "b", "fingerprint": fp, "choice": "approve", "by": "alice"}),
    );
    assert_eq!(a["by"], "alice");
    wait_text(&r, "b", "GOT:y");
    // The same answer cannot be replayed: the prompt on screen is no longer the one it was bound to.
    assert_eq!(
        code(
            &r,
            "agent.answer",
            json!({"agent": "b", "fingerprint": fp, "choice": "approve"})
        ),
        "stale_prompt"
    );
}

// ---------------------------------------------------------------- AGT-011

#[test]
fn takeover_refuses_automation_until_released() {
    let r = rt();
    start(&r, "t", "fake", "cat");
    ok(&r, "agent.attach", json!({"agent": "t", "holder": "human"}));
    assert_eq!(
        code(&r, "agent.attach", json!({"agent": "t", "holder": "bot"})),
        "conflict"
    );
    // Concurrent automation writers are all refused while a human holds the agent.
    let hs: Vec<_> = (0..4)
        .map(|i| {
            let r = r.clone();
            thread::spawn(move || {
                let m = [
                    "agent.prompt",
                    "agent.keys",
                    "agent.interrupt",
                    "agent.cancel",
                ][i];
                let p = match m {
                    "agent.prompt" => json!({"agent": "t", "text": "x"}),
                    "agent.keys" => json!({"agent": "t", "keys": ["a"]}),
                    _ => json!({"agent": "t"}),
                };
                r.call(m, p).err().map(|e| e.code)
            })
        })
        .collect();
    for h in hs {
        assert_eq!(h.join().unwrap().as_deref(), Some("taken_over"));
    }
    assert!(!screen(&r, "t").contains('x'), "nothing was written");
    // The holder itself may act.
    ok(
        &r,
        "agent.keys",
        json!({"agent": "t", "keys": ["z", "Enter"], "holder": "human"}),
    );
    wait_text(&r, "t", "z");
    assert_eq!(
        code(
            &r,
            "agent.release",
            json!({"agent": "t", "holder": "other"})
        ),
        "denied"
    );
    ok(
        &r,
        "agent.attach",
        json!({"agent": "t", "holder": "second", "takeover": true}),
    );
    ok(
        &r,
        "agent.release",
        json!({"agent": "t", "holder": "second"}),
    );
    ok(&r, "agent.keys", json!({"agent": "t", "keys": ["q"]}));
}

// ---------------------------------------------------------------- AGT-012

#[test]
fn focus_targets_the_pane_and_marks_seen() {
    let r = rt();
    let ws = ok(&r, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let v = ok(
        &r,
        "agent.start",
        json!({"name": "f", "kind": "fake", "argv": ["sh", "-c", "sleep 60"], "workspace": ws}),
    );
    let pane = v["pane"].as_str().unwrap().to_string();
    ok(&r, "agent.mark_unread", json!({"agent": "f", "by": "me"}));
    assert_eq!(
        ok(&r, "agent.describe", json!({"agent": "f"}))["unread"],
        true
    );
    let f = ok(&r, "agent.focus", json!({"agent": "f", "client": "term"}));
    assert_eq!(f["focused"], true);
    assert_eq!(f["pane"], pane.as_str());
    let d = ok(&r, "agent.describe", json!({"agent": "f"}));
    assert_eq!(d["unread"], false);
    assert!(d["settled"].is_null(), "focus never settles");
    start(&r, "nop", "fake", "sleep 60");
    assert_eq!(
        ok(&r, "agent.focus", json!({"agent": "nop"}))["focused"],
        false
    );
}

// ---------------------------------------------------------------- AGT-014

#[test]
fn report_channel_validates_token_sequence_and_lifecycle() {
    let r = rt();
    let s = start(
        &r,
        "rp",
        "fake",
        r#"printf '{"token":"%s","seq":1,"state":"working","submission":{}}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
printf '{"token":"%s","seq":1,"state":"working","wait":{"kind":"approval"}}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
printf '{"token":"%s","seq":1,"state":"working","message":"on it\\u0007"}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
printf '{"token":"nope","seq":2,"state":"done"}\n' >> "$SEYAL_AGENT_REPORT"
printf '{"token":"%s","seq":1,"state":"idle"}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
printf 'not json\n' >> "$SEYAL_AGENT_REPORT"
printf '{"token":"%s","seq":3,"state":"bogus"}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
sleep 60"#,
    );
    assert!(
        s["report_channel"]["env"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e == "SEYAL_AGENT_REPORT")
    );
    let v = until("report applied", 10, || {
        let v = ok(&r, "agent.get", json!({"agent": "rp"}));
        (v["source"] == "reported").then_some(v)
    });
    assert_eq!(v["state"], "working");
    assert_eq!(
        v["reported_message"], "on it",
        "control characters stripped"
    );
    // Reports are applied as they arrive. Wait for the rejections as well as the accepted line.
    let d = until("the six bad reports to be rejected", 10, || {
        let d = ok(&r, "agent.describe", json!({"agent": "rp"}));
        (d["reports_rejected"] == 6).then_some(d)
    });
    assert_eq!(
        d["reports_rejected"], 6,
        "malformed stamp, invalid wait, bad token, replayed seq, junk, unknown state"
    );
    assert_eq!(d["state"]["source"], "reported");
}

#[test]
fn report_after_done_is_rejected() {
    let r = rt();
    start(
        &r,
        "rd2",
        "fake",
        r#"printf '{"token":"%s","seq":1,"state":"done"}\n{"token":"%s","seq":2,"state":"working"}\n' "$SEYAL_AGENT_TOKEN" "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"; sleep 60"#,
    );
    until("done reported", 10, || {
        (state(&r, "rd2") == "done").then_some(())
    });
    // The second line is applied after the first: wait for its rejection (a failure deadline,
    // not a sleep) instead of reading the count the instant `done` shows.
    until("the late report to be rejected", 10, || {
        (ok(&r, "agent.describe", json!({"agent": "rd2"}))["reports_rejected"] == 1).then_some(())
    });
    assert_eq!(state(&r, "rd2"), "done");
}

// ------------------------------------------------------- AGT-015/016/017

#[test]
fn manifest_detects_explains_overrides_and_rejects_bad_input() {
    let r = rt();
    start(
        &r,
        "m",
        "fake2",
        "echo 'AWAITING GO token=supersecretvalue'; sleep 60",
    );
    wait_text(&r, "m", "AWAITING");
    // Built-in manifest knows nothing about this wording.
    assert_eq!(
        ok(&r, "agent.explain", json!({"agent": "m"}))["detection"]["rule"],
        Value::Null
    );
    assert_eq!(ok(&r, "agent.manifest", json!({}))["source"], "builtin");
    let m = r#"{"version":1,"kinds":{"fake2":{"rules":[{"id":"await-go","state":"blocked","contains":["awaiting go"],"approve_keys":["g"],"deny_keys":["x"]}]}}}"#;
    ok(&r, "agent.manifest_load", json!({"json": m}));
    let e = ok(&r, "agent.explain", json!({"agent": "m"}));
    assert_eq!(e["detection"]["rule"]["id"], "await-go");
    assert_eq!(e["detection"]["rule"]["scope"], "kind");
    assert_eq!(e["detection"]["inferred"], true);
    assert_eq!(e["manifest"]["source"], "inline");
    let ev = e["detection"]["evidence"].to_string();
    assert!(
        ev.contains("[redacted]") && !ev.contains("supersecretvalue"),
        "{ev}"
    );
    assert_eq!(
        state(&r, "m"),
        "blocked",
        "a manifest rule can raise a block"
    );
    // Malformed, invalid and mismatched-hash manifests leave the active one untouched.
    let before = ok(&r, "agent.manifest", json!({}))["sha256"].clone();
    for bad in [
        "{nope",
        r#"{"version":9}"#,
        r#"{"version":1,"kinds":{"k":{"rules":[{"id":"x","state":"win","contains":["a"]}]}}}"#,
    ] {
        assert_eq!(
            code(&r, "agent.manifest_load", json!({"json": bad})),
            "invalid_manifest"
        );
    }
    assert_eq!(
        code(
            &r,
            "agent.manifest_load",
            json!({"json": m, "sha256": "00"})
        ),
        "invalid_manifest"
    );
    assert_eq!(ok(&r, "agent.manifest", json!({}))["sha256"], before);
    // Local file override and rollback.
    let md = tmp("manifest");
    ok(&r, "files.roots", json!({"set": [md.to_str().unwrap()]}));
    let f = md.join("m.json");
    std::fs::write(&f, r#"{"version":1,"kinds":{"fake2":{"rules":[{"id":"other","state":"working","contains":["awaiting"]}]}}}"#).unwrap();
    ok(&r, "agent.manifest_load", json!({"path": f}));
    assert!(
        ok(&r, "agent.manifest", json!({}))["source"]
            .as_str()
            .unwrap()
            .starts_with("file:")
    );
    ok(&r, "agent.manifest_rollback", json!({}));
    assert_eq!(ok(&r, "agent.manifest", json!({}))["source"], "inline");
    ok(&r, "agent.manifest_rollback", json!({}));
    assert_eq!(ok(&r, "agent.manifest", json!({}))["source"], "builtin");
    assert_eq!(code(&r, "agent.manifest_rollback", json!({})), "conflict");
}

// ---------------------------------------------------------- AGT-022/023

#[test]
fn metadata_is_claimed_bounded_expiring_and_cannot_forge_state() {
    let r = rt();
    start(&r, "md", "fake", "sleep 60");
    let before = ok(&r, "agent.describe", json!({"agent": "md"}))["state"].clone();
    for k in ["state", "approved", "success", "done", "blocked", "result"] {
        assert_eq!(
            code(&r, "agent.meta", json!({"agent": "md", "set": {k: "yes"}})),
            "reserved_key",
            "{k}"
        );
    }
    ok(
        &r,
        "agent.meta",
        json!({"agent": "md", "set": {"title": "Fix\u{7}bug\n", "tokens_in": 120, "title2": "x"}, "seq": 5}),
    );
    let d = ok(&r, "agent.describe", json!({"agent": "md"}));
    assert_eq!(d["metadata"]["title"]["value"], "Fixbug");
    assert_eq!(d["metadata"]["title"]["source"], "claimed");
    assert_eq!(d["metadata"]["tokens_in"]["value"], 120);
    assert_eq!(d["state"], before, "metadata never touches lifecycle state");
    // stale sequence, null removal
    assert_eq!(
        ok(
            &r,
            "agent.meta",
            json!({"agent": "md", "set": {"title": "old"}, "seq": 5})
        )["applied"],
        false
    );
    ok(
        &r,
        "agent.meta",
        json!({"agent": "md", "set": {"title2": null}, "seq": 6}),
    );
    assert!(ok(&r, "agent.describe", json!({"agent": "md"}))["metadata"]["title2"].is_null());
    // value and size bounds
    assert_eq!(
        code(&r, "agent.meta", json!({"agent": "md", "set": {"n": -1}})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "agent.meta",
            json!({"agent": "md", "set": {"o": {"a": 1}}})
        ),
        "invalid_params"
    );
    let long = "x".repeat(1000);
    ok(
        &r,
        "agent.meta",
        json!({"agent": "md", "set": {"long": long}}),
    );
    assert_eq!(
        ok(&r, "agent.describe", json!({"agent": "md"}))["metadata"]["long"]["value"]
            .as_str()
            .unwrap()
            .len(),
        256
    );
    let many: serde_json::Map<String, Value> =
        (0..30).map(|i| (format!("k{i}"), json!(i))).collect();
    assert_eq!(
        code(&r, "agent.meta", json!({"agent": "md", "set": many})),
        "limit"
    );
    // ttl
    ok(
        &r,
        "agent.meta",
        json!({"agent": "md", "set": {"brief": "x"}, "ttl_ms": 60}),
    );
    thread::sleep(Duration::from_millis(150));
    assert!(ok(&r, "agent.describe", json!({"agent": "md"}))["metadata"]["brief"].is_null());
}

// ---------------------------------------------------- AGT-025/044/021/024

#[test]
fn delegation_limits_results_and_parent_independence() {
    let r = rt();
    start(&r, "boss", "fake", "sleep 60");
    let d = ok(
        &r,
        "agent.delegate",
        json!({"parent": "boss", "name": "w1", "kind": "fake", "access": "read", "argv": ["sh", "-c", TOK], "prompt": "do it"}),
    );
    let task = d["task"].as_str().unwrap().to_string();
    assert_eq!(d["depth"], 1);
    assert_eq!(d["prompt_submitted"], true);
    // The fan-out fixtures only read. Their shared directory is deliberate.
    // depth limit: boss -> w1 -> w2 -> w3 is 3, a 4th level is refused.
    for (p, c) in [("w1", "w2"), ("w2", "w3")] {
        ok(
            &r,
            "agent.delegate",
            json!({"parent": p, "name": c, "kind": "fake", "access": "read", "argv": ["sh", "-c", "sleep 60"]}),
        );
    }
    assert_eq!(
        code(
            &r,
            "agent.delegate",
            json!({"parent": "w3", "name": "w4", "kind": "fake", "access": "read", "argv": ["sh", "-c", "sleep 60"]})
        ),
        "limit_depth"
    );
    // fan-out limit
    for i in 0..5 {
        ok(
            &r,
            "agent.delegate",
            json!({"parent": "boss", "name": format!("c{i}"), "kind": "fake", "access": "read", "argv": ["sh", "-c", "sleep 60"]}),
        );
    }
    // result return needs the child's own token
    let tok = token(&r, "w1");
    assert_eq!(
        code(
            &r,
            "agent.delegation_result",
            json!({"task": task, "token": "wrong", "result": "x"})
        ),
        "bad_token"
    );
    ok(
        &r,
        "agent.delegation_result",
        json!({"task": task, "token": tok, "result": "all green"}),
    );
    let t = ok(&r, "agent.delegation", json!({"task": task}));
    assert_eq!(t["status"], "result_ready");
    assert_eq!(t["result"]["source"], "claimed");
    assert_eq!(t["observed_evidence"]["source"], "observed");
    let mail = ok(&r, "agent.mail_read", json!({"agent": "boss"}));
    let m = &mail["messages"][0];
    assert_eq!(m["kind"], "result");
    assert_eq!(m["thread"], task.as_str());
    assert_eq!(m["verified_sender"], true);
    assert_eq!(m["from"], "w1");
    assert_eq!(m["untrusted"], true);
    // child finishing does not complete the parent
    ok(
        &r,
        "agent.delegate",
        json!({"parent": "boss", "name": "gone", "kind": "fake", "access": "read", "argv": ["sh", "-c", "exit 0"]}),
    );
    until("child done", 10, || {
        (state(&r, "gone") == "done").then_some(())
    });
    let t2 = ok(&r, "agent.children", json!({"agent": "boss"}));
    assert_eq!(t2["counts"]["done"], 1);
    assert_ne!(t2["parent_state"]["value"], "done");
    assert_ne!(state(&r, "boss"), "done");
    // boss has w1, c0..c5 and gone: one more fills the eight, the next is refused
    ok(
        &r,
        "agent.delegate",
        json!({"parent": "boss", "name": "last", "kind": "fake", "access": "read", "argv": ["sh", "-c", "sleep 60"]}),
    );
    assert_eq!(
        code(
            &r,
            "agent.delegate",
            json!({"parent": "boss", "name": "c9", "kind": "fake", "access": "read", "argv": ["sh", "-c", "sleep 60"]})
        ),
        "limit_fanout"
    );
}

#[test]
fn children_rollup_and_inbox_keep_global_counts_and_coalesce_events() {
    let r = rt();
    start(&r, "p", "fake", "sleep 60");
    for (n, sc) in [("k1", "exit 0"), ("k2", "exit 0")] {
        ok(
            &r,
            "agent.start",
            json!({"name": n, "kind": "fake", "argv": ["sh", "-c", sc], "parent": "p"}),
        );
    }
    start(&r, "other", "fake", "sleep 60");
    ok(
        &r,
        "agent.label",
        json!({"agent": "k1", "labels": {"team": "a"}}),
    );
    until("kids done", 10, || {
        (state(&r, "k1") == "done" && state(&r, "k2") == "done").then_some(())
    });
    for _ in 0..4 {
        ok(&r, "agent.children", json!({"agent": "p"}));
    }
    let evs = ok(&r, "events.poll", json!({"after": 0}));
    let n = evs
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "agent.children_settled")
        .count();
    assert_eq!(n, 1, "one coalesced event, not one per child or call");
    let g = ok(
        &r,
        "agent.rollup",
        json!({"filter": {"label": {"team": "a"}}}),
    );
    assert_eq!(g["global"]["total"], 4);
    assert_eq!(g["global"]["counts"]["done"], 2);
    assert_eq!(g["filtered"]["agents"].as_array().unwrap().len(), 1);
    assert_eq!(g["filtered"]["counts"]["done"], 1);
    let all = ok(&r, "agent.rollup", json!({}));
    assert_eq!(
        all["global"], g["global"],
        "a filtered view does not change global counts"
    );
}

// ---------------------------------------------------------------- AGT-026

#[test]
fn cancel_confirms_only_when_the_screen_stops_working() {
    let r = rt();
    start(
        &r,
        "c1",
        "fake",
        r#"stty -icanon; printf 'thinking (esc to interrupt)\n'; dd bs=1 count=1 >/dev/null 2>&1; printf '\033[2J\033[H> \n'; sleep 60"#,
    );
    until("working", 10, || {
        (state(&r, "c1") == "working").then_some(())
    });
    let v = ok(&r, "agent.cancel", json!({"agent": "c1", "wait_ms": 4000}));
    assert_eq!(v["requested"], true);
    assert_eq!(v["confirmed"], true);
    assert_eq!(v["source"], "observed");
    start(
        &r,
        "c2",
        "fake",
        "printf 'thinking (esc to interrupt)\\n'; sleep 60",
    );
    until("working", 10, || {
        (state(&r, "c2") == "working").then_some(())
    });
    let v = ok(&r, "agent.cancel", json!({"agent": "c2", "wait_ms": 300}));
    assert_eq!(v["requested"], true);
    assert_eq!(v["confirmed"], false, "a request is not a cancellation");
}

// ------------------------------------------------------------- AGT-033/034

#[test]
fn discovery_never_trusts_names_and_keeps_identity_when_suspended() {
    let r = rt();
    let d = tmp("bins");
    for n in ["claude", "docker"] {
        // A named shell can wait on its PTY using a builtin, even on systems
        // whose coreutils binary chooses its command from argv[0]. A symlink, not a copy: macOS
        // kills a copied system shell (SIGKILL), while the link keeps the name the process shows.
        std::os::unix::fs::symlink("/bin/sh", d.join(n)).unwrap();
    }
    ok(
        &r,
        "agent.start",
        json!({"name": "nm", "kind": "claude", "argv": [d.join("claude"), "-c", "read -r line"]}),
    );
    let v = until("process visible", 10, || {
        let v = ok(&r, "agent.discover", json!({"agent": "nm"}));
        (v["classification"] != "unknown").then_some(v)
    });
    assert_eq!(v["classification"], "process_name_only");
    assert_eq!(v["confirmed"], false, "name alone is not proof");
    ok(
        &r,
        "agent.start",
        json!({"name": "wr", "kind": "fake", "argv": [d.join("docker"), "-c", "read -r line"]}),
    );
    let v = until("wrapper visible", 10, || {
        let v = ok(&r, "agent.discover", json!({"agent": "wr"}));
        (!v["wrappers"].as_array().unwrap().is_empty()).then_some(v)
    });
    assert_eq!(v["classification"], "unknown");
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("wrapper_hides_process")
    );
    // A suspended agent: stopped, not done, identity retained.
    start(&r, "sp", "fake", "kill -STOP $$");
    let v = until("stopped", 10, || {
        let v = ok(&r, "agent.discover", json!({"agent": "sp"}));
        (v["process_lifecycle"] == "stopped").then_some(v)
    });
    assert_eq!(v["identity"]["retained"], true);
    assert_ne!(state(&r, "sp"), "done");
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "sp"}))["lifecycle_state"],
        "unknown"
    );
    assert!(v["stopped_since_ms"].is_u64());
    // A reported completion does not change the suspended process's identity.
    common::report_ok(&r, json!({"agent": "sp", "state": "done"}));
    let stopped = ok(&r, "agent.discover", json!({"agent": "sp"}));
    assert_eq!(stopped["process_lifecycle"], "stopped");
    assert_eq!(stopped["identity"]["retained"], true);
    let pid = v["processes"][0]["pid"].as_i64().unwrap();
    Command::new("kill")
        .args(["-CONT", &pid.to_string()])
        .status()
        .unwrap();
    until("resumed and exited", 10, || {
        let v = ok(&r, "agent.discover", json!({"agent": "sp"}));
        (v["process_lifecycle"] == "exited").then_some(())
    });
}

// ---------------------------------------------------------------- AGT-035

#[test]
fn presets_validate_options_and_never_silently_weaken_approvals() {
    let r = rt();
    let p = ok(&r, "agent.presets", json!({}));
    let claude = p
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "claude")
        .unwrap();
    assert!(
        claude["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "bypass" && x["weakens_approvals"] == true)
    );
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "claude", "permission": "bypass"})
        ),
        "weakens_approvals"
    );
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "codex", "effort": "ultra"})
        ),
        "unsupported_option"
    );
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "codex", "host": "mars"})
        ),
        "unsupported"
    );
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "nope"})
        ),
        "invalid_params"
    );
    let m = r#"{"version":1,"kinds":{"fakep":{"command":["sh","-c","sleep 60"],"models":["m1","m2"],"model_args":["--model","{}"],
        "permissions":[{"name":"safe"},{"name":"yolo","args":["--yolo"],"weakens":true}],"default_permission":"safe"}}}"#;
    ok(&r, "agent.manifest_load", json!({"json": m}));
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "fakep", "model": "m3"})
        ),
        "unsupported_option"
    );
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "fakep", "model": "--evil"})
        ),
        "unsupported_option"
    );
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "x", "kind": "fakep", "permission": "yolo"})
        ),
        "weakens_approvals"
    );
    let v = ok(
        &r,
        "agent.start_preset",
        json!({"name": "fp", "kind": "fakep", "model": "m2"}),
    );
    assert_eq!(
        v["preset"]["argv"],
        json!(["sh", "-c", "sleep 60", "--model", "m2"])
    );
    let v = ok(
        &r,
        "agent.start_preset",
        json!({"name": "fy", "kind": "fakep", "permission": "yolo", "confirm_weaken": true}),
    );
    assert!(v["preset"]["argv"].to_string().contains("--yolo"));
}

// ------------------------------------------------------- AGT-039/040

#[test]
fn inbox_groups_settle_and_unread_are_separate_from_state() {
    let r = rt();
    start(
        &r,
        "w",
        "fake",
        r#"read x; printf 'thinking (esc to interrupt)\n'; sleep 1; printf '\033[2J\033[H> \n'; sleep 60"#,
    );
    start(
        &r,
        "q",
        "fake",
        "printf 'Do you want to proceed? (y/n) '; sleep 60",
    );
    start(&r, "z", "fake", "sleep 60");
    let group = |name: &str| -> (String, Value) {
        let g = ok(&r, "agent.inbox", json!({}));
        for (k, v) in g["groups"].as_object().unwrap() {
            if let Some(i) = v.as_array().unwrap().iter().find(|i| i["agent"] == name) {
                return (k.clone(), i.clone());
            }
        }
        panic!("{name} missing");
    };
    until("needs input", 10, || {
        (group("q").0 == "needs_input").then_some(())
    });
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "w", "text": "go", "force": true}),
    );
    until("working", 10, || (group("w").0 == "working").then_some(()));
    until("review ready", 10, || {
        (group("w").0 == "review_ready").then_some(())
    });
    let (_, item) = group("w");
    assert_eq!(item["unread"], true);
    assert_eq!(
        item["state"], "idle",
        "observed state is separate from unread"
    );
    ok(&r, "agent.settle", json!({"agent": "w", "by": "alice"}));
    let (g, item) = group("w");
    assert_eq!(g, "settled");
    assert_eq!(item["settled_by"]["by"], "alice");
    assert_eq!(item["unread"], false);
    ok(&r, "agent.mark_unread", json!({"agent": "w", "by": "bob"}));
    assert_eq!(group("w").0, "review_ready");
    assert_eq!(
        code(&r, "agent.settle", json!({"agent": "w", "by": ""})),
        "invalid_params"
    );
    ok(&r, "agent.snooze", json!({"agent": "z", "for_ms": 60000}));
    assert_eq!(group("z").0, "snoozed");
    let evs = ok(&r, "events.poll", json!({"after": 0}));
    assert!(
        evs.as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "agent.settled" && e["data"]["by"] == "alice")
    );
}

// ---------------------------------------------------------------- AGT-041

#[test]
fn queued_replies_wait_for_idle_and_skip_blocked_busy_and_human_drafts() {
    let r = rt();
    assert_eq!(
        code(
            &r,
            "agent.queue_reply",
            json!({"agent": "nope", "text": "x"})
        ),
        "not_found"
    );
    start(&r, "u", "unsupported", "sleep 60");
    assert_eq!(
        code(&r, "agent.queue_reply", json!({"agent": "u", "text": "x"})),
        "unsupported"
    );
    // busy now, idle after ~2s
    ok(
        &r,
        "agent.start",
        json!({"name": "qa", "kind": "claude", "argv": ["sh", "-c",
        r#"printf 'thinking (esc to interrupt)\n'; sleep 2; printf '\033[2J\033[H> \n'; while read l; do echo GOT:$l; done"#]}),
    );
    until("working", 10, || {
        (state(&r, "qa") == "working").then_some(())
    });
    let q = ok(
        &r,
        "agent.queue_reply",
        json!({"agent": "qa", "text": "hello\nsneaky"}),
    );
    assert_eq!(q["status"], "queued");
    thread::sleep(Duration::from_millis(600));
    assert_eq!(
        ok(&r, "agent.queue_list", json!({"agent": "qa"}))["items"][0]["status"],
        "queued",
        "not while busy"
    );
    wait_text(&r, "qa", "GOT:hellosneaky");
    let l = ok(&r, "agent.queue_list", json!({"agent": "qa"}));
    assert_eq!(l["items"][0]["status"], "delivered");
    assert_eq!(l["items"][0]["delivery"], "written_to_terminal");
    // never into a blocked program
    ok(
        &r,
        "agent.start",
        json!({"name": "qb", "kind": "claude", "argv": ["sh", "-c", "printf 'Allow this? (y/n) '; read a; echo GOT:$a; sleep 60"]}),
    );
    until("blocked", 10, || {
        (state(&r, "qb") == "blocked").then_some(())
    });
    ok(
        &r,
        "agent.queue_reply",
        json!({"agent": "qb", "text": "sneak"}),
    );
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        ok(&r, "agent.queue_list", json!({"agent": "qb"}))["items"][0]["status"],
        "queued"
    );
    assert!(!screen(&r, "qb").contains("GOT:"));
    // never over a human draft
    ok(
        &r,
        "agent.start",
        json!({"name": "qc", "kind": "claude", "argv": ["sh", "-c", "while read l; do echo GOT:$l; done"]}),
    );
    let sid = ok(&r, "agent.get", json!({"agent": "qc"}))["session"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        &r,
        "session.type_text",
        json!({"session": sid, "text": "dra"}),
    );
    ok(
        &r,
        "agent.queue_reply",
        json!({"agent": "qc", "text": "later"}),
    );
    thread::sleep(Duration::from_millis(600));
    assert_eq!(
        ok(&r, "agent.queue_list", json!({"agent": "qc"}))["items"][0]["status"],
        "queued"
    );
}

// ------------------------------------------------------- AGT-042/043

#[test]
fn mail_is_verified_bounded_granted_and_wake_never_pastes_the_body() {
    let r = rt();
    start(&r, "ma", "fake", TOK);
    start(&r, "mb", "fake", "sleep 60");
    let tok = token(&r, "ma");
    // unrelated verified sender needs a write grant
    assert_eq!(
        code(
            &r,
            "agent.mail_send",
            json!({"to": "mb", "from": "ma", "token": tok, "body": "hi"})
        ),
        "no_grant"
    );
    assert_eq!(
        code(
            &r,
            "agent.mail_send",
            json!({"to": "mb", "from": "ma", "token": "forged", "body": "hi"})
        ),
        "bad_token"
    );
    ok(&r, "agent.mail_grant", json!({"agent": "mb", "from": "ma"}));
    let s = ok(
        &r,
        "agent.mail_send",
        json!({"to": "mb", "from": "ma", "token": tok, "body": "hi\u{7} there", "subject": "s", "thread": "th1"}),
    );
    assert_eq!(s["verified_sender"], true);
    assert_eq!(s["thread"], "th1");
    assert_eq!(s["wake"]["woken"], false);
    let c = ok(
        &r,
        "agent.mail_send",
        json!({"to": "mb", "body": "from a client"}),
    );
    assert_eq!(c["verified_sender"], false);
    let m = ok(
        &r,
        "agent.mail_read",
        json!({"agent": "mb", "unread_only": true, "mark_seen": false}),
    );
    assert_eq!(m["messages"].as_array().unwrap().len(), 2);
    assert_eq!(m["messages"][0]["body"], "hi there");
    assert_eq!(m["messages"][0]["untrusted"], true);
    let ids: Vec<Value> = m["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].clone())
        .collect();
    ok(&r, "agent.mail_ack", json!({"agent": "mb", "ids": ids}));
    assert_eq!(
        ok(
            &r,
            "agent.mail_read",
            json!({"agent": "mb", "unread_only": true})
        )["messages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    // the hook event is metadata only
    let evs = ok(&r, "events.poll", json!({"after": 0}));
    let e = evs
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "agent.mail")
        .unwrap();
    assert!(!e.to_string().contains("there"));
    // bounded mailbox
    for i in 0..70 {
        let r2 = r.call(
            "agent.mail_send",
            json!({"to": "mb", "body": format!("n{i}")}),
        );
        if i < 62 {
            assert!(r2.is_ok());
        }
    }
    assert_eq!(
        code(
            &r,
            "agent.mail_send",
            json!({"to": "mb", "body": "overflow"})
        ),
        "mailbox_full"
    );
    // idle wake is opt-in, fixed text, never into a blocked pane
    start(
        &r,
        "wk",
        "fake",
        "echo '> '; while read l; do echo SAW:$l; done",
    );
    wait_text(&r, "wk", ">");
    // The prompt reads `unknown` until it has stood still for the settle window; a wake needs idle.
    until("the prompt settles to idle", 30, || {
        (ok(&r, "agent.get", json!({"agent": "wk"}))["state"] == "idle").then_some(())
    });
    ok(
        &r,
        "agent.mail_policy",
        json!({"agent": "wk", "wake": "idle"}),
    );
    let w = ok(
        &r,
        "agent.mail_send",
        json!({"to": "wk", "body": "SECRET-BODY-TEXT"}),
    );
    assert_eq!(w["wake"]["woken"], true);
    wait_text(&r, "wk", "new agent mail");
    assert!(!screen(&r, "wk").contains("SECRET-BODY"));
    start(&r, "wb", "fake", "printf 'Allow this? (y/n) '; sleep 60");
    until("blocked", 10, || {
        (state(&r, "wb") == "blocked").then_some(())
    });
    ok(
        &r,
        "agent.mail_policy",
        json!({"agent": "wb", "wake": "idle"}),
    );
    let w = ok(&r, "agent.mail_send", json!({"to": "wb", "body": "x"}));
    assert_eq!(w["wake"]["woken"], false);
    assert_eq!(w["wake"]["reason"], "blocked");
    assert_eq!(
        code(
            &r,
            "agent.mail_policy",
            json!({"agent": "wb", "wake": "loud"})
        ),
        "invalid_params"
    );
}

#[test]
fn mail_full_evicts_only_the_first_acknowledged_message() {
    let r = rt();
    start(&r, "mailbox", "fake", "sleep 60");
    let first = ok(&r, "agent.mail_send", json!({"to":"mailbox","body":"m0"}));
    for n in 1..64 {
        ok(
            &r,
            "agent.mail_send",
            json!({"to":"mailbox","body":format!("m{n}")}),
        );
    }
    let messages = ok(&r, "agent.mail_read", json!({"agent":"mailbox","limit":32}))["messages"]
        .as_array()
        .unwrap()
        .clone();
    let first_id = messages.iter().find(|m| m["body"] == "m0").unwrap()["id"].clone();
    ok(
        &r,
        "agent.mail_ack",
        json!({"agent":"mailbox","ids":[first_id]}),
    );
    ok(&r, "agent.mail_send", json!({"to":"mailbox","body":"m64"}));
    let all = ok(&r, "agent.mail_read", json!({"agent":"mailbox","limit":32}));
    let unread = all["messages"].as_array().unwrap();
    assert_eq!(unread.len(), 32);
    assert!(unread.iter().all(|m| m["body"] != "m0"));
    let ids = unread.iter().map(|m| m["id"].clone()).collect::<Vec<_>>();
    ok(&r, "agent.mail_ack", json!({"agent":"mailbox","ids":ids}));
    let last = ok(
        &r,
        "agent.mail_read",
        json!({"agent":"mailbox","limit":32,"unread_only":true}),
    );
    assert!(
        last["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["body"] == "m64")
    );
    assert_eq!(first["id"], 1);
}

#[test]
fn unread_full_parent_mailbox_does_not_reject_an_accepted_result() {
    let r = rt();
    start(&r, "full-boss", "fake", "sleep 60");
    for n in 0..64 {
        ok(
            &r,
            "agent.mail_send",
            json!({"to":"full-boss","body":format!("unread-{n}")}),
        );
    }
    let created = ok(
        &r,
        "agent.delegate",
        json!({"parent":"full-boss","name":"full-child","kind":"fake","access":"read",
            "argv":["sh","-c","echo TOK=$SEYAL_AGENT_TOKEN; printf '> '; while IFS= read -r line; do printf '> '; done"],
            "prompt":"return a result"}),
    );
    let task = created["task"].as_str().unwrap().to_owned();
    let token = until("full-child token", 30, || {
        screen(&r, "full-child")
            .split("TOK=")
            .nth(1)
            .and_then(|text| text.split_whitespace().next())
            .map(String::from)
    });
    until("full-child task delivery", 30, || {
        screen(&r, "full-child")
            .contains("return a result")
            .then_some(())
    });
    let receipt = ok(
        &r,
        "agent.delegation_result",
        json!({"task":task,"token":token,"result":"accepted despite full mail"}),
    );
    assert_eq!(receipt["accepted"], true);
    assert_eq!(receipt["notification"]["outcome"], "unavailable");
    assert_eq!(receipt["notification"]["reason"], "mailbox_full");
    let page = ok(
        &r,
        "agent.mail_read",
        json!({"agent":"full-boss","unread_only":true,"limit":32}),
    );
    let ids = page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 32);
    ok(&r, "agent.mail_ack", json!({"agent":"full-boss","ids":ids}));
    let remaining = ok(
        &r,
        "agent.mail_read",
        json!({"agent":"full-boss","unread_only":true,"limit":32}),
    );
    assert_eq!(remaining["messages"].as_array().unwrap().len(), 32);
    assert!(
        remaining["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|message| message["body"].as_str().unwrap().starts_with("unread-"))
    );
}

#[test]
fn local_owner_delegation_result_is_receipt_only_and_awaitable() {
    let r = rt();
    let created = ok(
        &r,
        "agent.task",
        json!({
            "task":"return a local result",
            "new":{"name":"local-result","kind":"fake","placement":"tab",
                "argv":["sh","-c","echo TOK=$SEYAL_AGENT_TOKEN; printf '> '; while IFS= read -r line; do printf '> '; done"]}
        }),
    );
    let task = created["task"].as_str().unwrap();
    let token = until("local worker token", 30, || {
        screen(&r, "local-result")
            .split("TOK=")
            .nth(1)
            .and_then(|text| text.split_whitespace().next())
            .map(String::from)
    });
    until("local task delivery", 30, || {
        screen(&r, "local-result")
            .contains("return a local result")
            .then_some(())
    });
    let empty = r
        .call(
            "agent.delegation_result",
            json!({"task":task,"token":token,"result":"   "}),
        )
        .unwrap_err();
    assert_eq!(empty.code, "invalid_params");
    let accepted = ok(
        &r,
        "agent.delegation_result",
        json!({"task":task,"token":token,"result":"owner result"}),
    );
    assert_eq!(accepted["accepted"], true);
    assert_eq!(accepted["persisted"], false);
    assert_eq!(accepted["persistence"], "memory_only");
    assert_eq!(
        accepted["notification"]["reason"],
        "local_owner_uses_agent_await"
    );
    let duplicate = ok(
        &r,
        "agent.delegation_result",
        json!({"task":task,"token":token,"result":"second result"}),
    );
    assert_eq!(duplicate["accepted"], false);
    assert_eq!(duplicate["notification"]["reason"], "duplicate_result");
    let delegation = ok(&r, "agent.delegation", json!({"task":task}));
    assert_eq!(delegation["result"]["text"], "owner result");
    assert_eq!(delegation["result"]["source"], "claimed");
}

#[test]
fn legacy_work_and_approval_reports_are_ordered_within_one_second() {
    let r = rt();
    let snippet = ok(&r, "integration.hook_snippet", json!({"kind":"claude"}));
    let hooks = &snippet["content"]["hooks"];
    let command = |name: &str| hooks[name][0]["hooks"][0]["command"].as_str().unwrap();
    let script = format!(
        "date() {{ printf '123\\n'; }}\n{}\nread proceed\n{}\nsleep 60",
        command("UserPromptSubmit"),
        command("PermissionRequest")
    );
    start(&r, "legacy-order", "fake", &script);
    until("legacy work applied", 10, || {
        let v = ok(&r, "agent.get", json!({"agent":"legacy-order"}));
        (v["state"] == "working" && v["source"] == "reported").then_some(())
    });
    ok(
        &r,
        "agent.keys",
        json!({"agent":"legacy-order","keys":["Enter"]}),
    );
    let v = until("legacy approval applied", 10, || {
        let v = ok(&r, "agent.get", json!({"agent":"legacy-order"}));
        (v["state"] == "blocked").then_some(v)
    });
    assert_eq!(v["wait"]["kind"], "approval");
}

#[test]
fn delegation_refuses_to_submit_over_a_human_draft() {
    let r = rt();
    start(&r, "boss", "fake", "sleep 60");
    let worker = {
        let r = r.clone();
        thread::spawn(move || {
            r.call("agent.delegate", json!({
            "parent":"boss", "name":"child", "kind":"generic", "prompt":"automated prompt",
            "argv":["/bin/sh","-c","printf 'esc to interrupt'; sleep 2; printf '\\033[2J\\033[H> '; while read line; do echo GOT:$line; done"]
        }))
            .map_err(common::code)
        })
    };
    let session = until("child session", 10, || {
        r.call("agent.get", json!({"agent":"child"})).ok()?["session"]
            .as_str()
            .map(str::to_owned)
    });
    until("child startup", 10, || {
        screen(&r, "child")
            .contains("esc to interrupt")
            .then_some(())
    });
    ok(
        &r,
        "session.type_text",
        json!({"session":session, "text":"human draft"}),
    );
    assert_eq!(worker.join().unwrap().unwrap_err(), "human_active");
    ok(
        &r,
        "session.type_text",
        json!({"session":session, "text":"\n"}),
    );
    until("draft submitted intact", 10, || {
        screen(&r, "child")
            .contains("GOT:human draft")
            .then_some(())
    });
    assert!(!screen(&r, "child").contains("automated prompt"));
}

#[test]
fn an_agent_report_directory_that_is_not_private_is_refused_before_anything_starts() {
    use std::os::unix::fs::PermissionsExt;
    let base = common::unique_dir("report-dir");
    let r = seyal_core::runtime::Runtime::with_state(Some(base.join("state.json")));
    let dir = base.join("agent-reports");
    let start = |name: &str| {
        r.call(
            "agent.start",
            json!({"name": name, "kind": "generic",
            "argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
    };
    let none_started = || {
        let list = r.call("agent.list", json!({})).unwrap();
        assert_eq!(list.as_array().map(Vec::len), Some(0), "{list}");
    };
    // Open to everyone.
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(start("a").unwrap_err().code, "denied");
    none_started();
    // A link to a private directory.
    std::fs::remove_dir(&dir).unwrap();
    let real = base.join("elsewhere");
    std::fs::create_dir(&real).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&real, &dir).unwrap();
    assert_eq!(start("b").unwrap_err().code, "denied");
    none_started();
    // Its own private directory: the agent starts and reports there.
    std::fs::remove_file(&dir).unwrap();
    start("c").unwrap();
    let env = r.call("agent.get", json!({"agent": "c"})).unwrap();
    assert!(dir.is_dir(), "{env}");
}
