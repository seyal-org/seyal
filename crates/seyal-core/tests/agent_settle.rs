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
        (view["state"] == "idle").then_some(view)
    });
    assert_eq!(historical["lifecycle_state"], "working");
    ok(
        &r,
        "agent.report",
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
            ok(
                &r,
                "agent.report",
                json!({"agent":"static","state":reported}),
            );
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
        ok(
            &r,
            "agent.report",
            json!({
                "agent":"static", "state":"idle", "submission":stamp, "seq":1,
            })
        )["applied"],
        true
    );
    assert_eq!(wait()["satisfied"], true);
}

#[test]
fn a_direct_prompt_retries_pending_output_without_submitting_into_an_approval() {
    let script = "
        stty -echo
        echo '>'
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
