use super::*;

/// An exact name wins; one that differs only in case counts only when it is the only one; with
/// two, Return does nothing.
#[test]
fn saved_hosts_that_differ_only_in_case_are_never_picked_for_each_other() {
    let fleet = [
        saved("h1", "Web", "a.example"),
        saved("h2", "web", "b.example"),
    ];
    for pill in [false, true] {
        for (text, want) in [("Web", Some("h1")), ("web", Some("h2")), ("WEB", None)] {
            let mut app = typed_into(hosts(&fleet), pill, text);
            let want = want.map(|id| Target::Host(id.into()));
            assert_eq!(default_of(&app), want, "{text} {pill}");
            if want.is_none() {
                enter(&mut app, ModifiersState::empty());
                assert!(acts(&app).is_empty(), "{:?}", acts(&app));
            }
        }
    }
    let mut app = typed_into(hosts(&fleet[..1]), false, "wEb");
    config_read(&mut app);
    assert_eq!(
        default_of(&app),
        Some(Target::Host("h1".into())),
        "the only one"
    );
}

/// ssh reads a bare word as an alias, exactly as written: `Db` and `db` are two machines. A DNS
/// name is one in any case.
#[test]
fn saved_hosts_whose_bare_addresses_differ_only_in_case_are_told_apart() {
    let fleet = [saved("h1", "one", "Db"), saved("h2", "two", "db")];
    for pill in [false, true] {
        for (text, want) in [
            ("Db", Some("h1")),
            ("db", Some("h2")),
            ("DB", None),
            ("deploy@db", Some("h2")),
            ("deploy@DB", None),
        ] {
            let mut app = typed_into(hosts(&fleet), pill, text);
            config_read(&mut app);
            let got = match default_of(&app) {
                Some(Target::Host(id)) => Some(id),
                _ => None,
            };
            assert_eq!(got.as_deref(), want, "{text} {pill}");
            if want.is_none() {
                enter(&mut app, ModifiersState::empty());
                assert!(acts(&app).is_empty(), "{:?}", acts(&app));
            }
        }
    }
    let dns = [saved("h1", "one", "Db.example")];
    let mut app = typed_into(hosts(&dns), false, "deploy@dB.example");
    config_read(&mut app);
    assert_eq!(default_of(&app), Some(Target::Host("h1".into())));
}

#[test]
fn config_aliases_and_contexts_that_differ_only_in_case_are_told_apart() {
    let config = json!({"candidates": [
        {"alias": "Web", "status": "new", "effective": {"hostname": "a.example"}},
        {"alias": "web", "status": "new", "effective": {"hostname": "b.example"}}]});
    let contexts = json!({"contexts": [], "recent": [
        {"context": "Prod", "last_ms": 9}, {"context": "prod", "last_ms": 8}]});
    for (text, alias, context) in [
        ("web", Some("web"), None),
        ("Web", Some("Web"), None),
        ("WEB", None, None),
        ("prod", None, Some("prod")),
        ("Prod", None, Some("Prod")),
        ("PROD", None, None),
    ] {
        let mut app = opened_with(Stub::default());
        answer(&mut app, IMPORT_DRY_RUN, config.clone());
        answer(&mut app, "kube.contexts", contexts.clone());
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies
            .insert("host.read_address".into(), Ok(read_of(text)));
        type_in(&mut app, text);
        match (default_of(&app), alias, context) {
            (Some(Target::Config(got, _)), Some(want), _) => assert_eq!(got, want),
            (Some(Target::Kube { context: got, .. }), _, Some(want)) => assert_eq!(got, want),
            (None, None, None) => {}
            (got, ..) => panic!("{text}: {got:?}"),
        }
    }
}

#[test]
fn the_palettes_host_rows_select_nothing_between_names_that_differ_only_in_case() {
    let fleet = [
        saved("h1", "Web", "a.example"),
        saved("h2", "web", "b.example"),
    ];
    for (text, want) in [("web", Some("web")), ("Web", Some("Web")), ("WEB", None)] {
        let mut app = opened_with(ssh_pill(hosts(&fleet)));
        app.cx_reset_for_test();
        app.set_overlay(Overlay::Palette);
        app.reset_palette_items();
        app.settle_palette();
        app.push_palette_query(text);
        app.refilter();
        app.settle_palette();
        let title = app
            .filtered
            .get(app.selected)
            .and_then(|r| r["title"].as_str());
        assert_eq!(
            title.filter(|t| t.eq_ignore_ascii_case("web")),
            want,
            "{text}"
        );
    }
}

/// What is later opened or compared is never cut to fit a card.
#[test]
fn long_names_are_used_whole() {
    let long = "c".repeat(200);
    let labels = json!({"labels": [{"name": "prod", "display": "prod", "protected": true,
        "contexts": [long]}]});
    let mut app = opened_with(Stub::default().with("connections.environments", labels));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": long, "namespace": long, "last_ms": 1}]}),
    );
    let entry = row(&app, &long);
    assert!(entry.env.is_some_and(|e| e.protected), "the lock stays");
    assert_eq!(
        entry.target,
        Target::Kube {
            context: long.clone(),
            namespace: Some(long.clone())
        }
    );
    // Two saved hosts that differ past the width of a label.
    let name = |end: &str| format!("{}{end}", "n".repeat(70));
    let fleet = [
        saved("h1", &name("-a"), "a.example"),
        saved("h2", &name("-b"), "b.example"),
    ];
    let app = typed_into(hosts(&fleet), false, &name("-b"));
    assert_eq!(default_of(&app), Some(Target::Host("h2".into())));
}

/// Every control of the card can be reached from any state: a row, its buttons, then the card's
/// own controls, and round again.
#[test]
fn every_link_of_the_card_is_reachable_from_a_selected_row() {
    let focused = |app: &App| {
        let rows = app.cx_accessible().rows;
        let on: Vec<String> = rows.into_iter().filter(|r| r.2).map(|r| r.1).collect();
        assert_eq!(on.len(), 1, "{on:?}");
        on[0].clone()
    };
    let tab = |app: &mut App, back: bool| {
        let mods = if back {
            ModifiersState::SHIFT
        } else {
            ModifiersState::empty()
        };
        press(app, mods, WinitKey::Named(NamedKey::Tab), None);
    };
    // A saved host is selected: Shift+Tab goes back onto the links.
    let mut app = opened_with(hosts(&[host("h1", "db", json!({}))]));
    let row = focused(&app);
    for want in ["Manage Connections", "New Connection\u{2026}"] {
        tab(&mut app, true);
        assert_eq!(focused(&app), want);
    }
    tab(&mut app, true);
    assert_eq!(focused(&app), row);
    // A row with buttons: the row, its buttons, the links, the row.
    let typed = json!({"enabled": true, "hosts": [
        {"id": "t1", "display": "a@x", "replay": true, "last_ms": 9}]});
    let mut app = opened_with(Stub::default().with("host.typed_list", typed));
    let row = focused(&app);
    let mut seen = Vec::new();
    for _ in 0..8 {
        tab(&mut app, false);
        let on = focused(&app);
        if on == row {
            break;
        }
        seen.push(on);
    }
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert_eq!(seen[2..], ["New Connection\u{2026}", "Manage Connections"]);
    // The first run: `Save These Hosts…` too.
    let mut app = opened_with(Stub::default());
    answer(&mut app, IMPORT_DRY_RUN, dry_run());
    let mut seen = Vec::new();
    for _ in 0..4 {
        tab(&mut app, false);
        seen.push(focused(&app));
    }
    assert_eq!(
        seen[..3],
        [
            rows::SAVE_THESE,
            "New Connection\u{2026}",
            "Manage Connections"
        ]
    );
    tab(&mut app, true);
    tab(&mut app, true);
    tab(&mut app, true);
    tab(&mut app, true);
    named(&mut app, NamedKey::ArrowDown);
    tab(&mut app, false);
    tab(&mut app, false);
    named(&mut app, NamedKey::Enter);
    assert!(
        sent(&app)
            .iter()
            .any(|(n, p)| n == "connections.show" && p["new_host"] == true),
        "{:?}",
        sent(&app)
    );
}

const ONE_COMMAND: &str = "Paste one command at a time";

/// A paste of several lines is never read as its first one where the text can be run.
#[test]
fn a_paste_of_several_lines_into_a_line_that_runs_is_refused_whole() {
    let paste = |text: &str| {
        let mut app = opened_with(Stub::default());
        app.cx_text(text);
        app
    };
    for text in ["ssh ops@h.example\nrm -rf /tmp/x", "ssh a\r\n\r\nssh b\n"] {
        let mut app = paste(text);
        assert_eq!(app.cx.quick.field, "", "{text:?}");
        assert!(says(&app, ONE_COMMAND), "{:?}", drawn(&app));
        enter(&mut app, ModifiersState::empty());
        assert!(acts(&app).is_empty());
    }
    // A trailing newline goes, and a backslash at a line's end joins the next.
    assert_eq!(
        paste("ssh ops@h.example\n\n").cx.quick.field,
        "ssh ops@h.example"
    );
    assert_eq!(
        paste("ssh -p 2222 \\\nops@h.example\n").cx.quick.field,
        "ssh -p 2222 ops@h.example"
    );
    // The palette: several lines are refused, of a command and of a search alike.
    let mut app = opened_with(Stub::default());
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.push_palette_query("ssh ops@h.example\nrm -rf /tmp/x");
    assert_eq!(app.query, "");
    app.push_palette_query("new tab\nsecond");
    assert_eq!(app.query, "");
    app.push_palette_query("new tab\n");
    assert_eq!(app.query, "new tab");
}

/// An alias of a config file that is not the default one means nothing in the default one, so
/// saving it goes through the page that reads that file.
#[test]
fn saving_an_alias_of_another_config_file_opens_the_import_page_for_it() {
    let save = |path: Option<&str>, text: &str| {
        let mut app = opened_with(Stub::default());
        let mut reply = dry_run();
        if let Some(path) = path {
            reply["path"] = json!(path);
        }
        answer(&mut app, IMPORT_DRY_RUN, reply);
        connect(&mut app, &Target::SaveAs(text.to_owned()), How::Return);
        let asked = sent(&app)
            .iter()
            .rfind(|(n, _)| n == "connections.show")
            .map(|(_, p)| p.clone())
            .expect("shown");
        let only = app.conn.import.as_ref().and_then(|v| v.only.clone());
        (asked, only)
    };
    let text = "bastion-eu";
    let (asked, only) = save(Some("/srv/team/config"), text);
    assert_eq!(asked, json!({"view": "manage"}), "{text}");
    assert_eq!(only.as_deref(), Some("bastion-eu"));
    // A command without `-F` uses the default file: its word is not the other file's alias.
    let (asked, only) = save(Some("/srv/team/config"), "ssh bastion-eu");
    assert_eq!(asked["new_host"], json!(true), "{asked}");
    assert_eq!(only, None);
    // The default file, another word, or the alias in another case: New Host, as before.
    for (path, text) in [
        (None, "bastion-eu"),
        (Some("/srv/team/config"), "Bastion-EU"),
        (Some("/srv/team/config"), "ops@h.example"),
    ] {
        let (asked, only) = save(path, text);
        assert_eq!(asked["text"], text);
        assert_eq!(only, None);
    }
}

/// Core names no saved host for a word two labels equal but for case: nothing is selected.
#[test]
fn a_word_core_cannot_tell_two_saved_hosts_by_selects_nothing() {
    let fleet = [
        saved("h1", "Db", "a.example"),
        saved("h2", "db", "b.example"),
    ];
    // Under the pill the word is a name, and two labels differ from it only in case.
    for pill in [false, true] {
        let text = if pill { "DB" } else { "ssh DB" };
        let stub = hosts(&fleet);
        let mut app = opened_with(if pill { ssh_pill(stub) } else { stub });
        if pill {
            pill_in(&mut app, "ssh");
            assert!(app.scopes.pilled());
        }
        let mut read = read_of("DB");
        read["saved_host_id"] = Value::Null;
        if !pill {
            read["kind"] = json!("command");
        }
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies.insert("host.read_address".into(), Ok(read));
        type_in(&mut app, text);
        config_read(&mut app);
        // A command runs as written, never as one of the two.
        let want = (!pill).then(|| Target::Connect(text.into()));
        assert_eq!(default_of(&app), want, "{pill}");
        if pill {
            enter(&mut app, ModifiersState::empty());
            assert!(acts(&app).is_empty(), "{:?}", acts(&app));
        }
    }
}

#[test]
fn a_recent_context_that_cannot_be_used_is_not_offered() {
    let mut app = opened_with(Stub::default());
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [{"name": "broken", "unusable": "its namespace is over 253 bytes"},
                {"name": "fine"}],
            "recent": [{"context": "broken", "last_ms": 9}, {"context": "fine", "last_ms": 8}]}),
    );
    let names: Vec<&str> = app
        .cx
        .quick
        .data
        .kube
        .iter()
        .map(|c| c.context.as_str())
        .collect();
    assert_eq!(names, ["fine"]);
}

fn remembered(id: &str, display: &str, last_ms: u64) -> Value {
    let (user, host) = match display.split_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, display),
    };
    json!({"id": id, "display": display, "user": user, "host": host, "replay": true,
        "last_ms": last_ms})
}

fn with_typed(stub: Stub, entries: &[Value]) -> Stub {
    stub.with(
        "host.typed_list",
        json!({"enabled": true, "hosts": entries}),
    )
}

/// The named row is listed and picked whatever its section's cap and the other case say.
#[test]
fn an_exact_name_beyond_the_recent_rows_is_listed_and_picked() {
    let mut entries = vec![remembered("t_up", "Web", 90)];
    entries.extend((1..=5).map(|n| remembered(&format!("t{n}"), &format!("web-{n}"), 80 - n)));
    entries.push(remembered("t_web", "web", 1));
    for pill in [false, true] {
        let mut app = typed_into(with_typed(Stub::default(), &entries), pill, "web");
        config_read(&mut app);
        assert_eq!(
            default_of(&app),
            Some(Target::Typed("t_web".into())),
            "{pill}"
        );
    }
}

#[test]
fn saved_and_remembered_dns_names_are_told_apart_over_everything_held() {
    let fleet = [saved("h1", "one", "Db.corp")];
    let entries = [remembered("t1", "db.corp", 5)];
    let saved_one = Some(Target::Host("h1".into()));
    let typed_one = Some(Target::Typed("t1".into()));
    for pill in [false, true] {
        for (text, want) in [
            ("Db.corp", &saved_one),
            ("db.corp", &typed_one),
            ("DB.corp", &None),
        ] {
            let mut app = typed_into(with_typed(hosts(&fleet), &entries), pill, text);
            config_read(&mut app);
            assert_eq!(default_of(&app), *want, "{text} {pill}");
            if want.is_none() {
                enter(&mut app, ModifiersState::empty());
                assert!(acts(&app).is_empty(), "{:?}", acts(&app));
            }
        }
    }
}

fn web_config() -> Value {
    json!({"path": "/srv/team/config", "candidates": [
        {"alias": "web", "status": "new", "effective": {"hostname": "a.example"}}]})
}

/// A case-only name is not taken while the config, which may hold the very name, is being read.
#[test]
fn a_return_waits_for_the_config_before_taking_another_case() {
    let fleet = [saved("h1", "Web", "b.example")];
    let unread = || {
        let mut app = typed_into(hosts(&fleet), false, "web");
        // Only the config is awaited here.
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": []}),
        );
        assert_eq!(default_of(&app), None);
        enter(&mut app, ModifiersState::empty());
        assert!(acts(&app).is_empty(), "{:?}", acts(&app));
        app
    };
    let ran = |app: &App| format!("{:?}", acts(app));
    let mut app = unread();
    answer(&mut app, IMPORT_DRY_RUN, web_config());
    assert!(ran(&app).contains("/srv/team/config"), "{}", ran(&app));
    let mut app = unread();
    answer(
        &mut app,
        IMPORT_DRY_RUN,
        json!({"error": {"code": "internal", "message": "no"}}),
    );
    assert!(ran(&app).contains("\"h1\""), "{}", ran(&app));
    // More typing drops the Return, even when the text ends as it was.
    let mut app = unread();
    type_in(&mut app, "x");
    named(&mut app, NamedKey::Backspace);
    answer(&mut app, IMPORT_DRY_RUN, web_config());
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
}

#[test]
fn a_pasted_command_runs_as_written_whatever_a_host_is_called() {
    let fleet = [saved("h1", "web", "10.0.0.2")];
    for line in ["ssh -l deploy web", "ssh -p 22 web"] {
        let mut app = opened_with(hosts(&fleet));
        let read = json!({"kind": "command", "display": "web", "host": "web",
            "saved_host_id": "h1"});
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies.insert("host.read_address".into(), Ok(read));
        type_in(&mut app, line);
        assert_eq!(
            default_of(&app),
            Some(Target::Connect(line.into())),
            "{line}"
        );
        enter(&mut app, ModifiersState::empty());
        assert_eq!(acts(&app)[0].1["text"], line);
    }
}

/// A value that cleaning would change is never used under its cleaned spelling.
#[test]
fn a_value_that_cannot_be_shown_as_written_is_not_used_cleaned() {
    let odd = "a\u{202e}b";
    let entry = remembered("t1", "web", 5);
    let mut bad_key = entry.clone();
    bad_key["id"] = json!("t2");
    bad_key["display"] = json!("db");
    bad_key["host"] = json!("db");
    bad_key["identity_file"] = json!(format!("/k/{odd}"));
    let mut renamed = saved("h2", "we\u{200b}b", "b.example");
    renamed["favorite"] = json!(false);
    let fleet = [saved("h1", "one", &format!("{odd}.example")), renamed];
    let mut app = typed_into(with_typed(hosts(&fleet), &[entry, bad_key]), false, "web");
    config_read(&mut app);
    let data = &app.cx.quick.data;
    let flags: Vec<(bool, bool)> = data
        .hosts
        .iter()
        .map(|h| (h.renamed, h.readdressed))
        .collect();
    assert_eq!(
        flags,
        [(false, true), (true, false)],
        "listed, not matched by it"
    );
    let typed: Vec<&str> = data.typed.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(typed, ["t1"]);
    // The label that only looks like `web` is not the name typed: the remembered `web` is.
    assert_eq!(default_of(&app), Some(Target::Typed("t1".into())));
    let config = rows::config_from(&json!({"candidates": [
        {"alias": odd, "effective": {}},
        {"alias": "c", "effective": {"proxy_jump": odd}},
        {"alias": "d", "effective": {}}]}));
    let aliases: Vec<&str> = config.iter().map(|c| c.alias.as_str()).collect();
    assert_eq!(aliases, ["d"]);
}

#[test]
fn a_row_read_for_one_host_is_not_pressed_as_the_one_now_in_its_place() {
    let list = [
        host("h1", "orders-db", json!({})),
        host("h2", "orders-api", json!({})),
    ];
    let mut app = opened_with(hosts(&list));
    app.cx_text("orders");
    let rows = accessible(&app).rows;
    let first = rows.iter().find(|r| r.1.starts_with("orders-db"));
    let first = accesskit::NodeId(first.expect("its row").0);
    app.cx_text("-api");
    accessible_click(&mut app, first);
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
    let rows = accessible(&app).rows;
    let own = rows.iter().find(|r| r.1.starts_with("orders-api"));
    accessible_click(&mut app, accesskit::NodeId(own.expect("its row").0));
    assert_eq!(acts(&app)[0].0, "remote.open_session");
}

#[test]
fn every_trouble_found_at_once_is_announced() {
    let end = |at: u64| json!({"reason": "no_answer", "at_ms": at, "pane": "gone"});
    let list = [
        host("h1", "alpha", json!({"last_end": end(1)})),
        host("h2", "beta", json!({"last_end": end(2)})),
    ];
    let app = opened_with(hosts(&list));
    let said = app.announcement_now();
    assert!(said.contains("alpha") && said.contains("beta"), "{said}");
}

#[test]
fn alias_rows_go_when_another_config_file_is_named() {
    let reply = |path: &str| {
        let mut reply = dry_run();
        reply["path"] = json!(path);
        reply
    };
    let elsewhere = [
        json!({"kind": "settings.changed", "data": {"key": "remote.ssh_config_path"}}),
        json!({"kind": "events.gap"}),
    ];
    for event in elsewhere {
        let mut app = opened_with(Stub::default());
        answer(&mut app, IMPORT_DRY_RUN, reply("/srv/old/config"));
        app.cx_event(&event);
        // No row is left that would open with the old file.
        named(&mut app, NamedKey::ArrowDown);
        enter(&mut app, ModifiersState::empty());
        assert!(
            !format!("{:?}", acts(&app)).contains("/srv/old/config"),
            "{event}: {:?}",
            acts(&app)
        );
        answer(&mut app, IMPORT_DRY_RUN, reply("/srv/new/config"));
        named(&mut app, NamedKey::ArrowDown);
        enter(&mut app, ModifiersState::empty());
        let ran = format!("{:?}", acts(&app));
        assert!(ran.contains("/srv/new/config"), "{event}: {ran}");
        assert!(!ran.contains("/srv/old/config"), "{event}: {ran}");
    }
}

#[test]
fn two_hosts_that_go_different_ways_are_not_chosen_between() {
    for (key, value) in [
        ("proxy_jump", json!("bastion")),
        ("identity_file", json!("/keys/other")),
        ("port", json!(2222)),
    ] {
        let mut other = json!({"host": "db.example", "last_opened_ms": 9});
        other[key] = value;
        let list = [
            host(
                "h1",
                "first",
                json!({"host": "db.example", "last_opened_ms": 1}),
            ),
            host("h2", "second", other),
        ];
        let mut app = opened_with(hosts(&list));
        app.cx_text("db.example");
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": []}),
        );
        enter(&mut app, ModifiersState::empty());
        assert!(acts(&app).is_empty(), "{key}: {:?}", acts(&app));
    }
    // The same way twice: the one used last.
    let same = |at: u64| json!({"host": "db.example", "last_opened_ms": at});
    let list = [host("h1", "first", same(1)), host("h2", "second", same(9))];
    let mut app = opened_with(hosts(&list));
    app.cx_text("db.example");
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    enter(&mut app, ModifiersState::empty());
    assert!(
        format!("{:?}", acts(&app)).contains("h2"),
        "{:?}",
        acts(&app)
    );
}

/// A reply too large to be sent may have left out an alias of the very text: a weaker match is
/// not taken for it, and Return still does something.
#[test]
fn a_config_read_that_was_cut_lets_nothing_weaker_pass_for_an_alias() {
    let list = [host("h1", "one", json!({"host": "web"}))];
    let stub = hosts(&list).with("host.read_address", read_of("web"));
    let mut app = opened_with(stub);
    app.cx_text("web");
    answer(
        &mut app,
        IMPORT_DRY_RUN,
        json!({"error": {"code": "too_large", "message": "frame too large"}}),
    );
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    enter(&mut app, ModifiersState::empty());
    let ran = acts(&app);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(ran[0].1["text"], json!("web"), "{ran:?}");
}

#[test]
fn an_entry_stays_remembered_when_saving_lost_something_of_it() {
    let entry = |extra: Value| {
        let mut entry = json!({"id": "t1", "display": "deploy@old.example", "user": "deploy",
            "host": "old.example", "replay": true, "last_ms": 5});
        for (key, value) in extra.as_object().into_iter().flatten() {
            entry[key] = value.clone();
        }
        typed_from(&json!({"hosts": [entry]})).remove(0)
    };
    let row = json!({"host": "old.example", "user": "deploy"});
    assert!(entry(json!({})).all_kept_by(&row));
    assert!(!entry(json!({"other_options": true})).all_kept_by(&row));
    assert!(!entry(json!({"replay": false})).all_kept_by(&row));
}

/// Only the text itself, or a difference of plain upper and lower case, picks a host by itself.
#[test]
fn a_text_that_only_looks_like_a_name_picks_nothing() {
    let list = [
        host("h1", "kiosk", json!({"host": "kiosk.example"})),
        host("h2", "\u{c4}rger", json!({"host": "a.example"})),
    ];
    for text in [
        "kiosk\u{3000}",
        "\u{3000}kiosk",
        "kiosk\u{a0}",
        "kiosk\u{2003}",
        "\u{212a}iosk",
        "ki\u{3000}osk",
        "kiosk\u{3000}example",
    ] {
        for pill in [false, true] {
            let mut app = typed_into(hosts(&list), pill, text);
            answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
            answer(
                &mut app,
                "kube.contexts",
                json!({"contexts": [], "recent": []}),
            );
            // At most what is typed is offered to run as it is; never another name.
            let default = default_of(&app);
            assert!(
                default.is_none() || default == Some(Target::Connect(text.to_owned())),
                "{text:?} {pill}: {default:?}"
            );
            enter(&mut app, ModifiersState::empty());
            let ran = format!("{:?}", acts(&app));
            assert!(!ran.contains("host_id"), "{text:?}: {ran}");
        }
    }
    // Plain spaces and plain case are still the name.
    for text in ["kiosk ", " KIOSK"] {
        let mut app = typed_into(hosts(&list), false, text);
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": []}),
        );
        assert_eq!(
            default_of(&app),
            Some(Target::Host("h1".into())),
            "{text:?}"
        );
    }
}

#[test]
fn a_host_is_listed_whatever_the_case_and_never_for_a_look_alike() {
    let list = [
        host("h1", "\u{c4}rger", json!({"host": "a.example"})),
        host(
            "h2",
            "\u{41c}\u{43e}\u{441}\u{43a}\u{432}\u{430}",
            json!({"host": "b.example"}),
        ),
        host("h3", "\u{212a}iosk", json!({"host": "c.example"})),
    ];
    for (typed, id) in [
        ("\u{e4}rger", "h1"),
        ("\u{43c}\u{43e}\u{441}\u{43a}\u{432}\u{430}", "h2"),
        ("kiosk", "h3"),
    ] {
        for pill in [false, true] {
            let mut app = typed_into(hosts(&list), pill, typed);
            answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
            answer(
                &mut app,
                "kube.contexts",
                json!({"contexts": [], "recent": []}),
            );
            let target = Target::Host(id.into());
            let listed = rows::rows(&items(&app)).any(|(_, r)| r.target == target);
            assert_eq!(listed, id != "h3", "{typed} {pill}");
            let chosen = default_of(&app) == Some(target);
            assert_eq!(chosen, id != "h3", "{typed} {pill}");
        }
    }
}

/// A name with a dotted capital I is that name, typed exactly.
#[test]
fn an_exact_name_with_a_dotted_capital_is_chosen() {
    let name = "\u{130}stanbul";
    let list = [host("h1", name, json!({"host": "a.example"}))];
    for pill in [false, true] {
        let mut app = typed_into(hosts(&list), pill, name);
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": []}),
        );
        assert_eq!(default_of(&app), Some(Target::Host("h1".into())), "{pill}");
    }
}

/// A whole command line runs as typed, whatever letters or spaces it holds.
#[test]
fn a_command_line_runs_as_typed() {
    for line in [
        "ssh -p 22 ops@h.example\u{3000}",
        "ssh -p 22 \u{212a}@h.example",
    ] {
        let mut app = opened_with(Stub::default());
        type_in(&mut app, line);
        answer(
            &mut app,
            "host.read_address",
            json!({"kind": "command", "display": "ops@h.example", "user": "ops",
                "host": "h.example", "port": 22}),
        );
        enter(&mut app, ModifiersState::empty());
        let ran = acts(&app);
        assert_eq!(ran.len(), 1, "{line:?}: {ran:?}");
        assert_eq!(ran[0].1["text"], json!(line), "{line:?}");
    }
}
