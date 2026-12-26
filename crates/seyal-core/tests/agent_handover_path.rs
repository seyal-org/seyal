//! The handover path with stand-in agents (shell loops, not real agent programs): the default
//! wait deadline, delivery confirmation, inferred and bound results, readiness for every kind
//! and children that need a person. One test per behaviour; each fails without its change.
mod common;

use std::{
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
    // No delivery_timeout_secs: the setting is the deadline.
    let h = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "busy", "task": "never taken"}),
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
        json!({"from": "boss", "to": "worker", "task": "line one\nline two"}),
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
        json!({"from": "boss", "to": "busy", "task": "x", "delivery_timeout_secs": 1}),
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
    assert_eq!(inferred["source"], "screen");
    assert!(
        inferred["text"].as_str().unwrap().contains("got: Task"),
        "{row}"
    );
    assert_ne!(
        row["status"], "done",
        "an inferred result never completes the task"
    );
}

/// The worker reports a result with its own agent token (printed by the stand-in).
fn report_result(r: &Arc<Runtime>, agent: &str, task: &Value, text: &str) -> Value {
    let token = until("the token", || {
        screen(r, agent)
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

/// A task that lists a delegation in `after` must be released once that delegation reports
/// (`result_ready`), not wait forever because a delegation never reaches the `done` status.
#[test]
fn a_task_waiting_on_a_delegation_is_released_once_it_reports() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", token_worker("worker"));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    // A delegation to the existing worker: a borrowed task that ends at `result_ready`, never `done`.
    let dele = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "upstream"}),
    );
    delivered(&r, &dele["task"]);
    // A dependent task (its own new child) waits on that delegation.
    let child = json!({"name": "down", "kind": "standin", "argv": ["/bin/sh","-c",STANDIN], "placement": "tab"});
    let dep = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "new": child, "task": "downstream-job", "after": [dele["task"]]}),
    );
    assert_eq!(dep["status"], "waiting", "{dep}");
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        !screen(&r, "down").contains("downstream-job"),
        "not delivered before the delegation reports"
    );
    // The delegation reports its result, reaching result_ready ...
    report_result(&r, "worker", &dele["task"], "upstream done");
    // ... which releases the dependent: it is delivered rather than waiting forever.
    until("dependent delivered after the delegation reported", || {
        screen(&r, "down").contains("downstream-job").then_some(())
    });
}

#[test]
fn the_inferred_result_prefers_the_hook_reply_and_never_reads_a_later_turn() {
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
    // The agent's own reply outranks the screen, which also shows text.
    assert_eq!(row["inferred"]["source"], "hook", "{row}");
    assert_eq!(row["inferred"]["text"], "the hook's own words");
    // Another prompt typed afterwards starts a new turn: it is not this task's answer.
    let t2 = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "second job"}),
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
    assert_eq!(still["inferred"]["text"], "the hook's own words", "{again}");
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
        json!({"from": "boss", "to": "worker", "task": "hello"}),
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
        json!({"from": "boss", "to": "odd", "task": "hello odd", "delivery_timeout_secs": 2}),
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
        json!({"from": "boss", "to": "asker", "task": "needs an answer"}),
    );
    let lim = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "limited", "task": "will hit a limit"}),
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
        json!({"from": "boss", "to": "limited2", "task": "limit me"}),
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
