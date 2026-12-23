use super::*;
use serde_json::json;
use winit::keyboard::{Key as WinitKey, NamedKey};

fn rules() -> Value {
    json!([
        {"rule_id":"r1","kind":"local","listen_port":8080,"target_host":"127.0.0.1","target_port":3000,
         "label":"web","auto_start":true,"listen":"127.0.0.1:8080","state":"open","forward_id":"f1"},
        {"rule_id":"r2","kind":"dynamic","listen_port":1080,"listen":"127.0.0.1:1080","state":"failed",
         "last_error":"local port 1080 is already in use by node (pid 12)"},
        {"rule_id":"r3","kind":"reverse","listen_port":9000,"target_host":"127.0.0.1","target_port":22,
         "listen":"127.0.0.1:9000","state":"closed"}
    ])
}

fn open() -> Value {
    json!([
        {"forward_id":"f1","kind":"local","listen":"127.0.0.1:8080","target":"127.0.0.1:3000","rule_id":"r1","state":"open","opened_by":"person"},
        {"forward_id":"f2","kind":"dynamic","listen":"127.0.0.1:1090","target":"socks","state":"open","opened_by":"t-agent"}
    ])
}

#[test]
fn rows_show_each_rule_with_its_state_and_forwards_opened_without_a_rule() {
    let rows = parse_rows(&rules(), &open());
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0].title, "web");
    assert_eq!(rows[0].state, State::Open);
    assert!(
        rows[0]
            .detail
            .contains("127.0.0.1:8080 \u{2192} 127.0.0.1:3000")
    );
    assert!(rows[0].detail.contains("opens on connect"));
    assert_eq!(rows[1].title, "SOCKS 1080");
    assert_eq!(rows[1].state, State::Failed);
    assert!(
        rows[1].detail.contains("in use by node"),
        "{}",
        rows[1].detail
    );
    assert_eq!(rows[2].title, "Remote port 9000");
    assert!(rows[2].detail.contains("on the host"));
    // The rule's own forward is not listed twice; the ad hoc one is, and says a grant opened it.
    assert_eq!(rows[3].forward_id.as_deref(), Some("f2"));
    assert!(rows[3].rule_id.is_none());
    assert!(rows[3].detail.contains("opened by a grant"));
    assert_eq!(rows[3].listen_port, Some(1090));
}

#[test]
fn each_state_offers_its_actions() {
    let rows = parse_rows(&rules(), &open());
    assert_eq!(rows[0].actions(true), [Act::Close, Act::Browser]);
    assert_eq!(rows[1].actions(true), [Act::Open, Act::Edit, Act::Remove]);
    assert_eq!(
        rows[2].actions(false),
        [Act::Edit, Act::Remove],
        "nothing opens before the host is connected"
    );
    assert_eq!(rows[3].actions(true), [Act::Close], "SOCKS has no browser");
}

#[test]
fn the_forms_send_the_typed_rule_actions_with_the_host() {
    let add = add_form("h7");
    assert_eq!(add.action, "forward.rule_add");
    let values = add.values();
    assert_eq!(values["host_id"], "h7");
    assert_eq!(values["kind"], "local");
    assert_eq!(values["auto_start"], false);
    let rows = parse_rows(&rules(), &json!([]));
    let edit = edit_form("h7", &rows[0]).unwrap();
    assert_eq!(edit.action, "forward.rule_edit");
    let values = edit.values();
    assert_eq!(values["rule_id"], "r1");
    assert_eq!(values["listen_port"], 8080);
    assert_eq!(values["target_port"], 3000);
    assert_eq!(values["auto_start"], true);
    let socks = edit_form("h7", &rows[1]).unwrap();
    assert!(
        !socks.fields.iter().any(|f| f.key.starts_with("target")),
        "a SOCKS rule has no target"
    );
}

fn app_with_rules() -> (App, String) {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    let h = app.call(
        "host.add",
        json!({"label":"lab","host":"lab.example","user":"me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    for p in [
        json!({"host_id": h, "kind": "dynamic", "listen_port": 41080, "label": "proxy"}),
        json!({"host_id": h, "kind": "local", "listen_port": 48080, "target_port": 3000}),
    ] {
        let r = app.call("forward.rule_add", p);
        assert!(r.get("error").is_none(), "{r}");
    }
    app.refresh_hosts();
    (app, h)
}

#[test]
fn a_host_with_rules_offers_forwards_and_the_view_is_keyboard_operable() {
    let (mut app, h) = app_with_rules();
    let item = super::super::connections::items(&app)
        .into_iter()
        .find(|i| i.id.as_deref() == Some(h.as_str()))
        .unwrap();
    assert!(
        item.actions()
            .contains(&super::super::connections::Action::Forwards)
    );
    app.toggle_connections();
    app.run_connection_target(super::super::connections::Target::Run {
        id: Some(h.clone()),
        action: super::super::connections::Action::Forwards,
    });
    let view = app
        .conn
        .forwards
        .clone()
        .expect("the Forwards view is shown");
    assert_eq!(view.rows.len(), 2);
    assert!(!view.connected);
    // Down to the second rule, Right to Remove (Edit, Remove: not connected), Enter.
    app.forwards_key(&WinitKey::Named(NamedKey::ArrowDown));
    app.forwards_key(&WinitKey::Named(NamedKey::ArrowRight));
    app.forwards_key(&WinitKey::Named(NamedKey::Enter));
    let left = app.call("forward.rule_list", json!({"host_id": h}));
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(app.conn.forwards.as_ref().unwrap().rows.len(), 1);
    // Enter on the first rule's first action opens its Edit form.
    app.forwards_key(&WinitKey::Named(NamedKey::ArrowUp));
    app.forwards_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(
        app.form.as_ref().map(|f| f.action.as_str()),
        Some("forward.rule_edit")
    );
    // Esc goes back to the hosts.
    app.form = None;
    app.set_overlay(super::super::Overlay::Connections);
    app.forwards_key(&WinitKey::Named(NamedKey::Escape));
    assert!(app.conn.forwards.is_none());
}

#[test]
fn the_view_is_one_accessible_panel_with_every_action() {
    let (mut app, h) = app_with_rules();
    app.open_forwards(&h);
    let view = app.conn.forwards.clone().unwrap();
    let panel = app.accessible_forwards(&view);
    assert_eq!(panel.label, "Forwards on lab");
    let names: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert!(
        names.iter().any(|n| n.starts_with("proxy, Closed")),
        "{names:?}"
    );
    assert!(names.contains(&"Remove Rule: proxy"), "{names:?}");
    assert!(names.contains(&"Add Forward"));
    assert!(names.contains(&"All Hosts"));
    // A screen reader's press on Remove runs it.
    let remove = panel
        .rows
        .iter()
        .find(|r| r.1 == "Remove Rule: proxy")
        .unwrap()
        .0;
    assert!(app.accessible_forwards_click(accesskit::NodeId(remove)));
    assert_eq!(
        app.call("forward.rule_list", json!({"host_id": h}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn the_host_chip_counts_open_forwards() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.conn.hosts = super::super::connections::parse_hosts(&json!([
        {"host_id":"h1","label":"a","host":"a.example","state":"connected","forwards_open":2},
        {"host_id":"h2","label":"b","host":"b.example","state":"connected","forwards_open":1}
    ]));
    assert_eq!(app.host_chip().forwards, 3);
    assert!(
        app.accessible_host_chip().rows[0]
            .1
            .contains("3 forwards open on saved hosts")
    );
}
