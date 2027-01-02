//! An exact name must win, whether it is held already or may still arrive.

use super::*;

fn web() -> Vec<Value> {
    vec![saved("h1", "Web", "a.example")]
}

/// A remembered `web` whose line cannot be run again.
fn lossy(display: &str, port: Value) -> Value {
    json!({"id": "t1", "display": display, "host": "web", "port": port, "replay": false,
        "other_options": true, "last_ms": 5})
}

fn remembering(entries: Value) -> Stub {
    hosts(&web()).with(
        "host.typed_list",
        json!({"enabled": true, "hosts": entries}),
    )
}

fn config(alias: &str) -> Value {
    json!({"path": "/srv/team/config", "candidates": [
        {"alias": alias, "status": "new", "effective": {"hostname": "c.example"}}]})
}

fn palette_on(app: &mut App, text: &str) {
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    // A scope word with a space after it was typed: the Space makes the pill.
    match text.strip_suffix(' ') {
        Some(word) => {
            app.push_palette_query(word);
            let space = winit::keyboard::Key::Named(NamedKey::Space);
            assert!(app.scopes_palette_key(&space, false), "{word}");
        }
        None => app.push_palette_query(text),
    }
    app.refilter();
    app.settle_palette();
}

#[test]
fn a_lossy_remembered_name_that_is_the_text_is_never_passed_over() {
    for pill in [false, true] {
        let mut app = typed_into(remembering(json!([lossy("web", Value::Null)])), pill, "web");
        config_read(&mut app);
        let got = default_of(&app);
        assert!(
            matches!(got, Some(Target::Connect(ref t)) if t == "web")
                || matches!(got, Some(Target::Fill { .. })),
            "{pill}: {got:?}"
        );
        enter(&mut app, ModifiersState::empty());
        assert!(
            !format!("{:?}", acts(&app)).contains("h1"),
            "{:?}",
            acts(&app)
        );
    }
    let mut app = opened_with(remembering(json!([lossy("web", Value::Null)])));
    palette_on(&mut app, "web");
    let row = app.filtered.get(app.selected).map(|r| r["title"].clone());
    assert_ne!(row, Some(json!("Web")), "{:?}", app.filtered);
}

/// The config not read yet is unread, not empty: nothing takes a case twin meanwhile.
#[test]
fn every_surface_waits_for_a_config_that_was_never_read() {
    let read_asked = |app: &App| {
        launched(app)
            .iter()
            .any(|(n, p)| n == IMPORT_DRY_RUN && *p == json!({"names_only": true, "limit": 256}))
    };
    // Opened with the text already in it.
    let mut app = opened_with(hosts(&web()));
    assert!(!read_asked(&app), "nothing typed, nothing read");
    app.cx_reset_for_test();
    app.cx_ask(json!({"view": "quick", "text": "web"}));
    assert_eq!(default_of(&app), None);
    assert!(read_asked(&app));
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
    answer(&mut app, IMPORT_DRY_RUN, config("web"));
    // A context called `web` would still come before the alias.
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    assert!(
        format!("{:?}", acts(&app)).contains("/srv/team/config"),
        "{:?}",
        acts(&app)
    );
    // The pill and the palette.
    for pill in [false, true] {
        let app = typed_into(hosts(&web()), pill, "web");
        assert_eq!(default_of(&app), None, "{pill}");
        assert!(read_asked(&app), "{pill}");
    }
    let mut app = opened_with(hosts(&web()));
    palette_on(&mut app, "web");
    assert!(read_asked(&app));
    assert!(app.selected >= app.filtered.len(), "{:?}", app.filtered);
}

#[test]
fn a_near_name_waits_for_the_recent_contexts_too() {
    let mut app = typed_into(hosts(&web()), false, "web");
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
    assert_eq!(default_of(&app), None, "contexts not read");
    enter(&mut app, ModifiersState::empty());
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "web", "last_ms": 1}]}),
    );
    let opened = format!("{:?} {:?}", acts(&app), launched(&app));
    assert!(opened.contains("kube.open_pane"), "{opened}");
    assert!(!format!("{:?}", acts(&app)).contains("h1"));
}

#[test]
fn a_text_without_a_port_prefers_the_entry_typed_without_one() {
    let entry = |id: &str, port: Value, last: u64| {
        json!({"id": id, "display": "web", "host": "web", "port": port, "replay": true,
            "last_ms": last})
    };
    let stub = Stub::default().with(
        "host.typed_list",
        json!({"enabled": true,
            "hosts": [entry("t22", json!(22), 9), entry("t0", Value::Null, 1)]}),
    );
    let mut app = typed_into(stub, false, "web");
    config_read(&mut app);
    assert_eq!(default_of(&app), Some(Target::Typed("t0".into())));
    let titles = listed(&app);
    assert!(titles.iter().any(|t| t == "web:22"), "{titles:?}");
}

#[test]
fn save_as_host_says_when_any_option_was_dropped() {
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "web", "host": "web",
        "replay": true, "other_options": true, "last_ms": 5}]});
    let mut app = opened_with(Stub::default().with("host.typed_list", entry));
    named(&mut app, NamedKey::Tab);
    // The form is shown for real, so that what it says can be read.
    app.cx.quick.stub = None;
    enter(&mut app, ModifiersState::empty());
    let mut scene = crate::app::UiScene::default();
    app.cx_draw(&mut scene, 1280.0, 720.0);
    let said: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(
        said.iter().any(|t| t.contains("remote command")),
        "{said:?}"
    );
}

/// An exact name that exists but cannot be used still keeps the case twin from being taken.
#[test]
fn a_name_that_cannot_be_used_is_not_replaced_by_its_case_twin() {
    let odd = json!({"id": "t1", "display": "web", "host": "web", "replay": true,
        "identity_file": "/k/a\u{200b}b", "last_ms": 5});
    let cases = [
        (
            json!([]),
            json!([{"alias": "web", "status": "skipped"}]),
            json!([]),
        ),
        (
            json!([]),
            json!([{"alias": "web", "status": "new", "effective": {"user": "a\u{200b}b"}}]),
            json!([]),
        ),
        (json!([odd]), json!([]), json!([])),
        (
            json!([]),
            json!([]),
            json!([{"context": "web", "namespace": "a\u{200b}b", "last_ms": 1}]),
        ),
    ];
    for (typed, config, recent) in cases {
        let what = format!("{typed} {config} {recent}");
        let mut app = typed_into(remembering(typed), false, "web");
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": config}));
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": recent}),
        );
        assert_eq!(default_of(&app), None, "{what}");
    }
}

/// Config answered, the recent contexts not yet: the palette still picks no case twin.
#[test]
fn the_palette_waits_for_the_contexts_once_the_config_has_answered() {
    let mut app = opened_with(hosts(&[saved("h1", "Prod", "a.example")]));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    // A new list reads the contexts again.
    app.cx.quick.data.contexts_read = false;
    app.cx.quick.awaiting_contexts = None;
    app.cx.quick.data.config_read = true;
    app.push_palette_query("prod");
    app.refilter();
    app.settle_palette();
    assert!(app.selected >= app.filtered.len(), "{:?}", app.filtered);
    enter_palette(&mut app);
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "prod", "last_ms": 1}]}),
    );
    app.settle_palette();
    let opened = format!("{:?} {:?}", acts(&app), launched(&app));
    assert!(opened.contains("kube.open_pane"), "{opened}");
    assert!(!format!("{:?}", acts(&app)).contains("h1"), "{opened}");
}

fn enter_palette(app: &mut App) {
    app.handle_key(&crate::app::keyboard::KeyInput {
        logical: WinitKey::Named(NamedKey::Enter),
        bare: WinitKey::Named(NamedKey::Enter),
        text: None,
        repeat: false,
    });
    app.settle_palette();
}

/// The saved host at `web` leaves out its user: a config alias `web` still unread beats it.
#[test]
fn a_match_that_an_unread_source_may_beat_waits_in_the_card_pill_and_palette() {
    let fleet = [saved("h1", "one", "web")];
    for surface in ["card", "pill", "palette"] {
        let mut app = match surface {
            "palette" => {
                let mut app = opened_with(hosts(&fleet));
                app.cx_reset_for_test();
                app.set_overlay(Overlay::Palette);
                app.reset_palette_items();
                app.settle_palette();
                app.push_palette_query("web");
                app.refilter();
                app.settle_palette();
                assert!(app.selected >= app.filtered.len(), "{:?}", app.filtered);
                enter_palette(&mut app);
                app
            }
            _ => {
                let mut app = typed_into(hosts(&fleet), surface == "pill", "web");
                assert_eq!(default_of(&app), None, "{surface}");
                enter(&mut app, ModifiersState::empty());
                app
            }
        };
        assert!(acts(&app).is_empty(), "{surface}: {:?}", acts(&app));
        answer(&mut app, IMPORT_DRY_RUN, config("web"));
        if app.cx.quick.awaiting_contexts.is_some() {
            answer(
                &mut app,
                "kube.contexts",
                json!({"contexts": [], "recent": []}),
            );
        }
        app.settle_palette();
        let ran = format!("{:?}", acts(&app));
        assert!(ran.contains("/srv/team/config"), "{surface}: {ran}");
    }
}

/// A user given leaves nothing for an alias to beat.
#[test]
fn a_text_with_its_user_does_not_wait_for_the_config() {
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "deploy@web:2222",
        "user": "deploy", "host": "web", "port": 2222, "replay": true, "last_ms": 1}]});
    let mut app = typed_into(
        Stub::default().with("host.typed_list", entry),
        false,
        "deploy@web",
    );
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    assert_eq!(default_of(&app), Some(Target::Typed("t1".into())));
}

/// A config with more hosts than are listed still names each of them: one past the list is
/// never replaced by a weaker match, and any other text is picked as with a short config.
#[test]
fn a_config_longer_than_the_list_still_names_its_hosts_and_holds_nothing() {
    let many: Vec<Value> = (0..1100)
        .map(|n| json!({"alias": format!("node-{n}"), "status": "new", "effective": {}}))
        .collect();
    let remembered = |host: &str| {
        json!([{"id": "t1", "display": format!("deploy@{host}"), "host": host,
            "user": "deploy", "replay": true, "last_ms": 5}])
    };
    for (host, picked) in [("node-1099", false), ("web", true)] {
        let mut app = typed_into(remembering(remembered(host)), false, host);
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": many}));
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": []}),
        );
        let want = picked.then(|| Target::Typed("t1".to_owned()));
        assert_eq!(default_of(&app), want, "{host}");
    }
}

/// The reviewer's five, on each surface.
#[path = "quick_surface_tests.rs"]
mod surfaces;

#[test]
fn a_literal_ip_waits_for_contexts_but_a_conflicting_nickname_is_never_the_default() {
    for ip in ["192.0.2.15", "2001:db8::15"] {
        let mut app = typed_into(Stub::default(), false, ip);
        answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
        enter(&mut app, ModifiersState::empty());
        assert!(acts(&app).is_empty(), "{ip}: {:?}", acts(&app));
        assert!(
            app.cx.quick.context_deadline().is_some(),
            "{ip} must have a deadline"
        );
        app.cx_tick(Instant::now() + Duration::from_secs(2));
        assert_eq!(acts(&app)[0].1["text"], ip);

        let fleet = [saved("different", ip, "elsewhere.example")];
        let mut app = typed_into(hosts(&fleet), false, ip);
        config_read(&mut app);
        assert_eq!(default_of(&app), None, "{ip} has two meanings");
        assert!(
            listed(&app)
                .iter()
                .any(|name| name == &format!("Connect to {ip}"))
        );
        enter(&mut app, ModifiersState::empty());
        assert!(acts(&app).is_empty(), "{ip}: {:?}", acts(&app));
    }
}

#[test]
fn an_address_does_not_inherit_a_previous_querys_context_deadline() {
    let first = "ops@first.example";
    let rest = "x";
    let mut app = typed_into(Stub::default(), false, first);
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
    enter(&mut app, ModifiersState::empty());
    let old = app
        .cx
        .quick
        .context_deadline()
        .expect("first address has a deadline");

    let replacement = format!("{first}{rest}");
    app.cx
        .quick
        .stub
        .as_mut()
        .unwrap()
        .replies
        .insert("host.read_address".into(), Ok(read_of(&replacement)));
    type_in(&mut app, rest);
    app.cx_tick(old);
    assert_eq!(default_of(&app), None, "the new address is still waiting");
    assert!(acts(&app).is_empty());

    enter(&mut app, ModifiersState::empty());
    app.cx_tick(old);
    assert!(acts(&app).is_empty());
    app.cx_tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(acts(&app)[0].1["text"], replacement);
}

#[test]
fn tab_takes_back_a_return_waiting_for_a_context() {
    let mut app = typed_into(Stub::default(), false, "ops@box.example");
    answer(&mut app, IMPORT_DRY_RUN, json!({"candidates": []}));
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty());
    named(&mut app, NamedKey::Tab);
    assert!(app.cx.quick.link.is_some());
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
    assert!(app.cx.quick.link.is_some());
}
