//! A name typed exactly is first in the pills, and a forward is asked once (`app::rules`).

use serde_json::json;

use super::*;

fn contexts() -> serde_json::Value {
    json!({"contexts": [
        {"name": "prod-eu", "cluster": "a", "namespace": "payments", "current": true},
        {"name": "prod", "cluster": "b", "namespace": "payments", "current": false}],
        "omitted": 0, "recent": [{"context": "prod", "namespace": "web-old", "last_ms": 5},
          {"context": "prod", "namespace": "web", "last_ms": 3}]})
}

fn lit(app: &App) -> Option<String> {
    let row = app.filtered.get(app.selected)?;
    row["title"].as_str().map(str::to_owned)
}

fn in_contexts() -> App {
    let mut app = palette_with(hosts(&saved()));
    typing(&mut app, "k8s ");
    answer(&mut app, "kube.contexts", contexts());
    app
}

#[test]
fn a_context_typed_exactly_is_lit_first_and_part_of_a_name_searches() {
    let mut app = in_contexts();
    typing(&mut app, "prod");
    assert_eq!(lit(&app).as_deref(), Some("prod"), "{:?}", titles(&app));
    let mut app = in_contexts();
    typing(&mut app, "pro");
    assert_eq!(lit(&app).as_deref(), Some("prod-eu"), "{:?}", titles(&app));
    key(&mut app, NamedKey::Enter);
    assert_eq!(pills(&app).len(), 2, "the first match is opened");
}

#[test]
fn a_namespace_opens_as_typed_never_a_longer_one() {
    for typed in ["web", "pay"] {
        let mut app = in_contexts();
        typing(&mut app, "prod");
        key(&mut app, NamedKey::Enter);
        typing(&mut app, typed);
        key(&mut app, NamedKey::Enter);
        let opened: Vec<_> = launched(&app)
            .iter()
            .filter(|(n, _)| n == "kube.open_pane")
            .collect();
        assert_eq!(opened.len(), 1, "{typed}: {:?}", titles(&app));
        assert_eq!(opened[0].1["namespace"], typed, "{opened:?}");
    }
}

#[test]
fn a_forward_is_asked_once_until_answered() {
    let rules = json!([{"rule_id": "r1", "kind": "local", "listen_port": 8080,
        "target_host": "10.0.4.50", "target_port": 80, "label": "Admin page", "state": "closed"}]);
    let mut app = palette_with(hosts(&saved()).with("forward.rule_list", rules));
    typing(&mut app, "forward ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Enter);
    for _ in 0..3 {
        if app.overlay != Overlay::Palette {
            break;
        }
        select(&mut app, "Admin page");
        key(&mut app, NamedKey::Enter);
    }
    let opened = launched(&app);
    let opened = opened.iter().filter(|(n, _)| n == "forward.open");
    assert_eq!(opened.count(), 1);
}
