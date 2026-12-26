//! Restored panes whose shell could not be started (#147).

use super::*;
use serde_json::json;
use std::time::Duration;

#[test]
fn simultaneous_guarded_restores_keep_the_first_shell() {
    let path = crate::test_support::unique_dir("guarded-restore").join("layout.json");
    let (pane, old_session) = {
        let rt = Runtime::with_state(Some(path.clone()));
        rt.call("pane.new", json!({})).unwrap();
        let layout = rt.call("layout.get", json!({})).unwrap();
        let pane = &layout["model"]["panes"][0];
        let _ = rt.shutdown(Duration::from_secs(5));
        (pane["id"].clone(), pane["session"].clone())
    };
    let rt = Runtime::with_state(Some(path));
    let request = json!({
        "pane":pane, "expected_missing_session":old_session,
        "argv":["/bin/sh","-c","exec sleep 300"]
    });
    let barrier = std::sync::Barrier::new(2);
    let restore = || {
        barrier.wait();
        rt.call("pane.restore", request.clone()).unwrap()
    };
    let (a, b) = std::thread::scope(|s| {
        let first = s.spawn(restore);
        let second = restore();
        (first.join().unwrap(), second)
    });
    assert_eq!(a["session"], b["session"]);
    assert_ne!(a["skipped"], b["skipped"]);
    assert!(a["skipped"] == true || b["skipped"] == true);
    let current = a["session"].as_str().unwrap();
    let skip = rt
        .call(
            "pane.restore",
            json!({"pane":pane,"expected_missing_session":current}),
        )
        .unwrap();
    assert_eq!(skip["skipped"], true);
    assert!(rt.session(current).is_some());
    let sessions = rt.call("session.list", json!({})).unwrap();
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["continuity"], "restarted_shell");
    let _ = rt.shutdown(Duration::from_secs(5));
}

/// No shell can be started at the restore (here: no session slot is free). The panes come back
/// with no process, are reported and never counted as live, until each has a shell or is closed.
#[test]
fn restored_panes_without_a_shell_are_reported_until_they_have_one_or_are_closed() {
    let path = crate::test_support::unique_dir("restore-no-shell").join("layout.json");
    {
        let rt = Runtime::with_state(Some(path.clone()));
        for _ in 0..2 {
            rt.call(
                "pane.new",
                json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
            )
            .unwrap();
        }
        let _ = rt.shutdown(Duration::from_secs(5));
    }
    let rt = Runtime::with_state(Some(path));
    let filler = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let filler = rt.session(&filler).unwrap();
    let padding = MAX_SESSIONS - rt.occupied_session_count();
    rt.closing_sessions
        .locked()
        .insert("cap-padding".into(), vec![filler; padding]);
    let check = |want: u64, live: u64, status: &str| {
        let sum = rt.call("restore.summary", json!({})).unwrap();
        assert_eq!(sum["failed_panes"], want, "{sum}");
        assert_eq!(sum["live"], live, "{sum}");
        assert_eq!(sum["layout"]["outcome"], "ok", "{sum}");
        let health = rt.call("core.health", json!({})).unwrap();
        assert_eq!(health["restore_failed_panes"], want, "{health}");
        assert_eq!(health["status"], status, "{health}");
    };
    let layout = rt.call("layout.get", json!({})).unwrap();
    let pane = |i: usize| layout["model"]["panes"][i]["id"].clone();
    // Nothing has tried yet, as with `core.restore` off: no failure, and still not live.
    check(0, 0, "ok");
    // The window's own start-up path fails, then the service's restore does.
    rt.call("pane.restore", json!({"pane": pane(0)}))
        .unwrap_err();
    check(1, 0, "degraded");
    let out = rt.cold_restore();
    rt.closing_sessions.locked().remove("cap-padding");
    assert_eq!(out["failed"].as_array().unwrap().len(), 2, "{out}");
    check(2, 0, "degraded");
    rt.call(
        "pane.restore",
        json!({"pane": pane(0), "argv":["/bin/sh","-c","exec sleep 300"]}),
    )
    .unwrap();
    check(1, 0, "degraded");
    rt.call("pane.terminate", json!({"pane": pane(1), "confirm": true}))
        .unwrap();
    check(0, 0, "ok");
    let _ = rt.shutdown(Duration::from_secs(5));
}
