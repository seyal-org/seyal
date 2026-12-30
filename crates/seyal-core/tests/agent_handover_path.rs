//! The handover path with stand-in agents (shell loops, not real agent programs): the default
//! wait deadline, delivery confirmation, inferred and bound results, readiness for every kind
//! and children that need a person. One test per behaviour; each fails without its change.
mod common;
#[allow(dead_code, reason = "approval replay also reads the plain cell text")]
#[path = "common/recorded_cells.rs"]
mod recorded_cells;

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const STANDIN: &str =
    "echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";
const BUSY: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn tab(name: &str, script: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": ["/bin/sh","-c",script], "placement": "tab"})
}
#[allow(dead_code)]
fn screen(r: &Arc<Runtime>, agent: &str) -> String {
    r.call("agent.read", json!({"agent": agent, "redact": false}))
        .ok()
        .and_then(|v| v["text"].as_str().map(String::from))
        .unwrap_or_default()
}

#[test]
fn a_handover_to_a_busy_agent_times_out_at_the_setting_and_the_work_is_left_alone() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", tab("busy", BUSY));
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.task_wait_secs", "value": 2}),
    );
    let started = Instant::now();
    // Read access lets the fixture test the delivery deadline regardless of which working
    // directories Core has observed by the time this task is admitted.
    // No delivery_timeout_secs: the setting is the deadline.
    let h = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "busy", "access": "read", "task": "never taken"}),
    );
    let row = until("the handover timed out", || {
        let v = ok(&r, "agent.handovers", json!({"task": h["task"]}));
        (v["status"] == "undelivered").then_some(v)
    });
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(row["delivery"], "timed_out");
    assert_eq!(row["timed_out"], true, "{row}");
    // The agent was not touched: it is still the one busy loop, not stopped.
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "busy"}))["state"],
        "working"
    );
    // An await on it says timed_out too, with the task's state.
    let w = ok(
        &r,
        "agent.await",
        json!({"tasks": [h["task"]], "timeout_ms": 100}),
    );
    assert_eq!(w["done"][0]["timed_out"], true, "{w}");
}

#[test]
fn a_task_says_whether_its_text_was_delivered_and_why_not() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", tab("worker", STANDIN));
    ok(&r, "agent.start", tab("busy", BUSY));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let t = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "access": "read", "task": "line one\nline two"}),
    );
    let view = until("delivered", || {
        let v = ok(
            &r,
            "agent.await",
            json!({"tasks": [t["task"]], "timeout_ms": 50}),
        );
        let row = v["pending"][0].clone();
        (row["delivered"]["delivered"] == true).then_some(row)
    });
    assert_eq!(view["delivered"]["reason"], Value::Null);
    // A target that never goes idle: not delivered, and the reason is the time running out.
    let h = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "busy", "access": "read", "task": "x", "delivery_timeout_secs": 1}),
    );
    let row = until("timed out", || {
        let v = ok(&r, "agent.handovers", json!({"task": h["task"]}));
        (v["status"] == "undelivered").then_some(v)
    });
    assert_eq!(row["delivered"]["delivered"], false);
    assert_eq!(row["delivered"]["reason"], "timed_out");
}

fn generic(name: &str) -> Value {
    json!({"name": name, "kind": "generic", "argv": ["/bin/sh","-c",STANDIN], "placement": "tab"})
}

#[test]
fn a_handover_explains_how_to_report_from_a_sandbox() {
    let r = Runtime::new();
    ok(&r, "agent.start", generic("boss"));
    let dir = common::unique_dir("handover-result-instructions");
    let received = dir.join("received.txt");
    let script =
        r#"printf '> '; while IFS= read -r l; do printf '%s\n' "$l" >> "$1"; printf '> '; done"#;
    ok(
        &r,
        "agent.start",
        json!({"name":"worker","kind":"generic","placement":"tab",
               "argv":["/bin/sh","-c",script,"_",received]}),
    );
    let handover = ok(
        &r,
        "agent.handover",
        json!({"from":"boss","to":"worker","access":"read","task":"Report the outcome"}),
    );
    let text = until("the complete handover prompt", || {
        let text = std::fs::read_to_string(&received).ok()?;
        text.contains("agent result --task").then_some(text)
    });
    let task = handover["task"].as_str().unwrap();
    assert!(text.contains("seyal_call"), "{text}");
    assert!(text.contains(r#""action":"agent.result""#), "{text}");
    assert!(text.contains(&format!(r#""task":"{task}""#)), "{text}");
    assert!(
        text.contains(&format!("agent result --task {task}")),
        "{text}"
    );
    let text = until("the sandbox instructions", || {
        let text = std::fs::read_to_string(&received).ok()?;
        text.contains("one-time approval").then_some(text)
    });
    assert!(text.contains("receives this pane's identity"), "{text}");
    assert!(text.contains("Keep the sandbox enabled"), "{text}");
}

#[test]
fn a_recorded_boxed_composer_protects_drafts_then_takes_a_handover() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents");
    for kind in ["amp", "droid"] {
        let r = Runtime::new();
        ok(
            &r,
            "settings.set",
            json!({"key":"agent.draft_wait_secs","value":1}),
        );
        ok(&r, "agent.start", generic("boss"));
        let dir = common::unique_dir("boxed-handover");
        let gate = dir.join("cleared");
        for (file, name) in [
            ("boxed-draft-80.cells.json", "draft"),
            ("boxed-idle-cleared-80.cells.json", "idle"),
        ] {
            let capture = std::fs::read_to_string(fixtures.join(kind).join(file)).unwrap();
            let cells: recorded_cells::RecordedCells = serde_json::from_str(&capture).unwrap();
            std::fs::write(dir.join(name), cells.ansi()).unwrap();
        }
        let script = r#"stty -echo
cat "$1/draft"
while [ ! -f "$1/cleared" ]; do sleep 0.05; done
printf '\033[2J\033[H'
cat "$1/idle"
while IFS= read -r line; do printf 'received: %s\n' "$line"; done"#;
        ok(
            &r,
            "agent.start",
            json!({"name":"worker","kind":kind,"placement":"tab",
                   "argv":["/bin/sh","-c",script,"replay",dir]}),
        );
        until("protected boxed draft", || {
            let view = ok(&r, "agent.get", json!({"agent":"worker"}));
            (view["person_draft"] == true && view["lifecycle_state"] == "unknown").then_some(())
        });
        let task = ok(
            &r,
            "agent.handover",
            json!({"from":"boss","to":"worker","access":"read","task":"fixture boxed payload"}),
        )["task"]
            .clone();
        until("handover waits for the boxed draft", || {
            let row = ok(&r, "agent.handovers", json!({"task":task}));
            (row["delivery"] == "waiting_for_person").then_some(())
        });
        assert!(!screen(&r, "worker").contains("fixture boxed payload"));
        std::fs::write(gate, []).unwrap();
        delivered(&r, &task);
        until("the worker received the boxed handover", || {
            screen(&r, "worker")
                .contains("fixture boxed payload")
                .then_some(())
        });
        ok(&r, "agent.close", json!({"agent":"worker","confirm":true}));
        common::remove_own(&dir).unwrap();
    }
}
/// Repaint one row at 20 Hz while the bottom of the screen behaves like an editor.
const ANIMATED_BOX: &str = r#"
import os
import select
import sys
import time
import tty
from pathlib import Path

tty.setraw(0)
directory = Path(sys.argv[1])
scene = (directory / 'scene').read_bytes()
if (directory / 'background').exists():
    scene += b'\x1b[19;1H1 background tasks'
os.write(1, scene)
draft = bytearray()
displayed_draft = b''
frame = 0
next_frame = time.monotonic()
working = False
while True:
    delay = max(0, next_frame - time.monotonic())
    if select.select([0], [], [], delay)[0]:
        incoming = os.read(0, 4096)
        if not incoming:
            break
        for byte in incoming:
            if byte in (10, 13):
                with (directory / 'received').open('ab') as log:
                    log.write(bytes(draft) + b'\n')
                draft.clear()
            elif byte == 21:
                draft.clear()
            elif 32 <= byte < 127:
                draft.append(byte)
        # Show the person's draft. An automated prompt goes to the receipt log without
        # changing the box, so animation alone must not acknowledge that submission.
        visible = bytes(draft[:60]) if draft.startswith(b'person') else b''
        if visible != displayed_draft:
            os.write(1, scene)
            if visible:
                os.write(1, b'\x1b[21;3H' + visible)
            displayed_draft = visible
    if time.monotonic() >= next_frame:
        frame += 1
        os.write(1, f'\x1b[1;1H\x1b[2Kstream frame {frame}'.encode())
        next_working = (directory / 'working').exists()
        if (directory / 'invalid-background').exists():
            os.write(1, b'\x1b[19;1H\x1b[2Kbackground tasks')
        if next_working != working:
            if next_working:
                os.write(1, '\x1b[24;1H╰ ≈ Running Tools'.encode())
            else:
                os.write(1, scene)
            working = next_working
        next_frame = time.monotonic() + 0.05
"#;

fn animated_worker(r: &Arc<Runtime>, dir: &Path) -> String {
    let cells: recorded_cells::RecordedCells = serde_json::from_str(include_str!(
        "fixtures/agents/amp/animated-welcome-idle-80.cells.json"
    ))
    .unwrap();
    std::fs::write(dir.join("scene"), cells.ansi()).unwrap();
    let worker = ok(
        r,
        "agent.start",
        json!({"name":"worker","kind":"amp","placement":"tab",
               "argv":["/usr/bin/python3","-I","-u","-c",ANIMATED_BOX,dir]}),
    );
    until("animated PTY frames", || {
        screen(r, "worker").contains("stream frame").then_some(())
    });
    worker["session"].as_str().unwrap().into()
}

#[test]
fn animated_box_settles_waits_and_delivers_one_handover_after_the_draft_clears() {
    if !Path::new("/usr/bin/python3").is_file() {
        common::skipped("the animated PTY stand-in needs /usr/bin/python3");
        return;
    }
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key":"agent.settle_ms","value":300}),
    );
    ok(
        &r,
        "settings.set",
        json!({"key":"agent.draft_wait_secs","value":1}),
    );
    ok(&r, "agent.start", generic("boss"));
    let dir = common::unique_dir("animated-handover");
    let sid = animated_worker(&r, &dir);
    let pty = r.session(&sid).unwrap();
    let generation = pty.generation();
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents":["worker"],"until":["idle"],"timeout_ms":3000}),
    );
    assert_eq!(wait["satisfied"], true, "{wait}");
    assert!(
        pty.generation() > generation,
        "screen repainted while waiting"
    );

    assert_eq!(
        common::report_ok(&r, json!({"agent":"worker","state":"idle"}))["applied"],
        true
    );
    assert_eq!(
        ok(&r, "agent.get", json!({"agent":"worker"}))["lifecycle_state"],
        "unknown",
        "an accepted report starts a fresh settle interval"
    );
    let settled_again = ok(
        &r,
        "agent.wait",
        json!({"agents":["worker"],"until":["idle"],"timeout_ms":3000}),
    );
    assert_eq!(settled_again["satisfied"], true, "{settled_again}");

    // Publish work and return to the identical empty box without a lifecycle reader
    // seeing the working frame. The old settle interval must still be revoked.
    let working_flag = dir.join("working");
    let shows_work =
        || seyal_core::runtime::screen_text(&pty.snapshot().screen).contains("Running Tools");
    std::fs::write(&working_flag, []).unwrap();
    until("the PTY published work", || shows_work().then_some(()));
    std::fs::remove_file(&working_flag).unwrap();
    until("the PTY restored the empty box", || {
        (!shows_work()).then_some(())
    });
    assert_eq!(
        ok(&r, "agent.get", json!({"agent":"worker"}))["lifecycle_state"],
        "unknown",
        "the working publication must revoke the settled interval"
    );

    ok(
        &r,
        "session.type_text",
        json!({"session":sid,"text":"person draft"}),
    );
    until("the PTY displayed the typed draft", || {
        let view = ok(&r, "agent.get", json!({"agent":"worker"}));
        (view["person_draft"] == true && view["lifecycle_state"] == "unknown").then_some(())
    });
    let handover = ok(
        &r,
        "agent.handover",
        json!({"from":"boss","to":"worker","access":"read","task":"animated handover marker"}),
    );
    let task = &handover["task"];
    until("the handover is held by the draft", || {
        let row = ok(&r, "agent.handovers", json!({"task":task}));
        (row["delivery"] == "waiting_for_person").then_some(())
    });
    assert!(!dir.join("received").exists());

    ok(
        &r,
        "session.send_key",
        json!({"session":sid,"key":"u","ctrl":true}),
    );
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents":["worker"],"until":["idle"],"timeout_ms":4000}),
    );
    let current = ok(&r, "agent.get", json!({"agent":"worker"}));
    let row = ok(&r, "agent.handovers", json!({"task":task}));
    assert!(
        wait["satisfied"] == true || dir.join("received").exists(),
        "clear did not settle: {current}; {row}; {wait}"
    );
    delivered(&r, task);
    until("the PTY received the handover", || {
        let received = std::fs::read_to_string(dir.join("received")).ok()?;
        received.contains("animated handover marker").then_some(())
    });
    let unchanged = ok(
        &r,
        "agent.wait",
        json!({"agents":["worker"],"until":["idle"],"timeout_ms":700}),
    );
    assert_eq!(
        unchanged["satisfied"], false,
        "animation cannot acknowledge the submitted prompt"
    );
    std::fs::write(dir.join("working"), []).unwrap();
    until("working footer takes precedence over the box", || {
        let view = ok(&r, "agent.get", json!({"agent":"worker"}));
        (view["state"] == "working" && view["lifecycle_state"] == "working").then_some(())
    });
    let received = std::fs::read_to_string(dir.join("received")).unwrap();
    assert_eq!(received.matches("animated handover marker").count(), 1);
    assert!(!received.contains("person draft"));
    ok(&r, "agent.close", json!({"agent":"worker","confirm":true}));
    ok(&r, "agent.close", json!({"agent":"boss","confirm":true}));
    common::remove_own(&dir).unwrap();
}

#[test]
fn animated_box_without_opt_in_stays_unknown_while_output_streams() {
    if !Path::new("/usr/bin/python3").is_file() {
        common::skipped("the animated PTY stand-in needs /usr/bin/python3");
        return;
    }
    let r = Runtime::new();
    let mut manifest: Value =
        serde_json::from_str(include_str!("fixtures/agents/builtin-manifest.json")).unwrap();
    let mut input = manifest["kinds"]["amp"]["input"].take();
    input["rendered_cursor"]["settle_on_composer"] = json!(false);
    let override_manifest = json!({"version":manifest["version"],"kinds":{"amp":{"input":input}}});
    ok(
        &r,
        "agent.manifest_load",
        json!({"json":override_manifest.to_string()}),
    );
    ok(
        &r,
        "settings.set",
        json!({"key":"agent.settle_ms","value":300}),
    );
    let dir = common::unique_dir("streaming-composer");
    let sid = animated_worker(&r, &dir);
    let pty = r.session(&sid).unwrap();
    let generation = pty.generation();
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents":["worker"],"until":["idle"],"timeout_ms":900}),
    );
    assert_eq!(wait["satisfied"], false, "{wait}");
    assert_eq!(
        ok(&r, "agent.get", json!({"agent":"worker"}))["lifecycle_state"],
        "unknown"
    );
    assert!(
        pty.generation() >= generation + 8,
        "output did not keep streaming"
    );
    ok(&r, "agent.close", json!({"agent":"worker","confirm":true}));
    common::remove_own(&dir).unwrap();
}

#[test]
fn background_row_and_composer_both_gate_idle_during_animation() {
    if !Path::new("/usr/bin/python3").is_file() {
        common::skipped("the animated PTY stand-in needs /usr/bin/python3");
        return;
    }
    for opt_in in [true, false] {
        let r = Runtime::new();
        let builtin: Value =
            serde_json::from_str(include_str!("fixtures/agents/builtin-manifest.json")).unwrap();
        let mut input = builtin["kinds"]["amp"]["input"].clone();
        input["rendered_cursor"]["settle_on_composer"] = json!(opt_in);
        let config = json!({"version":1,"kinds":{"amp":{"input":input,"rules":[{
            "id":"composer-idle", "state":"idle","wait":"background","tail":6,
            "contains":["background tasks","╭──────","╰──────"],
            "background_row":{"offset":-2,"before":"","after":" background tasks"},
        }]}}});
        ok(
            &r,
            "agent.manifest_load",
            json!({"json":config.to_string()}),
        );
        ok(
            &r,
            "settings.set",
            json!({"key":"agent.settle_ms","value":300}),
        );
        let dir = common::unique_dir("box-background");
        std::fs::write(dir.join("background"), []).unwrap();
        let sid = animated_worker(&r, &dir);
        let wait_idle = |timeout_ms| {
            ok(
                &r,
                "agent.wait",
                json!({
                    "agents":["worker"],"until":["idle"],"timeout_ms":timeout_ms,
                }),
            )
        };
        let wait = wait_idle(if opt_in { 3000 } else { 800 });
        assert_eq!(wait["satisfied"], opt_in, "{wait}");
        if opt_in {
            let view = ok(&r, "agent.get", json!({"agent":"worker"}));
            assert_eq!(view["wait"]["kind"], "background", "{view}");
            ok(
                &r,
                "session.type_text",
                json!({"session":sid,"text":"person draft"}),
            );
            until("the draft under the valid background row", || {
                screen(&r, "worker").contains("person draft").then_some(())
            });
            assert_eq!(wait_idle(800)["satisfied"], false);
            ok(
                &r,
                "session.send_key",
                json!({"session":sid,"key":"u","ctrl":true}),
            );
            assert_eq!(wait_idle(3000)["satisfied"], true);
            std::fs::write(dir.join("invalid-background"), []).unwrap();
            until("the malformed background row", || {
                let text = screen(&r, "worker");
                (!text.contains("1 background tasks") && text.contains("background tasks"))
                    .then_some(())
            });
            assert_eq!(wait_idle(800)["satisfied"], false);
        }
        ok(&r, "agent.close", json!({"agent":"worker","confirm":true}));
        common::remove_own(&dir).unwrap();
    }
}

#[test]
fn amp_billing_and_error_dialogs_hold_handover_and_refuse_prompt_and_answers() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents/amp");
    for (file, rule) in [
        ("amp-low-credit-80.cells.json", "amp-low-credit"),
        ("amp-bad-failed.cells.json", "amp-error-dialog"),
    ] {
        let r = Runtime::new();
        ok(&r, "agent.start", generic("boss"));
        let dir = common::unique_dir("amp-dialog");
        let capture = std::fs::read_to_string(fixtures.join(file)).unwrap();
        let cells: recorded_cells::RecordedCells = serde_json::from_str(&capture).unwrap();
        std::fs::write(dir.join("dialog"), cells.ansi()).unwrap();
        let script = r#"stty -echo
cat "$1/dialog"
while IFS= read -r line; do printf '%s\n' "$line" >> "$1/received"; done"#;
        ok(
            &r,
            "agent.start",
            json!({"name":"worker","kind":"amp","placement":"tab",
            "argv":["/bin/sh","-c",script,"dialog",dir]}),
        );
        let view = until("recorded Amp dialog", || {
            let v = ok(&r, "agent.get", json!({"agent":"worker"}));
            (v["detection"]["rule"] == rule).then_some(v)
        });
        assert_eq!(view["lifecycle_state"], "blocked", "{view}");
        assert_eq!(view["wait"]["kind"], "input", "{view}");
        let prompt = ok(&r, "agent.blocked", json!({"agent":"worker"}));
        assert_eq!(prompt["can_approve"], false, "{prompt}");
        assert_eq!(prompt["can_deny"], false, "{prompt}");
        for choice in ["approve", "deny"] {
            let answer = r
                .call(
                    "agent.answer",
                    json!({
                        "agent":"worker","choice":choice,"fingerprint":prompt["fingerprint"],
                    }),
                )
                .unwrap_err();
            assert_eq!(answer.code, "no_keys");
        }
        assert_eq!(
            r.call(
                "agent.prompt",
                json!({
                    "agent":"worker","text":"must not be typed",
                })
            )
            .unwrap_err()
            .code,
            "blocked"
        );
        let task = ok(
            &r,
            "agent.handover",
            json!({
                "from":"boss","to":"worker","access":"read","task":"must remain queued",
                "delivery_timeout_secs":2,
            }),
        )["task"]
            .clone();
        let held = until(
            "the handover deadline while the dialog is still open",
            || {
                let row = ok(&r, "agent.handovers", json!({"task":task}));
                assert_ne!(row["delivered"]["delivered"], true, "{row}");
                (row["status"] == "undelivered").then_some(row)
            },
        );
        assert_eq!(held["delivery"], "timed_out", "{held}");
        assert!(!dir.join("received").exists());
        ok(&r, "agent.close", json!({"agent":"worker","confirm":true}));
        ok(&r, "agent.close", json!({"agent":"boss","confirm":true}));
        common::remove_own(&dir).unwrap();
    }
}

fn await_first(r: &Arc<Runtime>, task: &Value) -> Value {
    until("an await result", || {
        let w = ok(
            r,
            "agent.await",
            json!({"tasks": [task], "timeout_ms": 300}),
        );
        w["done"].as_array()?.first().cloned()
    })
}
/// The agent ends its turn the way a hook does: an idle report stamped for the submission.
fn end_turn(r: &Arc<Runtime>, agent: &str, reply: Option<&str>) {
    let stamp = until("the submission", || {
        let s = ok(r, "agent.get", json!({"agent": agent}))["submission"].clone();
        (!s.is_null()).then_some(s)
    });
    let mut report = json!({"agent": agent, "state": "idle", "submission": stamp, "seq": 1});
    if let Some(t) = reply {
        report["reply"] = json!(t);
    }
    common::report_ok(r, report);
}
fn delivered(r: &Arc<Runtime>, task: &Value) {
    until("delivered", || {
        let w = ok(r, "agent.await", json!({"tasks": [task], "timeout_ms": 50}));
        (w["pending"][0]["delivered"]["delivered"] == true).then_some(())
    });
}

#[test]
fn a_turn_that_settles_without_a_report_returns_an_inferred_result() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", generic("worker"));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let t = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "do the thing"}),
    );
    delivered(&r, &t["task"]);
    // The worker's turn ends (its hook says so) and it never reports a result.
    end_turn(&r, "worker", None);
    let row = await_first(&r, &t["task"]);
    assert_eq!(row["result"], Value::Null, "nothing was reported: {row}");
    let inferred = &row["inferred"];
    assert_eq!(inferred["inferred"], true, "{row}");
    assert_eq!(inferred["source"], "unavailable");
    assert_eq!(
        inferred["text"], "",
        "unbounded screen tails are not replies"
    );
    assert_ne!(
        row["status"], "done",
        "an inferred result never completes the task"
    );
}

/// The worker reports a result with its own agent token (printed by the stand-in).
fn report_result(r: &Arc<Runtime>, agent: &str, task: &Value, text: &str) -> Value {
    let token = until("the token", || {
        // The handover can scroll the startup token above the visible rows.
        let text = r
            .call(
                "agent.read",
                json!({"agent": agent, "scope": "history", "unwrap": true, "redact": false}),
            )
            .ok()?;
        text["text"]
            .as_str()?
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .map(String::from)
    });
    ok(
        r,
        "agent.delegation_result",
        json!({"task": task, "token": token, "result": text}),
    )
}

fn token_worker(name: &str) -> Value {
    json!({"name": name, "kind": "generic", "placement": "tab", "argv": ["/bin/sh", "-c",
        "echo TOK=$SEYAL_AGENT_TOKEN; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done"]})
}

#[test]
fn a_second_report_for_a_task_is_ignored_and_the_result_names_its_task_and_turn() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", token_worker("worker"));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let t = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "report twice"}),
    );
    delivered(&r, &t["task"]);
    let first = report_result(&r, "worker", &t["task"], "the first answer");
    assert!(!first["delivered"].is_null(), "{first}");
    let second = report_result(&r, "worker", &t["task"], "a different answer");
    assert_eq!(second["accepted"], false, "{second}");
    assert_eq!(second["reason"], "already_reported");
    let row = await_first(&r, &t["task"]);
    assert_eq!(row["result"]["text"], "the first answer", "{row}");
    assert_eq!(row["result"]["task"], t["task"]);
    assert!(
        row["result"]["submission"]["generation"].as_u64().unwrap() >= 1,
        "{row}"
    );
    assert_eq!(row["result"]["submission"]["session"], "s2");
    assert_eq!(row["ignored_reports"], 1, "{row}");
}

#[test]
fn a_settled_handover_without_a_claim_shows_its_outcome_and_accepts_a_late_report() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", token_worker("worker"));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let h = ok(
        &r,
        "agent.handover",
        json!({
            "from": "boss", "to": "worker", "task": "report when done", "access": "read"
        }),
    );
    let task = &h["task"];
    delivered(&r, task);
    assert_eq!(
        ok(&r, "agent.handovers", json!({"task": task}))["status"],
        "running",
        "a queued or sent prompt is not a completed turn"
    );

    end_turn(&r, "worker", None);
    let row = await_first(&r, task);
    assert_eq!(row["status"], "child_finished_without_result", "{row}");
    assert_eq!(row["inferred"]["source"], "unavailable", "{row}");
    assert_eq!(row["result"], Value::Null, "{row}");
    let handover = ok(&r, "agent.handovers", json!({"task": task}));
    assert_eq!(handover["status"], row["status"], "{handover}");
    assert_eq!(handover["inferred"]["source"], "unavailable", "{handover}");
    assert!(handover["outcome_age_ms"].as_u64().is_some(), "{handover}");

    let late = report_result(&r, "worker", task, "the authenticated reply");
    assert_eq!(late["accepted"], true, "{late}");
    let row = await_first(&r, task);
    assert_eq!(row["status"], "done", "{row}");
    assert_eq!(row["result"]["source"], "claimed", "{row}");
    assert_eq!(row["result"]["text"], "the authenticated reply", "{row}");
}

#[test]
fn an_unbound_hook_reply_is_not_inferred_as_a_task_reply() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", generic("worker"));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let t = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "answer by hook"}),
    );
    delivered(&r, &t["task"]);
    end_turn(&r, "worker", Some("the hook's own words"));
    let row = await_first(&r, &t["task"]);
    // A generic hook reply is not tied to a provider session/turn key.
    assert_eq!(row["inferred"]["source"], "unavailable", "{row}");
    assert_eq!(row["inferred"]["text"], "");
    // Another prompt typed afterwards starts a new turn: it is not this task's answer.
    let t2 = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "second job", "share": true}),
    );
    delivered(&r, &t2["task"]);
    let v = ok(&r, "agent.get", json!({"agent": "worker"}));
    assert!(v["submission"]["generation"].as_u64().unwrap() > 1, "{v}");
    let again = ok(
        &r,
        "agent.await",
        json!({"tasks": [t["task"]], "timeout_ms": 100}),
    );
    let still = &again["done"][0];
    assert_eq!(still["inferred"], row["inferred"], "{again}");
}

#[test]
fn the_reply_says_what_evidence_ended_the_wait_for_readiness() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", generic("worker"));
    // A static display no rule recognises is never typed into; its wait ends at the deadline
    // and the reply says what the agent last showed.
    ok(
        &r,
        "agent.start",
        json!({"name": "odd", "kind": "generic", "placement": "tab", "argv": ["/bin/sh", "-c",
            "echo booted; while IFS= read -r l; do echo \"took: $l\"; done"]}),
    );
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let ok_task = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "access": "read", "task": "hello"}),
    );
    let row = until("delivered", || {
        let w = ok(
            &r,
            "agent.await",
            json!({"tasks": [ok_task["task"]], "timeout_ms": 50}),
        );
        let row = w["pending"][0].clone();
        (row["delivered"]["delivered"] == true).then_some(row)
    });
    let evidence = row["delivered"]["ready_evidence"].as_str().unwrap();
    assert!(
        evidence == "settled" || evidence == "report" || evidence.starts_with("rule:"),
        "{row}"
    );
    let stuck = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "odd", "access": "read", "task": "hello odd", "delivery_timeout_secs": 2}),
    );
    let row = until("the wait ended", || {
        let w = ok(
            &r,
            "agent.await",
            json!({"tasks": [stuck["task"]], "timeout_ms": 50}),
        );
        w["done"].as_array()?.first().cloned()
    });
    assert_eq!(row["delivered"]["delivered"], false, "{row}");
    assert_eq!(row["delivered"]["reason"], "timed_out");
    assert_eq!(
        row["delivered"]["ready_evidence"], "deadline: the agent last read unknown",
        "{row}"
    );
    assert!(!screen(&r, "odd").contains("took:"), "nothing was typed");
}

#[test]
fn a_child_that_asks_or_is_rate_limited_surfaces_on_the_task_with_the_reason() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", generic("asker"));
    ok(&r, "agent.start", generic("limited"));
    until("workers idle", || {
        (ok(&r, "agent.get", json!({"agent": "asker"}))["state"] == "idle"
            && ok(&r, "agent.get", json!({"agent": "limited"}))["state"] == "idle")
            .then_some(())
    });
    let ask = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "asker", "access": "read", "task": "needs an answer"}),
    );
    let lim = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "limited", "access": "read", "task": "will hit a limit"}),
    );
    delivered(&r, &ask["task"]);
    until("handover delivered", || {
        (ok(&r, "agent.handovers", json!({"task": lim["task"]}))["delivery"] == "delivered")
            .then_some(())
    });
    // The asker puts a question to the person: a wait of kind input.
    common::report_ok(
        &r,
        json!({"agent": "asker", "state": "blocked", "wait": {"kind": "input"}}),
    );
    let row = await_first(&r, &ask["task"]);
    assert_eq!(row["status"], "blocked", "{row}");
    assert_eq!(row["needs_attention"]["kind"], "input", "{row}");
    assert!(
        row["needs_attention"]["reason"]
            .as_str()
            .unwrap()
            .contains("answer")
    );
    // The limited agent's turn failed with a rate limit; the handover shows it too.
    common::report_ok(
        &r,
        json!({"agent": "limited", "state": "failed",
            "wait": {"kind": "error", "detail": "rate_limit: 429 too many requests"}}),
    );
    let h = until("the handover needs attention", || {
        let v = ok(&r, "agent.handovers", json!({"task": lim["task"]}));
        (!v["needs_attention"].is_null()).then_some(v)
    });
    assert_eq!(h["needs_attention"]["kind"], "rate_limited", "{h}");
    // A task to a rate-limited agent reads needs_attention, not pending forever.
    ok(&r, "agent.start", generic("limited2"));
    until("limited2 idle", || {
        (ok(&r, "agent.get", json!({"agent": "limited2"}))["state"] == "idle").then_some(())
    });
    let t2 = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "limited2", "access": "read", "task": "limit me"}),
    );
    delivered(&r, &t2["task"]);
    common::report_ok(
        &r,
        json!({"agent": "limited2", "state": "failed",
            "wait": {"kind": "error", "detail": "rate_limit: 429 too many requests"}}),
    );
    let row = await_first(&r, &t2["task"]);
    assert_eq!(row["status"], "needs_attention", "{row}");
    assert_eq!(row["needs_attention"]["kind"], "rate_limited", "{row}");
    // The attention path carries it: an event names the task.
    let events = ok(
        &r,
        "events.poll",
        json!({"after": 0, "timeout_ms": 0, "limit": 1000}),
    );
    assert!(
        events.to_string().contains("agent.task_attention"),
        "{events}"
    );
}

const CODEX_TRUST: &str = include_str!("fixtures/screens/codex-0.180.0-folder-trust.txt");
const CODEX_LIMIT: &str = include_str!("fixtures/screens/codex-0.180.0-usage-limit.txt");

fn codex_worker(r: &Arc<Runtime>, name: &str, script: &str) -> Value {
    let started = ok(
        r,
        "agent.start",
        json!({"name": name, "kind": "codex", "placement": "tab", "argv": ["/bin/sh", "-c", script]}),
    );
    ok(
        r,
        "session.resize",
        json!({"session": started["session"], "cols": 105, "rows": 33}),
    );
    started["session"].clone()
}

fn wait_for_attention(r: &Arc<Runtime>, task: &Value, kind: &str) -> Value {
    until(kind, || {
        let row = ok(r, "agent.handovers", json!({"task": task}));
        (row["needs_attention"]["kind"] == kind).then_some(row)
    })
}

fn check_alert_reason(r: &Arc<Runtime>, agent: &str, kind: &str, reason: &Value) {
    until("notification with the handover reason", || {
        let alerts = ok(r, "alert.list", json!({}));
        alerts["alerts"]
            .as_array()?
            .iter()
            .any(|a| {
                a["agent"] == agent
                    && a["kind"] == kind
                    && a["reason"] == *reason
                    && a["line"].as_str().unwrap_or("").len() <= 160
            })
            .then_some(())
    });
}

#[test]
fn codex_folder_trust_holds_a_queued_handover_for_a_manual_answer() {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "notify.channel", "value": "in_app"}),
    );
    ok(&r, "agent.start", generic("boss"));
    let script = format!(
        "stty -echo; printf '\\033[2J\\033[H%s' '{}'; IFS= read -r line; printf 'ANSWERED:%s' \"$line\"; sleep 60",
        CODEX_TRUST,
    );
    codex_worker(&r, "trust", &script);
    let h = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "trust", "access": "read", "task": "stay queued", "delivery_timeout_secs": 25}),
    );
    let row = wait_for_attention(&r, &h["task"], "input");
    assert_eq!(row["status"], "queued", "{row}");
    assert_eq!(row["delivered"]["delivered"], false, "{row}");
    assert_eq!(row["needs_attention"]["reason"], "waiting for an answer");
    check_alert_reason(&r, "trust", "request", &json!("Trust this folder?"));
    let prompt = ok(&r, "agent.blocked", json!({"agent": "trust"}));
    assert_eq!(prompt["prompt_detected"], true, "{prompt}");
    assert_eq!(prompt["can_approve"], false, "{prompt}");
    assert_eq!(prompt["can_deny"], false, "{prompt}");
    let answer = r
        .call(
            "agent.answer",
            json!({"agent": "trust", "choice": "approve", "fingerprint": prompt["fingerprint"]}),
        )
        .unwrap_err();
    assert_eq!(answer.code, "no_keys");
    assert!(!screen(&r, "trust").contains("ANSWERED:"));
}

#[test]
fn codex_usage_limit_needs_attention_on_the_delivered_turn_with_or_without_reports() {
    for hooks in [false, true] {
        let r = Runtime::new();
        ok(
            &r,
            "settings.set",
            json!({"key": "notify.channel", "value": "in_app"}),
        );
        ok(&r, "agent.start", generic("boss"));
        let (banner, composer) = CODEX_LIMIT.split_once("› Ask Codex").unwrap();
        let script = format!(
            "stty -echo; prompt() {{ printf '\\033[2J\\033[H\n› \\033[2mAsk Codex%s\\033[0m\\033[2;3H' '{composer}'; }}; \
             prompt; IFS= read -r line; printf '\\033[2J\\033[H• Working (2s • esc to interrupt)\n'; \
             sleep 2; printf '\\033[2J\\033[H\\033[31m%s\\033[0m› \\033[2mAsk Codex%s\\033[0m\\033[5;3H' '{banner}' '{composer}'; sleep 60"
        );
        codex_worker(&r, "limited", &script);
        let h = ok(
            &r,
            "agent.handover",
            json!({"from": "boss", "to": "limited", "access": "read", "task": "trigger provider usage limit"}),
        );
        delivered(&r, &h["task"]);
        if hooks {
            common::report_ok(&r, json!({"agent": "limited", "state": "working"}));
        }
        let row = wait_for_attention(&r, &h["task"], "rate_limited");
        assert_eq!(row["delivery"], "delivered", "{row}");
        let reason = &row["needs_attention"]["reason"];
        assert!(
            reason
                .as_str()
                .unwrap()
                .contains("You’ve hit your usage limit.")
        );
        assert!(reason.as_str().unwrap().contains("try again at 9:30 PM."));
        check_alert_reason(&r, "limited", "failed", reason);
    }
}
