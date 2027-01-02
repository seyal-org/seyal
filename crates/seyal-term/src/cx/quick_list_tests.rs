//! The list: sections, the first run, the empty state, long and many names, and the screen
//! reader.

use super::*;

fn dry_run() -> Value {
    let entry = |alias: &str, status: &str, effective: Value| json!({"alias": alias, "status": status, "effective": effective});
    let home = std::env::var("HOME").unwrap_or_default();
    json!({"path": format!("{home}/.ssh/config"), "dry_run": true, "candidates": [
        entry("bastion-eu", "new", json!({"hostname": "bastion.example.com", "user": "me", "port": 22})),
        entry("staging-web", "new", json!({"hostname": "web.staging.example.com", "user": "deploy",
            "port": 22, "proxy_jump": "bastion-eu"})),
        entry("build-runner-1", "new", json!({"hostname": "build-1.example.com", "user": "ci", "port": 2222})),
        {"alias": "old-nas", "status": "skipped", "reason": "ssh could not read this entry"},
    ]})
}

#[test]
fn qc_config_hosts_list_without_a_connection() {
    let machine = rows::local_name(cfg!(target_os = "macos"));
    let mut app = opened_with(Stub::default());
    let first = json!({"names_only": true, "limit": 256});
    assert!(launched(&app).contains(&(IMPORT_DRY_RUN.into(), first)));
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    assert_eq!(
        listed(&app),
        [
            "bastion-eu",
            "staging-web",
            "build-runner-1",
            &format!("# {machine}"),
            machine
        ]
    );
    assert_eq!(
        row(&app, "staging-web").subtitle,
        "deploy@web.staging.example.com \u{b7} through bastion-eu"
    );
    assert_eq!(
        row(&app, "build-runner-1").subtitle,
        "ci@build-1.example.com:2222"
    );
    assert_eq!(row(&app, machine).subtitle, "1 workspace");
    for words in [
        "From your SSH config",
        "~/.ssh/config",
        "Save These Hosts\u{2026}",
        "new tab",
    ] {
        assert!(says(&app, words), "{words}");
    }
    // The note wraps to the card's width, so it is read as its lines together.
    assert!(
        drawn(&app).join(" ").contains("These work now."),
        "{:?}",
        drawn(&app)
    );
    assert!(!says(&app, "go"), "Enter opens a new tab on a first run");
    assert!(acts(&app).is_empty(), "listing asks nothing that connects");
    let pane = app.focused.clone();
    enter(&mut app, ModifiersState::empty());
    // A Return on an alias goes to a pane that already runs it, where Core knows one.
    let want = json!({"text": "bastion-eu", "pane": pane, "placement": "new_tab",
        "reuse": true});
    assert_eq!(acts(&app), [("remote.open_typed".into(), want)]);
}

#[test]
fn the_config_read_runs_off_the_ui_thread() {
    let mut app = opened_with(Stub::default());
    // It was handed to the window's worker, and the card is up without its answer.
    assert!(
        launched(&app)
            .iter()
            .any(|(name, _)| name == IMPORT_DRY_RUN)
    );
    assert!(!sent(&app).iter().any(|(name, _)| name == IMPORT_DRY_RUN));
    assert!(app.overlay == Overlay::QuickConnect);
    assert!(says(&app, "Reading your SSH config\u{2026}"));
    assert!(!says(&app, "No saved hosts"));
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    assert!(!says(&app, "Reading your SSH config\u{2026}"));
    // With saved hosts the config is not read at all.
    let app = opened_with(hosts(&[host("h1", "db", json!({}))]));
    assert!(
        !launched(&app)
            .iter()
            .any(|(name, _)| name == IMPORT_DRY_RUN)
    );
}

#[test]
fn the_empty_state_says_what_to_type() {
    let mut app = opened_with(Stub::default());
    // No config file at all: nothing is reported.
    answer(
        &mut app,
        IMPORT_DRY_RUN,
        json!({"error": {"code": "not_found", "message": "no such file"}}),
    );
    assert!(!says(&app, "no such file"));
    for words in [
        "No saved hosts",
        "Type an address like ",
        "ops@10.0.4.21",
        " above to connect.",
        "Save it afterwards if you\u{2019}ll come back.",
        "Choose an SSH Config File\u{2026}",
    ] {
        assert!(says(&app, words), "{words}");
    }
    // The card ends after its two buttons: no links under them and no key hints.
    for words in ["Manage Connections", "go", "new tab", "split right"] {
        assert!(!says(&app, words), "{words}");
    }
    assert_eq!(
        drawn(&app)
            .iter()
            .filter(|w| *w == "New Host\u{2026}")
            .count(),
        1
    );
    let said = accessible(&app).rows;
    assert!(!said.iter().any(|r| r.1 == "Manage Connections"));
    assert!(!says(&app, rows::local_name(cfg!(target_os = "macos"))));
}

#[test]
fn a_recent_kubernetes_context_opens_with_its_namespace() {
    let labels = json!({"labels": [{"name": "staging", "display": "staging", "color": "#B8892A",
        "protected": false, "contexts": ["staging-eu"]}]});
    let mut app = opened_with(Stub::default().with("connections.environments", labels));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [
            {"context": "staging-eu", "namespace": "payments", "last_ms": 5},
            {"context": "dev", "namespace": null, "last_ms": 4}]}),
    );
    let staging = row(&app, "staging-eu");
    assert_eq!(staging.subtitle, "Kubernetes \u{b7} payments");
    assert_eq!(staging.env.map(|e| e.display), Some("staging".into()));
    assert_eq!(row(&app, "dev").subtitle, "Kubernetes");
    enter(&mut app, ModifiersState::empty());
    let want = json!({"context": "staging-eu", "namespace": "payments", "tab": true});
    // It runs kubectl, so it goes to the worker, once however often Return is pressed.
    enter(&mut app, ModifiersState::empty());
    let asked: Vec<_> = launched(&app)
        .iter()
        .filter(|(name, _)| name == "kube.open_pane")
        .cloned()
        .collect();
    assert_eq!(asked, [("kube.open_pane".to_owned(), want)]);
    assert!(acts(&app).is_empty());
    assert_eq!(app.overlay, Overlay::QuickConnect);
    let refused = json!({"error": {"code": "denied", "message": "no kubectl"}});
    answer(&mut app, "kube.open_pane", refused);
    assert!(says(&app, "no kubectl"), "{:?}", listed(&app));
}

/// The context's own namespace is not sent back to it: Core takes an override only for a
/// context that names its cluster and user.
#[test]
fn a_recent_contexts_own_namespace_is_not_sent() {
    for (own, recent, sent) in [
        (json!("payments"), "payments", Value::Null),
        (Value::Null, "default", Value::Null),
        (json!("payments"), "ledger", json!("ledger")),
        (json!("payments"), "default", json!("default")),
    ] {
        let mut app = opened_with(Stub::default());
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [{"name": "eu", "namespace": own}],
                "recent": [{"context": "eu", "namespace": recent, "last_ms": 5}]}),
        );
        enter(&mut app, ModifiersState::empty());
        let asked = launched(&app)
            .iter()
            .find(|(name, _)| name == "kube.open_pane")
            .map(|(_, params)| params["namespace"].clone());
        assert_eq!(asked, Some(sent), "{own} {recent}");
    }
}

#[test]
fn sections_are_open_now_recent_favorites_without_repeats() {
    let mut app = opened_with(hosts(&[
        host("h1", "open", json!({"last_opened_ms": 9, "favorite": true})),
        host(
            "h2",
            "recent",
            json!({"last_opened_ms": 8, "favorite": true}),
        ),
        host("h3", "star", json!({"favorite": true})),
        host("h4", "plain", json!({"tags": ["zed"]})),
    ]));
    panes_on(&mut app, "h1", "open", &["p1"]);
    let empty = [
        "# Open now",
        "open",
        "# Recent",
        "recent",
        "# Favorites",
        "star",
    ];
    assert_eq!(listed(&app), empty);
    // A search finds the rest too, and only what matches.
    type_in(&mut app, "zed");
    assert_eq!(listed(&app), ["plain"]);
    named(&mut app, NamedKey::Backspace);
    named(&mut app, NamedKey::Backspace);
    named(&mut app, NamedKey::Backspace);
    type_in(&mut app, "example");
    assert_eq!(
        listed(&app),
        [
            "# Open now",
            "open",
            "# Recent",
            "recent",
            "# Favorites",
            "star",
            "plain"
        ]
    );
}

#[test]
fn recent_merges_saved_typed_and_kubernetes_newest_first() {
    let saved: Vec<Value> = (1..=4)
        .map(|i| {
            host(
                &format!("h{i}"),
                &format!("s{i}"),
                json!({"last_opened_ms": i * 10}),
            )
        })
        .collect();
    let typed = json!({"enabled": true, "hosts": [
        {"id": "t1", "display": "typed@a", "last_ms": 35},
        {"id": "t2", "display": "typed@b", "last_ms": 1}]});
    let mut app = opened_with(hosts(&saved).with("host.typed_list", typed));
    answer(
        &mut app,
        "kube.contexts",
        json!({"recent": [{"context": "eu", "last_ms": 25}]}),
    );
    assert_eq!(
        listed(&app),
        ["# Recent", "s4", "typed@a", "s3", "eu", "s2"]
    );
}

#[test]
fn cmd_i_asks_core_for_the_details_view() {
    let mut app = opened_with(hosts(&[host("h1", "db", json!({"favorite": true}))]));
    press(
        &mut app,
        primary_mod(),
        WinitKey::Character("i".into()),
        None,
    );
    let want = json!({"view": "manage", "host_id": "h1", "tab": "details"});
    assert_eq!(acts(&app), [("connections.show".into(), want)]);
}

#[test]
fn favorite_key_toggles_the_host() {
    let chord = json!({"value": "ctrl+d"});
    let stub = hosts(&[host("h1", "db", json!({"favorite": true}))])
        .with("settings.get palette.favorite_key", chord);
    let mut app = opened_with(stub);
    press(
        &mut app,
        ModifiersState::CONTROL,
        WinitKey::Character("d".into()),
        None,
    );
    let want = json!({"host_id": "h1", "favorite": false});
    assert_eq!(acts(&app), [("host.edit".into(), want)]);
    assert!(app.overlay == Overlay::QuickConnect);
}

#[test]
fn the_links_and_a_press_outside() {
    for (hit_at, want) in [
        (Hit::NewHost, json!({"view": "manage", "new_host": true})),
        (Hit::Manage, json!({"view": "manage"})),
        (Hit::SaveThese, json!({"view": "manage", "page": "hosts"})),
    ] {
        let mut app = opened_with(Stub::default());
        hit(&mut app, hit_at);
        assert_eq!(acts(&app), [("connections.show".into(), want)]);
    }
    // A press on a row is Enter on it.
    let mut app = opened_with(hosts(&[host("h1", "db", json!({"favorite": true}))]));
    let at = draw::layout(&app, &items(&app))
        .lines
        .last()
        .map(|(_, r)| [r[0] + 20.0, r[1] + 20.0])
        .expect("a line");
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(at[0] * app.scale),
        f64::from(at[1] * app.scale),
    ));
    click(&mut app);
    assert_eq!(acts(&app)[0].0, "remote.open_session");
}

#[test]
fn hostile_names_are_cleaned_and_fitted() {
    let long = "x".repeat(300);
    let label = format!("a\u{1b}[31m\u{202e}b\n{long}");
    let mut app = opened_with(hosts(&[host(
        "h1",
        "h",
        json!({"label": label, "host": label, "user": label, "favorite": true}),
    )]));
    answer(
        &mut app,
        "kube.contexts",
        json!({"recent": [{"context": label, "namespace": label, "last_ms": 1}]}),
    );
    let room = card(1280.0, 720.0)[2];
    let words = drawn(&app);

    assert!(
        words
            .iter()
            .any(|t| t.starts_with("a [31mb") && t.ends_with('\u{2026}'))
    );
    for text in words {
        assert!(
            !text.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{text:?}"
        );
        assert!(crate::app::kit::text_width(&text, 11.0) <= room, "{text:?}");
    }
}

#[test]
fn fifty_hosts_scroll_and_keep_the_selection_in_view() {
    let list: Vec<Value> = (0..50)
        .map(|i| host(&format!("h{i}"), &format!("node-{i:02}"), json!({})))
        .collect();
    let mut app = opened_with(hosts(&list));
    type_in(&mut app, "node");
    let shown = |app: &App| draw::layout(app, &items(app));
    let first = shown(&app);
    assert!(first.lines.len() < 50 && first.card[1] + first.card[3] <= 720.0);
    for _ in 0..60 {
        named(&mut app, NamedKey::ArrowDown);
        let layout = shown(&app);
        let line = {
            let items = items(&app);
            selected(&app, &items).expect("a row").0
        };
        assert!(layout.lines.iter().any(|(l, _)| *l == line), "line {line}");
    }
    assert_eq!(chosen(&app), Target::Host("h49".into()), "no wrap");
    for _ in 0..60 {
        named(&mut app, NamedKey::ArrowUp);
    }
    assert_eq!(chosen(&app), Target::Host("h0".into()));
    assert_eq!(app.cx.quick.first, 0);
    wheel(&mut app, MouseScrollDelta::LineDelta(0.0, -200.0));
    let end = shown(&app);
    assert_eq!(
        end.lines.last().map(|(l, _)| *l),
        Some(49),
        "stops at the end"
    );
}

#[test]
fn rows_are_announced_with_their_state() {
    let end = json!({"at_ms": now_ms(), "reason": "no_answer", "pane": "p9"});
    let mut app = opened_with(hosts(&[
        host(
            "h1",
            "orders-db",
            json!({"group": "Production", "environment_label": prod(),
            "favorite": true, "forwards_open": 1}),
        ),
        host(
            "h2",
            "gpu-box",
            json!({"group": "Lab", "last_opened_ms": 3, "last_end": end,
            "environment_label": {"name": "dev", "display": "dev", "protected": false}}),
        ),
    ]));
    assert_eq!(
        app.announcement_now(),
        "gpu-box, Lab, dev, likely no answer"
    );
    panes_on(&mut app, "h1", "orders-db", &["p1", "p2"]);
    let panel = accessible(&app);
    assert_eq!(panel.label, "Quick Connect");
    let said: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(said[0], "Quick Connect, search field");
    for words in [
        "Open now, heading",
        "orders-db, Production, prod, protected, 2 panes open, 1 forward, favorite, Go to Pane",
        "gpu-box, Lab, dev, likely no answer, Connect",
        "Retry: gpu-box",
        "Manage Connections",
    ] {
        assert!(said.contains(&words), "{words} in {said:?}");
    }
    // Opening again does not announce the same trouble again.
    app.announce("other".into());
    app.cx_reset_for_test();
    show_quick(&mut app);
    assert_eq!(app.announcement_now(), "other");
    // A screen reader's press on a row is Enter on it.
    let id = panel
        .rows
        .iter()
        .find(|r| r.1.starts_with("gpu-box"))
        .map(|r| r.0);
    accessible_click(&mut app, accesskit::NodeId(id.expect("the row")));
    assert_eq!(acts(&app)[0].0, "remote.open_session");
}

#[test]
fn tab_opens_the_actions_core_lists_for_a_host() {
    let menu = json!({"results": [{"name": "host.edit",
        "row": {"param": "host_id", "title": "Edit Host\u{2026}"}}]});
    let stub = hosts(&[host("h1", "db", json!({"favorite": true}))]).with("actions.search", menu);
    let mut app = opened_with(stub);
    named(&mut app, NamedKey::Tab);
    assert!(app.overlay == Overlay::Palette);
    assert!(
        sent(&app)
            .iter()
            .any(|(n, p)| n == "actions.search" && p["row"] == "host")
    );
}

#[test]
fn hovering_the_row_below_a_typed_host_keeps_it_under_the_pointer() {
    let two = json!({"enabled": true, "hosts": [
        {"id": "t1", "display": "a@x", "last_ms": 9},
        {"id": "t2", "display": "b@x", "last_ms": 8}]});
    let mut app = opened_with(Stub::default().with("host.typed_list", two));
    let list = items(&app);
    let (second, _) = rows::rows(&list)
        .find(|(_, row)| row.title == "b@x")
        .expect("the second");
    let lines = draw::layout(&app, &list).lines;
    let (_, below) = lines
        .into_iter()
        .find(|(l, _)| *l == second)
        .expect("shown");
    let at = [below[0] + 20.0, below[1] + 10.0];
    for dx in [0.0, 1.0] {
        app.cursor_moved(winit::dpi::PhysicalPosition::new(
            f64::from((at[0] + dx) * app.scale),
            f64::from(at[1] * app.scale),
        ));
        hover(&mut app);
        assert_eq!(chosen(&app), Target::Typed("t2".into()));
    }
}

#[test]
fn this_machine_is_named_for_the_platform() {
    assert_eq!(rows::local_name(true), "This Mac");
    assert_eq!(rows::local_name(false), "This computer");
    if cfg!(target_os = "macos") {
        assert_eq!(rows::local_name(true), crate::app::chrome::LOCAL_HOST);
    }
}

#[test]
fn saved_hosts_are_listed_when_no_section_would_show_any() {
    let mut app = opened_with(hosts(&[
        host("h1", "zulu", json!({})),
        host("h2", "Alpha", json!({})),
        host("h3", "mike", json!({})),
    ]));
    assert_eq!(listed(&app), ["# Saved hosts", "Alpha", "mike", "zulu"]);
    // Once something was opened the card is not empty, and the rest wait for a search.
    let opened = [
        host("h1", "zulu", json!({"last_opened_ms": 5})),
        host("h2", "Alpha", json!({})),
    ];
    app = opened_with(hosts(&opened));
    assert_eq!(listed(&app), ["# Recent", "zulu"]);
    // Many of them scroll.
    let many: Vec<Value> = (0..50)
        .map(|i| host(&format!("h{i}"), &format!("node-{i:02}"), json!({})))
        .collect();
    let mut app = opened_with(hosts(&many));
    assert_eq!(listed(&app).len(), 51);
    assert!(draw::layout(&app, &items(&app)).lines.len() < 51);
    for _ in 0..60 {
        named(&mut app, NamedKey::ArrowDown);
    }
    assert_eq!(chosen(&app), Target::Host("h49".into()));
    assert!(app.cx.quick.first > 0);
}

#[test]
fn the_footer_lists_only_keys_the_selected_row_answers() {
    let footer = |app: &App| -> Vec<&'static str> {
        let words = drawn(app);
        ["go", "new tab", "split right", "what it can do", "details"]
            .into_iter()
            .filter(|hint| words.iter().any(|w| w == hint))
            .collect()
    };
    let all = ["go", "new tab", "split right", "what it can do", "details"];
    let app = opened_with(hosts(&[host("h1", "db", json!({}))]));
    assert_eq!(footer(&app), all);

    let app = opened_with(Stub::default().with("host.typed_list", typed()));
    assert_eq!(footer(&app), all[..3]);

    let mut app = opened_with(Stub::default());
    assert!(footer(&app).is_empty(), "nothing to select");
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    assert_eq!(footer(&app), ["new tab", "split right"], "a config host");
    for _ in 0..5 {
        named(&mut app, NamedKey::ArrowDown);
    }
    assert_eq!(chosen(&app), Target::Local);
    assert_eq!(footer(&app), ["go"]);

    let mut app = opened_with(Stub::default());
    no_contexts(&mut app);
    type_in(&mut app, "deploy@10.0.4.41");
    answer(&mut app, "host.read_address", address("deploy@10.0.4.41"));
    assert_eq!(footer(&app), all[..3]);
    named(&mut app, NamedKey::ArrowDown);
    assert_eq!(footer(&app), ["go"], "Save as Host only opens the view");
}

#[test]
fn an_address_a_listed_host_already_is_gets_no_connect_rows() {
    let parts = |text: &str, user: Option<&str>, host: &str, port: Option<u16>| json!({"kind": "address", "display": text, "user": user, "host": host, "port": port});
    let saved = json!({"favorite": true, "host": "10.0.4.31", "user": "ops", "port": 2222});
    for (text, user, port, offered) in [
        ("10.0.4.31", None, None, false),
        ("ops@10.0.4.31", Some("ops"), None, false),
        ("ops@10.0.4.31:2222", Some("ops"), Some(2222), false),
        ("root@10.0.4.31", Some("root"), None, true),
        ("10.0.4.31:22", None, Some(22), true),
    ] {
        let mut app = opened_with(hosts(&[host("h1", "api", saved.clone())]));
        type_in(&mut app, "10.0.4.31");
        answer(
            &mut app,
            "host.read_address",
            parts(text, user, "10.0.4.31", port),
        );
        let rows = listed(&app);
        assert_eq!(
            rows.iter().any(|r| r.starts_with("Connect to")),
            offered,
            "{text}"
        );
        assert_eq!(
            rows.contains(&"Save as Host\u{2026}".to_owned()),
            offered,
            "{text}"
        );
    }
    // A typed host, as board 3 shows it.
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "deploy@10.0.4.40",
        "user": "deploy", "host": "10.0.4.40", "last_ms": 1}]});
    let mut app = opened_with(Stub::default().with("host.typed_list", entry));
    type_in(&mut app, "10.0.4.40");
    answer(
        &mut app,
        "host.read_address",
        parts("10.0.4.40", None, "10.0.4.40", None),
    );
    assert_eq!(listed(&app), ["# Recent", "deploy@10.0.4.40"]);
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

/// CONN-003: two or three typed characters put the intended host first among 64.
#[test]
fn two_or_three_characters_put_the_intended_host_first_among_sixty_four() {
    let Value::Array(all) = sixty_four() else {
        unreachable!("a list");
    };
    let mut app = opened_with(hosts(&all));
    let mut wrong = Vec::new();
    for (query, first) in [
        ("bas", "bastion"),
        ("nas", "nas-home"),
        ("tok", "edge-tokyo"),
        // Letters at the starts of words, in order.
        ("frk", "edge-frankfurt"),
        // A name that starts with it beats "stage" further in.
        ("sta", "staging-sandbox"),
        ("erp", "legacy-erp"),
        ("kit", "pi-kitchen"),
        ("gra", "monitoring-grafana"),
        ("vpn", "vpn-gw"),
        ("ld", "ldap"),
        ("db", "db-primary"),
        ("gpu", "gpu-trainer-b"),
        ("ci", "ci-linux"),
        ("10.", "office printer"),
        ("zfs", "backup-vault"),
        ("lab", "pi-garden"),
    ] {
        app.cx.quick.field = query.to_owned();
        let shown = listed(&app);
        let got = shown.iter().find(|title| !title.starts_with('#'));
        if got.map(String::as_str) != Some(first) {
            wrong.push(format!("{query}: {:?}", &shown[..shown.len().min(4)]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn config_reads(app: &App) -> usize {
    launched(app)
        .iter()
        .filter(|(name, _)| name == IMPORT_DRY_RUN)
        .count()
}

#[test]
fn typing_finds_config_hosts_beside_saved_ones_and_reads_at_most_every_five_minutes() {
    let mut app = opened_with(hosts(&[host("h1", "bastion", json!({"favorite": true}))]));
    assert_eq!(config_reads(&app), 0, "not on opening");
    type_in(&mut app, "b");
    type_in(&mut app, "u");
    assert_eq!(config_reads(&app), 1, "not for each key");
    let mut reply = dry_run();
    reply["candidates"]
        .as_array_mut()
        .expect("candidates")
        .push(json!({"alias": "bulk", "status": "already_saved", "effective": {}}));
    answer(&mut app, IMPORT_DRY_RUN, reply.clone());
    // Only what no saved host stands for, under its caption.
    assert_eq!(listed(&app), ["build-runner-1"]);
    assert!(says(&app, "From your SSH config") && !says(&app, "Reading your SSH config\u{2026}"));
    named(&mut app, NamedKey::Backspace);
    assert_eq!(
        listed(&app),
        [
            "# Favorites",
            "bastion",
            "bastion-eu",
            "staging-web",
            "build-runner-1"
        ]
    );
    // With nothing typed, nothing changes.
    named(&mut app, NamedKey::Backspace);
    assert_eq!(listed(&app), ["# Favorites", "bastion"]);
    // Opening again uses what was read.
    app.cx_reset_for_test();
    show_quick(&mut app);
    type_in(&mut app, "build");
    assert_eq!(config_reads(&app), 1);
    assert_eq!(listed(&app), ["build-runner-1"]);
    let pane = app.focused.clone();
    enter(&mut app, ModifiersState::empty());
    // A Return on an alias goes to a pane that already runs it, where Core knows one.
    let want = json!({"text": "build-runner-1", "pane": pane, "placement": "new_tab",
        "reuse": true});
    assert_eq!(acts(&app), [("remote.open_typed".into(), want)]);
    // An old read is made again, and its failure shows nothing.
    show_quick(&mut app);
    app.cx.quick.config_at = Instant::now().checked_sub(Duration::from_secs(301));
    type_in(&mut app, "b");
    assert_eq!(config_reads(&app), 2);
    let failed = json!({"error": {"code": "unavailable", "message": "ssh did not run"}});
    answer(&mut app, IMPORT_DRY_RUN, failed);
    assert!(!says(&app, "ssh did not run") && !says(&app, "From your SSH config"));
}

#[test]
fn an_ssh_pill_lists_config_hosts_too() {
    let mut app = opened_with(ssh_pill(hosts(&[host("h1", "bastion", json!({}))])));
    pill_in(&mut app, "ssh");
    type_in(&mut app, "stag");
    assert_eq!(config_reads(&app), 1);
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    assert!(listed(&app).contains(&"staging-web".to_owned()));
    assert!(says(&app, "From your SSH config"));
}

#[test]
fn opening_checks_the_hosts_that_look_connected() {
    let app = opened_with(hosts(&[
        host("h1", "up", json!({"state": "connected"})),
        host("h2", "down", json!({})),
    ]));
    let asked: Vec<&Value> = launched(&app)
        .iter()
        .filter(|(name, _)| name == "host.status")
        .map(|(_, params)| params)
        .collect();
    assert_eq!(asked, [&json!({"host_id": "h1"})]);
    assert!(!sent(&app).iter().any(|(name, _)| name == "host.status"));
}

#[test]
fn letters_of_a_name_do_not_hide_the_connect_row() {
    let mut app = opened_with(ssh_pill(hosts(&[host("h1", "edge-frankfurt", json!({}))])));
    pill_in(&mut app, "ssh");
    type_in(&mut app, "frk");
    answer(&mut app, "host.read_address", address("frk"));
    let shown = listed(&app);
    assert!(shown.contains(&"edge-frankfurt".to_owned()), "{shown:?}");
    assert!(shown.iter().any(|row| row.contains("frk")), "{shown:?}");
}

/// Core names `ssh` as a word that becomes a pill.
fn ssh_pill(stub: Stub) -> Stub {
    let words = json!({"scopes": [{"id": "ssh", "words": ["ssh"]}]});
    stub.with("palette.scopes", words)
}

/// What Core reads `text` as: `[user@]host`.
fn read_of(text: &str) -> Value {
    let (user, host) = match text.split_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, text),
    };
    json!({"kind": "address", "display": text, "user": user, "host": host})
}

fn saved(id: &str, label: &str, host: &str) -> Value {
    json!({"host_id": id, "label": label, "host": host, "user": "deploy", "favorite": true,
        "state": "disconnected"})
}

/// The saved `.41` must never take the Return meant for a `.4` typed in full, and `api-1` must
/// not give way to an open `api-10`; in the card and under the `SSH \u{203a}` pill.
#[test]
fn return_never_opens_another_machine_than_one_typed_in_full() {
    let fleet = [
        saved("h41", "web", "10.0.4.41"),
        saved("h10", "api-10", "api-10.example"),
        saved("h1", "api-1", "api-1.example"),
    ];
    for pill in [false, true] {
        let open = |text: &str, read: bool| {
            let mut app = opened_with(ssh_pill(hosts(&fleet)));
            no_contexts(&mut app);
            panes_on(&mut app, "h10", "api-10", &["p10"]);
            if pill {
                pill_in(&mut app, "ssh");
                assert!(app.scopes.pilled());
            }
            if read {
                let stub = app.cx.quick.stub.as_mut().expect("stub");
                stub.replies
                    .insert("host.read_address".into(), Ok(read_of(text)));
            }
            type_in(&mut app, text);
            app
        };
        let ran = |app: &mut App| -> Vec<(String, Value)> {
            enter(app, ModifiersState::empty());
            acts(app)
        };
        // A full address no listed host equals: what was typed is opened.
        for text in ["deploy@10.0.4.4", "root@10.0.4.41"] {
            let mut app = open(text, true);
            assert_eq!(chosen(&app), Target::Connect(text.into()), "{text} {pill}");
            let ran = ran(&mut app);
            assert_eq!(ran[0].0, "remote.open_typed", "{text}");
            assert_eq!(ran[0].1["text"], text);
        }
        // Until the address is read, Return does nothing rather than take a partial match.
        let mut app = open("deploy@10.0.4.4", false);
        assert!(ran(&mut app).is_empty(), "{pill}");
        assert_eq!(app.overlay, Overlay::QuickConnect);
        // The host named exactly, by name or address, wins over an open longer one.
        for (text, host) in [
            ("api-1", "h1"),
            ("API-1", "h1"),
            ("deploy@10.0.4.41", "h41"),
            ("10.0.4.41", "h41"),
        ] {
            let mut app = open(text, true);
            config_read(&mut app);
            assert_eq!(chosen(&app), Target::Host(host.into()), "{text} {pill}");
        }
        // Some letters of names still take the first match.
        let app = open("api", true);
        assert_eq!(chosen(&app), Target::Host("h10".into()), "{pill}");
    }
}

#[test]
fn the_palettes_host_rows_never_lead_with_another_machine() {
    let fleet = [
        saved("h41", "web", "10.0.4.41"),
        saved("h10", "api-10", "api-10.example"),
        saved("h1", "api-1", "api-1.example"),
    ];
    let titled = |text: &str| -> Vec<String> {
        let mut app = opened_with(ssh_pill(hosts(&fleet)));
        panes_on(&mut app, "h10", "api-10", &["p10"]);
        no_contexts(&mut app);
        app.cx_reset_for_test();
        app.set_overlay(Overlay::Palette);
        app.query = text.to_owned();
        let mut rows = Vec::new();
        app.scopes_decorate(&mut rows);
        rows.iter()
            .filter_map(|r| r["title"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(titled("api-1")[0], "api-1");
    assert!(titled("deploy@10.0.4.4").is_empty());
    assert_eq!(titled("deploy@10.0.4.41"), ["web"]);
    assert_eq!(titled("api")[0], "api-10");
}

#[test]
fn hosts_that_cannot_be_read_are_not_an_empty_card() {
    let mut stub = Stub::default();
    stub.replies.insert(
        "host.list".into(),
        Err(ErrorBody::new("busy", "the service is busy")),
    );
    let mut app = opened_with(stub);
    assert!(says(
        &app,
        "Could not read your saved hosts: the service is busy"
    ));
    assert!(!says(&app, "No saved hosts"));
    assert_eq!(config_reads(&app), 0, "nothing says there is no saved host");
    // Read again once due.
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    let found = json!([host("h1", "db", json!({}))]);
    stub.replies.insert("host.list".into(), Ok(found));
    app.cx_tick(Instant::now() + Duration::from_secs(3));
    assert_eq!(listed(&app), ["# Saved hosts", "db"]);
    // A later failure keeps what was read.
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    let gone = ErrorBody::new("unavailable", "gone");
    stub.replies.insert("host.list".into(), Err(gone));
    app.cx_reset_for_test();
    show_quick(&mut app);
    assert_eq!(listed(&app), ["# Saved hosts", "db"]);
    assert!(says(&app, "Could not read your saved hosts: gone"));
}

#[test]
fn an_address_the_busy_service_did_not_read_is_read_on_the_next_tick() {
    let mut stub = Stub::default();
    stub.replies.insert(
        "host.read_address".into(),
        Err(ErrorBody::new("busy", "busy")),
    );
    let mut app = opened_with(stub);
    no_contexts(&mut app);
    type_in(&mut app, "deploy@10.0.4.4");
    assert!(listed(&app).is_empty());
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty());
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies
        .insert("host.read_address".into(), Ok(read_of("deploy@10.0.4.4")));
    app.cx_tick(Instant::now() + Duration::from_secs(1));
    assert_eq!(chosen(&app), Target::Connect("deploy@10.0.4.4".into()));
}

#[test]
fn the_palettes_host_rows_lead_with_the_best_match() {
    let fleet = [
        saved("h9", "my-web", "10.0.0.9"),
        saved("h1", "web-1", "10.0.0.1"),
    ];
    let mut app = opened_with(ssh_pill(hosts(&fleet)));
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.query = "web".to_owned();
    let mut rows = Vec::new();
    app.scopes_decorate(&mut rows);
    assert_eq!(rows[0]["title"], "web-1");
}

#[test]
fn return_in_the_same_batch_as_the_text_opens_exactly_what_was_typed() {
    let mut stub = Stub::default();
    stub.replies
        .insert("host.read_address".into(), Ok(read_of("h0.example")));
    let mut app = opened_with(stub);
    type_in(&mut app, "h0.example");
    enter(&mut app, ModifiersState::empty());
    let ran = acts(&app);
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].0, "remote.open_typed");
    assert_eq!(ran[0].1["text"], "h0.example");
}

/// The busy service reads the text a moment later: the Return waits for that text and no other.
#[test]
fn a_return_that_has_to_wait_is_kept_for_that_text_only() {
    let busy = || Err(ErrorBody::new("busy", "busy"));
    let later = || Instant::now() + Duration::from_secs(1);
    let typed = || {
        let mut stub = Stub::default();
        stub.replies.insert("host.read_address".into(), busy());
        let mut app = opened_with(stub);
        type_in(&mut app, "h0.example");
        enter(&mut app, ModifiersState::empty());
        app
    };
    let answered = |app: &mut App, text: &str| {
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies
            .insert("host.read_address".into(), Ok(read_of(text)));
        app.cx_tick(later());
    };
    let mut app = typed();
    answered(&mut app, "h0.example");
    assert_eq!(acts(&app).len(), 1);
    assert_eq!(acts(&app)[0].1["text"], "h0.example");
    app.cx_tick(later());
    assert_eq!(acts(&app).len(), 1, "once");
    // An edit, a move or Esc takes it back.
    let mut app = typed();
    type_in(&mut app, "x");
    answered(&mut app, "h0.examplex");
    assert!(acts(&app).is_empty());
    let mut app = typed();
    named(&mut app, NamedKey::ArrowDown);
    answered(&mut app, "h0.example");
    assert!(acts(&app).is_empty());
    let mut app = typed();
    named(&mut app, NamedKey::Escape);
    answered(&mut app, "h0.example");
    assert!(acts(&app).is_empty());
}

/// Core knows a saved host by more than the row shows (its ssh alias), and says which host the
/// text is. A host's own name still wins, and a context named exactly beats a longer host name.
#[test]
fn the_host_core_recognises_and_a_context_named_in_full_beat_a_partial_name() {
    let tagged = |id: &str, label: &str, host: &str, user: Value| {
        json!({"host_id": id, "label": label, "host": host, "user": user, "tags": ["db1"],
            "favorite": true, "state": "disconnected"})
    };
    let opened = |fleet: &[Value], text: &str, saved: &str| {
        let mut reply = read_of(text);
        reply["saved_host_id"] = json!(saved);
        let mut stub = hosts(fleet);
        stub.replies.insert("host.read_address".into(), Ok(reply));
        let mut app = opened_with(stub);
        type_in(&mut app, text);
        config_read(&mut app);
        app
    };
    let fleet = [
        tagged("h1", "db1-replica", "10.0.0.1", json!("deploy")),
        tagged("h2", "orders", "10.0.0.2", json!("deploy")),
    ];
    let app = opened(&fleet, "db1", "h2");
    assert_eq!(chosen(&app), Target::Host("h2".into()));
    // The name the text equals wins over the host Core matched by its address.
    let named = [
        saved("h3", "cache", "10.0.0.3"),
        saved("h4", "web", "cache"),
    ];
    let app = opened(&named, "cache", "h4");
    assert_eq!(chosen(&app), Target::Host("h3".into()));
    // Typed with a user the saved host does not sign in as: that host is not what was typed.
    let other = [tagged("h5", "db1-replica", "10.0.0.5", Value::Null)];
    let app = opened(&other, "root@10.0.0.5", "h5");
    assert_eq!(chosen(&app), Target::Connect("root@10.0.0.5".into()));

    let mut app = opened_with(hosts(&[saved("h6", "prod-db", "10.0.0.6")]));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "prod", "namespace": null, "last_ms": 5}]}),
    );
    type_in(&mut app, "prod");
    assert!(matches!(chosen(&app), Target::Kube { context, .. } if context == "prod"));
}

/// Return must not start to mean something else after the card is on screen.
#[test]
fn contexts_that_arrive_late_do_not_move_the_default_of_an_untouched_card() {
    let mut app = opened_with(hosts(&[saved("h1", "bastion", "10.0.0.1")]));
    assert_eq!(chosen(&app), Target::Host("h1".into()));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "prod", "namespace": null, "last_ms": 5}]}),
    );
    assert!(
        listed(&app).iter().any(|l| l == "prod"),
        "{:?}",
        listed(&app)
    );
    assert_eq!(chosen(&app), Target::Host("h1".into()));
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app)[0].0, "remote.open_session");
}

/// ssh takes a user as it is written and a host without regard to case: `Root@h` is not
/// `root@h`, whether the row is saved, typed before or from the SSH config.
#[test]
fn a_typed_user_that_differs_in_any_way_never_selects_the_host() {
    let at = |id: &str, label: &str, host: &str| {
        json!({"host_id": id, "label": label, "host": host, "user": "root", "favorite": true,
            "state": "disconnected"})
    };
    let typed_before = json!({"enabled": true, "hosts": [
        {"id": "t1", "display": "root@typed.example", "user": "root", "host": "typed.example",
         "last_ms": 5}]});
    let open = |fleet: &[Value], text: &str| {
        let mut stub = hosts(fleet).with("host.typed_list", typed_before.clone());
        stub.replies
            .insert("host.read_address".into(), Ok(read_of(text)));
        let mut app = opened_with(stub);
        no_contexts(&mut app);
        type_in(&mut app, text);
        app
    };
    let fleet = [
        at("h1", "box", "h.example"),
        at("h2", "ops@two", "two.example"),
    ];
    for text in ["Root@h.example", "ROOT@typed.example"] {
        let app = open(&fleet, text);
        assert_eq!(chosen(&app), Target::Connect(text.into()), "{text}");
    }
    // A name with a user in it is still not that user; it is also a name, so the person says.
    let app = open(&fleet, "ops@two");
    assert_eq!(default_of(&app), None);
    let shown = listed(&app);
    for want in ["ops@two", "Connect to ops@two"] {
        assert!(shown.iter().any(|r| r == want), "{want}: {shown:?}");
    }
    let mut app = open(&fleet, "root@H.Example");
    config_read(&mut app);
    assert_eq!(chosen(&app), Target::Host("h1".into()));
    // A config host.
    let mut app = opened_with(Stub::default());
    no_contexts(&mut app);
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    let text = "Me@bastion.example.com";
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies
        .insert("host.read_address".into(), Ok(read_of(text)));
    type_in(&mut app, text);
    assert_eq!(chosen(&app), Target::Connect(text.into()));

    // The palette's rows.
    let mut app = opened_with(ssh_pill(hosts(&fleet)));
    no_contexts(&mut app);
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.query = "Root@h.example".to_owned();
    let mut rows = Vec::new();
    app.scopes_decorate(&mut rows);
    assert!(rows.is_empty(), "{rows:?}");
}

/// A row read from the file `remote.ssh_config_path` names opens with that file: its alias in
/// the default config can be another machine.
#[test]
fn a_row_of_another_config_file_opens_with_that_file() {
    for path in [
        "/srv/team/ssh_config",
        "/srv/my configs/o'brien \"x\" $y/~/config",
    ] {
        let mut app = opened_with(Stub::default());
        let mut reply = dry_run();
        reply["path"] = json!(path);
        answer(&mut app, IMPORT_DRY_RUN, reply);
        // Choosing the row, not typing: the second host of the list.
        named(&mut app, NamedKey::ArrowDown);
        enter(&mut app, ModifiersState::empty());
        let ran = acts(&app);
        assert_eq!(ran[0].0, "remote.open_typed");
        let text = ran[0].1["text"].as_str().expect("text").to_owned();
        // Core's own reader gets the very file and alias back.
        let read = app
            .rt
            .call("host.read_address", json!({"text": text}))
            .unwrap_or_else(|e| panic!("{text}: {}", e.message));
        assert_eq!(read["config_file"], json!(path), "{text}");
        assert_eq!(read["host"], "staging-web", "{text}");
    }
}

fn remembered(replay: Value) -> Value {
    let mut entry = json!({"id": "t1", "display": "deploy@old.example", "user": "deploy",
        "host": "old.example", "other_options": true, "last_ms": 5});
    if !replay.is_null() {
        entry["replay"] = replay;
    }
    json!({"enabled": true, "hosts": [entry]})
}

/// An entry whose line cannot be run again as it was stays listed and says why; Return puts its
/// address in the field, for the person to decide. In the card and under the `SSH \u{203a}` pill.
#[test]
fn an_entry_that_cannot_be_replayed_fills_the_field_instead_of_connecting() {
    // An absent answer with other options is not a yes.
    for replay in [json!(false), Value::Null] {
        for pill in [false, true] {
            let stub =
                ssh_pill(Stub::default().with("host.typed_list", remembered(replay.clone())));
            let mut app = opened_with(stub);
            if pill {
                pill_in(&mut app, "ssh");
                type_in(&mut app, "old");
            }
            let entry = row(&app, "deploy@old.example");
            assert_eq!(
                entry.selected_subtitle.as_deref(),
                Some("Typed \u{b7} Used other ssh options"),
                "{replay} {pill}"
            );
            enter(&mut app, ModifiersState::empty());
            assert!(acts(&app).is_empty(), "{:?}", acts(&app));
            assert_eq!(app.overlay, Overlay::QuickConnect);
            assert_eq!(app.cx.quick.field, "deploy@old.example");
        }
    }
    // Options that change nothing about where it goes leave it one press away.
    let stub = Stub::default().with("host.typed_list", remembered(json!(true)));
    let mut app = opened_with(stub);
    let entry = row(&app, "deploy@old.example");
    assert_eq!(
        entry.selected_subtitle.as_deref(),
        Some("Typed \u{b7} used other options")
    );
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app)[0].1["typed_id"], "t1");
}

/// The filled field then connects to what it says, and only that.
#[test]
fn a_filled_address_connects_as_typed() {
    let mut stub = Stub::default().with("host.typed_list", remembered(json!(false)));
    stub.replies.insert(
        "host.read_address".into(),
        Ok(read_of("deploy@old.example")),
    );
    let mut app = opened_with(stub);
    enter(&mut app, ModifiersState::empty());
    config_read(&mut app);
    assert_eq!(chosen(&app), Target::Connect("deploy@old.example".into()));
    enter(&mut app, ModifiersState::empty());
    let ran = acts(&app);
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].1["text"], "deploy@old.example");
}

/// A line is run whole or not at all: never the part of it that fitted.
#[test]
fn a_long_line_is_kept_whole_and_past_the_limit_says_so_and_runs_nothing() {
    let line = |n: usize| {
        let head = "ssh ops@long.example echo ";
        format!("{head}{}", "x".repeat(n - head.len()))
    };
    let typed_in = |text: &str| {
        let mut stub = Stub::default();
        stub.replies.insert(
            "host.read_address".into(),
            Ok(
                json!({"kind": "command", "display": "ops@long.example", "user": "ops",
                "host": "long.example", "remote_command": true}),
            ),
        );
        let mut app = opened_with(stub);
        app.cx_text(text);
        app
    };
    for n in [600, 4096] {
        let mut app = typed_in(&line(n));
        enter(&mut app, ModifiersState::empty());
        assert_eq!(acts(&app)[0].1["text"], line(n), "{n}");
    }
    let mut app = typed_in(&line(4097));
    assert_eq!(app.cx.quick.field, line(4097), "kept as it came");
    assert!(says(&app, "Too long: shorten it to 4096 bytes or less."));
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty());
    assert!(
        sent(&app).iter().all(|(n, p)| n != "host.read_address"
            || p["text"].as_str().is_some_and(|t| t.len() <= 4096))
    );
    // Shortened, it is a line again.
    named(&mut app, NamedKey::Backspace);
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app)[0].1["text"], line(4096));

    // The palette's query, pilled or not.
    let mut app = opened_with(Stub::default());
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.push_palette_query(&line(4097));
    app.refilter();
    app.settle_palette();
    assert_eq!(app.query, line(4097));
    assert!(
        app.filtered.iter().all(|r| r["available"] == false),
        "{:?}",
        app.filtered
    );
    assert!(
        app.filtered[0]["title"]
            .as_str()
            .expect("title")
            .starts_with("Too long")
    );
    named(&mut app, NamedKey::Enter);
    assert!(acts(&app).is_empty());
    assert_eq!(app.overlay, Overlay::Palette);
}

/// Each reply belongs to the card that asked: an earlier card's refused pane or config read is
/// not shown on this one.
#[test]
fn a_late_reply_of_an_earlier_card_is_not_shown_on_this_one() {
    let stale = |mut reply: Value, owner: &str| {
        reply["cx_asked"] = crate::app::cx::requests::tag(owner, 0);
        reply
    };
    let mut app = opened_with(Stub::default());
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "dev", "namespace": null, "last_ms": 4}]}),
    );
    app.cx.quick.picked = Some(Target::Kube {
        context: "dev".into(),
        namespace: None,
    });
    enter(&mut app, ModifiersState::empty());
    let refused = json!({"error": {"code": "denied", "message": "earlier refusal"}});
    app.cx_answered("kube.open_pane", &stale(refused, "quick-kube"));
    assert!(!says(&app, "earlier refusal"));
    // The config read the card waits for is its own; another surface's is not taken for it.
    let other = stale(dry_run(), "panel");
    app.cx_answered(IMPORT_DRY_RUN, &other);
    assert!(!says(&app, "From your SSH config"));
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    assert!(says(&app, "From your SSH config"));
}

/// The window's own prefill stays in the window: Core's event reaches every reader, and Core
/// refuses text that is not a plain search or a clean address.
#[test]
fn what_the_window_prefills_is_never_sent_to_core() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    let line = "ssh -o ProxyCommand=nc-helper ops@h.example";
    for view in ["quick", "manage"] {
        app.cx_ask(json!({"view": view, "new_host": view == "manage", "text": line}));
        assert_eq!(
            app.cx.request.as_ref().and_then(|r| r.text.as_deref()),
            Some(line),
            "{view}"
        );
        app.cx_reset_for_test();
    }
    let events = app
        .rt
        .call("events.poll", json!({"after": 0}))
        .expect("events");
    let shown: Vec<&Value> = events
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["kind"] == "connections.show")
        .collect();
    assert_eq!(shown.len(), 2, "{events}");
    assert!(!events.to_string().contains("nc-helper"), "{events}");
}

/// With no row to stand on, `Tab` goes round the card's own controls, and each says it has the
/// keyboard and answers to Return and Space.
#[test]
fn tab_reaches_every_control_of_a_card_with_no_row() {
    let focused = |app: &App| {
        app.cx_accessible()
            .rows
            .into_iter()
            .filter(|r| r.2)
            .map(|r| r.1)
            .collect::<Vec<_>>()
    };
    let tab = |app: &mut App, back: bool| {
        let mods = if back {
            ModifiersState::SHIFT
        } else {
            ModifiersState::empty()
        };
        press(app, mods, WinitKey::Named(NamedKey::Tab), None);
    };
    // Nothing saved and nothing in the config.
    let empty = || {
        let mut app = opened_with(Stub::default());
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
        app
    };
    let mut app = empty();
    for want in [
        "New Host\u{2026}",
        "Choose an SSH Config File\u{2026}",
        "New Host\u{2026}",
    ] {
        tab(&mut app, false);
        assert_eq!(focused(&app), [want]);
    }
    tab(&mut app, true);
    assert_eq!(focused(&app), ["Choose an SSH Config File\u{2026}"]);
    for key in [NamedKey::Enter, NamedKey::Space] {
        let mut app = empty();
        tab(&mut app, false);
        named(&mut app, key);
        let asked = sent(&app).iter().rfind(|(n, _)| n == "connections.show");
        assert_eq!(
            asked.map(|a| a.1["new_host"].clone()),
            Some(json!(true)),
            "{key:?}"
        );
    }
    // A search that finds nothing has the links under it.
    let mut app = opened_with(hosts(&[host("h1", "db", json!({}))]));
    type_in(&mut app, "zz zz");
    for want in [
        "New Connection\u{2026}",
        "Manage Connections",
        "New Connection\u{2026}",
    ] {
        tab(&mut app, false);
        assert_eq!(focused(&app), [want]);
    }
    // Typing takes the keyboard back.
    type_in(&mut app, "z");
    assert!(focused(&app).iter().all(|f| f != "New Connection\u{2026}"));
}

// ---------------------------------------------------------------- names and lengths

/// The card, or the `SSH` pill, with `text` typed and read.
/// The config read a search starts answers: a name in another case is taken only then.
fn config_read(app: &mut App) {
    answer(app, IMPORT_DRY_RUN, json!({"candidates": []}));
    // The recent contexts too: either could hold the exact name.
    if app.cx.quick.awaiting_contexts.is_some() {
        answer(app, "kube.contexts", json!({"contexts": [], "recent": []}));
    }
}

fn typed_into(stub: Stub, pill: bool, text: &str) -> App {
    let mut app = opened_with(ssh_pill(stub));
    if pill {
        pill_in(&mut app, "ssh");
    }
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies
        .insert("host.read_address".into(), Ok(read_of(text)));
    type_in(&mut app, text);
    app
}

fn default_of(app: &App) -> Option<Target> {
    let list = items(app);
    selected(app, &list).map(|(_, row)| row.target.clone())
}

/// Exact names against near ones.
#[path = "quick_list_exact_tests.rs"]
mod exact;
/// Names told apart, lengths and pastes.
#[path = "quick_list_names_tests.rs"]
mod names;
/// The remembered entry goes after saving only when the host keeps its route: an imported host
/// keeps its alias, not the address the alias resolves to.
#[test]
fn an_imported_host_keeps_a_remembered_alias_and_not_its_address() {
    let row = json!({"host_id": "w", "label": "web", "host": "10.0.0.9", "ssh_alias": "web"});
    let entry = |host: &str| {
        let list = json!({"enabled": true, "hosts": [
            {"id": "t1", "display": host, "host": host, "replay": true, "last_ms": 5}]});
        rows::typed_from(&list).remove(0)
    };
    assert!(entry("web").all_kept_by(&row));
    assert!(!entry("10.0.0.9").all_kept_by(&row));
}

/// The config read in pages.
#[path = "quick_list_pages_tests.rs"]
mod pages;
