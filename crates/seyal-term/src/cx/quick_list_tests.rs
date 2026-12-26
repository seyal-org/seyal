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
    assert!(launched(&app).contains(&(IMPORT_DRY_RUN.into(), json!({}))));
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
        "These work now. Save them to add groups, labels and forwards.",
        "Save These Hosts\u{2026}",
        "new tab",
    ] {
        assert!(says(&app, words), "{words}");
    }
    assert!(!says(&app, "go"), "Enter opens a new tab on a first run");
    assert!(acts(&app).is_empty(), "listing asks nothing that connects");
    let pane = app.focused.clone();
    enter(&mut app, ModifiersState::empty());
    let want = json!({"text": "bastion-eu", "pane": pane, "placement": "new_tab"});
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
    assert_eq!(acts(&app), [("kube.open_pane".into(), want)]);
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
    app.cx_close();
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
    app.cx_close();
    show_quick(&mut app);
    type_in(&mut app, "build");
    assert_eq!(config_reads(&app), 1);
    assert_eq!(listed(&app), ["build-runner-1"]);
    let pane = app.focused.clone();
    enter(&mut app, ModifiersState::empty());
    let want = json!({"text": "build-runner-1", "pane": pane, "placement": "new_tab"});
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
    type_in(&mut app, "ssh ");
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
    type_in(&mut app, "ssh ");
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
