//! The usage ledger: labels, bounds, replay and cumulative handling, budgets, the pack gate,
//! redaction and restart persistence.

mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::{access, runtime::Runtime};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syusage-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rt(d: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(d.join("layout.json")))
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn rep(run: &str, input: u64, output: u64) -> Value {
    json!({"agent": "claude", "source_label": "reported", "run": run, "model": "m1",
        "input_tokens": input, "output_tokens": output})
}

fn group<'a>(s: &'a Value, g: &str) -> &'a Value {
    s["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["group"] == g)
        .unwrap_or_else(|| panic!("no group {g} in {s}"))
}

#[test]
fn each_label_is_kept_apart_and_an_unknown_is_never_summed() {
    let d = dir("labels");
    let r = rt(&d);
    ok(&r, "usage.record", rep("r1", 100, 50));
    ok(
        &r,
        "usage.record",
        json!({"agent": "claude", "source_label": "estimated", "run": "r1", "model": "m1",
            "input_tokens": 10, "output_tokens": 5, "cost": 0.25, "currency": "usd"}),
    );
    ok(
        &r,
        "usage.record",
        json!({"agent": "claude", "source_label": "unknown", "run": "r1", "model": "m1"}),
    );
    let s = ok(&r, "usage.summary", json!({"by": "run"}));
    let g = group(&s, "r1");
    assert_eq!(g["reported"]["input_tokens"], 100);
    assert_eq!(g["estimated"]["input_tokens"], 10);
    assert_eq!(g["unknown_records"], 1);
    assert_eq!(g["complete"], false);
    assert_eq!(g["cost"][0]["currency"], "USD");
    assert_eq!(g["cost"][0]["estimated"], 0.25);
    assert_eq!(g["cost"][0]["reported"], 0.0);
    // A group with only complete reported figures says so.
    ok(&r, "usage.record", rep("r2", 1, 2));
    let s = ok(&r, "usage.summary", json!({"by": "run"}));
    assert_eq!(group(&s, "r2")["complete"], true);
}

#[test]
fn nothing_is_invented_an_unknown_has_no_numbers_and_a_figure_needs_a_label() {
    let r = rt(&dir("invent"));
    for p in [
        json!({"agent": "a", "source_label": "unknown", "input_tokens": 5}),
        json!({"agent": "a", "source_label": "reported"}),
        json!({"agent": "a", "source_label": "guess", "input_tokens": 5}),
        json!({"agent": "a", "source_label": "reported", "cost": 1.0}),
        json!({"agent": "a", "source_label": "reported", "input_tokens": -4}),
        json!({"agent": "a", "source_label": "reported", "input_tokens": 1, "cumulative": true}),
    ] {
        assert_eq!(
            common::code(r.call("usage.record", p.clone()).unwrap_err()),
            "invalid_params",
            "{p}"
        );
    }
    assert_eq!(ok(&r, "usage.summary", json!({}))["records"], 0);
}

#[test]
fn a_replayed_event_counts_once_and_a_cumulative_snapshot_counts_its_increase() {
    let r = rt(&dir("replay"));
    let mut p = rep("r1", 100, 10);
    p["event_id"] = json!("e1");
    assert_eq!(ok(&r, "usage.record", p.clone())["recorded"], true);
    let again = ok(&r, "usage.record", p);
    assert_eq!(again["replay"], true);
    let snap = |i, o| {
        let mut p = rep("r2", i, o);
        p["cumulative"] = json!(true);
        p
    };
    ok(&r, "usage.record", snap(100, 10));
    ok(&r, "usage.record", snap(250, 30));
    assert_eq!(ok(&r, "usage.record", snap(250, 30))["unchanged"], true);
    // A figure below the last one is a restarted source: it counts whole.
    ok(&r, "usage.record", snap(40, 5));
    let s = ok(&r, "usage.summary", json!({"by": "run"}));
    assert_eq!(group(&s, "r1")["reported"]["input_tokens"], 100);
    assert_eq!(group(&s, "r2")["reported"]["input_tokens"], 290);
    assert_eq!(group(&s, "r2")["reported"]["output_tokens"], 35);
}

#[test]
fn the_ledger_is_bounded_and_says_what_it_dropped() {
    let d = dir("bound");
    // A file one record short of the bound, written the way the store writes it.
    let recs: Vec<Value> = (0..4999)
        .map(|i| {
            json!({"ts_ms": 1, "agent": "a", "run": format!("old{i}"), "source_label": "reported",
            "input_tokens": 1, "output_tokens": 1})
        })
        .collect();
    let body = json!({"store_schema": 1, "data": {"records": recs}});
    std::fs::write(d.join("usage.json"), serde_json::to_vec(&body).unwrap()).unwrap();
    let r = rt(&d);
    for i in 0..4 {
        ok(&r, "usage.record", rep(&format!("new{i}"), 1, 1));
    }
    let s = ok(&r, "usage.summary", json!({"by": "run", "limit": 50}));
    assert_eq!(s["records"], 5000);
    assert_eq!(s["dropped_records"], 3);
    assert_eq!(s["truncated"], true);
    assert!(s["groups"].as_array().unwrap().len() <= 50);
    let e = ok(&r, "usage.export", json!({"limit": 100000}));
    assert_eq!(e["records"].as_array().unwrap().len(), 100);
    assert_eq!(e["truncated"], true);
}

#[test]
fn the_ledger_survives_a_restart_and_keeps_fields_it_does_not_know() {
    let d = dir("restart");
    {
        let r = rt(&d);
        ok(&r, "usage.record", rep("r1", 7, 3));
        r.shutdown(std::time::Duration::from_secs(5));
    }
    // A later build wrote an extra field; this build reads it and writes it back.
    let file = d.join("usage.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(v["store_schema"], 1);
    v["data"]["future_field"] = json!({"x": 1});
    v["data"]["records"][0]["future"] = json!("keep");
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let r = rt(&d);
    let s = ok(&r, "usage.summary", json!({"by": "run"}));
    assert_eq!(group(&s, "r1")["reported"]["input_tokens"], 7);
    ok(&r, "usage.record", rep("r2", 1, 1));
    let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(v["data"]["future_field"], json!({"x": 1}));
    assert_eq!(v["data"]["records"][0]["future"], "keep");
    assert_eq!(v["data"]["records"].as_array().unwrap().len(), 2);
}

#[test]
fn a_newer_file_is_left_alone() {
    let d = dir("newer");
    let file = d.join("usage.json");
    let body = br#"{"store_schema": 99, "data": {"records": []}}"#;
    std::fs::write(&file, body).unwrap();
    let r = rt(&d);
    let out = ok(&r, "usage.record", rep("r1", 1, 1));
    assert_eq!(out["persisted"], false);
    assert_eq!(std::fs::read(&file).unwrap(), body);
}

#[test]
fn no_budget_is_set_by_default_and_the_check_says_ok() {
    let r = rt(&dir("nobudget"));
    ok(&r, "usage.record", rep("r1", 1_000_000, 1_000_000));
    let b = ok(&r, "usage.budget.get", json!({}));
    for l in ["run", "team", "day"] {
        assert_eq!(b["levels"][l]["tokens"], 0);
        assert_eq!(b["levels"][l]["set"], false);
    }
    let c = ok(&r, "usage.budget.check", json!({"run": "r1"}));
    assert_eq!(c["decision"], "ok");
    assert_eq!(c["refuses_next_start"], false);
}

fn events(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "events.poll", json!({"after": 0}))
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e["kind"] == "usage.budget")
        .collect()
}

#[test]
fn each_enforcement_behaves_at_its_limit_and_the_event_fires_once_on_crossing() {
    let r = rt(&dir("enforce"));
    for (level, enforce) in [("run", "warn"), ("team", "ask"), ("day", "stop")] {
        ok(
            &r,
            "usage.budget.set",
            json!({"level": level, "tokens": 100, "enforce": enforce}),
        );
    }
    let with = |run: &str, team: &str, n: u64| {
        let mut p = rep(run, n, 0);
        p["team"] = json!(team);
        p
    };
    ok(&r, "usage.record", with("r1", "t1", 60));
    assert_eq!(
        ok(&r, "usage.budget.check", json!({"run": "r1", "team": "t1"}))["decision"],
        "ok"
    );
    // The run and team limits are reached; the day total is 120 so the stop applies as well.
    ok(&r, "usage.record", with("r1", "t1", 60));
    let c = ok(&r, "usage.budget.check", json!({"run": "r1", "team": "t1"}));
    assert_eq!(c["decision"], "stop");
    assert_eq!(c["refuses_next_start"], true);
    assert!(
        c["message"].as_str().unwrap().contains("budget reached"),
        "{c}"
    );
    // A different run and team: only the day limit applies.
    assert_eq!(
        ok(&r, "usage.budget.check", json!({"run": "r9", "team": "t9"}))["decision"],
        "stop"
    );
    // Further usage past the limits raises no second event for the same limit.
    ok(&r, "usage.record", with("r1", "t1", 10));
    let levels: Vec<String> = events(&r)
        .iter()
        .map(|e| e["data"]["level"].as_str().unwrap().to_string())
        .collect();
    let mut sorted = levels.clone();
    sorted.sort();
    assert_eq!(sorted, ["day", "run", "team"], "{levels:?}");
    // A stop never ends anything: recording still works afterwards.
    assert_eq!(
        ok(&r, "usage.record", with("r1", "t1", 1))["recorded"],
        true
    );
    // Only warn and ask limits: the decision follows the strictest reached.
    ok(&r, "usage.budget.set", json!({"level": "day", "tokens": 0}));
    assert_eq!(
        ok(&r, "usage.budget.check", json!({"run": "r1", "team": "t1"}))["decision"],
        "ask"
    );
    ok(
        &r,
        "usage.budget.set",
        json!({"level": "team", "tokens": 0}),
    );
    assert_eq!(
        ok(&r, "usage.budget.check", json!({"run": "r1", "team": "t1"}))["decision"],
        "warn"
    );
}

#[test]
fn usage_nobody_reports_is_shown_as_not_enforceable() {
    let r = rt(&dir("blind"));
    ok(
        &r,
        "usage.budget.set",
        json!({"level": "run", "tokens": 10, "enforce": "stop"}),
    );
    ok(
        &r,
        "usage.record",
        json!({"agent": "x", "source_label": "unknown", "run": "r1"}),
    );
    let c = ok(&r, "usage.budget.check", json!({"run": "r1"}));
    assert_eq!(c["decision"], "ok");
    assert_eq!(c["not_enforceable"][0]["level"], "run");
    assert_eq!(c["not_enforceable"][0]["records_without_figures"], 1);
}

#[test]
fn budgets_persist_across_a_restart_and_reject_bad_values() {
    let d = dir("budgetrestart");
    {
        let r = rt(&d);
        ok(
            &r,
            "usage.budget.set",
            json!({"level": "day", "tokens": 500, "enforce": "ask"}),
        );
        assert_eq!(
            r.call("usage.budget.set", json!({"level": "day"}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            r.call("usage.budget.set", json!({"level": "day", "tokens": -1}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            r.call("usage.budget.set", json!({"level": "week", "tokens": 1}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            r.call(
                "usage.budget.set",
                json!({"level": "day", "enforce": "kill"})
            )
            .unwrap_err()
            .code,
            "invalid_params"
        );
        r.shutdown(std::time::Duration::from_secs(5));
    }
    let r = rt(&d);
    let b = ok(&r, "usage.budget.get", json!({}));
    assert_eq!(b["levels"]["day"]["tokens"], 500);
    assert_eq!(b["levels"]["day"]["enforce"], "ask");
}

#[test]
fn the_export_redacts_paths_and_keeps_labels() {
    let r = rt(&dir("export"));
    ok(
        &r,
        "usage.record",
        json!({"agent": "claude", "source_label": "reported", "input_tokens": 3,
            "run": "/Users/someone/project/run-1", "session": "~/work", "model": "m1"}),
    );
    let e = ok(&r, "usage.export", json!({}));
    let text = e.to_string();
    assert!(
        !text.contains("someone") && !text.contains("/Users"),
        "{text}"
    );
    assert_eq!(e["records"][0]["run"], "[path]");
    assert_eq!(e["records"][0]["source_label"], "reported");
    assert_eq!(e["records"][0]["model"], "m1");
}

#[test]
fn record_needs_control_and_the_teamwork_pack_gates_every_usage_action() {
    let r = rt(&dir("gate"));
    let mut reader = access::Caller::full();
    reader.scopes = vec!["read".into()];
    let e = access::with_caller(Some(reader.clone()), || {
        r.call("usage.record", rep("r1", 1, 1))
    })
    .unwrap_err();
    assert_ne!(e.code, "ok");
    access::with_caller(Some(reader), || r.call("usage.summary", json!({}))).unwrap();
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.teamwork", "value": "off"}),
    );
    for m in [
        "usage.record",
        "usage.summary",
        "usage.export",
        "usage.budget.get",
        "usage.budget.check",
        "usage.budget.set",
    ] {
        assert_eq!(r.call(m, json!({})).unwrap_err().code, "disabled", "{m}");
    }
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.teamwork", "value": "on"}),
    );
    assert!(r.call("usage.summary", json!({})).is_ok());
}
