//! A stamped completion keeps live workers and children settled after its report expires.
//! Own binary: its checks run in a child copy of it whose environment sets a 1 s report TTL.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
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
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}
fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}
fn repo(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syttl-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    std::fs::write(d.join("a.txt"), "base\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}
fn start(r: &Arc<Runtime>, name: &str, parent: Option<&str>, script: &str) {
    let mut p = json!({"name": name, "kind": "generic", "argv": ["/bin/sh", "-c", script]});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    ok(r, "agent.start", p);
}
fn complete(r: &Arc<Runtime>, agent: &str) {
    stamp_end(r, agent, 1);
}
fn stamp_end(r: &Arc<Runtime>, agent: &str, seq: u64) {
    let stamp = ok(r, "agent.get", json!({"agent": agent}))["submission"].clone();
    assert!(!stamp.is_null());
    let applied = common::report_ok(
        r,
        json!({"agent": agent, "state": "idle", "submission": stamp, "seq": seq}),
    );
    assert_eq!(applied["applied"], true, "{applied}");
}
fn expire_report(r: &Arc<Runtime>, agent: &str) {
    until("the report to expire", || {
        ok(r, "agent.get", json!({"agent": agent}))["report"]["stale"] == true
    });
}

#[test]
fn a_stamped_completion_outlives_its_report_for_children_and_fan_slots() {
    // The report TTL is read once per process from the environment, so the checks run in a child
    // copy of this binary that has it set; this process's environment is never changed.
    if std::env::var("SEYAL_AGENT_REPORT_TTL_SECS").as_deref() != Ok("1") {
        let o = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_stamped_completion_outlives_its_report_for_children_and_fan_slots",
                "--test-threads=1",
            ])
            .env("SEYAL_AGENT_REPORT_TTL_SECS", "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(
            o.status.success() && out.contains("1 passed"),
            "{out}{}",
            String::from_utf8_lossy(&o.stderr)
        );
        return;
    }
    staggered_children();
    work_shown_again_unsettles_a_child();
    later_work_withdraws_an_expired_settlement_until_a_new_stamp();
    a_stamped_end_after_a_reported_turn_outlives_its_report();
    delayed_fan_refill();
}

fn staggered_children() {
    let r = Runtime::new();
    start(&r, "parent", None, "sleep 60");
    for child in ["early", "late"] {
        start(&r, child, Some("parent"), "sleep 60");
        ok(&r, "agent.prompt", json!({"agent": child, "text": "go"}));
    }
    let after = r.last_seq();
    let children = || ok(&r, "agent.children", json!({"agent": "parent"}));
    let settled_events = || {
        ok(&r, "events.poll", json!({"after": after}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "agent.children_settled")
            .count()
    };
    complete(&r, "early");
    assert_eq!(children()["all_children_settled"], false);
    expire_report(&r, "early");
    complete(&r, "late");
    let view = children();
    assert_eq!(view["all_children_settled"], true, "{view}");
    assert_eq!(settled_events(), 1);
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "early", "text": "more"}),
    );
    assert_eq!(
        children()["all_children_settled"],
        false,
        "new work unsettles the group"
    );
}

fn work_shown_again_unsettles_a_child() {
    let r = Runtime::new();
    start(&r, "parent", None, "sleep 60");
    start(
        &r,
        "busy",
        Some("parent"),
        "stty -echo; printf '> '; IFS= read -r request; printf '\\033[2J\\033[Hesc to interrupt'; sleep 50",
    );
    let get = || ok(&r, "agent.get", json!({"agent": "busy"}));
    until("the busy child's initial prompt", || {
        get()["state"] == "idle"
    });
    ok(&r, "agent.prompt", json!({"agent": "busy", "text": "go"}));
    until("the child to show current work", || {
        get()["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("esc to interrupt"))
            && get()["state"] == "working"
    });
    let settled =
        || ok(&r, "agent.children", json!({"agent": "parent"}))["all_children_settled"].clone();
    complete(&r, "busy");
    assert_eq!(
        settled(),
        true,
        "a fresh stamped report outranks the screen"
    );
    expire_report(&r, "busy");
    assert_eq!(
        settled(),
        false,
        "after the ttl the live screen shows work again"
    );
}

fn delayed_fan_refill() {
    let r = Runtime::new();
    let d = repo("fan-ttl");
    let fan = ok(
        &r,
        "fan.start",
        json!({"id": "ttl", "repo": d, "prompt": "go", "max_parallel": 1,
            "attempts": [{"kind": "fake", "argv": ["sh", "-c", "sleep 60"]},
                         {"kind": "fake", "argv": ["sh", "-c", "sleep 60"]}]}),
    );
    assert_eq!(fan["attempts"][1]["status"], "pending");
    let agent = fan["attempts"][0]["agent"].as_str().unwrap().to_owned();
    complete(&r, &agent);
    expire_report(&r, &agent);
    let status = ok(&r, "fan.status", json!({"id": "ttl"}));
    assert_eq!(status["attempts"][1]["status"], "started", "{status}");
}

fn later_work_withdraws_an_expired_settlement_until_a_new_stamp() {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 300}),
    );
    start(&r, "parent", None, "sleep 60");
    start(
        &r,
        "child",
        Some("parent"),
        "stty -echo; printf '> '; cat >/dev/null",
    );
    let get = || ok(&r, "agent.get", json!({"agent": "child"}));
    until("the child's prompt to settle", || get()["state"] == "idle");
    ok(&r, "agent.prompt", json!({"agent": "child", "text": "go"}));
    let sid = get()["session"].as_str().unwrap().to_owned();
    let session = r.session(&sid).unwrap();
    let settled =
        || ok(&r, "agent.children", json!({"agent": "parent"}))["all_children_settled"].clone();
    complete(&r, "child");
    assert_eq!(settled(), true);
    expire_report(&r, "child");
    assert_eq!(
        settled(),
        true,
        "an expired stamp still settles a quiet child"
    );
    session.inject_output(b"\x1b[2J\x1b[Hesc to interrupt".to_vec());
    until("the work to be sampled", || {
        get()["text"]
            .as_str()
            .is_some_and(|t| t.contains("esc to interrupt"))
    });
    assert_eq!(settled(), false, "work after the ttl unsettles the child");
    session.inject_output(b"\x1b[2J\x1b[Hplain output".to_vec());
    until("the unknown screen", || {
        get()["text"]
            .as_str()
            .is_some_and(|t| t.contains("plain output"))
    });
    assert_eq!(
        settled(),
        false,
        "an unknown screen does not restore the old stamp"
    );
    session.inject_output(b"\x1b[2J\x1b[H> ".to_vec());
    until("the prompt to settle again", || get()["state"] == "idle");
    assert_eq!(
        settled(),
        false,
        "an idle prompt does not restore the old stamp"
    );
    stamp_end(&r, "child", 2);
    assert_eq!(settled(), true, "a newer stamped end settles it again");
}

/// A done or failed end stamped for a turn the agent reported itself stays settled after the
/// report expires: the turn still waits for its idle report before new input, but that wait is
/// not new work. Work shown afterwards still withdraws it.
fn a_stamped_end_after_a_reported_turn_outlives_its_report() {
    for end in ["done", "failed"] {
        let r = Runtime::new();
        ok(
            &r,
            "settings.set",
            json!({"key": "agent.settle_ms", "value": 300}),
        );
        start(&r, "parent", None, "sleep 60");
        start(
            &r,
            "child",
            Some("parent"),
            "stty -echo; printf '> '; cat >/dev/null",
        );
        let get = || ok(&r, "agent.get", json!({"agent": "child"}));
        until("the child's prompt to settle", || get()["state"] == "idle");
        ok(&r, "agent.prompt", json!({"agent": "child", "text": "go"}));
        let session = r.session(get()["session"].as_str().unwrap()).unwrap();
        let settled =
            || ok(&r, "agent.children", json!({"agent": "parent"}))["all_children_settled"].clone();
        complete(&r, "child");
        // The agent reports new work on its own: a new generation with its own stamp.
        let managed = get()["submission"].clone();
        common::report_ok(&r, json!({"agent": "child", "state": "working"}));
        let reported = get()["submission"].clone();
        assert!(!reported.is_null() && reported != managed, "{reported}");
        let applied = common::report_ok(
            &r,
            json!({"agent": "child", "state": end, "submission": reported, "seq": 1}),
        );
        assert_eq!(applied["applied"], true, "{end}: {applied}");
        assert_eq!(settled(), true, "{end}: the stamped end settles the child");
        // A failed report stays fresh for `agent.wait_max_secs` (at least a minute), so only a
        // done report can be aged out here; a fresh failed one must not be withdrawn either.
        if end == "done" {
            expire_report(&r, "child");
        }
        let view = get();
        assert_eq!(view["submission_settled"], true, "{end}: {view}");
        assert_eq!(
            settled(),
            true,
            "{end}: an expired stamp still settles a quiet child"
        );
        // Readiness still waits for the idle report of the reported turn (unchanged).
        if end == "done" {
            assert_eq!(view["lifecycle_state"], "working", "{end}: {view}");
        }
        // A quiet redraw of the prompt is not work.
        session.inject_output(b"\x1b[2J\x1b[H> ".to_vec());
        until("the redraw to be sampled", || {
            get()["text"].as_str().is_some_and(|t| t.trim() == ">")
        });
        assert_eq!(
            settled(),
            true,
            "{end}: a redrawn prompt does not withdraw it"
        );
        // Work shown after the report expired still withdraws it (a fresh failed report outranks
        // the screen, as a fresh stamped end always does).
        if end == "done" {
            session.inject_output(b"\x1b[2J\x1b[Hesc to interrupt".to_vec());
            until("the work to be sampled", || {
                get()["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("esc to interrupt"))
            });
            assert_eq!(
                settled(),
                false,
                "{end}: work after the ttl unsettles the child"
            );
        }
    }
}
