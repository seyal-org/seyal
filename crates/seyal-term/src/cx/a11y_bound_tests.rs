//! A screen reader presses what it was told about, or nothing: never what has taken its place.

use serde_json::json;

use super::*;

fn node(app: &App, starts: &str) -> accesskit::NodeId {
    let rows = app.cx_accessible().rows;
    let found = rows.iter().find(|(_, words, _)| words.starts_with(starts));
    accesskit::NodeId(found.unwrap_or_else(|| panic!("{starts}: {rows:#?}")).0)
}

#[test]
fn a_remembered_rows_remove_is_that_entrys_or_nothing() {
    let entry = |id: &str, host: &str| json!({"id": id, "display": host, "host": host});
    let two = json!({"hosts": [entry("t1", "alpha.example"), entry("t2", "beta.example")]});
    let mut app = opened_with(stub().with("host.typed_list", two));
    app.cx_close();
    let mut recent = manage();
    recent.page = Some("recent".into());
    app.cx_show(recent);
    let remove = node(&app, "Remove: alpha.example");
    app.cx_text("beta");
    app.cx_accessible_click(remove);
    assert!(
        sent_named(&app, "host.typed_remove").is_empty(),
        "{:?}",
        sent(&app)
    );
    assert!(app.confirm.is_none());
}

#[test]
fn a_panel_button_read_for_one_host_does_not_act_on_another() {
    let mut app = on(stub(), "h1");
    let test = node(&app, "Test Connection");
    let connect = node(&app, "Connect, button");
    select_host(&mut app, "h2");
    app.cx_accessible_click(test);
    assert_eq!(app.cx.card, None);
    app.cx_accessible_click(connect);
    assert!(sent_named(&app, "remote.open_session").is_empty());
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    let own = node(&app, "Connect, button");
    app.cx_accessible_click(own);
    assert_eq!(sent_named(&app, "remote.open_session")[0]["host_id"], "h2");
}

#[test]
fn a_connected_hosts_agents_and_favorite_are_separate_accessible_controls() {
    let mut hosts = fleet();
    hosts[0]["state"] = json!("connected");
    let mut app = on(stub_with(hosts), "h1");
    give_pane(&mut app, "h1", "orders-db");
    node(&app, "Go to Pane, button");

    let agents = node(&app, "Agents");
    let favorite = node(&app, "Favorite, switch");
    assert_ne!(agents, favorite);

    app.cx_accessible_click(agents);
    assert_eq!(
        super::super::shown_tab(&app)
            .as_ref()
            .map(|(host, tab)| (host.as_str(), *tab)),
        Some(("h1", "agents"))
    );
    assert!(sent_named(&app, "host.edit").is_empty());

    app.cx_accessible_click(favorite);
    assert_eq!(edits(&app), [json!({"host_id": "h1", "favorite": true})]);
    assert_eq!(
        super::super::shown_tab(&app).map(|(_, tab)| tab),
        Some("agents")
    );
}

#[test]
fn an_import_of_one_files_alias_reads_that_file() {
    let mut app = opened_with(stub());
    crate::app::cx::view::import_alias(&mut app, "bastion-eu", "/srv/team/config");
    let asked = crate::app::cx::view::tests::launched(&app);
    let read = asked
        .iter()
        .rfind(|(name, _)| name == "host.import_ssh_config");
    assert_eq!(
        read.map(|r| &r.1),
        Some(&json!({"compact": true, "limit": 256, "path": "/srv/team/config"}))
    );
}
