//! A panic that poisons a lock a pack owns is repaired whether the pack is on or off: core still
//! reaches some of these locks with the pack off, and turning the pack on again must find them
//! usable.

use std::sync::Arc;

use serde_json::json;

use crate::{
    runtime::{Runtime, state::contain},
    sync::LockExt,
};

pub(super) fn off(rt: &Arc<Runtime>, packs: &[&str]) {
    for p in packs {
        // Already off when a device policy locks it (scripts/test-core-only.sh).
        if rt.pack_state(p) == crate::packs::PackState::Off {
            continue;
        }
        rt.call(
            "settings.set",
            json!({"key": format!("packs.{p}"), "value": "off", "confirm": true}),
        )
        .unwrap();
        assert_eq!(rt.pack_state(p), crate::packs::PackState::Off);
    }
}

/// The names `core.health` says the latest contained panic had poisoned.
pub(super) fn repaired(rt: &Arc<Runtime>) -> Vec<String> {
    let h = rt.call("core.health", json!({})).unwrap();
    let last = h["faults"].as_array().unwrap().last().unwrap().clone();
    serde_json::from_value(last["repaired_locks"].clone()).unwrap()
}

#[test]
fn locks_that_moved_out_of_the_shared_store_are_repaired_with_their_pack_off() {
    let rt = Runtime::new();
    off(&rt, &["review", "teamwork", "automation"]);
    contain(&rt, "test", || {
        let _leases = rt.leases().locked();
        let _confirms = rt.publish_confirms().locked();
        let _inflight = rt.packs.automation().inflight.locked();
        panic!("died holding pack locks");
    });
    assert!(!rt.leases().is_poisoned());
    assert!(!rt.publish_confirms().is_poisoned());
    assert!(!rt.packs.automation().inflight.is_poisoned());
    let names = repaired(&rt);
    for n in ["more_live", "more_plive", "more_inflight"] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
}

/// A pack's `more/` file is a store: its poison is what keeps a half-made change off the disk, so
/// it is reported and not cleared, with the pack off as well.
#[test]
fn a_poisoned_pack_file_stays_frozen_and_is_reported_under_its_name() {
    let rt = Runtime::new();
    off(&rt, &["automation"]);
    contain(&rt, "test", || {
        let _g = rt.automation_file().d.locked();
        panic!("died half-way through a change");
    });
    assert!(rt.automation_file().d.is_poisoned());
    let h = rt.call("core.health", json!({})).unwrap();
    assert!(
        h["frozen_stores"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["store"] == "more" && f["file"] == "automation"),
        "{h}"
    );
}

/// `power.report` asks every pack: a stored schedule counts with Automation off too, as before.
#[test]
fn standing_work_is_asked_of_every_pack_on_or_off() {
    let rt = Runtime::new();
    assert!(!rt.packs.standing_work());
    rt.automation_file()
        .d
        .locked()
        .sched
        .schedules
        .push(Default::default());
    assert!(rt.packs.standing_work());
    off(&rt, &["automation"]);
    assert!(rt.packs.standing_work());
    rt.automation_file().d.locked().sched.schedules.clear();
    assert!(!rt.packs.standing_work());
    rt.teamwork_file().d.locked().dispatch.policy.mode = "auto".into();
    assert!(rt.packs.standing_work());
    off(&rt, &["teamwork"]);
    assert!(rt.packs.standing_work());
}
