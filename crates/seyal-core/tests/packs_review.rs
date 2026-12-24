//! The Review pack: its actions work as before with the pack on, refuse with it off, its store
//! opens only when something needs it, and the core paths that reach it (health, privacy delete,
//! rollback, flush) still do.

mod common;

use std::{path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("syreview-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn set_review(r: &Arc<Runtime>, v: &str) {
    ok(
        r,
        "settings.set",
        json!({"key": "packs.review", "value": v}),
    );
}

fn count(v: &Value) -> usize {
    v.as_array()
        .map_or_else(|| v["items"].as_array().map_or(0, Vec::len), Vec::len)
}

fn work_file(d: &std::path::Path) -> PathBuf {
    d.join("work").join("work.json")
}

#[test]
fn work_actions_behave_as_before_with_the_pack_on() {
    let (r, d) = runtime("on");
    assert!(
        !work_file(&d).exists(),
        "nothing is read or written before the first review action"
    );
    let w = ok(
        &r,
        "work.create",
        json!({"objective": "ship it", "owner": "me"}),
    );
    let id = w["id"].as_str().unwrap().to_string();
    assert_eq!(
        ok(&r, "work.get", json!({"id": id}))["objective"],
        "ship it"
    );
    assert_eq!(count(&ok(&r, "work.list", json!({}))), 1);
    ok(&r, "receipt.list", json!({}));
    ok(&r, "worktree.repositories", json!({}));
    // A task still reaches the same store (Teamwork keeps using the accessor).
    ok(&r, "task.list", json!({}));
}

#[test]
fn the_pack_off_refuses_its_actions_and_keeps_its_data() {
    let (r, _d) = runtime("off");
    ok(
        &r,
        "work.create",
        json!({"objective": "keep", "owner": "me"}),
    );
    set_review(&r, "off");
    for m in [
        "work.list",
        "receipt.list",
        "worktree.list",
        "worktree.repositories",
        "ship.preview",
    ] {
        let e = r.call(m, json!({})).unwrap_err();
        assert_eq!(e.code, "disabled", "{m}");
    }
    // Tasks are Teamwork's: the store stays reachable with Review off.
    ok(&r, "task.list", json!({}));
    set_review(&r, "on");
    assert_eq!(count(&ok(&r, "work.list", json!({}))), 1);
}

#[test]
fn privacy_delete_and_health_reach_the_store_with_the_pack_off() {
    let (r, _d) = runtime("privacy");
    ok(&r, "work.create", json!({"objective": "x", "owner": "me"}));
    set_review(&r, "off");
    let out = ok(
        &r,
        "privacy.delete",
        json!({"what": ["work_records"], "confirm": "delete"}),
    );
    assert_eq!(out["complete"], true, "{out}");
    let h = ok(&r, "core.health", json!({}));
    assert!(h["frozen_stores"].as_array().unwrap().is_empty(), "{h}");
    set_review(&r, "on");
    assert_eq!(count(&ok(&r, "work.list", json!({}))), 0);
}

#[test]
fn state_rollback_reaches_the_work_store_through_the_pack() {
    let (r, _d) = runtime("rollback");
    let e = r
        .call("state.rollback", json!({"store": "work"}))
        .unwrap_err();
    // No backup exists yet: the pack's rollback ran and said so (not "unknown store").
    assert_eq!(e.code, "not_found", "{} {}", e.code, e.message);
}

#[test]
fn packs_list_reports_the_review_store_health() {
    let (r, _d) = runtime("health");
    let rows = ok(&r, "packs.list", json!({}));
    let row = rows["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "review")
        .unwrap()
        .clone();
    assert_eq!(row["store_health"]["store"], "work", "{row}");
}
