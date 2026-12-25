use super::*;
use serde_json::json;

/// A synthetic `host.list`: one host in each state Core can report.
fn fixture() -> Value {
    json!([
        {"host_id":"h1","label":"alpha","host":"alpha.example","user":"me","state":"connected","transport":"ssh"},
        {"host_id":"h2","label":"beta","host":"beta.example","user":"me","state":"failed","transport":"ssh",
         "error":{"code":"connection_dropped","message":"the managed connection ended","retry_safe":false}},
        {"host_id":"h3","label":"gamma","host":"gamma.example","state":"failed","transport":"ssh",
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
    assert_eq!(lost.actions(), [Action::Reconnect, Action::OpenPane]);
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
    // Open Pane remains available; Retry is the only managed recovery action and trusts nothing.
    assert_eq!(item.actions(), [Action::Retry, Action::OpenPane]);
    let (_, params) = host_call(&item, Action::Retry).unwrap();
    assert_eq!(params["force"], true);
    assert!(host_call(&item, Action::Connect).is_some_and(|(_, p)| p.get("force").is_none()));
}

#[test]
fn rows_offer_focus_only_when_a_pane_runs_there() {
    let mut app = app();
    let alpha = |app: &App| items(app).into_iter().find(|i| i.label == "alpha").unwrap();
    // A connected saved host also offers its Forwards view (CONN-005).
    assert_eq!(alpha(&app).actions(), [Action::OpenPane, Action::Forwards]);
    let mut row = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"t","host":"me@alpha.example"}]}));
    assert_eq!(row[0].host.as_deref(), Some("me@alpha.example"));
    app.panels.rows.append(&mut row);
    assert_eq!(
        alpha(&app).actions(),
        [Action::Focus, Action::OpenPane, Action::Forwards]
    );
    assert_eq!(alpha(&app).panes, ["p1"]);
}

#[test]
fn saved_pane_focus_uses_profile_identity_and_ad_hoc_matching_is_unambiguous() {
    let mut app = app();
    app.conn.hosts.push(HostEntry {
        id: "h6".into(),
        label: "alpha alias".into(),
        destination: "me@alpha.example".into(),
        transport: "ssh".into(),
        link: Link::Connected,
        reason: None,
        ..HostEntry::default()
    });
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"saved-one","title":"t","host":"me@alpha.example",
         "saved_host":{"id":"h1","label":"old alpha","endpoint":"me@alpha.example"}},
        {"pane":"saved-two","title":"t","host":"me@alpha.example",
         "saved_host":{"id":"h6","label":"alpha alias","endpoint":"me@alpha.example"}},
        {"pane":"ad-hoc","title":"t","host":"me@alpha.example"},
        {"pane":"cold-history","title":"t",
         "saved_host":{"id":"h1","label":"old alpha","endpoint":"me@alpha.example"}}
    ]}));
    app.panels.rows.append(&mut rows);
    let listed = items(&app);
    let alpha = listed
        .iter()
        .find(|item| item.id.as_deref() == Some("h1"))
        .unwrap();
    let alias = listed
        .iter()
        .find(|item| item.id.as_deref() == Some("h6"))
        .unwrap();
    assert_eq!(alpha.panes, ["saved-one"]);
    assert_eq!(alias.panes, ["saved-two"]);
    assert_eq!(
        alpha.actions(),
        [Action::Focus, Action::OpenPane, Action::Forwards]
    );
    assert_eq!(
        alias.actions(),
        [Action::Focus, Action::OpenPane, Action::Forwards]
    );
}

#[test]
fn a_connect_in_flight_shows_connecting_and_keeps_open_pane_available() {
    let mut app = app();
    app.conn.connecting.insert("h4".into());
    let item = items(&app)
        .into_iter()
        .find(|i| i.label == "delta")
        .unwrap();
    assert_eq!(item.link, Link::Connecting);
    assert_eq!(item.actions(), [Action::OpenPane]);
}

#[test]
fn open_pane_is_available_independently_of_every_saved_host_transport_state() {
    let app = app();
    for link in [
        Link::Saved,
        Link::Connecting,
        Link::Connected,
        Link::Lost,
        Link::KeyRejected,
        Link::Failed,
    ] {
        let item = Item {
            id: Some("stable-profile-id".into()),
            label: "alpha".into(),
            destination: "me@alpha.example".into(),
            link,
            subtitle: String::new(),
            panes: vec![],
            ..Item::default()
        };
        assert!(item.actions().contains(&Action::OpenPane), "{link:?}");
    }
    let item = items(&app)
        .into_iter()
        .find(|i| i.label == "delta")
        .unwrap();
    assert!(item.actions().contains(&Action::Connect));
    let failed = items(&app).into_iter().find(|i| i.label == "eps").unwrap();
    assert_eq!(failed.actions(), [Action::Retry, Action::OpenPane]);
}

#[test]
fn saved_open_uses_the_profile_id_and_explicit_split_anchor_and_direction() {
    let item = Item {
        id: Some("stable-profile-id".into()),
        label: "alpha".into(),
        destination: "me@alpha.example".into(),
        link: Link::Saved,
        subtitle: String::new(),
        panes: vec![],
        ..Item::default()
    };
    assert_eq!(
        open_saved_host_call(&item, "p42"),
        Some((
            "remote.open_session",
            json!({"host_id":"stable-profile-id","pane":"p42","placement":"split","dir":"right"})
        ))
    );
}

#[test]
fn the_real_open_pane_dispatcher_surfaces_a_core_error() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    let workspace = app.call("workspace.create", json!({"name":"Connections test"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let tab = app.call(
        "tab.create",
        json!({"workspace":workspace,"name":"anchor","argv":["/bin/cat"]}),
    );
    app.focused = tab["pane"].as_str().expect("focused pane").to_owned();
    app.conn.hosts = parse_hosts(&json!([
        {"host_id":"missing-profile","label":"gone","host":"gone.example","state":"disconnected"}
    ]));
    app.reduced_motion = true;
    app.overlay = Overlay::Connections;
    let open_pane = app
        .accessible_connections()
        .rows
        .into_iter()
        .find(|(_, label, _)| label == "Open Pane: gone")
        .map(|(node, _, _)| accesskit::NodeId(node))
        .expect("accessible Open Pane action");
    assert!(app.accessible_connections_click(open_pane));
    assert_eq!(app.overlay, Overlay::None);
    assert_eq!(app.notices.recent().count(), 1);
    assert_eq!(
        app.notices
            .latest()
            .and_then(|notice| notice.detail.as_deref()),
        Some("remote.open_session failed with code not_found")
    );
}

#[test]
fn the_chip_names_this_mac_or_the_focused_panes_host() {
    let mut app = app();
    assert_eq!(app.host_chip().link, Some(Link::Local));
    assert!(app.host_chip().label.ends_with("local"));
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"t","focused":true,"host":"gamma.example",
         "saved_host":{"id":"h3","label":"gamma","endpoint":"gamma.example"}}]}));
    app.panels.rows.append(&mut rows);
    let chip = app.host_chip();
    assert_eq!(
        chip.link, None,
        "saved-profile pane state is distinct from managed transport"
    );
    assert_eq!(chip.label, "gamma");
    app.panels.rows[0].saved_host = None;
    let ad_hoc = app.host_chip();
    assert_eq!(ad_hoc.link, Some(Link::KeyRejected));
    assert_eq!(ad_hoc.label, "gamma \u{b7} host key rejected");
    // A destination that is not a saved host has a name and no state.
    app.panels.rows[0].host = Some("other.example".into());
    app.panels.rows[0].saved_host = None;
    assert_eq!(app.host_chip().link, None);
    assert_eq!(app.host_chip().label, "other.example");
}

#[test]
fn saved_pane_chip_does_not_relabel_managed_connected_or_connecting_as_pane_state() {
    let mut app = app();
    let rows = crate::app::panels::pane_rows(&json!({"rows":[{
        "pane":"p1","title":"t","host":"me@alpha.example",
        "saved_host":{"id":"h1","label":"alpha","endpoint":"me@alpha.example"}
    }]}));
    let row = &rows[0];
    assert_eq!(app.pane_location(Some(row)).unwrap().label, "alpha");
    assert_eq!(app.pane_location(Some(row)).unwrap().link, None);
    app.conn.connecting.insert("h1".into());
    let chip = app.pane_location(Some(row)).unwrap();
    assert_eq!(chip.label, "alpha");
    assert_eq!(chip.link, None);
}

#[test]
fn a_typed_ssh_chip_says_likely_and_offers_no_managed_state() {
    let app = app();
    let rows = crate::app::panels::pane_rows(&json!({"rows":[{
        "pane":"p1","title":"t",
        "identity":{"connection":"unknown","connection_basis":"program_name",
            "typed":{"destination":"mac-mini","saved_label":"build box"}}
    }]}));
    let chip = app.pane_location(Some(&rows[0])).unwrap();
    assert_eq!(chip.label, "build box (likely)");
    assert_eq!((chip.link, chip.forwards), (None, 0));
    assert!(!chip.historical && !chip.context);
}

#[test]
fn cold_restored_saved_location_is_historical_and_does_not_become_a_route() {
    let mut app = app();
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[{
        "pane":"p1","title":"t","saved_host":{
            "id":"profile-1","label":"Build host","endpoint":"alice@build.example"
        }
    }]}));
    app.panels.rows.append(&mut rows);
    let row = &app.panels.rows[0];
    assert_eq!(
        row.host, None,
        "restored local execution is not routed remotely"
    );
    let chip = app.pane_location(Some(row)).unwrap();
    assert_eq!(chip.label, "Build host");
    assert!(chip.historical);
    assert_eq!(chip.link, None, "history makes no managed-state claim");
}

/// #431: the `panel.state` rows a live handoff leaves. A pane whose location Core does not know
/// is neither listed under this Mac nor labelled local; a handed-off remote pane keeps its host.
#[test]
fn after_a_handoff_an_unknown_location_is_never_this_mac() {
    let mut app = app();
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"local","focused":false},
        {"pane":"p2","title":"unknown","focused":true,"endpoint":"unknown"},
        {"pane":"p3","title":"remote","focused":false,"host":"me@alpha.example"}]}));
    app.panels.rows.append(&mut rows);
    assert!(app.panels.rows[1].endpoint_unknown);
    let listed = items(&app);
    let this_mac = listed.iter().find(|i| i.link == Link::Local).unwrap();
    assert_eq!(
        this_mac.panes,
        ["p1"],
        "the unknown pane is not grouped as local"
    );
    let alpha = listed.iter().find(|i| i.label == "alpha").unwrap();
    assert_eq!(alpha.panes, ["p3"]);
    assert!(listed.iter().all(|i| !i.panes.contains(&"p2".to_owned())));
    let chip = app.host_chip();
    assert_eq!(chip.label, UNKNOWN_LOCATION);
    assert_eq!(chip.link, None, "no Local state for an unknown location");
    assert!(!chip.historical);
}

#[test]
fn the_popover_opens_selects_and_runs_with_the_keyboard() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    let workspace = app.call("workspace.create", json!({"name":"Connections test"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let tab = app.call(
        "tab.create",
        json!({"workspace":workspace,"name":"anchor","argv":["/bin/cat"]}),
    );
    app.focused = tab["pane"].as_str().expect("focused pane").to_owned();
    app.reduced_motion = true;
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    app.conn.hosts = parse_hosts(&fixture());
    assert_eq!(app.overlay, Overlay::Connections);
    let count = app.connection_row_count();
    assert_eq!(
        count, 10,
        "this Mac, five hosts, Add Host, Open SSH Pane, Import and SSH Keys"
    );
    // Enter keeps the managed recovery action as the default, and Right–Enter opens a pane.
    app.selected = 2;
    assert_eq!(
        app.selected_connection_target(),
        Some(Target::Run {
            id: Some("h2".into()),
            action: Action::Reconnect
        })
    );
    app.conn.action = 0;
    app.connections_key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowRight),
        None,
    );
    assert_eq!(
        app.selected_connection_target(),
        Some(Target::Run {
            id: Some("h2".into()),
            action: Action::OpenPane
        })
    );
    app.connections_key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        None,
    );
    assert_eq!(app.overlay, Overlay::None, "Open Pane was dispatched");
    assert_eq!(app.notices.recent().count(), 1);
    assert_eq!(
        app.notices
            .latest()
            .and_then(|notice| notice.detail.as_deref()),
        Some("remote.open_session failed with code not_found")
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
    let (button, action) = *actions
        .iter()
        .find(|(_, a)| *a == Action::Reconnect)
        .unwrap();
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
fn public_saved_host_action_in_palette_opens_connections_for_the_profile_pick() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.open_palette_for("remote.open_session");
    assert_eq!(app.overlay, Overlay::Connections);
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

/// #449: a pane's environment label is drawn in its header, and a protected one says so in
/// words and with the lock, not by colour alone. A pane without a label draws nothing new.
#[test]
fn a_protected_pane_header_says_its_label_and_protected_in_words() {
    let mut app = app();
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"db","focused":true,"host":"me@alpha.example",
         "environment":{"name":"prod","display":"prod","color":"#C8463D","protected":true}},
        {"pane":"p2","title":"web","focused":false,
         "environment":{"name":"staging","display":"staging","color":"#B8892A","protected":false}},
        {"pane":"p3","title":"plain","focused":false}]}));
    app.panels.rows.append(&mut rows);
    let tag = app.panels.rows[0].environment.clone().unwrap();
    assert!(tag.protected);
    assert_eq!(
        app.panels.rows[1].environment.as_ref().unwrap().words(),
        "staging"
    );
    assert!(app.panels.rows[2].environment.is_none());

    let colors = app.chrome_colors();
    let mut scene = crate::app::gpu::UiScene::default();
    let used = crate::app::environment_tag::draw(&mut scene, [0.0, 0.0, 300.0, 28.0], &tag, colors);
    assert!(used > 0.0);
    let words: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert_eq!(words, ["prod", "\u{b7} Protected"]);
    for t in scene.texts() {
        assert_eq!(
            t.color, colors.text,
            "the words keep the readable text colour"
        );
    }
    // Short of room the word goes and the label and lock stay.
    let mut narrow = crate::app::gpu::UiScene::default();
    crate::app::environment_tag::draw(&mut narrow, [0.0, 0.0, 60.0, 28.0], &tag, colors);
    let words: Vec<String> = narrow.texts().iter().map(|t| t.text.clone()).collect();
    assert_eq!(words, ["prod"]);
    assert!(narrow.shapes().len() >= 3, "tray, shackle and body");
}

/// #449: Core asks before typing broadcast reaches a protected pane; the card names it and
/// accepting repeats Core's call with confirm.
#[test]
fn turning_broadcast_on_over_a_protected_pane_asks_with_the_pane_named() {
    let mut app = app();
    let reply = json!({"needs_confirm": true, "reasons": ["protected"],
        "protected_panes": [{"pane": "p1", "session": "s1",
            "environment": {"name": "prod", "display": "prod", "protected": true}}],
        "params": {"tab": "t1", "on": true}});
    assert!(app.ask_protected_broadcast("tab.broadcast", &reply));
    let card = app.confirm.clone().unwrap();
    assert_eq!(card.title, "Send typing to protected panes?");
    assert_eq!(card.focus, 0, "Cancel is first in focus");
    let rows = &card.rich.as_ref().unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].0.ends_with("prod, protected"), "{rows:?}");
    assert_eq!(
        card.accepted_params(),
        json!({"tab": "t1", "on": true, "confirm": true})
    );
    let plain = json!({"broadcast": true, "tab": "t1"});
    assert!(!app.ask_protected_broadcast("tab.broadcast", &plain));
}
