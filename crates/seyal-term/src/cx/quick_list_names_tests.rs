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
    let app = typed_into(hosts(&fleet[..1]), false, "wEb");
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
    let app = typed_into(hosts(&dns), false, "deploy@dB.example");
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
        app.cx_close();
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
    for want in ["Manage Connections", "New Host\u{2026}"] {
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
    assert_eq!(seen[2..], ["New Host\u{2026}", "Manage Connections"]);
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
        [rows::SAVE_THESE, "New Host\u{2026}", "Manage Connections"]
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
    // The palette: a command is refused, a plain search keeps its first line.
    let mut app = opened_with(Stub::default());
    app.cx_close();
    app.set_overlay(Overlay::Palette);
    app.push_palette_query("ssh ops@h.example\nrm -rf /tmp/x");
    assert_eq!(app.query, "");
    app.push_palette_query("new tab\nsecond");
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
    for text in ["bastion-eu", "ssh bastion-eu"] {
        let (asked, only) = save(Some("/srv/team/config"), text);
        assert_eq!(asked, json!({"view": "manage"}), "{text}");
        assert_eq!(only.as_deref(), Some("bastion-eu"));
    }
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
    for pill in [false, true] {
        let text = if pill { "DB" } else { "ssh DB" };
        let mut app = opened_with(hosts(&fleet));
        if pill {
            type_in(&mut app, "ssh ");
        }
        let mut read = read_of("DB");
        read["saved_host_id"] = Value::Null;
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies.insert("host.read_address".into(), Ok(read));
        type_in(&mut app, text);
        assert_eq!(default_of(&app), None, "{pill}");
        enter(&mut app, ModifiersState::empty());
        assert!(acts(&app).is_empty(), "{:?}", acts(&app));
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
