//! ARCH-F19-17: the event log is a bounded ring and a call finds its action by index.

use std::time::Duration;

use serde_json::json;

use super::{ACTIONS, EVENT_HISTORY, Runtime, spec_of};

#[test]
fn the_event_log_keeps_the_newest_events_in_order_and_reports_the_oldest() {
    let rt = Runtime::new();
    let total = EVENT_HISTORY as u64 + 25;
    for i in 0..total {
        rt.emit("bench.tick", json!({"i": i}));
    }
    let (events, oldest, newest) = rt.event_window(0, Duration::ZERO);
    assert_eq!(events.len(), EVENT_HISTORY);
    assert_eq!(newest, total);
    assert_eq!(oldest, total - EVENT_HISTORY as u64 + 1);
    assert!(
        events.windows(2).all(|w| w[1].seq == w[0].seq + 1),
        "consecutive and in order"
    );
    assert_eq!(events[0].seq, oldest);
    assert_eq!(events.last().map(|e| e.seq), Some(total));
    // A cursor inside the retained window returns exactly what follows it.
    let after = total - 3;
    assert_eq!(rt.events_after(after, Duration::ZERO).len(), 3);
}

#[test]
fn the_action_index_agrees_with_a_scan_of_the_registry() {
    for (i, a) in ACTIONS.iter().enumerate() {
        let hit = spec_of(a.name).expect(a.name);
        let first = ACTIONS.iter().position(|s| s.name == a.name).unwrap();
        assert!(std::ptr::eq(hit, &ACTIONS[first]), "{} (entry {i})", a.name);
    }
    assert!(spec_of("no.such.action").is_none());
    assert!(spec_of("").is_none());
}

/// Validation borrows the parsed parameter table: a missing, unknown and mistyped parameter are
/// still refused with the same words.
#[test]
fn validation_through_the_shared_table_still_refuses_bad_calls() {
    let e = crate::schema::validate_call("session.send_key", &json!({})).unwrap_err();
    assert!(e.contains("needs"), "{e}");
    let e = crate::schema::validate_call(
        "session.send_key",
        &json!({"session": "s1", "key": "a", "bogus": 1}),
    )
    .unwrap_err();
    assert!(e.contains("no parameter"), "{e}");
    let e = crate::schema::validate_call("session.send_key", &json!({"session": 5, "key": "a"}))
        .unwrap_err();
    assert!(e.contains("must be"), "{e}");
    assert!(
        crate::schema::validate_call("session.send_key", &json!({"session": "s1", "key": "a"}))
            .is_ok()
    );
    // The last parameter is the required one (`{session, name}`): dropping it from the table
    // would let this call through.
    let e = crate::schema::validate_call("session.rename", &json!({"session": "s1"})).unwrap_err();
    assert!(e.contains("needs name"), "{e}");
    assert!(
        crate::schema::validate_call("session.rename", &json!({"session": "s1", "name": 7}))
            .is_err()
    );
    // An action that takes nothing says so.
    let e = crate::schema::validate_call("core.info", &json!({"x": 1})).unwrap_err();
    assert!(e.contains("it takes none"), "{e}");
    // Not a built-in: not checked here.
    assert!(crate::schema::validate_call("plugin.thing", &json!({"x": 1})).is_ok());
}

/// The result-type record follows the result: a type that changes is recorded again (the read
/// fast path must not skip a changed type), and a first sighting is recorded.
#[test]
fn the_observed_result_type_follows_the_result() {
    let rt = Runtime::new();
    let seen = |m: &str| rt.more.observed.read().unwrap().get(m).copied();
    assert_eq!(seen("bench.thing"), None);
    rt.more.note_result("bench.thing", &json!({"a": 1}));
    assert_eq!(seen("bench.thing"), Some("object"));
    rt.more.note_result("bench.thing", &json!({"a": 2}));
    assert_eq!(seen("bench.thing"), Some("object"));
    rt.more.note_result("bench.thing", &serde_json::Value::Null);
    assert_eq!(seen("bench.thing"), Some("null"));
    rt.more.note_result("bench.thing", &json!([1]));
    assert_eq!(seen("bench.thing"), Some("array"));
}

#[test]
fn person_edit_history_restores_workspace_name() {
    let rt = Runtime::new();
    crate::access::with_caller(Some(crate::access::Caller::full()), || {
        let ws = rt
            .call("workspace.create", json!({"name": "First"}))
            .unwrap();
        let id = &ws["workspace"];
        rt.call(
            "workspace.rename",
            json!({"workspace": id, "name": "Second"}),
        )
        .unwrap();
        assert_eq!(
            rt.call("edit.history", json!({})).unwrap()["undo"]["label"],
            "Undo Rename Workspace"
        );
        rt.call("edit.undo", json!({})).unwrap();
        assert_eq!(
            rt.call("workspace.get", json!({"workspace": id})).unwrap()["workspace"]["name"],
            "First"
        );
    });
}
