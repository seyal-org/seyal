//! What the registry says about repeating and stopping an action is what the action does (F08,
//! #27). `repeatable` is an instruction to clients: after a lost reply, send it again
//! (`seyal-client`, `OutcomeUnknown`). So each case here runs twice against a live runtime, and the
//! declared class must match whether the second call changed anything more.
mod common;

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use seyal_core::{
    policy::{self, Idempotency},
    runtime::{ACTIONS, ActionSpec, Runtime},
};

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A workspace with three tabs; the first is split into three panes `a`, `b`, `c`.
struct Bench {
    rt: Arc<Runtime>,
    ws: String,
    ws2: String,
    tabs: Vec<String>,
    panes: Vec<String>,
    session: String,
}

fn bench() -> Bench {
    let rt = Runtime::new();
    let s = |v: &Value| v.as_str().unwrap_or_else(|| panic!("{v}")).to_string();
    let argv = json!(["/bin/sh", "-c", "printf 'one\ntwo\nthree\n'; exec sleep 60"]);
    let make = |name: &str| s(&ok(&rt, "workspace.create", json!({"name": name}))["workspace"]);
    let (ws2, ws) = (make("other"), make("bench"));
    let mut tabs = vec![];
    let mut first = Value::Null;
    for _ in 0..3 {
        let t = ok(&rt, "tab.create", json!({"workspace": ws, "argv": argv}));
        tabs.push(s(&t["tab"]));
        if first.is_null() {
            first = t;
        }
    }
    let mut panes = vec![s(&first["pane"])];
    for dir in ["right", "down"] {
        let p = ok(
            &rt,
            "pane.split",
            json!({"pane": panes[0], "dir": dir, "argv": argv}),
        );
        panes.push(s(&p["pane"]));
    }
    ok(&rt, "workspace.activate", json!({"workspace": ws}));
    ok(&rt, "tab.activate", json!({"tab": tabs[0]}));
    for p in [&panes[1], &panes[2], &panes[0]] {
        ok(&rt, "pane.focus", json!({"pane": p}));
    }
    for (name, ratio) in [("t1", 0.3), ("t2", 0.4), ("t3", 0.6)] {
        ok(
            &rt,
            "pane.resize",
            json!({"pane": panes[0], "ratio": ratio}),
        );
        ok(
            &rt,
            "layout.template.save",
            json!({"tab": tabs[0], "name": name}),
        );
    }
    let session = s(&first["session"]);
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !ok(&rt, "session.read", json!({"session": session}))
        .to_string()
        .contains("three")
    {
        assert!(std::time::Instant::now() < end, "the program never printed");
        std::thread::sleep(Duration::from_millis(20));
    }
    ok(&rt, "copymode.enter", json!({"session": session}));
    Bench {
        rt,
        ws,
        ws2,
        tabs,
        panes,
        session,
    }
}

impl Bench {
    /// Everything a case can change, as one comparable text.
    fn state(&self) -> String {
        let mut layout = ok(&self.rt, "layout.get", json!({}));
        // Counts edits, including ones that change nothing.
        layout.as_object_mut().unwrap().remove("revision");
        [
            layout,
            ok(&self.rt, "buffer.list", json!({})),
            ok(&self.rt, "keys.list", json!({})),
            self.rt
                .call("copymode.state", json!({"session": self.session}))
                .unwrap_or(Value::Null),
        ]
        .map(|v| v.to_string())
        .join("\n")
    }
}

#[test]
fn a_second_identical_call_does_what_the_registry_says() {
    type Params = fn(&Bench) -> Value;
    let cases: &[(&str, Params)] = &[
        ("buffer.set", |_| json!({"text": "x"})),
        ("copymode.cancel", |b| json!({"session": b.session})),
        (
            "copymode.move",
            |b| json!({"session": b.session, "motion": "up"}),
        ),
        (
            "copymode.select",
            |b| json!({"session": b.session, "mode": "line"}),
        ),
        (
            "keys.bind",
            |_| json!({"chord": "ctrl+alt+9", "action": "session.list", "replace": true}),
        ),
        ("layout.columns.cycle", |b| json!({"tab": b.tabs[0]})),
        (
            "layout.template.cycle",
            |b| json!({"tab": b.tabs[0], "direction": "next"}),
        ),
        ("layout.template.delete", |_| json!({"name": "t1"})),
        ("pane.balance", |b| json!({"tab": b.tabs[0]})),
        (
            "pane.cycle",
            |b| json!({"pane": b.panes[0], "direction": "next"}),
        ),
        ("pane.focus", |b| json!({"pane": b.panes[1]})),
        (
            "pane.focus_directional",
            |b| json!({"pane": b.panes[0], "direction": "right"}),
        ),
        ("pane.focus_previous", |b| json!({"tab": b.tabs[0]})),
        (
            "pane.move",
            |b| json!({"pane": b.panes[2], "tab": b.tabs[1]}),
        ),
        (
            "pane.multifocus",
            |b| json!({"pane": b.panes[1], "selected": true}),
        ),
        ("pane.reorder", |b| json!({"pane": b.panes[0], "index": 2})),
        ("pane.resize", |b| json!({"pane": b.panes[0], "ratio": 0.3})),
        (
            "pane.resize_edge",
            |b| json!({"pane": b.panes[0], "edge": "right", "delta_cells": 4, "cols": 200, "rows": 60}),
        ),
        (
            "pane.restore",
            |b| json!({"pane": b.panes[1], "argv": ["/bin/sleep", "60"]}),
        ),
        (
            "pane.retile",
            |b| json!({"pane": b.panes[2], "target": b.panes[1], "edge": "left"}),
        ),
        ("pane.swap", |b| json!({"a": b.panes[0], "b": b.panes[1]})),
        ("pane.title", |b| json!({"pane": b.panes[0], "title": "T"})),
        ("tab.activate", |b| json!({"tab": b.tabs[2]})),
        (
            "tab.move",
            |b| json!({"tab": b.tabs[1], "workspace": b.ws2}),
        ),
        ("tab.navigate", |_| json!({"direction": "next"})),
        ("tab.rename", |b| json!({"tab": b.tabs[0], "name": "n"})),
        ("tab.reorder", |b| json!({"tab": b.tabs[0], "index": 2})),
        ("tab.select", |_| json!({"last": true})),
        ("workspace.activate", |b| json!({"workspace": b.ws2})),
        (
            "workspace.collapse",
            |b| json!({"workspace": b.ws, "collapsed": true}),
        ),
        (
            "workspace.rename",
            |b| json!({"workspace": b.ws, "name": "n"}),
        ),
        ("workspace.slot", |b| json!({"workspace": b.ws, "slot": 5})),
    ];
    let mut wrong = vec![];
    for (action, params) in cases {
        let b = bench();
        let (p, before) = (params(&b), b.state());
        ok(&b.rt, action, p.clone());
        let once = b.state();
        if before == once {
            wrong.push(format!("{action}: the case changes nothing"));
        }
        // A refusal (already gone) is a fine answer to a retry; a further change is not.
        let _ = b.rt.call(action, p);
        let repeats = b.state() != once;
        let declared = policy::of_name(action).unwrap().idempotency;
        if repeats != (declared == Idempotency::Once) {
            wrong.push(format!(
                "{action}: declared {}, but a second call {}",
                declared.name(),
                if repeats {
                    "changes more"
                } else {
                    "changes nothing"
                }
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_action_with_no_declared_retry_or_stop_behaviour_fails_validation() {
    let with = |name: &'static str, params: &'static str| {
        let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
        specs.retain(|s| s.name != name);
        specs.push(ActionSpec {
            name,
            description: "test action",
            scope: "control",
            params,
        });
        policy::problems(&specs)
    };
    let has = |p: &[String], why: &str| assert!(p.iter().any(|m| m.contains(why)), "{why}: {p:?}");
    has(
        &with("task.create", "{title, timeout_ms?}"),
        "task.create: takes a time limit but declares no deadline or stop action",
    );
    has(
        &with("job.wait", "{job}"),
        "job.wait: declares a deadline but takes no time limit",
    );
    has(
        &with("brand.new_action", "{}"),
        "brand.new_action: no idempotency declared",
    );
    // A stop action that goes away leaves what it stopped claiming something untrue.
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.retain(|s| s.name != "capture.stop");
    has(
        &policy::problems(&specs),
        "capture.stop: stop action row for an action that is not registered",
    );
}

/// An action whose description says it steps or toggles is relative to where things are, unless it
/// names its starting point.
#[test]
fn a_relative_action_is_never_repeatable() {
    /// Steps from the pane named in the call, so the same call lands on the same pane.
    const ANCHORED: &[&str] = &["pane.cycle"];
    let bad: Vec<&str> = ACTIONS
        .iter()
        .filter(|a| policy::of(a).unwrap().idempotency == Idempotency::Repeatable)
        .filter(|a| a.params.contains("next|previous") || a.params.contains("delta"))
        .map(|a| a.name)
        .filter(|n| !ANCHORED.contains(n))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}
