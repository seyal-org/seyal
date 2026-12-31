use super::{Arc, Runtime, json, one_tab, tmp};

#[test]
fn core_stop_flags_are_checked_in_process() {
    let dir = tmp("stop");
    let state = dir.join("layout.json");
    let rt = Runtime::with_state(Some(state.clone()));
    let stopped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = stopped.clone();
    rt.set_shutdown_hook(move || {
        s.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    let e = rt.call("core.stop", json!({"discard": true})).unwrap_err();
    assert_eq!(e.code, "confirm_required");
    let e = rt
        .call(
            "core.stop",
            json!({"discard": true, "confirm": "discard", "restart": true}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 0);
    let r = rt.call("core.stop", json!({"restart": true})).unwrap();
    assert_eq!(
        (r["stopping"].as_bool(), r["restart"].as_bool()),
        (Some(true), Some(true))
    );
    assert!(rt.restart_requested());
    let r = rt.call("core.stop", json!({"restore": false})).unwrap();
    assert_eq!(r["restore_next_start"], false);
    assert_eq!(
        rt.call("settings.get", json!({"key":"core.restore"}))
            .unwrap()["value"],
        "on"
    );
    assert!(state.exists());
    let start = || Runtime::with_state(Some(state.clone())).cold_restore();
    assert!(start()["skipped"].is_string(), "the next start only");
    assert_eq!(start()["restored"].as_array().unwrap().len(), 1);
    // This marker cannot be unlinked as a file. The next start still skips recovery.
    std::fs::create_dir(dir.join("skip-restore-once")).unwrap();
    let refused = start();
    assert!(refused["cleanup_error"].is_string(), "{refused}");
    assert_eq!(refused["restored"], json!([]));
    // A successful discard does not need to replace that marker to skip recovery.
    rt.call(
        "core.stop",
        json!({"discard": true, "confirm": "discard", "restore": false}),
    )
    .unwrap();
    assert!(!state.exists());
    assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 3);
    // no later save brings the discarded file back
    rt.call("workspace.create", json!({"name":"again"}))
        .unwrap();
    assert!(!state.exists());
}
