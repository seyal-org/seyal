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
    if app.cx.quick.awaiting_contexts {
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
