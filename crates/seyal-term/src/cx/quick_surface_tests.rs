//! Five wrong or dead Returns, on every surface, with the replies Core really gives.

use super::*;

/// `host.read_address` of `text`, naming the saved host `id`: found as written, or by case.
fn core(text: &str, id: Option<(&str, bool)>) -> Value {
    let mut reply = read_of(text);
    let (host, port) = match reply["host"].as_str().and_then(|h| h.split_once(':')) {
        Some((host, port)) => (host.to_owned(), port.parse::<u16>().ok()),
        None => (reply["host"].as_str().unwrap_or("").to_owned(), None),
    };
    reply["host"] = json!(host);
    reply["port"] = json!(port);
    reply["saved_host_id"] = json!(id.map(|i| i.0));
    reply["saved_exact"] = json!(id.map(|i| i.1));
    reply
}

/// Types `text` on `surface` with Core's `reply` to it.
fn on(surface: &str, stub: Stub, text: &str, reply: Value) -> App {
    let mut stub = stub;
    stub.replies.insert("host.read_address".into(), Ok(reply));
    match surface {
        "card" => {
            let mut app = opened_with(ssh_pill(stub));
            type_in(&mut app, text);
            app
        }
        "pill" => {
            let mut app = opened_with(ssh_pill(stub));
            pill_in(&mut app, "ssh");
            type_in(&mut app, text);
            app
        }
        "opened" => {
            let mut app = opened_with(stub);
            app.cx_reset_for_test();
            app.cx_ask(json!({"view": "quick", "text": text}));
            app
        }
        _ => {
            let mut app = opened_with(stub);
            palette_on(&mut app, text);
            app
        }
    }
}

/// Every source that is still out answers.
fn answer_all(app: &mut App, config: Value) {
    if app.cx.quick.data.reading_config {
        answer(app, IMPORT_DRY_RUN, config);
    }
    if app.cx.quick.awaiting_contexts.is_some() {
        answer(app, "kube.contexts", json!({"contexts": [], "recent": []}));
    }
    app.settle_palette();
}

fn press_return(app: &mut App) {
    if app.overlay == Overlay::Palette {
        enter_palette(app);
    } else {
        enter(app, ModifiersState::empty());
    }
}

/// Everything that was run.
fn ran(app: &App) -> String {
    format!("{:?} {:?}", acts(app), launched(app))
}

fn opened_h1(app: &App) -> bool {
    format!("{:?}", acts(app)).contains("String(\"h1\")")
}

const SURFACES: [&str; 4] = ["card", "pill", "opened", "palette"];

/// G1: `deploy@web` with a saved `deploy@Web` and a config alias `web`.
#[test]
fn an_alias_that_is_the_host_part_keeps_another_case_from_opening() {
    for surface in SURFACES {
        let fleet = hosts(&[saved("h1", "one", "Web")]);
        let reply = core("deploy@web", Some(("h1", false)));
        let mut app = on(surface, fleet, "deploy@web", reply);
        answer_all(&mut app, config("web"));
        press_return(&mut app);
        assert!(!opened_h1(&app), "{surface}: {}", ran(&app));
    }
}

/// G2: Core's own guess by case, and a config alias of the very text that cannot be used.
#[test]
fn a_guess_by_case_does_not_pass_a_name_that_cannot_be_used() {
    let skipped = json!({"candidates": [{"alias": "web", "status": "skipped"}]});
    for surface in SURFACES {
        let fleet = hosts(&[saved("h1", "Web", "a.example")]);
        let mut app = on(surface, fleet, "web", core("web", Some(("h1", false))));
        answer_all(&mut app, skipped.clone());
        press_return(&mut app);
        assert!(!opened_h1(&app), "{surface}: {}", ran(&app));
    }
}

/// G3: a host only Core can match (by its ssh alias): Return is held, then runs.
#[test]
fn a_host_only_core_matches_is_opened_once_everything_has_answered() {
    for surface in SURFACES {
        let fleet = hosts(&[saved("h1", "one", "a.example")]);
        let mut app = on(surface, fleet, "edge", core("edge", Some(("h1", true))));
        press_return(&mut app);
        assert!(acts(&app).is_empty(), "{surface}: {}", ran(&app));
        answer_all(&mut app, json!({"candidates": []}));
        assert!(opened_h1(&app), "{surface}: {}", ran(&app));
    }
}

/// G4: `web:22` names the entry typed with `-p 22`, whose row does not read so.
#[test]
fn a_named_entry_always_has_a_row() {
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "web", "host": "web",
        "port": 22, "replay": true, "last_ms": 5}]});
    for surface in SURFACES {
        let stub = Stub::default().with("host.typed_list", entry.clone());
        let mut app = on(surface, stub, "web:22", core("web:22", None));
        answer_all(&mut app, json!({"candidates": []}));
        press_return(&mut app);
        assert!(ran(&app).contains("t1"), "{surface}: {}", ran(&app));
    }
}

/// G5: one failed read of the remembered entries is read again, and two end the wait.
#[test]
fn a_failed_read_of_the_remembered_entries_holds_nothing_for_good() {
    let busy = || Err(ErrorBody::new("busy", "busy"));
    let later = || Instant::now() + Duration::from_secs(5);
    for fails_again in [false, true] {
        let mut stub = hosts(&web());
        stub.replies.insert("host.typed_list".into(), busy());
        let mut app = on("card", stub, "web", core("web", Some(("h1", false))));
        answer_all(&mut app, json!({"candidates": []}));
        press_return(&mut app);
        assert!(acts(&app).is_empty(), "{}", ran(&app));
        if !fails_again {
            let stub = app.cx.quick.stub.as_mut().expect("stub");
            stub.replies
                .insert("host.typed_list".into(), Ok(json!({"hosts": []})));
        }
        app.cx_tick(later());
        assert!(opened_h1(&app), "{fails_again}: {}", ran(&app));
    }
}

/// Return on a remembered line that cannot be replayed, the query already being it, does
/// something: the card opens with the text, where a row connects it.
#[test]
fn the_palettes_return_on_a_lossy_line_already_typed_opens_the_card() {
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "web", "host": "web",
        "replay": false, "other_options": true, "last_ms": 5}]});
    let stub = Stub::default().with("host.typed_list", entry);
    let mut app = on("palette", stub, "web", core("web", None));
    answer_all(&mut app, json!({"candidates": []}));
    press_return(&mut app);
    assert_eq!(app.overlay, Overlay::QuickConnect, "{}", ran(&app));
}

/// A port in the text is never dropped for a remembered line typed without one.
#[test]
fn a_port_in_the_text_is_not_lost_to_an_entry_typed_without_one() {
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "web", "host": "web",
        "replay": true, "last_ms": 5}]});
    for text in ["web:22", "web:2222"] {
        let stub = Stub::default().with("host.typed_list", entry.clone());
        let mut app = on("card", stub, text, core(text, None));
        answer_all(&mut app, json!({"candidates": []}));
        press_return(&mut app);
        let ran = ran(&app);
        assert!(!ran.contains("t1"), "{ran}");
        assert!(ran.contains(&format!("String(\"{text}\")")), "{ran}");
    }
}

/// H2: two busy answers do not end the reading; one good read does not stop the other's.
#[test]
fn a_list_that_keeps_failing_is_read_until_it_answers() {
    let busy = || Err(ErrorBody::new("busy", "busy"));
    let later = |n: u64| Instant::now() + Duration::from_secs(3 * n);
    // The saved hosts: busy, busy, then good.
    let mut stub = hosts(&web());
    let good = stub
        .replies
        .insert("host.list".into(), busy())
        .expect("list");
    let mut app = opened_with(stub);
    app.cx_tick(later(1));
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert("host.list".into(), good);
    app.cx_tick(later(2));
    assert_eq!(app.cx.quick.data.hosts.len(), 1);
    assert_eq!(app.cx.quick.data.unread, None);
    // Both fail, the hosts recover alone: the remembered entries are still read again.
    let mut stub = hosts(&web());
    let good = stub
        .replies
        .insert("host.list".into(), busy())
        .expect("list");
    stub.replies.insert("host.typed_list".into(), busy());
    let mut app = opened_with(stub);
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert("host.list".into(), good);
    app.cx_tick(later(1));
    app.cx_tick(later(2));
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "db", "host": "db",
        "replay": true, "last_ms": 1}]});
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert("host.typed_list".into(), Ok(entry));
    app.cx_tick(later(3));
    assert_eq!(app.cx.quick.data.typed.len(), 1);
    assert!(!app.cx.quick.data.typed_unread);
}

/// The saved hosts could not be read yet, and Core names one of them for the text: Return waits
/// for that host rather than running the text.
#[test]
fn a_host_core_names_is_waited_for_while_the_hosts_are_unread() {
    let mut stub = hosts(&web());
    let good = stub
        .replies
        .insert("host.list".into(), Err(ErrorBody::new("busy", "busy")))
        .expect("list");
    let mut app = on("card", stub, "web", core("web", Some(("h1", true))));
    answer_all(&mut app, json!({"candidates": []}));
    assert_eq!(default_of(&app), None);
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert("host.list".into(), good);
    app.cx_tick(Instant::now() + Duration::from_secs(3));
    assert_eq!(default_of(&app), Some(Target::Host("h1".into())));
}

/// H3: a port in the text and a saved host with none saved.
#[test]
fn a_port_in_the_text_is_not_lost_to_a_saved_host_with_no_port() {
    let at = |id: &str, port: Value| {
        json!({"host_id": id, "label": format!("lab-{id}"), "host": "web", "port": port,
            "last_opened_ms": if id == "h1" { 9 } else { 1 }, "state": "disconnected"})
    };
    let open = |fleet: &[Value], config: Value| {
        let mut app = on("card", hosts(fleet), "web:22", core("web:22", None));
        answer_all(&mut app, config);
        app
    };
    // The one that has the port saved comes first.
    let app = open(
        &[at("h1", Value::Null), at("h2", json!(22))],
        json!({"candidates": []}),
    );
    assert_eq!(default_of(&app), Some(Target::Host("h2".into())));
    // An alias `web` may set another port: what is typed is what runs.
    let app = open(&[at("h1", Value::Null)], config("web"));
    assert_eq!(default_of(&app), Some(Target::Connect("web:22".into())));
    // Unread is not "no alias".
    let app = on(
        "card",
        hosts(&[at("h1", Value::Null)]),
        "web:22",
        core("web:22", None),
    );
    assert_eq!(default_of(&app), None);
    // With no alias, as before.
    let app = open(&[at("h1", Value::Null)], json!({"candidates": []}));
    assert_eq!(default_of(&app), Some(Target::Host("h1".into())));
}

/// H4: under `Forward \u{203a}` a config alias, listed nowhere, still keeps another case away,
/// and what is picked has its row.
#[test]
fn the_forward_pill_knows_the_aliases_and_lists_what_it_picks() {
    let forward = |stub: Stub| {
        stub.with(
            "palette.scopes",
            json!({"scopes": [{"id": "forward", "words": ["forward"]}]}),
        )
    };
    let open = |fleet: &[Value], text: &str, reply: Value| {
        let mut stub = forward(hosts(fleet));
        stub.replies.insert("host.read_address".into(), Ok(reply));
        let mut app = opened_with(stub);
        pill_in(&mut app, "forward");
        assert!(app.scopes.pilled());
        type_in(&mut app, text);
        app
    };
    let mut app = open(&[saved("h1", "Web", "a.example")], "web", core("web", None));
    answer_all(&mut app, config("web"));
    assert_eq!(default_of(&app), None);
    let mut app = open(
        &[saved("h1", "one", "a.example")],
        "edge",
        core("edge", Some(("h1", true))),
    );
    answer_all(&mut app, json!({"candidates": []}));
    assert_eq!(default_of(&app), Some(Target::Host("h1".into())));
}

/// The held Return acts on the list as it is once the answer is in, not the one it was pressed on.
#[test]
fn a_held_return_runs_on_the_rebuilt_list() {
    let mut app = opened_with(ssh_pill(hosts(&web())));
    app.cx
        .quick
        .stub
        .as_mut()
        .expect("stub")
        .replies
        .insert("host.read_address".into(), Ok(read_of("web")));
    palette_on(&mut app, "ssh ");
    for c in "web".chars() {
        app.push_palette_query(&c.to_string());
        app.refilter();
        app.settle_palette();
    }
    enter_palette(&mut app);
    assert!(acts(&app).is_empty(), "{}", ran(&app));
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    answer(&mut app, IMPORT_DRY_RUN, config("web"));
    app.settle_palette();
    let opened = format!("{:?}", acts(&app));
    assert_eq!(acts(&app).len(), 1, "{opened}");
    assert!(opened.contains("/srv/team/config"), "{opened}");
}

/// A word and an option that no row would run says why nothing is listed.
#[test]
fn a_line_that_lists_nothing_beside_saved_hosts_says_why() {
    let line = "web -p 2222";
    let asked = json!({"text": line});
    let read = app_with_real_tabs(1).0.rt.call("host.read_address", asked);
    let app = on(
        "card",
        hosts(&[host("h1", "orders-db", json!({}))]),
        line,
        read.expect("read"),
    );
    let drawn = drawn(&app);
    assert!(
        drawn.iter().any(|t| t.contains("start with ssh")),
        "{drawn:?}"
    );
}
