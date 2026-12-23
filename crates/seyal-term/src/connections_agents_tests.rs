use super::*;
use serde_json::json;
use winit::keyboard::{Key as WinitKey, NamedKey};

const NOW: u64 = 1_000_000;

fn list() -> Value {
    json!([
        {"token_id":"t1","label":"deploy bot","hosts":["h1"],"families":["exec","forward"],
         "expires": NOW + 7300, "revoked": false, "active": true, "protected": true},
        {"token_id":"t2","label":"reader","hosts":["h1","h2"],"families":null,
         "expires": NOW + 90, "revoked": false, "active": true, "protected": false},
        {"token_id":"t3","label":"revoked","hosts":["h1"],"revoked":true,"active":false,"expires":NOW+9999},
        {"token_id":"t4","label":"elsewhere","hosts":["h2"],"revoked":false,"active":true,"expires":NOW+9999},
        {"token_id":"t5","label":"no host limit","hosts":null,"revoked":false,"active":true,"expires":NOW+9999}
    ])
}

#[test]
fn rows_are_the_active_grants_naming_the_host_with_families_expiry_and_protected() {
    assert_eq!(count_for(&list(), "h1"), 2);
    assert_eq!(count_for(&list(), "h2"), 2);
    assert_eq!(count_for(&list(), "h9"), 0);
    let rows = parse_rows(&list(), "h1", NOW);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].title, "deploy bot");
    assert_eq!(
        rows[0].detail,
        "exec, forward \u{b7} expires in 2h \u{b7} protected"
    );
    assert_eq!(rows[1].detail, "every action family \u{b7} expires in 1m");
}

#[test]
fn expiry_is_in_words() {
    assert_eq!(expiry_words(NOW + 30, NOW), "expires in under a minute");
    assert_eq!(expiry_words(NOW + 300, NOW), "expires in 5m");
    assert_eq!(expiry_words(NOW + 2 * 86_400 + 5, NOW), "expires in 2d");
    assert_eq!(expiry_words(NOW, NOW), "expired");
}

#[test]
fn grant_text_is_cleaned() {
    let list = json!([{"token_id":"t1","label":"bad\u{1b}[31m\nname","hosts":["h1"],
        "families":["ex\u{7}ec"],"expires":NOW+60,"revoked":false,"active":true}]);
    let rows = parse_rows(&list, "h1", NOW);
    assert!(
        !rows[0].title.contains(['\u{1b}', '\n']) && !rows[0].detail.contains('\u{7}'),
        "{rows:?}"
    );
}

fn app_with_grants() -> (App, String, [String; 2]) {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    let h = app.call(
        "host.add",
        json!({"label":"lab","host":"lab.example","user":"me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut ids = Vec::new();
    for label in ["deploy bot", "reader"] {
        let t = app.call(
            "token.issue",
            json!({"label": label, "kind":"agent", "subject":"bot", "ttl_secs": 7200,
                   "scopes": ["read"], "hosts": [h], "families": ["exec"]}),
        );
        assert!(
            t.get("error").is_none(),
            "issuing a grant failed: {:?}",
            t.get("error")
        );
        ids.push(t["token_id"].as_str().unwrap().to_owned());
    }
    app.refresh_hosts();
    let ids = [ids[0].clone(), ids[1].clone()];
    (app, h, ids)
}

#[test]
fn a_host_offers_agents_only_while_a_grant_names_it() {
    let (mut app, h, ids) = app_with_grants();
    let offers = |app: &App| {
        super::super::connections::items(app)
            .into_iter()
            .find(|i| i.id.as_deref() == Some(h.as_str()))
            .unwrap()
            .actions()
            .contains(&super::super::connections::Action::Agents)
    };
    assert!(offers(&app));
    for id in &ids {
        app.call("token.revoke", json!({"token_id": id}));
    }
    app.refresh_hosts();
    assert!(!offers(&app), "no active grant left");
}

#[test]
fn the_view_lists_grants_and_enter_revokes_then_refreshes_the_counts() {
    let (mut app, h, ids) = app_with_grants();
    app.toggle_connections();
    app.run_connection_target(super::super::connections::Target::Run {
        id: Some(h.clone()),
        action: super::super::connections::Action::Agents,
    });
    let view = app.conn.agents.clone().expect("the Agents view is shown");
    assert_eq!(view.rows.len(), 2);
    assert_eq!(view.rows[0].title, "deploy bot");
    assert!(view.rows[0].detail.starts_with("exec \u{b7} expires in"));
    app.agents_key(&WinitKey::Named(NamedKey::Enter));
    let list = app.call("token.list", json!({}));
    let revoked = |id: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|g| g["token_id"] == id)
            .unwrap()["revoked"]
            == true
    };
    assert!(
        revoked(&ids[0]) && !revoked(&ids[1]),
        "only the first grant is revoked"
    );
    assert_eq!(app.conn.agents.as_ref().unwrap().rows.len(), 1);
    assert_eq!(app.conn.hosts[0].agents, 1);
    // Down to All Hosts, Enter goes back.
    app.agents_key(&WinitKey::Named(NamedKey::ArrowDown));
    app.agents_key(&WinitKey::Named(NamedKey::Enter));
    assert!(app.conn.agents.is_none());
}

#[test]
fn escape_goes_back_to_the_hosts() {
    let (mut app, h, _) = app_with_grants();
    app.open_agents(&h);
    app.agents_key(&WinitKey::Named(NamedKey::Escape));
    assert!(app.conn.agents.is_none());
}

#[test]
fn the_view_is_one_accessible_panel_with_revoke_per_grant() {
    let (mut app, h, ids) = app_with_grants();
    app.open_agents(&h);
    let view = app.conn.agents.clone().unwrap();
    let panel = app.accessible_agents(&view);
    assert_eq!(panel.label, "Agents on lab");
    let names: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert!(
        names.iter().any(|n| n.starts_with("reader, exec")),
        "{names:?}"
    );
    assert!(names.contains(&"All Hosts"));
    let revoke = panel
        .rows
        .iter()
        .find(|r| r.1 == "Revoke: reader")
        .unwrap()
        .0;
    assert!(app.accessible_agents_click(accesskit::NodeId(revoke)));
    let list = app.call("token.list", json!({}));
    let reader = list
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["token_id"] == ids[1])
        .unwrap();
    assert_eq!(reader["revoked"], true);
    // Pressing a grant's own row revokes nothing.
    let row = panel.rows[0].0;
    assert!(app.accessible_agents_click(accesskit::NodeId(row)));
    assert_eq!(app.conn.agents.as_ref().unwrap().rows.len(), 1);
}
