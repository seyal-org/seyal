//! Quick Connect's Return acts on what the person has seen (`app::rules`).

use serde_json::json;

use super::*;

fn two() -> (serde_json::Value, serde_json::Value) {
    (
        host("h1", "alpha", json!({"last_opened_ms": 50})),
        host("h2", "beta", json!({"last_opened_ms": 30})),
    )
}

fn listing(app: &mut App, hosts: Vec<serde_json::Value>, kind: &str) {
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies
        .insert("host.list".into(), Ok(serde_json::Value::Array(hosts)));
    app.cx_event(&json!({"kind": kind, "data": {"host_id": "h2"}}));
}

#[test]
fn an_event_leaves_the_lit_row_the_one_it_was() {
    let (a, b) = two();
    let mut app = opened_with(hosts(&[a.clone(), b]));
    let newer = host("h2", "beta", json!({"last_opened_ms": 90}));
    listing(&mut app, vec![a, newer], "host.updated");
    assert_eq!(chosen(&app), Target::Host("h1".into()));
}

#[test]
fn a_pane_opened_elsewhere_leaves_the_lit_row_and_its_new_action_waits() {
    let (a, b) = two();
    let mut app = opened_with(hosts(&[a, b]));
    assert_eq!(chosen(&app), Target::Host("h1".into()));
    let rows = panels::pane_rows(
        &json!({"rows": [{"pane": "p7", "session": "p7", "title": "t",
        "tab": "t1", "workspace": app.workspace, "host": "x@y",
        "saved_host": {"id": "h1", "label": "alpha"}}]}),
    );
    app.pane_rows_replaced(rows);
    assert_eq!(chosen(&app), Target::Host("h1".into()));
    // Return would now go to the pane: not before it has been seen.
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
    app.cx.quick.moved.age();
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app), [("pane.focus".into(), json!({"pane": "p7"}))]);
}

#[test]
fn a_row_that_left_is_not_replaced_under_return() {
    let (a, b) = two();
    let mut app = opened_with(hosts(&[a, b.clone()]));
    listing(&mut app, vec![b], "host.removed");
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
    // Moving makes what is lit the person's own.
    named(&mut app, NamedKey::ArrowDown);
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app).len(), 1);
}

#[test]
fn return_on_a_button_that_is_gone_does_nothing() {
    let signing = host(
        "h1",
        "db",
        json!({"state": "connecting", "last_opened_ms": 5}),
    );
    let mut app = opened_with(hosts(&[signing]));
    app.conn.connecting.insert("h1".into());
    named(&mut app, NamedKey::Tab);
    assert_eq!(app.cx.quick.focus, Some(rows::Button::Cancel));
    app.conn.connecting.remove("h1");
    let ended = host(
        "h1",
        "db",
        json!({"state": "disconnected", "last_opened_ms": 5,
            "last_end": {"pane": "p9", "at_ms": now_ms() - 1000, "reason": "refused",
                "code": 255}}),
    );
    listing(&mut app, vec![ended], "host.changed");
    app.cx.quick.moved.age();
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
}

#[test]
fn a_context_is_opened_once_until_answered() {
    let mut app = opened_with(Stub::default());
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "staging-eu", "namespace": null,
            "last_ms": 4}]}),
    );
    named(&mut app, NamedKey::ArrowDown);
    app.cx.quick.picked = Some(Target::Kube {
        context: "staging-eu".into(),
        namespace: None,
    });
    for _ in 0..3 {
        enter(&mut app, ModifiersState::empty());
    }
    let opened = launched(&app);
    let opened = opened.iter().filter(|(n, _)| n == "kube.open_pane");
    assert_eq!(opened.count(), 1);
}
