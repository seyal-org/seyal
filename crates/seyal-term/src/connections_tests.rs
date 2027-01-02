use super::*;
use crate::app::Overlay;
use crate::app::cx::hosts::{attach_panes, hosts_from};
use serde_json::{Value, json};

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
}

#[test]
fn saved_pane_matching_uses_profile_identity_and_ad_hoc_matching_is_unambiguous() {
    let list = json!([
        {"host_id":"h1","label":"alpha","host":"alpha.example","user":"me","state":"connected"},
        {"host_id":"h6","label":"alpha alias","host":"alpha.example","user":"me","state":"connected"},
        {"host_id":"h7","label":"solo","host":"solo.example","state":"disconnected"}
    ]);
    let rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"saved-one","title":"t","host":"me@alpha.example",
         "saved_host":{"id":"h1","label":"old alpha","endpoint":"me@alpha.example"}},
        {"pane":"saved-two","title":"t","host":"me@alpha.example",
         "saved_host":{"id":"h6","label":"alpha alias","endpoint":"me@alpha.example"}},
        {"pane":"ad-hoc","title":"t","host":"me@alpha.example"},
        // Its ssh has exited, with any status: it is not open (no failure card says so).
        {"pane":"gone","title":"t","host":"me@alpha.example","exited":true,
         "saved_host":{"id":"h1","label":"alpha","endpoint":"me@alpha.example"}},
        {"pane":"cold-history","title":"t",
         "saved_host":{"id":"h1","label":"old alpha","endpoint":"me@alpha.example"}},
        // Its own typed route is the saved one.
        {"pane":"only-one","title":"t",
         "identity":{"typed":{"destination":"solo.example","replay":true}}},
        // The same words shown, but no typed route: not a match.
        {"pane":"by-words","title":"t","host":"solo.example"},
        // 22 typed where no port is saved, another user, a jump, an option no host keeps.
        {"pane":"port","title":"t","identity":{"typed":{"destination":"solo.example","port":22}}},
        {"pane":"user","title":"t","identity":{"typed":{"destination":"solo.example","user":"me"}}},
        {"pane":"jump","title":"t",
         "identity":{"typed":{"destination":"solo.example","jump":"b.example"}}},
        {"pane":"more","title":"t",
         "identity":{"typed":{"destination":"solo.example","other_options":true}}},
        {"pane":"unknown","title":"t","endpoint":"unknown"}
    ]}));
    let mut hosts = hosts_from(&list);
    attach_panes(&mut hosts, &rows);
    let on = |id: &str| -> Vec<&str> {
        let host = hosts.iter().find(|h| h.id == id).unwrap();
        host.panes.iter().map(|p| p.pane.as_str()).collect()
    };
    // Two profiles on one destination: a pane no profile opened is neither's.
    assert_eq!(on("h1"), ["saved-one"]);
    assert_eq!(on("h6"), ["saved-two"]);
    assert_eq!(on("h7"), ["only-one"]);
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
/// is never labelled local.
#[test]
fn after_a_handoff_an_unknown_location_is_never_this_mac() {
    let mut app = app();
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"local","focused":false},
        {"pane":"p2","title":"unknown","focused":true,"endpoint":"unknown"},
        {"pane":"p3","title":"remote","focused":false,"host":"me@alpha.example"}]}));
    app.panels.rows.append(&mut rows);
    assert!(app.panels.rows[1].endpoint_unknown);
    let chip = app.host_chip();
    assert_eq!(chip.label, UNKNOWN_LOCATION);
    assert_eq!(chip.link, None, "no Local state for an unknown location");
    assert!(!chip.historical);
}

/// The host list's chip and rail tile ask Core for the Connections view at the focused pane's
/// saved host, and a second press closes it.
#[test]
fn a_press_on_the_chip_opens_connections_at_the_panes_host_and_closes_it_again() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.viewport_size = (1488, 846);
    app.reduced_motion = true;
    let id = app.call(
        "host.add",
        json!({"label":"alpha","host":"alpha.example","user":"me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.refresh_hosts();
    let mut rows = crate::app::panels::pane_rows(&json!({"rows":[
        {"pane":"p1","title":"t","focused":true,"host":"me@alpha.example"}]}));
    app.panels.rows.append(&mut rows);
    app.open_connections_at_focus();
    assert!(app.connections_front());
    assert_eq!(app.cx_selected_host().as_deref(), Some(id.as_str()));
    // Pressing it again goes to the tab there is: the chip does not close it.
    app.open_connections_at_focus();
    assert!(app.connections_front() && app.window_tabs.ids().len() == 1);
    // A screen reader's press on the chip does the same.
    assert!(app.accessible_chip_click(accesskit::NodeId(A11Y_HOST_CHIP)));
    assert!(app.connections_front());
}

#[test]
fn the_public_open_session_command_opens_quick_connect_for_the_host_pick() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.open_palette_for("remote.open_session");
    assert!(app.overlay == Overlay::QuickConnect);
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

/// A host imported from the config goes through its alias: the alias as written is that host,
/// the address it resolves to is another way there.
#[test]
fn a_typed_ssh_is_on_an_imported_host_only_by_its_alias() {
    let list = json!([
        {"host_id":"w","label":"web","host":"10.0.0.9","ssh_alias":"web"},
        {"host_id":"f","label":"far","host":"10.0.0.8","ssh_alias":"far","source":"/srv/team/config"}
    ]);
    let typed = |pane: &str, typed: serde_json::Value| {
        let mut typed = typed;
        typed["replay"] = json!(true);
        json!({"pane": pane, "title": "t", "identity": {"typed": typed}})
    };
    let rows = crate::app::panels::pane_rows(&json!({"rows": [
        typed("address", json!({"destination":"10.0.0.9"})),
        typed("alias", json!({"destination":"web"})),
        typed("case", json!({"destination":"Web"})),
        typed("user", json!({"destination":"web","user":"me"})),
        typed("key", json!({"destination":"web","identity_file":"/k"})),
        // Plain `ssh far` reads the default file, not the one `far` came from.
        typed("far", json!({"destination":"far"})),
    ]}));
    let mut hosts = hosts_from(&list);
    attach_panes(&mut hosts, &rows);
    let on = |at: usize| -> Vec<&str> { hosts[at].panes.iter().map(|p| p.pane.as_str()).collect() };
    assert_eq!(on(0), ["alias"]);
    assert!(on(1).is_empty(), "{:?}", on(1));
}

/// A service from before `replay` says too little of the route for any saved host to claim it.
#[test]
fn a_row_that_does_not_say_replay_is_no_hosts_pane() {
    let list = json!([{"host_id":"h7","label":"solo","host":"solo.example"}]);
    for replay in [serde_json::Value::Null, json!("true")] {
        let mut typed = json!({"destination":"solo.example","saved_label":"solo"});
        if !replay.is_null() {
            typed["replay"] = replay.clone();
        }
        let rows = crate::app::panels::pane_rows(&json!({"rows": [
            {"pane":"old","title":"t","identity":{"typed": typed}}]}));
        let mut hosts = hosts_from(&list);
        attach_panes(&mut hosts, &rows);
        assert!(hosts[0].panes.is_empty(), "{replay}");
    }
}
