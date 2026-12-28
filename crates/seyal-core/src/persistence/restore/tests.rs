use super::*;

const SESSION: &str = "s1";
const OLD: &[u8] = br#"{"schema":1,"lines":["predecessor"]}"#;
const NEW: &[u8] = br#"{"schema":1,"lines":["successor"]}"#;

#[test]
fn a_full_clearance_table_preserves_the_snapshot_when_a_new_range_is_refused() {
    let state = crate::test_support::unique_dir("history-clear-limit").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    for _ in 0..8195 {
        rt.reserve_session_id().expect("fixture session id");
    }
    let clear = |n| {
        rt.call(
            "history.clear",
            json!({"session": format!("s{n}"), "confirm": "clear"}),
        )
    };
    for n in (2..=8192).step_by(2) {
        assert_eq!(clear(n).unwrap()["deleted"], 0);
    }
    let separate = hist_file(&rt, "s8193").unwrap();
    std::fs::create_dir_all(separate.parent().unwrap()).unwrap();
    std::fs::write(&separate, NEW).unwrap();

    let isolated = hist_file(&rt, "s8195").unwrap();
    std::fs::write(&isolated, NEW).unwrap();
    let epoch = rt.history.gate.locked().epoch;
    assert_eq!(clear(8195).unwrap_err().code, "too_large");
    assert_eq!(rt.history.gate.locked().epoch, epoch);
    assert_eq!(std::fs::read(&isolated).unwrap(), NEW);
    assert!(!rt.history.gate.locked().source_gone(8195, 0));

    let already = hist_file(&rt, "s2").unwrap();
    std::fs::write(&already, NEW).unwrap();
    assert_eq!(clear(2).unwrap()["deleted"], 1);
    assert_eq!(clear(8193).unwrap()["deleted"], 1);
    assert_eq!(clear(3).unwrap()["deleted"], 0);
    assert_eq!(clear(8195).unwrap()["deleted"], 1);
    let history = rt.history.gate.locked();
    assert!(!history.source_gone(1, 0));
    assert!(history.source_gone(2, 0));
    assert!(history.source_gone(8193, 0));
    assert!(!history.source_gone(8194, 0));
}

#[test]
fn a_noncanonical_history_filename_cannot_clear_the_canonical_session() {
    let state = crate::test_support::unique_dir("history-clear-canonical").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let id = rt.reserve_session_id().expect("fixture session id");
    let alternate = format!("s0{}", id.strip_prefix('s').unwrap());
    rt.call(
        "history.clear",
        json!({"session": alternate, "confirm": "clear"}),
    )
    .unwrap();
    assert!(!rt.history.gate.locked().is_gone(&id, 0));
}

#[test]
fn history_clear_reports_disk_failures_and_can_be_retried() {
    let state = crate::test_support::unique_dir("history-clear-io").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let file = hist_file(&rt, SESSION).unwrap();
    let dir = file.parent().unwrap();
    let named = json!({"session": SESSION, "confirm": "clear"});
    let all = json!({"all": true, "confirm": "clear"});

    std::fs::create_dir_all(&file).unwrap();
    for request in [&named, &all] {
        let before = rt.call("history.clear", request.clone());
        assert_eq!(before.unwrap_err().code, "io");
    }
    std::fs::remove_dir(&file).unwrap();
    std::fs::remove_dir(dir).unwrap();
    std::fs::write(dir, []).unwrap();
    assert_eq!(
        rt.call("history.clear", all.clone()).unwrap_err().code,
        "io"
    );
    std::fs::remove_file(dir).unwrap();

    assert_eq!(rt.call("history.clear", all.clone()).unwrap()["deleted"], 0);
    std::fs::create_dir(dir).unwrap();
    for request in [named, all] {
        std::fs::write(&file, NEW).unwrap();
        assert_eq!(
            rt.call("history.clear", request.clone()).unwrap()["deleted"],
            1
        );
        assert_eq!(rt.call("history.clear", request).unwrap()["deleted"], 0);
        assert_eq!(
            rt.call("history.get", json!({"session": SESSION}))
                .unwrap_err()
                .code,
            "not_found"
        );
    }
}

// Exercise the checkpoint's final commit separately from scrollback capture so the test
// can finish the handoff between the snapshot and its write without scheduling a timer.
#[test]
fn saved_history_handoff_protects_the_successor_after_a_lost_reclaim() {
    let dir = crate::test_support::unique_dir("history-handoff");
    let state = dir.join("layout.json");
    let predecessor = Runtime::try_with_state(Some(state.clone())).unwrap();
    assert_eq!(predecessor.state_lock_status(), "held");
    predecessor
        .call("history.policy", json!({"enabled": true}))
        .unwrap();
    let file = hist_file(&predecessor, SESSION).unwrap();
    let stale_epoch = predecessor.history.write().unwrap().epoch;

    predecessor.release_state_lock();
    let successor = Runtime::try_with_state(Some(state)).unwrap();
    assert_eq!(successor.state_lock_status(), "held");
    let epoch = successor.history.write().unwrap().epoch;
    commit_history(&successor, SESSION, false, epoch, &file, NEW).unwrap();

    assert_eq!(
        commit_history(&predecessor, SESSION, false, stale_epoch, &file, OLD)
            .unwrap_err()
            .code,
        "unavailable"
    );
    predecessor.retake_state_lock();
    assert!(!predecessor.owns_state_dir());

    for explicit in [false, true] {
        assert_eq!(
            save_one(&predecessor, SESSION, explicit).unwrap_err().code,
            "unavailable"
        );
    }
    assert_eq!(
        predecessor
            .call("history.clear", json!({"all": true, "confirm": "clear"}))
            .unwrap_err()
            .code,
        "unavailable"
    );
    let deleted = predecessor
        .call(
            "privacy.delete",
            json!({"what": ["history"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(deleted["complete"], false);
    assert_eq!(deleted["deleted"], json!([]));
    assert_eq!(deleted["failed"][0]["what"], "history");
    assert!(!history_deleted_through(&predecessor).unwrap().exists());
    assert_eq!(std::fs::read(&file).unwrap(), NEW);
}

#[test]
fn saved_history_handoff_allows_fresh_checkpoints_after_reclaim() {
    let state = crate::test_support::unique_dir("history-reclaim").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    assert_eq!(rt.state_lock_status(), "held");
    let file = hist_file(&rt, SESSION).unwrap();
    let stale_epoch = rt.history.write().unwrap().epoch;

    rt.release_state_lock();
    rt.retake_state_lock();
    assert_eq!(rt.state_lock_status(), "held");
    let epoch = rt.history.write().unwrap().epoch;
    commit_history(&rt, SESSION, false, epoch, &file, NEW).unwrap();

    assert_eq!(
        commit_history(&rt, SESSION, false, stale_epoch, &file, OLD)
            .unwrap_err()
            .code,
        "conflict"
    );
    assert_eq!(std::fs::read(&file).unwrap(), NEW);
}
