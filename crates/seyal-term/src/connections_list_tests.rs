use super::*;
use crate::app::Overlay;
use crate::app::connections::Popover;
use serde_json::json;
use winit::keyboard::{Key, ModifiersState, NamedKey};

fn app_with(hosts: &Value) -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.conn.hosts = parse_hosts(hosts);
    app
}

/// 64 saved hosts as a person with a real estate might keep them: groups, tags, a favorite, a
/// recent one and an address-only host.
fn sixty_four() -> Value {
    let labels = [
        "web-prod-01",
        "web-prod-02",
        "web-prod-03",
        "web-prod-04",
        "web-stage-01",
        "web-stage-02",
        "api-prod-01",
        "api-prod-02",
        "api-prod-03",
        "api-stage-01",
        "db-primary",
        "db-replica-1",
        "db-replica-2",
        "db-stage",
        "cache-redis-1",
        "cache-redis-2",
        "queue-kafka-1",
        "queue-kafka-2",
        "queue-kafka-3",
        "search-elastic-1",
        "search-elastic-2",
        "build-runner-1",
        "build-runner-2",
        "build-runner-3",
        "build-runner-4",
        "ci-mac-mini",
        "ci-linux",
        "gpu-trainer-a",
        "gpu-trainer-b",
        "jump-eu",
        "jump-us",
        "bastion",
        "nas-home",
        "pi-garden",
        "pi-kitchen",
        "router-office",
        "mail-relay",
        "vpn-gw",
        "monitoring-grafana",
        "monitoring-prom",
        "logs-loki",
        "backup-vault",
        "dns-1",
        "dns-2",
        "ldap",
        "git-mirror",
        "artifact-store",
        "docs-site",
        "staging-sandbox",
        "dev-box-1",
        "dev-box-2",
        "k8s-node-1",
        "k8s-node-2",
        "k8s-node-3",
        "edge-tokyo",
        "edge-frankfurt",
        "edge-virginia",
        "raspberry-lab",
        "windows-builder",
        "freebsd-jail",
        "legacy-erp",
        "office printer",
        "media-server",
        "home-assistant",
    ];
    assert_eq!(labels.len(), 64);
    let hosts: Vec<Value> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let group = if label.contains("prod") || label.starts_with("db-") {
                json!("Production")
            } else if label.contains("stage") || label.contains("staging") {
                json!("Staging")
            } else if label.starts_with("pi-") || label.contains("lab") {
                json!("Lab")
            } else {
                Value::Null
            };
            let host = if *label == "office printer" {
                "10.0.4.17".to_owned()
            } else {
                format!("{}.example", label.replace(' ', "-"))
            };
            json!({"host_id": format!("h{}", i + 1), "label": label, "host": host, "user": "me",
                "state": "disconnected", "transport": "ssh", "group": group,
                "tags": if *label == "backup-vault" { json!(["zfs", "offsite"]) } else { json!([]) },
                "favorite": *label == "gpu-trainer-b",
                "last_opened_ms": if *label == "ci-linux" { json!(1_766_000_000_000u64) } else { Value::Null }})
        })
        .collect();
    json!(hosts)
}

/// The test cases of the acceptance criterion: two or three typed characters put the intended
/// host first among 64.
#[test]
fn two_or_three_characters_put_the_intended_host_first_among_sixty_four() {
    let mut app = app_with(&sixty_four());
    for (query, first) in [
        ("bas", "bastion"),            // start of the label
        ("nas", "nas-home"),           // start of the label
        ("tok", "edge-tokyo"),         // start of a word
        ("erp", "legacy-erp"),         // start of a word
        ("kit", "pi-kitchen"),         // start of a word
        ("gra", "monitoring-grafana"), // start of a word
        ("vpn", "vpn-gw"),
        ("ld", "ldap"),
        ("db", "db-primary"),       // first of four in Core's order
        ("frk", "edge-frankfurt"),  // letters at the starts of words, in order
        ("gpu", "gpu-trainer-b"),   // tie: the favorite first
        ("ci", "ci-linux"),         // tie: the recently opened first
        ("10.", "office printer"),  // the address
        ("zfs", "backup-vault"),    // a tag
        ("lab", "pi-garden"),       // the group named exactly, in Core order
        ("sta", "staging-sandbox"), // a label start beats "stage" further in
    ] {
        app.query = query.into();
        let shown = items(&app);
        assert_eq!(
            shown.first().map(|item| item.label.as_str()),
            Some(first),
            "{query}: {:?}",
            shown.iter().take(4).map(|i| &i.label).collect::<Vec<_>>()
        );
        assert!(
            shown.iter().all(|item| item.section.title.is_empty()),
            "search results have no captions"
        );
    }
    app.query = "zzq".into();
    assert!(items(&app).is_empty());
}

#[test]
fn an_empty_query_lists_live_favorites_recent_groups_then_saved_each_host_once() {
    let mut hosts = sixty_four();
    // Six recently opened hosts (one is the favorite), and one connected host.
    for (at, when) in [
        (1usize, 9u64),
        (2, 8),
        (3, 7),
        (4, 6),
        (5, 5),
        (6, 4),
        (28, 10),
    ] {
        hosts[at]["last_opened_ms"] = json!(1_766_000_000_000u64 + when);
    }
    hosts[31]["state"] = json!("connected"); // bastion
    let app = app_with(&hosts);
    let all = items(&app);
    assert_eq!(all.len(), 65, "this Mac and every host, once");
    let titles: Vec<&str> = {
        let mut seen: Vec<&str> = Vec::new();
        for item in &all {
            if seen.last() != Some(&item.section.title.as_str()) {
                seen.push(&item.section.title);
            }
        }
        seen
    };
    assert_eq!(
        titles,
        [
            LIVE,
            FAVORITES,
            RECENT,
            "Lab",
            "Production",
            "Staging",
            SAVED
        ]
    );
    let in_section = |title: &str| -> Vec<&str> {
        all.iter()
            .filter(|i| i.section.title == title)
            .map(|i| i.label.as_str())
            .collect()
    };
    assert_eq!(in_section(LIVE), [LOCAL_HOST, "bastion"]);
    assert_eq!(in_section(FAVORITES), ["gpu-trainer-b"]);
    // The favorite is not repeated; the newest five of the rest, newest first.
    assert_eq!(
        in_section(RECENT),
        [
            "web-prod-02",
            "web-prod-03",
            "web-prod-04",
            "web-stage-01",
            "web-stage-02"
        ]
    );
    assert!(in_section("Production").contains(&"db-primary"));
    assert!(!in_section("Production").contains(&"web-prod-02"));
    assert!(in_section(SAVED).contains(&"ci-linux"));
    let mut ids: Vec<_> = all.iter().map(|i| i.id.clone()).collect();
    ids.dedup();
    assert_eq!(ids.len(), 65);
}

#[test]
fn many_hosts_keep_the_popover_inside_the_window_and_the_selection_in_view() {
    let mut app = app_with(&sixty_four());
    app.viewport_size = (1180, 740);
    app.overlay = Overlay::Connections;
    for selected in [0, 30, 64] {
        app.selected = selected;
        let pop = Popover::new(&app, 1180.0, 740.0);
        assert!(pop.panel[1] >= crate::app::scene::TITLE_HEIGHT);
        assert!(pop.panel[1] + pop.panel[3] <= 740.0, "{:?}", pop.panel);
        assert!(
            (pop.first..pop.first + pop.capacity).contains(&selected),
            "{selected} not in view from {} ({})",
            pop.first,
            pop.capacity
        );
    }
}

fn with_saved_host() -> (App, String) {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    let workspace = app.call("workspace.create", json!({"name":"Connections test"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let tab = app.call(
        "tab.create",
        json!({"workspace":workspace,"name":"anchor","argv":["/bin/cat"]}),
    );
    app.focused = tab["pane"].as_str().expect("focused pane").to_owned();
    app.call(
        "host.add",
        json!({"label":"alpha","host":"alpha.example","group":"Lab"}),
    );
    let id = app.call(
        "host.add",
        json!({"label":"beta","host":"beta.example","tags":["db"]}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.reduced_motion = true;
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    (app, id)
}

fn primary() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

#[test]
fn the_favorite_key_marks_the_host_in_core_and_the_selection_follows_it() {
    let (mut app, beta) = with_saved_host();
    app.selected = items(&app)
        .iter()
        .position(|i| i.id.as_deref() == Some(beta.as_str()))
        .unwrap();
    assert_eq!(items(&app)[app.selected].section.title, SAVED);
    // The popover uses the palette's favorite chord, read from Core as it opens.
    assert_eq!(app.palette_favorite_key, "ctrl+d", "the setting's default");
    app.modifiers = ModifiersState::CONTROL;
    app.connections_key(&Key::Character("d".into()), Some("d"));
    app.modifiers = ModifiersState::empty();
    assert!(
        app.query.is_empty(),
        "the chord is not typed into the search"
    );
    let listed = app.call("host.list", json!({"favorite": true}));
    assert_eq!(listed[0]["host_id"], beta.as_str(), "stored by Core");
    let item = &items(&app)[app.selected];
    assert_eq!(item.id.as_deref(), Some(beta.as_str()));
    assert_eq!(item.section.title, FAVORITES);
    // The screen reader offers the same toggle, worded for the state.
    let panel = app.accessible_connections();
    let (node, _, _) = panel
        .rows
        .iter()
        .find(|(_, label, _)| label == "Remove from Favorites: beta")
        .cloned()
        .expect("favorite toggle row");
    assert!(app.accessible_connections_click(accesskit::NodeId(node)));
    assert_eq!(
        app.call("host.list", json!({"favorite": true})),
        json!([]),
        "unmarked again"
    );
    assert_eq!(app.overlay, Overlay::Connections, "the popover stays open");
}

#[test]
fn command_enter_opens_the_selected_saved_host_in_a_new_tab() {
    let (mut app, beta) = with_saved_host();
    let item = items(&app)
        .into_iter()
        .find(|i| i.id.as_deref() == Some(beta.as_str()))
        .unwrap();
    assert_eq!(
        crate::app::connections::open_saved_host_tab_call(&item, "p7"),
        Some((
            "remote.open_session",
            json!({"host_id": beta, "pane": "p7", "placement": "new_tab"})
        ))
    );
    // Dispatch through the real path without starting any process: the anchor pane does not
    // exist, so Core refuses before it would spawn ssh (no test here runs ssh or reads ~/.ssh).
    app.selected = items(&app)
        .iter()
        .position(|i| i.id.as_deref() == Some(beta.as_str()))
        .unwrap();
    app.focused = "missing-pane".into();
    app.modifiers = primary();
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    app.modifiers = ModifiersState::empty();
    assert_eq!(app.overlay, Overlay::None, "the open was dispatched");
    assert_eq!(
        app.notices
            .latest()
            .and_then(|notice| notice.detail.as_deref()),
        Some("remote.open_session failed with code not_found"),
        "Core received remote.open_session and refused the missing anchor"
    );
    // This Mac has no saved profile: the chord does nothing there.
    app.toggle_connections();
    app.selected = 0;
    app.modifiers = primary();
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    app.modifiers = ModifiersState::empty();
    assert_eq!(app.overlay, Overlay::Connections);
}

#[test]
fn accessible_rows_name_the_search_field_section_group_and_favorite() {
    let mut hosts = sixty_four();
    hosts[57]["favorite"] = json!(true); // raspberry-lab, in group Lab
    let mut app = app_with(&hosts);
    app.query.clear();
    let panel = app.accessible_connections();
    assert_eq!(panel.rows[0].1, "Search hosts, groups and tags: ");
    assert!(
        panel
            .rows
            .iter()
            .any(|(_, t, _)| t.starts_with("raspberry-lab, ")
                && t.contains(", favorite")
                && t.contains(", group Lab")
                && t.ends_with(", in Favorites"))
    );
    assert!(
        panel
            .rows
            .iter()
            .any(|(_, t, _)| t == "Add to Favorites: bastion")
    );
    let ids: std::collections::HashSet<_> = panel.rows.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(ids.len(), panel.rows.len(), "node ids are unique");
    app.query = "bas".into();
    assert_eq!(
        app.accessible_connections().rows[0].1,
        "Search hosts, groups and tags: bas"
    );
}

#[test]
fn the_palette_lists_each_saved_host_as_open_ssh_with_the_same_action() {
    let mut app = app_with(&sixty_four());
    app.focused = "p3".into();
    let extras = app.palette_extras();
    let row = extras
        .iter()
        .find(|r| r["name"] == "Open SSH: backup-vault")
        .expect("a row per saved host");
    assert_eq!(row["run"]["action"], "remote.open_session");
    assert_eq!(
        row["run"]["params"],
        json!({"host_id":"h42","pane":"p3","placement":"split","dir":"right"})
    );
    assert_eq!(row["description"], "me@backup-vault.example");
    assert!(
        crate::app::palette::action_matches(row, "offsite"),
        "found by a tag"
    );
    assert_eq!(
        extras
            .iter()
            .filter(|r| r["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("Open SSH: ")))
            .count(),
        64
    );
}

#[test]
fn hosts_from_a_core_without_organisation_fields_still_list() {
    let app = app_with(&json!([
        {"host_id":"h1","label":"old","host":"old.example","state":"disconnected"}
    ]));
    let host = &app.conn.hosts[0];
    assert_eq!(
        (host.favorite, &host.group, host.tags.len()),
        (false, &None, 0)
    );
    assert_eq!(items(&app)[1].section.title, SAVED);
}

#[test]
fn groups_that_differ_only_in_case_are_one_section() {
    let app = app_with(&json!([
        {"host_id":"h1","label":"a","host":"a.example","group":"Prod"},
        {"host_id":"h2","label":"b","host":"b.example","group":"dev"},
        {"host_id":"h3","label":"c","host":"c.example","group":"prod"}
    ]));
    let titles: Vec<(String, String)> = items(&app)
        .into_iter()
        .skip(1)
        .map(|i| (i.label, i.section.title))
        .collect();
    assert_eq!(
        titles,
        [
            ("b".into(), "dev".into()),
            ("a".into(), "Prod".into()),
            ("c".into(), "Prod".into())
        ]
    );
}

#[test]
fn a_changed_palette_favorite_key_is_the_popover_favorite_key_too() {
    let (mut app, beta) = with_saved_host();
    app.call(
        "settings.set",
        json!({"key": "palette.favorite_key", "value": "alt+f"}),
    );
    app.set_overlay(Overlay::None);
    app.toggle_connections();
    assert_eq!(app.palette_favorite_key, "alt+f");
    app.selected = items(&app)
        .iter()
        .position(|i| i.id.as_deref() == Some(beta.as_str()))
        .unwrap();
    app.modifiers = ModifiersState::CONTROL;
    app.connections_key(&Key::Character("d".into()), Some("d"));
    assert_eq!(app.call("host.list", json!({"favorite": true})), json!([]));
    app.modifiers = ModifiersState::ALT;
    app.connections_key(&Key::Character("f".into()), Some("f"));
    app.modifiers = ModifiersState::empty();
    assert_eq!(
        app.call("host.list", json!({"favorite": true}))[0]["host_id"],
        beta.as_str()
    );
}
