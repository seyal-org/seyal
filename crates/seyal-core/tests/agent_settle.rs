//! Readiness requires a recognised prompt or a correlated report.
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
fn state(r: &Arc<Runtime>, agent: &str) -> String {
    ok(r, "agent.get", json!({"agent": agent}))["state"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

/// Redraws `tick N` ten times a second for 8 seconds, then stops at a plain prompt.
const TICKING: &str = "i=0; while [ $i -lt 80 ]; do i=$((i+1)); printf '\\rtick %s' $i; sleep 0.1; done; printf '\\n> '; sleep 300";

#[test]
fn a_changing_screen_with_no_known_text_never_reads_idle_then_settles() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "ticker", "kind": "generic", "argv": ["/bin/sh", "-c", TICKING]}),
    );
    // While the timer advances every 100 ms (far inside the 1500 ms window) the state is never
    // idle. It is unknown at least once: the screen has text, but nothing says what it means.
    let end = Instant::now() + Duration::from_secs(4);
    let mut unknown = false;
    while Instant::now() < end {
        let s = state(&r, "ticker");
        assert_ne!(s, "idle", "a screen that is still changing read idle");
        unknown |= s == "unknown";
        thread::sleep(Duration::from_millis(50));
    }
    assert!(unknown, "the state was never reported as unknown");
    // Once the timer stops, the same screen settles to idle, observed.
    until("the stopped screen to settle", || {
        (state(&r, "ticker") == "idle").then_some(())
    });
    let v = ok(&r, "agent.get", json!({"agent": "ticker"}));
    assert_eq!(v["source"], "observed", "{v}");
}

#[test]
fn a_waiter_is_not_released_by_a_changing_screen_and_is_by_a_settled_one() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "ticker", "kind": "generic", "argv": ["/bin/sh", "-c", TICKING]}),
    );
    // A short wait with the default targets times out: unknown is not a target.
    let t = ok(
        &r,
        "agent.wait",
        json!({"agents": ["ticker"], "timeout_ms": 2500}),
    );
    assert_eq!(t["satisfied"], false, "{t}");
    assert_eq!(t["timed_out"], true, "{t}");
    // A wait that is allowed to outlast the timer returns idle after it stops.
    let w = ok(
        &r,
        "agent.wait",
        json!({"agents": ["ticker"], "timeout_ms": 30_000}),
    );
    assert_eq!(w["satisfied"], true, "{w}");
    assert_eq!(w["agents"][0]["state"], "idle", "{w}");
}

#[test]
fn a_wait_with_an_unknown_mode_is_refused_and_not_read_as_any() {
    let r = Runtime::new();
    for mode in ["All", "al", ""] {
        let e = r
            .call("agent.wait", json!({"agents": ["nobody"], "mode": mode}))
            .expect_err("an unknown mode must be refused");
        assert_eq!(e.code, "invalid_params", "{mode:?}: {}", e.message);
        assert!(e.message.contains("any or all"), "{}", e.message);
    }
}

#[test]
fn an_idle_prompt_in_scrollback_cannot_establish_automated_readiness() {
    let r = Runtime::new();
    let script = "
        stty -echo
        i=0
        while [ $i -lt 500 ]; do printf '>\n'; i=$((i+1)); done
        i=0
        while [ $i -lt 200 ]; do printf 'output\n'; i=$((i+1)); done
        echo live-end
        sleep 60
    ";
    let agent = ok(
        &r,
        "agent.start",
        json!({
            "name":"history", "kind":"generic", "argv":["/bin/sh", "-c", script],
        }),
    );
    let get = || ok(&r, "agent.get", json!({"agent":"history"}));
    until("the latest output to appear", || {
        get()["text"]
            .as_str()
            .is_some_and(|text| text.contains("live-end"))
            .then_some(())
    });
    let submission =
        ok(&r, "agent.prompt", json!({"agent":"history","text":"work"}))["submission"].clone();
    ok(
        &r,
        "session.scroll",
        json!({"session":agent["session"],"to":"top"}),
    );
    let historical = until("scrollback to show the old prompt", || {
        let view = get();
        view["text"]
            .as_str()
            .is_some_and(|text| text.contains('>'))
            .then_some(view)
    });
    assert!(
        historical["text"]
            .as_str()
            .is_some_and(|text| text.contains('>'))
    );
    assert_ne!(
        historical["state"], "idle",
        "historical prompt is not live readiness"
    );
    common::report_ok(
        &r,
        json!({
            "agent":"history", "state":"idle", "seq":1, "submission":submission,
        }),
    );
    assert_eq!(
        get()["lifecycle_state"],
        "unknown",
        "a fresh idle report cannot clear a hidden approval"
    );
    let waited = ok(
        &r,
        "agent.wait",
        json!({
            "agents":["history"], "until":["idle"], "timeout_ms":250,
        }),
    );
    assert_eq!(waited["satisfied"], false, "{waited}");
}

#[test]
fn an_unstamped_idle_hint_cannot_make_a_static_prompt_ready_after_reported_work() {
    let r = Runtime::new();
    let script = "stty -echo; printf '> '; cat >/dev/null";
    ok(
        &r,
        "agent.start",
        json!({
            "name":"static", "kind":"generic", "argv":["/bin/sh", "-c", script],
        }),
    );
    until("the initial prompt to settle", || {
        (state(&r, "static") == "idle").then_some(())
    });
    let report_unstamped_work = || {
        for reported in ["working", "idle"] {
            common::report_ok(&r, json!({"agent":"static","state":reported}));
        }
        // The display still recognizes the same prompt. Automation needs evidence of this turn.
        assert_eq!(state(&r, "static"), "idle");
    };
    let wait = || {
        ok(
            &r,
            "agent.wait",
            json!({
                "agents":["static"], "until":["idle"], "timeout_ms":250,
            }),
        )
    };
    report_unstamped_work();
    assert_eq!(wait()["satisfied"], false, "before the first submission");
    let stamp =
        ok(&r, "agent.prompt", json!({"agent":"static","text":"work"}))["submission"].clone();
    assert_eq!(
        wait()["satisfied"],
        false,
        "a no-echo submission consumes the idle prompt"
    );
    report_unstamped_work();
    assert_eq!(wait()["satisfied"], false, "after a managed submission");
    assert_eq!(
        common::report_ok(
            &r,
            json!({
                "agent":"static", "state":"idle", "submission":stamp, "seq":1,
            })
        )["applied"],
        true
    );
    assert_eq!(wait()["satisfied"], true);
}

#[test]
fn a_direct_prompt_delivers_once_or_refuses_a_new_approval() {
    let script = "
        stty -echo
        printf '> '
        read trigger
        printf '%s\n' \"$1\"
        while IFS= read -r line; do printf 'received:%s\n' \"$line\"; done
    ";
    for (output, allowed) in [
        ("esc to interrupt", true),
        ("Do you want to proceed?", false),
    ] {
        let r = Runtime::new();
        let agent = ok(
            &r,
            "agent.start",
            json!({
                "name":"intake", "kind":"generic", "argv":["/bin/sh", "-c", script, "intake", output],
            }),
        );
        let session = r.session(agent["session"].as_str().unwrap()).unwrap();
        until("initial idle prompt", || {
            (state(&r, "intake") == "idle").then_some(())
        });
        let (pending, received) = std::sync::mpsc::channel();
        let (unblock, resume) = std::sync::mpsc::channel();
        session.set_tap(Some(Box::new(move |_| {
            let _ = pending.send(());
            let _ = resume.recv();
            false
        })));
        session.write_raw(b"trigger\n".to_vec());
        received.recv_timeout(Duration::from_secs(10)).unwrap();
        let (calling, started) = std::sync::mpsc::channel();
        let caller = {
            let r = r.clone();
            thread::spawn(move || {
                calling.send(()).unwrap();
                r.call(
                    "agent.prompt",
                    json!({"agent":"intake","text":"verify-payload"}),
                )
            })
        };
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        unblock.send(()).unwrap();
        let result = caller.join().unwrap();
        if allowed {
            assert_eq!(result.unwrap()["sent"], true);
        } else {
            assert_eq!(result.unwrap_err().code, "blocked");
        }
        // Input is FIFO. Read the child's receipt for the sentinel before
        // counting any earlier deliveries of the actual prompt.
        session.write_raw(b"sentinel\n".to_vec());
        let received = until("the sentinel receipt", || {
            let view = ok(&r, "agent.get", json!({"agent":"intake"}));
            let text = view["text"].as_str().unwrap();
            text.contains("received:sentinel").then(|| text.to_owned())
        });
        assert_eq!(
            received.matches("received:verify-payload").count(),
            usize::from(allowed)
        );
    }
}

#[test]
fn the_settle_window_is_a_setting_with_a_bounded_range() {
    let r = Runtime::new();
    let all = ok(&r, "settings.list", json!({}));
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "agent.settle_ms")
        .expect("agent.settle_ms is a setting");
    assert_eq!(row["default"], 1500);
    for bad in [199, 30_001] {
        assert!(
            r.call(
                "settings.set",
                json!({"key": "agent.settle_ms", "value": bad})
            )
            .is_err(),
            "{bad} is outside the range"
        );
    }
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 300}),
    );
}

#[test]
fn a_static_tool_display_stays_unknown_and_receives_no_delegated_prompt() {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 200}),
    );
    ok(
        &r,
        "agent.start",
        json!({
            "name": "parent", "kind": "generic", "argv": ["/bin/sh", "-c", "sleep 60"],
        }),
    );
    let delegated = ok(
        &r,
        "agent.delegate",
        json!({
            "parent": "parent", "name": "child", "kind": "generic", "prompt": "must not arrive",
            "argv": ["/bin/sh", "-c", "echo 'tool display'; read line; echo received; sleep 60"],
        }),
    );
    assert_eq!(delegated["prompt_submitted"], false, "{delegated}");
    let child = ok(&r, "agent.get", json!({"agent": "child"}));
    assert_eq!(child["state"], "unknown", "{child}");
    assert_eq!(child["lifecycle_state"], "unknown", "{child}");
    let text = child["text"].as_str().unwrap();
    assert!(
        text.contains("tool display") && !text.contains("received"),
        "{child}"
    );
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["child"], "timeout_ms": 300}),
    );
    assert_eq!(wait["timed_out"], true, "{wait}");
    assert_eq!(wait["agents"][0]["state"], "unknown", "{wait}");
}

fn finished_turns(r: &Arc<Runtime>, after: u64) -> Vec<Value> {
    ok(r, "events.poll", json!({"after": after}))
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "agent.state" && e["data"]["turn_finished"] == true)
        .cloned()
        .collect()
}

/// Keeps its prompt in place when input arrives; the test draws every later screen.
const NO_ECHO: &str = "stty -echo; printf '> '; cat >/dev/null";
const WORK_FRAME: &[u8] = b"\x1b[2J\x1b[Hesc to interrupt";
const PROMPT_FRAME: &[u8] = b"\x1b[2J\x1b[H> ";

fn start_no_echo(r: &Arc<Runtime>, name: &str, settle_ms: u64) -> String {
    ok(
        r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": settle_ms}),
    );
    let agent = ok(
        r,
        "agent.start",
        json!({"name": name, "kind": "generic", "argv": ["/bin/sh", "-c", NO_ECHO]}),
    );
    agent["session"].as_str().unwrap().to_owned()
}

fn sample_work(r: &Arc<Runtime>, name: &str) -> Value {
    until("the work to be sampled", || {
        let v = ok(r, "agent.get", json!({"agent": name}));
        v["text"]
            .as_str()
            .is_some_and(|t| t.contains("esc to interrupt"))
            .then_some(v)
    })
}

#[test]
fn the_same_prompt_drawn_again_after_seen_work_settles_the_turn_once() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "redraw", 300);
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "redraw") == "idle").then_some(())
    });
    let stamp = ok(
        &r,
        "agent.prompt",
        json!({"agent": "redraw", "text": "work"}),
    )["submission"]
        .clone();
    let after = r.last_seq();
    session.inject_output(WORK_FRAME.to_vec());
    let seen = sample_work(&r, "redraw");
    assert_eq!(seen["lifecycle_state"], "working", "{seen}");
    session.inject_output(PROMPT_FRAME.to_vec());
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["redraw"], "until": ["idle"], "timeout_ms": 10_000}),
    );
    assert_eq!(wait["satisfied"], true, "{wait}");
    ok(&r, "agent.get", json!({"agent": "redraw"}));
    ok(&r, "agent.get", json!({"agent": "redraw"}));
    let finished = finished_turns(&r, after);
    assert_eq!(finished.len(), 1, "{finished:?}");
    assert_eq!(finished[0]["data"]["submission"], stamp);
    assert_eq!(finished[0]["data"]["state"], "idle");
}

#[test]
fn a_prompt_redrawn_without_work_still_cannot_settle_the_turn() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "stale", 300);
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "stale") == "idle").then_some(())
    });
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "stale", "text": "work"}),
    );
    let after = r.last_seq();
    session.inject_output(PROMPT_FRAME.to_vec());
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["stale"], "until": ["idle"], "timeout_ms": 1500}),
    );
    assert_eq!(wait["satisfied"], false, "{wait}");
    let pending = ok(&r, "agent.get", json!({"agent": "stale"}));
    assert_eq!(pending["lifecycle_state"], "working", "{pending}");
    assert_eq!(pending["submission_settled"], false, "{pending}");
    assert!(finished_turns(&r, after).is_empty());
}

#[test]
fn a_settling_prompt_keeps_the_seen_work_for_the_turns_completion() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "settling", 3000);
    let session = r.session(&sid).unwrap();
    let get = || ok(&r, "agent.get", json!({"agent": "settling"}));
    until("the prompt to be drawn", || {
        get()["text"]
            .as_str()
            .is_some_and(|t| t.contains('>'))
            .then_some(())
    });
    let stamp = ok(
        &r,
        "agent.prompt",
        json!({"agent": "settling", "text": "work"}),
    )["submission"]
        .clone();
    let after = r.last_seq();
    session.inject_output(WORK_FRAME.to_vec());
    sample_work(&r, "settling");
    session.inject_output(b"\x1b[2J\x1b[Hdone\r\n> ".to_vec());
    let settling = until("the new prompt to be sampled", || {
        let v = get();
        v["text"]
            .as_str()
            .is_some_and(|t| t.contains("done"))
            .then_some(v)
    });
    assert_eq!(settling["lifecycle_state"], "unknown", "{settling}");
    assert!(finished_turns(&r, after).is_empty());
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["settling"], "until": ["idle"], "timeout_ms": 10_000}),
    );
    assert_eq!(wait["satisfied"], true, "{wait}");
    get();
    let finished = finished_turns(&r, after);
    assert_eq!(finished.len(), 1, "{finished:?}");
    assert_eq!(finished[0]["data"]["submission"], stamp);
}

#[test]
fn a_prompt_wait_ends_when_the_same_prompt_returns_after_work() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "again", 300);
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "again") == "idle").then_some(())
    });
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({"agent": "again", "text": "work", "wait": true, "timeout_ms": 15_000}),
            )
        })
    };
    until("the submission", || {
        (!ok(&r, "agent.get", json!({"agent": "again"}))["submission"].is_null()).then_some(())
    });
    session.inject_output(WORK_FRAME.to_vec());
    sample_work(&r, "again");
    // The wait wakes on every new screen; leave the work frame up across several of its ticks.
    thread::sleep(Duration::from_millis(500));
    session.inject_output(PROMPT_FRAME.to_vec());
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    assert_eq!(done["started"], true, "{done}");
}

#[test]
fn a_working_report_after_seen_work_needs_its_own_fresh_output() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "rearm", 300);
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "rearm") == "idle").then_some(())
    });
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "rearm", "text": "work"}),
    );
    session.inject_output(WORK_FRAME.to_vec());
    sample_work(&r, "rearm");
    session.inject_output(PROMPT_FRAME.to_vec());
    until("the prompt to be drawn again", || {
        let v = ok(&r, "agent.get", json!({"agent": "rearm"}));
        (!v["text"].as_str().unwrap().contains("esc")).then_some(())
    });
    for reported in ["working", "idle"] {
        common::report_ok(&r, json!({"agent": "rearm", "state": reported}));
    }
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["rearm"], "until": ["idle"], "timeout_ms": 1500}),
    );
    assert_eq!(wait["satisfied"], false, "{wait}");
}

/// Draws through the program's own output on request: `work` shows the marker on the top row
/// and the prompt on the bottom row, `done` a finished screen.
const DRAWS: &str = "stty -echo; printf '> '; while IFS= read -r l; do case $l in work) printf '\\033[2J\\033[Hesc to interrupt\\033[999;1H> ';; done) printf '\\033[2J\\033[Hdone\\r\\n> ';; esac; done";

#[test]
fn a_resize_that_hides_seen_work_needs_new_output_to_finish_the_turn() {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 300}),
    );
    let sid = ok(
        &r,
        "agent.start",
        json!({"name": "resized", "kind": "generic", "argv": ["/bin/sh", "-c", DRAWS]}),
    )["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let run_id = ok(&r, "agent.get", json!({"agent": "resized"}))["run_id"].clone();
    let session = r.session(&sid).unwrap();
    let cols = until("the terminal to report its size", || {
        let cols = ok(&r, "session.read", json!({"session": sid}))["cols"].as_u64()?;
        (cols > 0).then_some(cols as u16)
    });
    // Twenty rows keep the top-row marker inside the lines the detector reads.
    session.resize(cols, 20).unwrap();
    until("the prompt to settle at twenty rows", || {
        let rows = ok(&r, "session.read", json!({"session": sid}))["rows"].clone();
        (rows == 20 && state(&r, "resized") == "idle").then_some(())
    });
    let stamp = ok(
        &r,
        "agent.prompt",
        json!({"agent": "resized", "text": "go"}),
    )["submission"]
        .clone();
    let after = r.last_seq();
    session.write_raw(b"work\n".to_vec());
    let seen = sample_work(&r, "resized");
    assert_eq!(seen["lifecycle_state"], "working", "{seen}");
    // Fewer rows push the marker into scrollback; the prompt stays and the program is silent.
    session.resize(cols, 4).unwrap();
    until("the resize to hide the work marker", || {
        let v = ok(&r, "agent.get", json!({"agent": "resized"}));
        let text = v["text"].as_str().unwrap_or_default();
        (!text.contains("esc to interrupt") && text.contains('>')).then_some(())
    });
    let quiet = ok(
        &r,
        "agent.wait",
        json!({"agents": ["resized"], "until": ["idle"], "timeout_ms": 1500}),
    );
    assert_eq!(quiet["satisfied"], false, "{quiet}");
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "resized"}))["lifecycle_state"],
        "working"
    );
    assert!(finished_turns(&r, after).is_empty());
    // Real output from the program after the resize ends the turn.
    session.write_raw(b"done\n".to_vec());
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["resized"], "until": ["idle"], "timeout_ms": 10_000}),
    );
    assert_eq!(wait["satisfied"], true, "{wait}");
    ok(&r, "agent.get", json!({"agent": "resized"}));
    let finished = finished_turns(&r, after);
    assert_eq!(finished.len(), 1, "{finished:?}");
    assert_eq!(finished[0]["data"]["submission"], stamp);
    // A viewport-only resize after independently observed completion keeps the receipt. A
    // follow-up still starts a new generation and must show fresh work before it is accepted.
    session.resize(cols, 20).unwrap();
    let receipt = ok(&r, "agent.get", json!({"agent": "resized"}));
    assert!(
        matches!(
            receipt["lifecycle_state"].as_str(),
            Some("idle" | "unknown")
        ),
        "{receipt}"
    );
    assert_eq!(receipt["submission_settled"], true, "{receipt}");
    assert_eq!(
        finished_turns(&r, after).len(),
        1,
        "resize emitted another end"
    );
    session.resize(cols, 4).unwrap();
    let follow_up = ok(
        &r,
        "agent.prompt",
        json!({"agent": "resized", "text": "go"}),
    );
    assert_ne!(follow_up["submission"]["generation"], stamp["generation"]);
    session.write_raw(b"work\n".to_vec());
    let new_work = until("the follow-up work to start fresh", || {
        let v = ok(&r, "agent.get", json!({"agent": "resized"}));
        (v["lifecycle_state"] == "working" && v["submission_settled"] == false).then_some(v)
    });
    assert_eq!(new_work["run_id"], run_id);
}

#[test]
fn a_status_line_redrawn_beside_the_prompt_does_not_finish_the_turn() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "status", 300);
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "status") == "idle").then_some(())
    });
    session.inject_output(b"\x1b[2J\x1b[Hstatus 1\r\n> ".to_vec());
    until("the first status to settle", || {
        let v = ok(&r, "agent.get", json!({"agent": "status"}));
        (v["state"] == "idle" && v["text"].as_str().is_some_and(|t| t.contains("status 1")))
            .then_some(())
    });
    let after = r.last_seq();
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({"agent": "status", "text": "work", "wait": true, "timeout_ms": 15_000}),
            )
        })
    };
    until("the submission", || {
        (!ok(&r, "agent.get", json!({"agent": "status"}))["submission"].is_null()).then_some(())
    });
    session.inject_output(b"\x1b[2J\x1b[Hstatus 2\r\n> ".to_vec());
    // The changed screen still makes the agent ready, as before.
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents": ["status"], "until": ["idle"], "timeout_ms": 10_000}),
    );
    assert_eq!(wait["satisfied"], true, "{wait}");
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "uncertain_no_activity_seen", "{done}");
    assert_eq!(done["started"], false, "{done}");
    ok(&r, "agent.get", json!({"agent": "status"}));
    let finished = finished_turns(&r, after);
    assert!(finished.is_empty(), "{finished:?}");
}

/// After the echo was sampled, the same prompt drawn again must neither ready the agent nor
/// finish the turn: the echo was the only screen with a work word on it.
fn assert_echo_was_not_work(r: &Arc<Runtime>, name: &str, after: u64) {
    let wait = ok(
        r,
        "agent.wait",
        json!({"agents": [name], "until": ["idle"], "timeout_ms": 1500}),
    );
    assert_eq!(wait["satisfied"], false, "{wait}");
    let pending = ok(r, "agent.get", json!({"agent": name}));
    assert_eq!(pending["lifecycle_state"], "working", "{pending}");
    assert_eq!(pending["submission_settled"], false, "{pending}");
    let finished = finished_turns(r, after);
    assert!(finished.is_empty(), "{finished:?}");
}

#[test]
fn a_soft_wrapped_echo_with_a_work_word_is_not_work() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "wrapped", 300);
    let session = r.session(&sid).unwrap();
    let cols = until("the terminal to report its size", || {
        let cols = ok(&r, "session.read", json!({"session": sid}))["cols"].as_u64()?;
        (cols > 0).then_some(cols as usize)
    });
    until("the initial prompt to settle", || {
        (state(&r, "wrapped") == "idle").then_some(())
    });
    // Longer than a row, so the terminal wraps it; the work words land whole on the second row.
    let text = format!("{}esc to interrupt", "word ".repeat(cols / 5 + 1));
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "wrapped", "text": text}),
    );
    let after = r.last_seq();
    session.inject_output(format!("\x1b[2J\x1b[H> {text}").into_bytes());
    let echo = sample_work(&r, "wrapped");
    let first_row = echo["text"]
        .as_str()
        .unwrap()
        .lines()
        .next()
        .unwrap_or_default();
    assert!(
        first_row.starts_with("> word") && !first_row.contains("esc"),
        "the echo must wrap for this test to mean anything: {echo}"
    );
    assert_eq!(echo["lifecycle_state"], "working", "{echo}");
    session.inject_output(PROMPT_FRAME.to_vec());
    assert_echo_was_not_work(&r, "wrapped", after);
}

#[test]
fn a_partial_echo_scrolling_a_full_viewport_does_not_finish_the_turn() {
    let r = Runtime::new();
    let sid = start_no_echo(&r, "scroll-echo", 200);
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "scroll-echo") == "idle").then_some(())
    });
    let dimensions = ok(&r, "session.read", json!({"session": sid}));
    let cols = dimensions["cols"].as_u64().unwrap() as usize;
    let rows = dimensions["rows"].as_u64().unwrap() as usize;
    assert!(cols > 20 && rows > 2, "{dimensions}");
    let screen = format!(
        "\x1b[2J\x1b[Hfirst row\r\n{}> ",
        "earlier output\r\n".repeat(rows - 2)
    );
    session.inject_output(screen.into_bytes());
    until("the full viewport to settle", || {
        let v = ok(&r, "agent.get", json!({"agent": "scroll-echo"}));
        (v["lifecycle_state"] == "idle" && v["text"].as_str()?.starts_with("first row"))
            .then_some(())
    });
    // Fill the prompt row so the second chunk wraps and scrolls the viewport.
    let prefix = "x".repeat(cols - 2);
    let tail = format!("{}esc to interrupt (y/n)", "z".repeat(cols * (rows + 1)));
    let text = format!("{prefix}esc to interrupt (y/n){tail} in my question");
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "scroll-echo", "text": text}),
    );
    let after = r.last_seq();
    session.inject_output(prefix.into_bytes());
    session.inject_output(b"esc to interrupt (y/n)".to_vec());
    let partial = sample_work(&r, "scroll-echo");
    assert!(
        !partial["text"].as_str().unwrap().contains("first row"),
        "{partial}"
    );
    assert_ne!(partial["lifecycle_state"], "blocked", "{partial}");
    session.inject_output(tail.into_bytes());
    let filled = until("the input to replace the whole viewport", || {
        let v = ok(&r, "agent.get", json!({"agent": "scroll-echo"}));
        let screen = v["text"].as_str()?;
        (screen.starts_with("zzz") && screen.contains("(y/n)")).then_some(v)
    });
    assert_ne!(filled["lifecycle_state"], "blocked", "{filled}");
    session.inject_output(PROMPT_FRAME.to_vec());
    until("the changed idle screen to settle", || {
        (state(&r, "scroll-echo") == "idle").then_some(())
    });
    assert!(finished_turns(&r, after).is_empty());

    // A genuine frame with the same marker now establishes activity and finishes exactly once.
    session.inject_output(WORK_FRAME.to_vec());
    sample_work(&r, "scroll-echo");
    session.inject_output(PROMPT_FRAME.to_vec());
    until("the genuine turn to settle", || {
        (state(&r, "scroll-echo") == "idle").then_some(())
    });
    assert_eq!(finished_turns(&r, after).len(), 1);
}

#[test]
fn a_queued_reply_echoed_with_a_work_word_is_not_work() {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 300}),
    );
    // A kind that accepts queued replies; the program draws nothing after its prompt.
    let sid = ok(
        &r,
        "agent.start",
        json!({"name": "queued", "kind": "claude", "argv": ["/bin/sh", "-c",
            "stty -echo; printf '%s' \"$1\"; cat >/dev/null", "fixture", common::claude_composer()]}),
    )["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = r.session(&sid).unwrap();
    until("the initial prompt to settle", || {
        (state(&r, "queued") == "idle").then_some(())
    });
    let text = "why does the footer say esc to interrupt";
    ok(
        &r,
        "agent.queue_reply",
        json!({"agent": "queued", "text": text}),
    );
    until("the queued reply to be delivered", || {
        (ok(&r, "agent.queue_list", json!({"agent": "queued"}))["items"][0]["status"]
            == "delivered")
            .then_some(())
    });
    let after = r.last_seq();
    // Append the wrapper’s echo to the existing frame so the pre-submit screen
    // still anchors the sampled reply.
    session.inject_output(format!("\x1b[24;41H{text}").into_bytes());
    let echo = sample_work(&r, "queued");
    assert_eq!(echo["lifecycle_state"], "working", "{echo}");
    session.inject_output(format!("\x1b[2J\x1b[H{}", common::claude_composer()).into_bytes());
    assert_echo_was_not_work(&r, "queued", after);
}

/// Work, then a plain prompt, with nobody having submitted anything: the observed turn's end is
/// news only when the work itself lasted a few seconds, and the prompt's settle window is not
/// counted as work nor does it hide the end.
fn unmanaged_turn_events(work_secs: u32, unknown_secs: u32) -> usize {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 200}),
    );
    let between = if unknown_secs == 0 {
        String::new()
    } else {
        format!("printf '\\033[2J\\033[Hunclassified output'; sleep {unknown_secs}; ")
    };
    let script = format!(
        "echo 'esc to interrupt'; sleep {work_secs}; {between}printf '\\033[2J\\033[H> '; sleep 300"
    );
    ok(
        &r,
        "agent.start",
        json!({"name": "obs", "kind": "generic", "argv": ["/bin/sh", "-c", script]}),
    );
    let after = r.last_seq();
    until("work to be seen", || {
        (ok(&r, "agent.get", json!({"agent": "obs"}))["lifecycle_state"] == "working").then_some(())
    });
    if unknown_secs > 0 {
        until("unclassified output to be seen", || {
            (state(&r, "obs") == "unknown").then_some(())
        });
    }
    until("the prompt to settle", || {
        (state(&r, "obs") == "idle").then_some(())
    });
    ok(&r, "agent.get", json!({"agent": "obs"}));
    ok(&r, "events.poll", json!({"after": after}))
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "agent.state" && e["data"]["turn_finished"] == true)
        .count()
}

#[test]
fn an_unmanaged_turn_of_real_work_is_news_when_the_prompt_settles() {
    assert_eq!(unmanaged_turn_events(4, 0), 1);
}

#[test]
fn an_unmanaged_blip_of_work_is_not_news() {
    assert_eq!(unmanaged_turn_events(1, 0), 0);
}

#[test]
fn unclassified_output_does_not_extend_an_unmanaged_blip_of_work() {
    assert_eq!(unmanaged_turn_events(1, 4), 0);
}
