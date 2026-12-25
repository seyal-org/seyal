//! The Automation pack: on behaves as before, off refuses and runs nothing, turning it off stops
//! its jobs, and its data stays on disk.

mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{packs, runtime::Runtime};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn state_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syauto-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn runtime(d: &std::path::Path) -> Arc<Runtime> {
    Runtime::with_state(Some(d.join("layout.json")))
}

fn set(r: &Arc<Runtime>, v: &str, confirm: bool) -> Result<Value, seyal_core::proto::ErrorBody> {
    r.call(
        "settings.set",
        json!({"key": "packs.automation", "value": v, "confirm": confirm}),
    )
}

fn row(r: &Arc<Runtime>) -> Value {
    ok(r, "packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "automation")
        .cloned()
        .unwrap()
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn with_the_pack_on_jobs_schedules_scripts_and_tapes_work_as_before() {
    let d = state_dir("on");
    let r = runtime(&d);
    set(&r, "on", false).unwrap();
    assert_eq!(row(&r)["state"], "idle");
    let j = ok(
        &r,
        "job.start",
        json!({"argv": ["/bin/sh", "-c", "echo hi"]}),
    );
    let id = j["job"].as_str().unwrap().to_string();
    wait_until("the job to finish", || {
        ok(&r, "job.get", json!({"job": id}))["state"] != "running"
    });
    assert!(
        ok(&r, "job.output", json!({"job": id}))["text"]
            .as_str()
            .is_some_and(|o| o.contains("hi"))
    );
    assert!(ok(&r, "job.list", json!({})).as_array().unwrap().len() == 1);
    assert!(ok(&r, "background.summary", json!({})).is_object());
    assert!(ok(&r, "schedule.list", json!({})).is_array());
    assert!(ok(&r, "script.list", json!({})).is_object());
    assert!(ok(&r, "tape.parse", json!({"text": "Type \"ls\"\nEnter"})).is_object());
    assert!(
        ok(&r, "capture.list", json!({})).is_array()
            || ok(&r, "capture.list", json!({})).is_object()
    );
}

#[test]
fn a_due_schedule_fires_on_its_own_while_the_pack_is_on() {
    let d = state_dir("fires");
    let r = runtime(&d);
    let s = ok(
        &r,
        "schedule.add",
        json!({"name": "t", "action": "job.list", "at_ms": now_ms() + 800}),
    );
    let id = s["schedule"].as_str().unwrap().to_string();
    wait_until("the schedule to run", || {
        ok(&r, "schedule.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["schedule"] == id.as_str() && x["runs"].as_u64().unwrap_or(0) >= 1)
    });
}

#[test]
fn with_the_pack_off_every_action_refuses_and_the_data_stays_on_disk() {
    let d = state_dir("off");
    let r = runtime(&d);
    let s = ok(
        &r,
        "schedule.add",
        json!({"name": "keep", "action": "job.list", "every_ms": 60000}),
    );
    let id = s["schedule"].as_str().unwrap().to_string();
    let j = ok(
        &r,
        "job.start",
        json!({"argv": ["/bin/sh", "-c", "exit 0"]}),
    );
    let job = j["job"].as_str().unwrap().to_string();
    wait_until("the job to finish", || {
        ok(&r, "job.get", json!({"job": job}))["state"] != "running"
    });
    set(&r, "off", false).unwrap();
    assert_eq!(row(&r)["state"], "off");
    for (m, p) in [
        ("job.list", json!({})),
        ("job.start", json!({"argv": ["/bin/true"]})),
        ("schedule.list", json!({})),
        ("script.list", json!({})),
        ("tape.parse", json!({})),
        ("capture.list", json!({})),
        ("background.summary", json!({})),
        ("flow.run", json!({})),
        ("tool.list", json!({})),
        ("isolation.capabilities", json!({})),
        ("secret.job", json!({})),
    ] {
        let e = r.call(m, p).unwrap_err();
        assert_eq!(e.code, "disabled", "{m}: {}", e.message);
        let detail = packs::refusal_detail(&e).unwrap();
        assert_eq!(detail["pack"], "automation", "{m}");
    }
    // The stored data was not touched: on again, the schedule and the job are there.
    assert!(
        d.join("jobs")
            .read_dir()
            .is_ok_and(|mut x| x.next().is_some())
    );
    set(&r, "on", false).unwrap();
    assert!(
        ok(&r, "schedule.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["schedule"] == id.as_str())
    );
    assert!(
        ok(&r, "job.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["job"] == job.as_str())
    );
}

#[test]
fn turning_it_off_with_a_running_job_needs_confirm_and_stops_the_job() {
    let d = state_dir("live");
    let r = runtime(&d);
    let j = ok(&r, "job.start", json!({"argv": ["/bin/sleep", "60"]}));
    let id = j["job"].as_str().unwrap().to_string();
    assert_eq!(row(&r)["state"], "running");
    assert_eq!(row(&r)["live_objects"], 1);
    // The objects themselves are listed, so a client can say what turning it off stops.
    assert_eq!(row(&r)["live"][0]["kind"], "job");
    assert_eq!(row(&r)["live"][0]["id"], id.as_str());
    let e = set(&r, "off", false).unwrap_err();
    assert_eq!(e.code, "confirm_required", "{}", e.message);
    assert_eq!(row(&r)["state"], "running", "refused, nothing changed");
    set(&r, "off", true).unwrap();
    assert_eq!(row(&r)["state"], "off");
    set(&r, "on", false).unwrap();
    wait_until("the job to be gone", || {
        ok(&r, "job.get", json!({"job": id}))["state"] != "running"
    });
    assert_eq!(row(&r)["live_objects"], 0);
}

#[test]
fn job_logs_from_an_earlier_run_come_back_and_a_privacy_delete_reaches_them_with_the_pack_off() {
    let d = state_dir("restore");
    let r = runtime(&d);
    let j = ok(
        &r,
        "job.start",
        json!({"argv": ["/bin/sh", "-c", "echo kept"]}),
    );
    let id = j["job"].as_str().unwrap().to_string();
    wait_until("the job to finish", || {
        ok(&r, "job.get", json!({"job": id}))["state"] != "running"
    });
    r.shutdown(Duration::from_secs(5));
    drop(r);
    // A new runtime restores the log at boot (standing work).
    let r = runtime(&d);
    assert!(
        ok(&r, "job.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["job"] == id.as_str())
    );
    set(&r, "off", false).unwrap();
    ok(
        &r,
        "privacy.delete",
        json!({"what": ["jobs"], "confirm": "delete"}),
    );
    assert!(
        !d.join("jobs")
            .read_dir()
            .is_ok_and(|mut x| x.next().is_some()),
        "the logs went with the jobs"
    );
}
