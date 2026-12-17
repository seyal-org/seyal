mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn rows_carry_customer_presentation_beside_the_unchanged_fields() {
    let r = Runtime::new();
    let all = ok(&r, "actions.list", json!({}));
    let split = all
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "pane.split")
        .unwrap();
    assert_eq!(split["title"], "Pane: split", "existing field unchanged");
    let p = &split["presentation"];
    assert_eq!(p["title"], "Split Pane");
    assert_eq!(p["group"], "Panes");
    assert_eq!(p["visibility"], "primary");
    // An unlisted action still gets a title, group and a visibility.
    let any = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["presentation"]["visibility"] == "advanced")
        .count();
    assert!(any > 0);
    for a in all.as_array().unwrap() {
        assert!(
            a["presentation"]["title"]
                .as_str()
                .is_some_and(|t| !t.is_empty())
        );
    }
}

#[test]
fn search_ranks_word_starts_first_and_filters_by_visibility() {
    let r = Runtime::new();
    let s = ok(&r, "actions.search", json!({"query": "tab cre"}));
    assert_eq!(s["results"][0]["id"], "tab.create", "{s}");
    let s = ok(&r, "actions.search", json!({"query": "close pane"}));
    assert_eq!(s["results"][0]["presentation"]["title"], "Close Pane");
    // A prefix of the shown title beats scattered letters elsewhere.
    let s = ok(&r, "actions.search", json!({"query": "split"}));
    assert_eq!(s["results"][0]["presentation"]["title"], "Split Pane");
    // Empty query lists the palette's primary actions, in catalogue order, first.
    let primary = ok(
        &r,
        "actions.search",
        json!({"visibility": ["primary"], "limit": 100}),
    );
    assert!(
        primary["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["presentation"]["visibility"] == "primary")
    );
    assert!(primary["matches"].as_u64().unwrap() >= 40);
    let both = ok(
        &r,
        "actions.search",
        json!({"visibility": ["primary", "advanced"], "limit": 100}),
    );
    assert!(both["matches"].as_u64() > primary["matches"].as_u64());
    assert!(
        both["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["presentation"]["visibility"] != "automation")
    );
}

#[test]
fn unavailable_rows_carry_a_machine_readable_code() {
    let r = Runtime::new();
    let z = ok(&r, "actions.search", json!({"query": "zoom pane"}));
    let zoom = z["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "pane.zoom")
        .unwrap();
    assert_eq!(zoom["available"], false);
    assert_eq!(zoom["unavailable_code"], "needs_context");
    assert_eq!(zoom["unavailable_detail"], "pane");
    let reopen = ok(&r, "actions.search", json!({"query": "reopen closed pane"}));
    let row = &reopen["results"][0];
    assert_eq!(row["id"], "pane.reopen");
    assert_eq!(row["available"], false);
    assert_eq!(row["unavailable_code"], "nothing_to_reopen");
    let one_tab = ok(
        &r,
        "actions.search",
        json!({"query": "close other tabs", "context": {"tab": "t1"}}),
    );
    assert_eq!(one_tab["results"][0]["id"], "tab.close_others");
    assert_eq!(one_tab["results"][0]["unavailable_code"], "only_one_tab");
    let scoped = ok(
        &r,
        "actions.search",
        json!({"query": "split pane", "scopes": ["read"], "context": {"pane": "p1"}}),
    );
    assert_eq!(scoped["results"][0]["unavailable_code"], "needs_scope");
    // Available rows say nothing.
    let ready = ok(
        &r,
        "actions.search",
        json!({"query": "new tab", "scopes": ["control"], "context": {"workspace": "w1"}}),
    );
    assert_eq!(
        ready["results"][0]["available"], true,
        "{}",
        ready["results"][0]
    );
    assert!(ready["results"][0]["unavailable_code"].is_null());
}

#[test]
fn shortcuts_follow_the_live_key_table() {
    let r = Runtime::new();
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+alt+j", "action": "tab.create"}),
    );
    let s = ok(&r, "actions.search", json!({"query": "new tab"}));
    let row = &s["results"][0];
    assert_eq!(row["id"], "tab.create");
    let chords: Vec<_> = row["shortcuts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["chord"].as_str().unwrap().to_owned())
        .collect();
    assert!(chords.contains(&"ctrl+alt+j".to_owned()), "{chords:?}");
}
