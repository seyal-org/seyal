//! A line that comes in one piece is what it says: no paste turns into a pill, and no
//! `ssh <name>` picks a saved host of that name.

use super::*;

fn fleet() -> Stub {
    hosts(&[host("h1", "staging-web", json!({}))])
}

fn ran(app: &App) -> Vec<(String, Value)> {
    let all = sent(app).iter().chain(launched(app));
    all.filter(|(n, _)| n.starts_with("remote.open"))
        .cloned()
        .collect()
}

fn as_typed(app: &App, line: &str) {
    let ran = ran(app);
    assert_eq!(ran.len(), 1, "{line}: {ran:?}");
    assert_eq!(ran[0].0, "remote.open_typed", "{line}: {ran:?}");
    assert_eq!(ran[0].1["text"], line, "{ran:?}");
}

/// Core's reading of `ssh <name>`.
fn command(line: &str, name: &str) -> Value {
    json!({"kind": "command", "display": line, "user": null, "host": name, "port": null})
}

#[test]
fn a_pasted_ssh_name_runs_as_typed_in_the_palette() {
    for name in ["staging-web", "Staging-Web", "gpu9"] {
        let line = format!("ssh {name}");
        let mut app = palette_with(fleet());
        app.push_palette_query(&line);
        app.refilter_now();
        assert!(pills(&app).is_empty(), "{line}: {:?}", pills(&app));
        answer(&mut app, "host.read_address", command(&line, name));
        app.settle_palette();
        key(&mut app, NamedKey::Enter);
        as_typed(&app, &line);
    }
}

#[test]
fn a_pasted_ssh_name_runs_as_typed_in_quick_connect() {
    let words = words(&palette());
    for name in ["staging-web", "Staging-Web", "gpu9"] {
        let line = format!("ssh {name}");
        let stub = fleet()
            .with("palette.scopes", words.clone())
            .with("host.read_address", command(&line, name));
        let mut app = opened_with(stub);
        type_in(&mut app, &line);
        assert!(pills(&app).is_empty(), "{line}: {:?}", pills(&app));
        assert_eq!(app.cx.quick.field, line);
        named(&mut app, NamedKey::Enter);
        as_typed(&app, &line);
    }
}

#[test]
fn no_other_scope_word_takes_a_paste_either() {
    for line in ["ssh ", "k8s prod", "forward staging-web", "ssh   spaced"] {
        let mut app = palette_with(fleet());
        app.push_palette_query(line);
        app.refilter_now();
        assert!(pills(&app).is_empty(), "{line}: {:?}", pills(&app));
    }
    // Space or Tab after the lone word still makes one, also after a pasted word.
    let mut app = palette_with(fleet());
    app.push_palette_query("ssh");
    app.refilter_now();
    key(&mut app, NamedKey::Tab);
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
}

const ADMIN: &str = "kubernetes-admin@kubernetes";

fn admin_context() -> Value {
    json!({"contexts": [{"name": ADMIN, "cluster": "kubernetes", "current": true}],
        "recent": []})
}

fn admin_read() -> Value {
    json!({"kind": "address", "display": ADMIN, "user": "kubernetes-admin",
        "host": "kubernetes"})
}

fn answered_card(stub: Stub) -> App {
    let words = words(&palette());
    let mut app = opened_with(stub.with("palette.scopes", words));
    type_in(&mut app, ADMIN);
    app
}

fn both_listed(rows: &[String], what: &str) {
    assert!(rows.iter().any(|r| r == ADMIN), "{what}: {rows:?}");
    let connect = format!("Connect to {ADMIN}");
    assert!(rows.contains(&connect), "{what}: {rows:?}");
}

/// The text is a context's name and reads as `user@host`: the person says which.
#[test]
fn a_context_named_like_an_address_is_never_reached_by_ssh_on_return_alone() {
    let stub = fleet().with("host.read_address", admin_read());
    let mut app = answered_card(stub);
    // Before the contexts are read, Return waits: the name may be one of them.
    named(&mut app, NamedKey::Enter);
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
    answer(&mut app, "kube.contexts", admin_context());
    both_listed(&listed(&app), "card");
    named(&mut app, NamedKey::Enter);
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
    // In the palette too.
    let mut app = palette_with(fleet().with("host.read_address", admin_read()));
    app.push_palette_query(ADMIN);
    app.refilter();
    app.settle_palette();
    if app.cx.quick.awaiting_contexts.is_some() {
        answer(&mut app, "kube.contexts", admin_context());
        app.settle_palette();
    }
    both_listed(&titles(&app), "palette");
    key(&mut app, NamedKey::Enter);
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
}

/// A label or an alias spelled like an address that goes elsewhere is listed beside running
/// the text, and Return takes neither.
#[test]
fn a_name_like_an_address_that_goes_elsewhere_leaves_the_choice() {
    let labelled = hosts(&[host("h1", ADMIN, json!({"host": "elsewhere.example"}))])
        .with("host.read_address", admin_read());
    let mut app = answered_card(labelled);
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    both_listed(&listed(&app), "label");
    named(&mut app, NamedKey::Enter);
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
}

fn reading_said(rows: &[String]) -> bool {
    rows.iter()
        .any(|r| r == "Reading Kubernetes contexts\u{2026}")
}

/// A list of contexts that never answers holds a typed address for a moment, no longer.
#[test]
fn contexts_that_never_answer_hold_an_address_only_so_long() {
    let soon = std::time::Duration::from_millis(1400);
    let late = std::time::Duration::from_millis(1600);
    let stub = fleet().with("host.read_address", admin_read());
    // In the card.
    let mut app = answered_card(stub);
    let pressed = std::time::Instant::now();
    named(&mut app, NamedKey::Enter);
    assert!(reading_said(&drawn(&app)));
    app.cx_tick(pressed + soon);
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
    app.cx_tick(pressed + late);
    as_typed(&app, ADMIN);
    // In the palette, which runs a typed address only where a saved host is at it.
    let at_address = hosts(&[host(
        "h1",
        "box",
        json!({"host": "kubernetes", "user": "kubernetes-admin"}),
    )]);
    let mut app = palette_with(at_address.with("host.read_address", admin_read()));
    app.push_palette_query(ADMIN);
    app.refilter();
    app.settle_palette();
    let pressed = std::time::Instant::now();
    key(&mut app, NamedKey::Enter);
    assert!(reading_said(&titles(&app)), "{:?}", titles(&app));
    app.cx_tick(pressed + soon);
    app.settle_palette();
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
    app.cx_tick(pressed + late);
    app.settle_palette();
    let ran = ran(&app);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(ran[0].1["host_id"], "h1", "{ran:?}");
}

/// A list that answers in time is used: the context's name is not run.
#[test]
fn contexts_that_answer_in_time_are_still_asked_about_a_name() {
    let mut app = answered_card(fleet().with("host.read_address", admin_read()));
    let pressed = std::time::Instant::now();
    named(&mut app, NamedKey::Enter);
    answer(&mut app, "kube.contexts", admin_context());
    app.cx_tick(pressed + std::time::Duration::from_secs(5));
    assert!(ran(&app).is_empty(), "{:?}", ran(&app));
    assert!(!reading_said(&drawn(&app)));
}

/// Against Core itself: a config of several name pages is listed whole, by the last alias and
/// the files' stamp.
#[test]
fn core_pages_a_long_config_by_name() {
    let dir = std::env::temp_dir().join(format!("seyal-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("config");
    let config: String = (0..700)
        .map(|i| format!("Host box-{i:03}\n  HostName 10.9.{}.{}\n", i / 250, i % 250))
        .collect();
    std::fs::write(&path, config).expect("config");
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    let set = json!({"key": "remote.ssh_config_path", "value": path});
    app.rt.call("settings.set", set).expect("the setting");
    show_quick(&mut app);
    let listed = &app.cx.quick.data.config;
    assert!(app.cx.quick.data.config_read && !app.cx.quick.data.config_cut);
    assert_eq!(listed.len(), 700, "{:?}", app.cx.quick.error);
    assert_eq!(listed[699].alias, "box-699");
    let _ = crate::test_support::remove_own(&dir);
}
