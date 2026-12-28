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
