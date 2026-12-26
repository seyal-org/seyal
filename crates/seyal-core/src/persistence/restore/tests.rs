use super::*;

const SESSION: &str = "s1";
const OLD: &[u8] = br#"{"schema":1,"lines":["predecessor"]}"#;
const NEW: &[u8] = br#"{"schema":1,"lines":["successor"]}"#;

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
