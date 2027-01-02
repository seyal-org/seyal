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

fn config_with_one_alias() -> serde_json::Value {
    json!({"candidates": [{"alias": "bastion", "status": "new",
        "written": {"hostname": "bastion.example"}}]})
}

fn focused_labels(app: &App) -> Vec<String> {
    app.cx_accessible()
        .rows
        .into_iter()
        .filter(|row| row.2)
        .map(|row| row.1)
        .collect()
}

#[test]
fn new_host_keeps_keyboard_focus_when_ssh_config_adds_save_these_hosts() {
    for activation in [NamedKey::Space, NamedKey::Enter] {
        let mut app = opened_with(Stub::default());
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
        named(&mut app, NamedKey::Tab);
        assert_eq!(focused_labels(&app), ["New Host\u{2026}"]);

        config_moved(&mut app);
        answer(&mut app, IMPORT_DRY_RUN, config_with_one_alias());
        app.cx.quick.moved.age();

        // The empty card's button is now the list's row of the same meaning.
        assert_eq!(focused_labels(&app), ["New Connection\u{2026}"]);
        named(&mut app, activation);
        assert_eq!(
            acts(&app),
            [(
                "connections.show".into(),
                json!({"view": "manage", "new_host": true})
            )]
        );
    }
}

#[test]
fn removing_a_focused_quick_connect_control_cannot_activate_its_replacement() {
    let mut app = opened_with(Stub::default());
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Tab);
    assert_eq!(focused_labels(&app), ["Choose an SSH Config File\u{2026}"]);

    config_moved(&mut app);
    answer(&mut app, IMPORT_DRY_RUN, config_with_one_alias());
    app.cx.quick.moved.age();

    assert!(focused_labels(&app).is_empty());
    named(&mut app, NamedKey::Space);
    assert!(acts(&app).is_empty());
    named(&mut app, NamedKey::Tab);
    assert!(!focused_labels(&app).is_empty());
}

#[test]
fn tab_reveals_save_these_hosts_and_wheeling_it_out_disables_activation() {
    use winit::event::MouseScrollDelta;

    let mut app = opened_with(Stub::default());
    app.viewport_size = (900, 360);
    let aliases: Vec<_> = (0..20)
        .map(|n| json!({"alias": format!("sample-{n}"), "status": "new"}))
        .collect();
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": aliases}));
    let shows_save = |app: &App| {
        draw::layout(app, &items(app))
            .hits
            .iter()
            .any(|(_, hit)| *hit == Hit::SaveThese)
    };
    assert!(!shows_save(&app), "the note starts below the visible list");
    named(&mut app, NamedKey::Tab);
    assert!(shows_save(&app), "the focused control must be visible");
    assert_eq!(focused_labels(&app), ["Save These Hosts\u{2026}"]);

    app.cx_wheel(MouseScrollDelta::LineDelta(0.0, 1000.0));
    assert!(!shows_save(&app));
    assert!(focused_labels(&app).is_empty());
    named(&mut app, NamedKey::Space);
    assert!(acts(&app).is_empty(), "Space cannot press a hidden control");
}

#[test]
fn late_context_reply_cannot_release_return_on_a_reopened_card() {
    let destination = "ops@hello.example";
    let mut app = opened_with(Stub::default().with("host.read_address", address(destination)));
    app.cx_reset_for_test();
    show_quick(&mut app);
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
    type_in(&mut app, destination);
    named(&mut app, NamedKey::Enter);
    let deadline = app.cx.quick.context_deadline().expect("Return waits");
    let [first, current] = app
        .cx
        .quick
        .stub
        .as_ref()
        .expect("stub")
        .context_requests
        .as_slice()
    else {
        panic!("expected two context reads");
    };
    let (first, current) = (first.clone(), current.clone());
    let mut stale = json!({"contexts": [
        {"name": destination, "namespace": "old"}
    ]});
    crate::app::cx::requests::attach(&mut stale, &first);
    app.cx_answered("kube.contexts", &stale);

    assert_eq!(app.cx.quick.context_deadline(), Some(deadline));
    assert!(acts(&app).is_empty());
    assert!(
        !launched(&app)
            .iter()
            .any(|(name, _)| name == "kube.open_pane")
    );

    let mut fresh = json!({"contexts": [], "recent": []});
    crate::app::cx::requests::attach(&mut fresh, &current);
    app.cx_answered("kube.contexts", &fresh);
    assert!(app.cx.quick.context_deadline().is_none());
    let calls = acts(&app);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "remote.open_typed");
    assert_eq!(calls[0].1["text"], destination);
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
