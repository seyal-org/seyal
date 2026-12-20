use super::*;
use serde_json::json;
use std::collections::HashSet;

/// A synthetic `host.list`: one host in each state Core can report.
fn fixture() -> Value {
    json!([
        {"host_id":"h1","host_connection":"alpha-settings","label":"alpha","host":"alpha.example","user":"me","state":"connected","transport":"ssh","port":2222},
        {"host_id":"h2","label":"beta","host":"beta.example","user":"me","state":"failed","transport":"ssh",
         "error":{"code":"connection_dropped","message":"the managed connection ended","retry_safe":false}},
        {"host_id":"h3","host_connection":"gamma-settings","label":"gamma","host":"gamma.example","state":"failed","transport":"ssh",
         "error":{"code":"host_key","message":"Host key verification failed.","retry_safe":false}},
        {"host_id":"h4","label":"delta","host":"delta.example","user":"me","state":"disconnected","transport":"ssh"},
        {"host_id":"h5","label":"eps","host":"eps.example","state":"auth_failed","transport":"ssh",
         "error":{"code":"auth_failed","message":"denied"}}
    ])
}

fn app() -> App {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.conn.hosts = parse_hosts(&fixture());
    app
}

#[test]
fn core_states_map_to_the_words_the_interface_uses() {
    let hosts = parse_hosts(&fixture());
    let links: Vec<_> = hosts.iter().map(|h| h.link).collect();
    assert_eq!(
        links,
        [
            Link::Connected,
            Link::Lost,
            Link::KeyRejected,
            Link::Saved,
            Link::Failed
        ]
    );
    assert_eq!(hosts[0].destination, "me@alpha.example");
    assert_eq!(hosts[2].destination, "gamma.example");
    assert_eq!(
        hosts[2].reason.as_deref(),
        Some("Host key unknown or changed")
    );
    assert_eq!(hosts[1].reason.as_deref(), Some("The connection was lost"));
}

#[test]
fn live_hosts_are_listed_before_saved_ones_and_this_mac_leads() {
    let app = app();
    let all = items(&app);
    let names: Vec<_> = all.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(names[0], LOCAL_HOST);
    assert_eq!(
        &names[1..3],
        ["alpha", "beta"],
        "connected and lost are live"
    );
    assert_eq!(&names[3..], ["gamma", "delta", "eps"]);
}

#[test]
fn the_filter_matches_names_and_destinations() {
    let mut app = app();
    app.query = "DELTA".into();
    assert_eq!(items(&app).len(), 1);
    app.query = "me@".into();
    assert_eq!(items(&app).len(), 3, "alpha, beta and delta have a user");
    app.query = "zzz".into();
    assert!(items(&app).is_empty());
}

#[test]
fn a_lost_transport_offers_reconnect_without_force() {
    let app = app();
    let lost = items(&app)
        .into_iter()
        .find(|i| i.link == Link::Lost)
        .unwrap();
    assert_eq!(lost.actions(), [Action::Reconnect]);
    let (name, params) = host_call(&lost, Action::Reconnect).unwrap();
    assert_eq!(name, "host.connect");
    assert_eq!(
        params,
        json!({"host_id": "h2"}),
        "no force: nothing was refused"
    );
    assert!(lost.subtitle.starts_with("The connection was lost"));
}

#[test]
fn a_rejected_host_key_shows_its_reason_and_only_an_explicit_retry_forces() {
    let app = app();
    let item = items(&app)
        .into_iter()
        .find(|i| i.link == Link::KeyRejected)
        .unwrap();
    assert!(
        item.subtitle.starts_with("Host key unknown or changed"),
        "{}",
        item.subtitle
    );
    // The only way forward is Retry; there is no "trust" action anywhere.
    assert_eq!(item.actions(), [Action::Retry]);
    let (_, params) = host_call(&item, Action::Retry).unwrap();
    assert_eq!(params["force"], true);
    assert!(host_call(&item, Action::Connect).is_some_and(|(_, p)| p.get("force").is_none()));
}

#[test]
fn rows_offer_focus_only_when_a_pane_runs_there() {
    let mut app = app();
    let alpha = |app: &App| items(app).into_iter().find(|i| i.label == "alpha").unwrap();
    assert_eq!(alpha(&app).actions(), [Action::OpenPane]);
    let mut row = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"t","host":"me@alpha.example"}]}));
    assert_eq!(row[0].host.as_deref(), Some("me@alpha.example"));
    app.panels.rows.extend(row.iter().cloned());
    assert_eq!(alpha(&app).actions(), [Action::OpenPane]);
    assert!(
        app.pane_location(app.panels.rows.first())
            .unwrap()
            .link
            .is_none()
    );
    row[0].pane = "p2".into();
    row[0].host_id = Some("h1".into());
    row[0].host_connection = Some("alpha-settings".into());
    app.panels.rows.append(&mut row);
    assert_eq!(alpha(&app).actions(), [Action::Focus, Action::OpenPane]);
    assert_eq!(alpha(&app).panes, ["p2"]);
}

#[test]
fn long_destinations_match_the_saved_profile_and_offer_focus() {
    let mut app = app();
    let hostname = [
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61),
    ]
    .join(".");
    let username = "u".repeat(64);
    let destination = format!("{username}@{hostname}");
    app.conn.hosts = parse_hosts(&json!([
        {"host_id":"long", "host_connection":"expected", "label":"Long", "user": username, "host": hostname, "state":"connected"}
    ]));
    app.panels.rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1", "title":"t", "host_id":"long", "host_connection":"expected", "host": destination}
    ]}));
    assert_eq!(
        app.panels.rows[0].host.as_deref(),
        Some(destination.as_str())
    );
    let row = items(&app)
        .into_iter()
        .find(|row| row.id.as_deref() == Some("long"))
        .unwrap();
    assert_eq!(row.actions(), [Action::Focus, Action::OpenPane]);
    assert_eq!(row.panes, ["p1"]);
    assert_eq!(
        app.pane_location(app.panels.rows.first()).unwrap().link,
        Some(Link::Connected)
    );
}

#[test]
fn open_pane_refuses_an_endpoint_edited_after_the_row_was_loaded() {
    let (mut app, _) = crate::app::ui_tests::app_with_real_tabs(1);
    let host = app
        .rt
        .call(
            "host.add",
            json!({"label": "edit fixture", "host": "edited.invalid", "port": 2222}),
        )
        .unwrap();
    app.refresh_hosts();
    let before = sessions(&app);
    let target = Target::Run {
        id: host["host_id"].as_str().map(str::to_owned),
        action: Action::OpenPane,
    };
    let connection = app.conn.hosts[0].connection.take();
    app.run_connection_target(target.clone());
    assert_eq!(
        sessions(&app),
        before,
        "a legacy row cannot identify the endpoint"
    );
    app.conn.hosts[0].connection = connection;
    app.rt
        .call(
            "host.edit",
            json!({"host_id": host["host_id"], "port": 2200}),
        )
        .unwrap();
    app.run_connection_target(target);
    assert_eq!(sessions(&app), before);
    assert!(
        app.notices
            .recent()
            .any(|notice| notice.text.contains("saved host settings changed"))
    );
}

#[test]
fn a_connect_in_flight_shows_connecting_and_offers_nothing() {
    let mut app = app();
    app.conn.connecting.insert("h4".into(), 1);
    let item = items(&app)
        .into_iter()
        .find(|i| i.label == "delta")
        .unwrap();
    assert_eq!(item.link, Link::Connecting);
    assert!(item.actions().is_empty());
}

#[test]
fn panes_and_location_chips_follow_the_saved_profile_when_destinations_match() {
    let mut app = app();
    app.conn.hosts = parse_hosts(&json!([
        {"host_id":"h1","host_connection":"first-settings","label":"First","host":"twin.example","state":"connected"},
        {"host_id":"h2","host_connection":"second-settings","label":"Second","host":"twin.example","state":"failed",
         "error":{"code":"connection_dropped"}}
    ]));
    app.panels.rows = crate::app::panels::pane_rows(&json!({"rows": [
        {"pane":"p1","title":"first","host":"twin.example","host_id":"h1","host_connection":"first-settings"},
        {"pane":"p2","title":"second","host":"twin.example","host_id":"h2","host_connection":"second-settings","host_port":2222,"focused":true},
        {"pane":"p3","title":"legacy","host":"twin.example"}
    ]}));
    let entries = items(&app);
    let panes = |id| {
        &entries
            .iter()
            .find(|row| row.id.as_deref() == Some(id))
            .unwrap()
            .panes
    };
    assert_eq!(panes("h1"), &["p1"]);
    assert_eq!(panes("h2"), &["p2"]);
    assert_eq!(app.host_chip().label, "Second \u{b7} lost");
    let unknown = app.pane_location(app.panels.rows.get(2)).unwrap();
    assert_eq!(unknown.label, "twin.example");
    assert!(unknown.link.is_none());
    app.conn.hosts[1].connection = Some("edited-settings".into());
    let edited = items(&app)
        .into_iter()
        .find(|row| row.id.as_deref() == Some("h2"))
        .unwrap();
    assert!(edited.panes.is_empty());
    assert_eq!(app.host_chip().label, "twin.example (port 2222)");
    assert!(app.host_chip().link.is_none());
}

#[test]
fn the_chip_names_this_mac_or_the_focused_panes_host() {
    let mut app = app();
    assert_eq!(app.host_chip().link, Some(Link::Local));
    assert!(app.host_chip().label.ends_with("local"));
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"t","focused":true,"host":"gamma.example","host_id":"h3","host_connection":"gamma-settings"}]}));
    app.panels.rows.append(&mut rows);
    let chip = app.host_chip();
    assert_eq!(chip.link, Some(Link::KeyRejected));
    assert_eq!(chip.label, "gamma \u{b7} host key rejected");
    // A destination that is not a saved host has a name and no state.
    app.panels.rows[0].host = Some("other.example".into());
    assert_eq!(app.host_chip().link, None);
}

#[test]
fn the_popover_opens_selects_and_runs_with_the_keyboard() {
    let mut app = app();
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    app.conn.hosts = parse_hosts(&fixture());
    assert_eq!(app.overlay, Overlay::Connections);
    let count = app.connection_row_count();
    assert_eq!(count, 8, "this Mac, five hosts, Add Host and Open SSH Pane");
    // Down to the lost host, Enter asks for a reconnect and keeps the popover open.
    app.selected = 2;
    assert_eq!(
        app.selected_connection_target(),
        Some(Target::Run {
            id: Some("h2".into()),
            action: Action::Reconnect
        })
    );
    app.selected = 6;
    assert_eq!(app.selected_connection_target(), Some(Target::AddHost));
    app.selected = 7;
    assert_eq!(app.selected_connection_target(), Some(Target::SshPane));
}

#[test]
fn geometry_hits_rows_actions_and_add_host() {
    let mut app = app();
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    app.conn.hosts = parse_hosts(&fixture());
    let pop = Popover::new(&app, 1180.0, 740.0);
    assert!(pop.panel[1] >= super::super::scene::TITLE_HEIGHT);
    let Some(Entry::Row { rect, actions, .. }) = pop
        .entries
        .iter()
        .find(|e| matches!(e, Entry::Row { index: 2, .. }))
    else {
        panic!("the lost host's row is shown");
    };
    let (button, action) = actions[0];
    assert_eq!(action, Action::Reconnect);
    let point = [button[0] + 2.0, button[1] + 2.0];
    assert!(super::super::scene::contains(*rect, point));
    assert_eq!(
        pop.hit(point),
        Some(Target::Run {
            id: Some("h2".into()),
            action: Action::Reconnect
        })
    );
    let add = pop.add;
    assert_eq!(pop.hit([add[0] + 4.0, add[1] + 4.0]), Some(Target::AddHost));
    let ssh = pop.ssh;
    assert_eq!(pop.hit([ssh[0] + 4.0, ssh[1] + 4.0]), Some(Target::SshPane));
    assert_eq!(
        pop.row_at([add[0] + 4.0, add[1] + 4.0]),
        Some(pop.items.len())
    );
}

#[test]
fn the_mouse_reaches_every_action_of_a_row_and_a_press_elsewhere_runs_the_first() {
    let mut app = app();
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    app.conn.hosts = parse_hosts(&fixture());
    let pop = Popover::new(&app, 1180.0, 740.0);
    let mut multi = 0;
    for entry in &pop.entries {
        let Entry::Row {
            rect,
            index,
            actions,
        } = entry
        else {
            continue;
        };
        if actions.len() < 2 {
            continue;
        }
        multi += 1;
        let id = pop.items[*index].id.clone();
        for (slot, action) in actions {
            let point = [slot[0] + slot[2] * 0.5, slot[1] + slot[3] * 0.5];
            assert_eq!(
                pop.hit(point),
                Some(Target::Run {
                    id: id.clone(),
                    action: *action
                })
            );
        }
        let left = [rect[0] + 20.0, rect[1] + rect[3] * 0.5];
        assert_eq!(
            pop.hit(left),
            Some(Target::Run {
                id,
                action: actions[0].1
            })
        );
    }
    assert!(multi > 0, "the fixture has a row with two actions");
}

#[test]
fn no_saved_hosts_shows_the_empty_state_with_add_host() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    let pop = Popover::new(&app, 1180.0, 740.0);
    let empty = pop
        .entries
        .iter()
        .find_map(|e| match e {
            Entry::Empty(rect, true) => Some(*rect),
            _ => None,
        })
        .expect("an empty state");
    let button = kit::empty_state_button(empty, EMPTY_DETAIL, "Add Host\u{2026}");
    assert_eq!(
        pop.hit([button[0] + 4.0, button[1] + 4.0]),
        Some(Target::AddHost)
    );
}

#[test]
fn the_screen_reader_gets_each_row_its_actions_and_add_host() {
    let app = app();
    let panel = app.accessible_connections();
    assert_eq!(panel.label, "Connections");
    assert!(
        panel
            .rows
            .iter()
            .any(|(_, t, _)| t.contains("gamma") && t.contains("Host key rejected"))
    );
    assert!(panel.rows.iter().any(|(_, t, _)| t == "Reconnect: beta"));
    assert!(panel.rows.iter().any(|(_, t, _)| t == "Add Host"));
    let ids: HashSet<_> = panel.rows.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(ids.len(), panel.rows.len(), "node ids are unique");
}

#[test]
fn a_host_refresh_keeps_keyboard_selection_and_accessible_actions_on_the_same_host() {
    let mut app = app();
    app.set_overlay(Overlay::Connections);
    app.query = ".example".into();
    app.selected = 0;
    let alpha = Target::Run {
        id: Some("h1".into()),
        action: Action::OpenPane,
    };
    assert_eq!(app.selected_connection_target(), Some(alpha.clone()));
    let open_alpha = |app: &App| {
        accesskit::NodeId(
            app.accessible_connections()
                .rows
                .into_iter()
                .find(|(_, text, _)| text == "Open Pane: alpha")
                .unwrap()
                .0,
        )
    };
    let original_node = open_alpha(&app);
    let mut updated = fixture();
    updated[0]["state"] = json!("disconnected");
    updated[1]["state"] = json!("connected");
    app.apply_host_list(&updated, None);

    assert_eq!(items(&app)[0].id.as_deref(), Some("h2"));
    assert_eq!(app.selected_connection_target(), Some(alpha.clone()));
    assert_eq!(open_alpha(&app), original_node);
    assert_eq!(
        app.accessible_connection_target(original_node),
        Some(Target::RunObserved {
            id: Some("h1".into()),
            connection: Some("alpha-settings".into()),
            action: Action::OpenPane,
        })
    );

    updated.as_array_mut().unwrap().remove(0);
    app.apply_host_list(&updated, None);
    let _ = app.accessible_connections();
    assert_eq!(app.selected_connection_target(), Some(Target::AddHost));
    assert!(app.accessible_connection_target(original_node).is_none());
}

#[test]
fn a_queued_accessible_open_is_invalidated_when_saved_connection_settings_change() {
    let mut app = app();
    app.set_overlay(Overlay::Connections);
    let old_node = accesskit::NodeId(
        app.accessible_connections()
            .rows
            .into_iter()
            .find(|(_, text, _)| text == "Open Pane: alpha")
            .unwrap()
            .0,
    );
    let queued = app.accessible_connection_target(old_node).unwrap();
    let before = sessions(&app);
    let mut updated = fixture();
    updated[0]["host_connection"] = json!("alpha-new-settings");
    app.apply_host_list(&updated, None);
    let current_node = accesskit::NodeId(
        app.accessible_connections()
            .rows
            .into_iter()
            .find(|(_, text, _)| text == "Open Pane: alpha")
            .unwrap()
            .0,
    );
    assert_ne!(old_node, current_node);
    assert!(app.accessible_connection_target(old_node).is_none());
    app.run_connection_target(queued);
    assert_eq!(
        sessions(&app),
        before,
        "a queued node action must keep its observed endpoint"
    );
}

fn sessions(app: &App) -> Vec<String> {
    app.rt
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["session"].as_str().or(s["id"].as_str()).map(String::from))
        .collect()
}

#[test]
fn open_pane_on_a_saved_host_asks_core_for_that_profile() {
    let (mut app, _) = crate::app::ui_tests::app_with_real_tabs(1);
    app.conn.hosts = parse_hosts(&fixture());
    // `h1` is in the list but not saved in this Core: the id is what Core resolves, so it
    // refuses, where a bare `user@host` would have opened a session on whatever answers.
    let before = (app.views.len(), sessions(&app));
    app.open_host_pane(Some("h1"), "me@alpha.example", None);
    assert_eq!((app.views.len(), sessions(&app)), before);
    // A saved host opens a pane marked with its destination and its profile.
    let saved = app
        .rt
        .call(
            "host.add",
            json!({"label": "twin", "host": "twin.invalid", "user": "me", "port": 2222}),
        )
        .unwrap()["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.open_host_pane(Some(&saved), "me@twin.invalid", None);
    app.refresh_layout();
    assert_eq!(app.views.len(), before.0 + 1);
    let state = app.call("panel.state", json!({}));
    let row = state["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["host"] == "me@twin.invalid")
        .unwrap();
    assert_eq!(row["host_id"], saved);
}

#[test]
fn a_new_session_goes_beside_the_pane_that_was_focused_when_it_was_asked() {
    use crate::app::ui_tests::{app_with_real_tabs, pane_of_tab};

    let (mut app, tabs) = app_with_real_tabs(2);
    let original = pane_of_tab(&app, &tabs[0]).unwrap();
    let other = pane_of_tab(&app, &tabs[1]).unwrap();
    app.focus_tab(tabs[0].clone(), Some(original.clone()));
    let (method, params) =
        app.window_action("remote.session".into(), json!({"host": "example.invalid"}));
    assert_eq!(method, "remote.open_session");
    assert_eq!(params["pane"], original);
    app.focus_tab(tabs[1].clone(), Some(other.clone()));
    assert_eq!(app.focused, other);
    let made = app.rt.call(&method, params).unwrap();
    let state = app.call("panel.state", json!({"processes": false}));
    let row = state["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["pane"] == made["pane"])
        .unwrap();
    assert_eq!(row["tab"], tabs[0]);
}

#[test]
#[ignore = "requires SEYAL_TEST_MAIN_DAEMON built from 872ceefdc"]
fn ssh_pane_and_headless_profile_requests_are_refused_by_main() {
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    struct Daemon(Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let exe = std::env::var_os("SEYAL_TEST_MAIN_DAEMON").expect("path to seyald from 872ceefdc");
    let root = crate::test_support::root().join("main-ssh-compat");
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("s.sock");
    let _daemon = Daemon(
        Command::new(exe)
            .arg(&socket)
            .env("HOME", &root)
            .env("SEYAL_CONFIG", root.join("config.toml"))
            .env_remove("SEYAL_SSH")
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client = loop {
        if let Ok(client) = seyal_client::Client::connect(&socket) {
            break client;
        }
        assert!(Instant::now() < deadline, "main daemon did not start");
        std::thread::sleep(Duration::from_millis(20));
    };
    let legacy = client
        .call("api.schema", json!({"action": "remote.session"}))
        .unwrap();
    assert_eq!(legacy["policy_revision"], 9);
    assert!(
        !legacy["methods"][0]["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input["name"] == "host_id" || input["name"] == "pane")
    );
    let workspace = client
        .call("workspace.create", json!({"name": "Test"}))
        .unwrap();
    client
        .call(
            "tab.create",
            json!({"workspace": workspace["workspace"], "argv": ["/bin/cat"]}),
        )
        .unwrap();
    let profile = client
        .call(
            "host.add",
            json!({"label": "Test", "host": "profile.invalid", "port": 2222}),
        )
        .unwrap();
    let id = profile["host_id"].as_str().unwrap();
    let count = |client: &mut seyal_client::Client| {
        client
            .call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    };
    let before = count(&mut client);
    let error = client
        .call(
            "remote.open_session",
            json!({"host": "profile.invalid", "host_id": id}),
        )
        .unwrap_err();
    assert!(error.to_string().contains("unknown_method"), "{error}");
    assert_eq!(count(&mut client), before);

    let mut app = crate::app::ui_tests::window_on(&socket);
    app.open_host_pane(Some(id), "profile.invalid", None);
    assert!(
        app.notices
            .recent()
            .any(|item| item.text.contains("Update the Seyal service"))
    );
    assert_eq!(count(&mut client), before);
}
