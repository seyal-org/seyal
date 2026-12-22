//! A person's unsent draft in an agent's input line is never merged with automated text (#374).
//! Stand-ins are shell loops that echo what is typed after a prompt mark; the person is
//! `session.type_text` / `session.send_key`, automation is `agent.prompt`.
mod common;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seyal_core::access::{Caller, with_caller};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
fn session(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.get", json!({"agent": name}))["session"]
        .as_str()
        .unwrap()
        .to_string()
}
/// A stand-in: `prompt` printed (with optional raw bytes after it), then each line is echoed.
fn start(r: &Arc<Runtime>, name: &str, kind: &str, prompt: &str) {
    let script = format!("{prompt}; while IFS= read -r l; do echo \"got: $l\"; {prompt}; done");
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["/bin/sh", "-c", script]}),
    );
    until(&format!("{name} prompt"), || {
        screen(r, name)
            .lines()
            .any(|l| {
                l.trim_end().ends_with(['>', '❯', '»', '%'])
                    || l.contains("Open the PR")
                    || l.contains("Try \"how")
            })
            .then_some(())
    });
}
fn person_types(r: &Arc<Runtime>, name: &str, text: &str) {
    let sid = session(r, name);
    ok(
        r,
        "session.type_text",
        json!({"session": sid, "text": text}),
    );
    until("echo", || screen(r, name).contains(text).then_some(()));
}
/// The longest of the grace windows, so only the draft (not a recent keystroke) can refuse.
fn past_grace() {
    thread::sleep(Duration::from_millis(3300));
}
fn prompt(r: &Arc<Runtime>, name: &str, text: &str) -> Result<Value, String> {
    r.call("agent.prompt", json!({"agent": name, "text": text}))
        .map_err(|e| e.code)
}

#[test]
fn a_draft_is_kept_byte_for_byte_and_delivery_waits_until_it_is_sent() {
    let r = Runtime::new();
    // Kinds with no entry of their own and a manifest-only kind with its own mark.
    let kinds = [
        ("one", "claude", "printf '> '"),
        ("two", "codex", "printf '> '"),
        ("three", "gemini", "printf '❯ '"),
        ("four", "cust", "printf '» '"),
    ];
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {
        "cust": {"process_names": ["cust"], "input": {"marks": ["»"]}}}}).to_string()}),
    );
    for (n, k, p) in kinds {
        start(&r, n, k, p);
    }
    for (n, _, _) in kinds {
        person_types(&r, n, "half-written");
    }
    past_grace();
    for (n, _, _) in kinds {
        assert_eq!(
            prompt(&r, n, "AUTOMATED").unwrap_err(),
            "person_draft",
            "{n}"
        );
        let s = screen(&r, n);
        assert!(
            s.contains("half-written") && !s.contains("AUTOMATED"),
            "{n}: {s}"
        );
        let v = ok(&r, "agent.get", json!({"agent": n}));
        assert_eq!(v["person_draft"], true, "{n}: {v}");
        // Not submitted either: the stand-in would print `got:`.
        assert!(!s.contains("got:"), "{n}: {s}");
    }
    // The person sends it; then delivery goes through.
    for (n, _, _) in kinds {
        let sid = session(&r, n);
        ok(
            &r,
            "session.send_key",
            json!({"session": sid, "key": "Enter"}),
        );
        until("sent", || {
            screen(&r, n).contains("got: half-written").then_some(())
        });
    }
    past_grace();
    for (n, _, _) in kinds {
        prompt(&r, n, "AUTOMATED").unwrap_or_else(|e| panic!("{n}: {e}"));
        until("delivered", || {
            screen(&r, n).contains("got: AUTOMATED").then_some(())
        });
        assert_eq!(
            ok(&r, "agent.get", json!({"agent": n}))["person_draft"],
            false
        );
    }
}

#[test]
fn a_dimmed_placeholder_or_suggestion_in_an_empty_box_is_not_a_draft() {
    let r = Runtime::new();
    // Faint text after the mark, and plain text that matches a configured placeholder.
    start(
        &r,
        "faint",
        "claude",
        "printf '> \\0337\\033[2mOpen the PR for this\\033[0m\\0338'",
    );
    start(
        &r,
        "plain",
        "codex",
        "printf '> \\0337Try \"how do I log\"\\0338'",
    );
    for n in ["faint", "plain"] {
        prompt(&r, n, "AUTOMATED").unwrap_or_else(|e| panic!("{n}: {e}"));
        until("delivered", || {
            screen(&r, n).contains("got: AUTOMATED").then_some(())
        });
    }
}

#[test]
fn a_pane_with_no_input_rule_is_judged_conservatively() {
    let r = Runtime::new();
    // No mark this kind (or the shared rules) knows: the screen cannot say, so what the person
    // typed and never sent counts as a draft; a pane nobody typed in takes the text.
    start(&r, "plain-a", "claude", "printf '%% '");
    start(&r, "plain-b", "codex", "printf '%% '");
    prompt(&r, "plain-b", "AUTOMATED").unwrap();
    until("delivered", || {
        screen(&r, "plain-b")
            .contains("got: AUTOMATED")
            .then_some(())
    });
    person_types(&r, "plain-a", "half");
    past_grace();
    assert_eq!(
        prompt(&r, "plain-a", "AUTOMATED").unwrap_err(),
        "person_draft"
    );
    assert!(!screen(&r, "plain-a").contains("AUTOMATED"));
}

#[test]
fn automation_cannot_force_a_merge() {
    let r = Runtime::new();
    start(&r, "x", "claude", "printf '> '");
    person_types(&r, "x", "half");
    past_grace();
    let mut token = Caller::full();
    token.scopes.retain(|s| s != "approve" && s != "admin");
    let denied = with_caller(Some(token), || {
        r.call(
            "agent.prompt",
            json!({"agent": "x", "text": "AUTOMATED", "force": true}),
        )
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied", "{}", denied.message);
    assert!(!screen(&r, "x").contains("AUTOMATED"));
    // A person accepting the merge may.
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "x", "text": "AUTOMATED", "force": true}),
    );
    until("merged", || {
        screen(&r, "x").contains("got: halfAUTOMATED").then_some(())
    });
}

#[test]
fn a_task_waits_for_the_person_and_shows_it_then_goes_through() {
    let r = Runtime::new();
    start(&r, "boss", "claude", "printf '> '");
    start(&r, "worker", "codex", "printf '> '");
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.draft_wait_secs", "value": 1}),
    );
    person_types(&r, "worker", "half-written");
    past_grace();
    let task = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "worker", "task": "TASKTEXT", "delivery_timeout_secs": 60}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let delivery = |r: &Arc<Runtime>| {
        ok(r, "agent.handovers", json!({"task": task}))["delivery"]
            .as_str()
            .unwrap()
            .to_string()
    };
    until("waiting for the person", || {
        (delivery(&r) == "waiting_for_person").then_some(())
    });
    let s = screen(&r, "worker");
    assert!(s.contains("half-written") && !s.contains("TASKTEXT"), "{s}");
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "worker"}))["person_draft"],
        true
    );
    // The person sends their line; the task is then delivered.
    let sid = session(&r, "worker");
    ok(
        &r,
        "session.send_key",
        json!({"session": sid, "key": "Enter"}),
    );
    until("delivered", || (delivery(&r) == "delivered").then_some(()));
    until("task text typed", || {
        screen(&r, "worker")
            .contains("got: [seyal handover")
            .then_some(())
            .or_else(|| screen(&r, "worker").contains("TASKTEXT").then_some(()))
    });
}
