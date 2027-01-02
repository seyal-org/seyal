//! The ⌘K row menu is read from the catalogue and the registry: every item is one typed action
//! whose parameter names the row's kind, so nothing a client lists is invented by the client.

mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const KINDS: [&str; 6] = ["layout", "agent", "tab", "pane", "workspace", "host"];

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn menu(r: &Arc<Runtime>, kind: &str, context: Value) -> Vec<Value> {
    ok(
        r,
        "actions.search",
        json!({"row": kind, "context": context}),
    )["results"]
        .as_array()
        .unwrap()
        .clone()
}

fn titles(items: &[Value]) -> Vec<&str> {
    items
        .iter()
        .map(|i| i["row"]["title"].as_str().unwrap())
        .collect()
}

#[test]
fn every_item_is_a_registered_action_whose_parameter_names_the_rows_kind() {
    let r = Runtime::new();
    let registry = ok(&r, "actions.list", json!({}));
    let mut seen = 0;
    for kind in KINDS {
        let items = menu(&r, kind, json!({}));
        assert!(!items.is_empty(), "{kind} rows have a menu");
        for item in &items {
            let spec = registry
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["id"] == item["name"])
                .unwrap_or_else(|| panic!("{} is not a registered action", item["name"]));
            let param = item["row"]["param"].as_str().unwrap();
            let arg = spec["args"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["name"] == param)
                .unwrap_or_else(|| panic!("{} has no parameter {param}", item["name"]));
            assert_eq!(arg["kind"], kind, "{} {param}", item["name"]);
            seen += 1;
        }
    }
    // A catalogue entry that no kind surfaces would be a silently dropped menu item.
    // (Malformed entries and entries past the fourth of an action are dropped by the reader.)
    let catalogue = include_str!("../src/action_catalogue.toml");
    let written = catalogue.matches("{ kind = \"").count();
    assert_eq!(seen, written, "every catalogue row entry is listed");
    assert_eq!(
        catalogue.matches("{ kind = \"").count(),
        catalogue.matches(", rank = ").count(),
        "every catalogue row entry says its rank"
    );
}

#[test]
fn a_layout_and_an_agent_list_what_they_can_do_in_menu_order() {
    let r = Runtime::new();
    let layout = menu(&r, "layout", json!({"tab": "t1"}));
    assert_eq!(titles(&layout), ["Replace This Tab", "Delete Layout"]);
    assert!(layout.iter().all(|i| i["row"]["param"] == "name"));
    assert_eq!(layout[0]["row"]["destructive"], false);
    assert_eq!(layout[1]["row"]["destructive"], true, "Delete is a destroy");
    assert_eq!(layout[1]["name"], "layout.template.delete");

    let agent = menu(&r, "agent", json!({}));
    assert_eq!(
        titles(&agent),
        [
            "Go to Agent",
            "Show Changes",
            "Pass to Another Agent…",
            "Quiet Alerts…",
            "Rename Agent…",
            "Interrupt",
            "Stop Agent"
        ]
    );
    assert_eq!(agent[1]["name"], "agent.focus");
    assert_eq!(agent[1]["row"]["preset"], json!({"panel": "changes"}));
    assert_eq!(agent[6]["row"]["destructive"], true);
}

#[test]
fn the_row_supplies_its_own_target_but_not_the_others() {
    let r = Runtime::new();
    // Closing a tab needs no tab in the context: the row is the tab. "Close Other Tabs" depends
    // on what exists (another tab in the workspace), not on the context: with one tab it is
    // unavailable for its own stated reason, with two every entry is.
    let t = Runtime::new();
    let ws = ok(&t, "workspace.create", json!({"name": "w"}));
    ok(
        &t,
        "tab.create",
        json!({"workspace": ws["workspace"], "argv": ["/bin/sh"]}),
    );
    let one = menu(&t, "tab", json!({}));
    let lonely: Vec<_> = one.iter().filter(|i| i["available"] == false).collect();
    assert_eq!(lonely.len(), 1, "{one:?}");
    assert_eq!(lonely[0]["unavailable_code"], "only_one_tab");
    ok(
        &t,
        "tab.create",
        json!({"workspace": ws["workspace"], "argv": ["/bin/sh"]}),
    );
    let tab = menu(&t, "tab", json!({}));
    assert!(tab.iter().all(|i| i["available"] == true), "{tab:?}");
    // Replacing a tab's layout needs the tab to replace, which the row does not supply.
    let without = menu(&r, "layout", json!({}));
    assert_eq!(without[0]["available"], false);
    assert_eq!(without[0]["unavailable_reason"], "needs a tab");
    assert_eq!(without[1]["available"], true);
    let only = ok(
        &r,
        "actions.search",
        json!({"row": "layout", "available": true}),
    );
    assert_eq!(only["matches"], 1);
}

#[test]
fn a_row_of_an_unknown_kind_is_refused_and_an_unknown_panel_is_too() {
    let r = Runtime::new();
    let e = r
        .call("actions.search", json!({"row": "host-ish"}))
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    let e = r
        .call("agent.focus", json!({"agent": "a", "panel": "nonsense"}))
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}

#[test]
fn the_palettes_own_search_still_takes_every_parameter_it_sends() {
    let r = Runtime::new();
    let found = ok(
        &r,
        "actions.search",
        json!({"query": "open saved layout", "visibility": ["primary", "advanced"],
            "catalogued": true, "context": {}, "limit": 10, "offset": 0, "brief": true}),
    );
    let ids: Vec<&str> = found["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"layout.template.load"), "{ids:?}");
}

#[test]
fn show_changes_focuses_the_agents_pane_and_shows_the_changes_view() {
    let r = Runtime::new();
    let ws = ok(&r, "workspace.create", json!({"name": "W"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "name": "t", "argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    ok(
        &r,
        "agent.start",
        json!({"name": "bot", "kind": "shell", "argv": ["/bin/sh", "-c", "sleep 30"],
            "placement": "split"}),
    );
    let got = ok(&r, "agent.get", json!({"agent": "bot"}));
    let pane = got["pane"]
        .as_str()
        .unwrap_or_else(|| panic!("the agent has a pane: {got}"));
    let shown = ok(
        &r,
        "agent.focus",
        json!({"agent": "bot", "panel": "changes"}),
    );
    assert_eq!(shown["focused"], true);
    assert_eq!(shown["pane"], pane);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "ui.right_panel"}))["value"],
        "changes"
    );
    // Without a panel it only focuses, as before.
    ok(
        &r,
        "settings.set",
        json!({"key": "ui.right_panel", "value": "hidden"}),
    );
    ok(&r, "agent.focus", json!({"agent": "bot"}));
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "ui.right_panel"}))["value"],
        "hidden"
    );
}

#[test]
fn the_row_actions_key_is_empty_for_the_platforms_own_or_one_chord_with_a_modifier() {
    let r = Runtime::new();
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "palette.actions_key"}))["value"],
        ""
    );
    for good in ["ctrl+shift+k", "alt+k", ""] {
        ok(
            &r,
            "settings.set",
            json!({"key": "palette.actions_key", "value": good}),
        );
    }
    for bad in ["k", "Ctrl+K", "ctrl+b k"] {
        let e = r
            .call(
                "settings.set",
                json!({"key": "palette.actions_key", "value": bad}),
            )
            .unwrap_err();
        assert!(
            e.message.contains("palette.actions_key"),
            "{bad}: {}",
            e.message
        );
    }
}

#[test]
fn the_row_actions_key_is_reported_when_it_shadows_a_palette_binding_or_the_favorite_key() {
    let rt = Runtime::new();
    let clash = |rt: &Arc<Runtime>| {
        ok(rt, "keys.conflicts", json!({}))["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["source"] == "setting" && p["field"] == "palette.actions_key")
            .count()
    };
    ok(
        &rt,
        "settings.set",
        json!({"key": "palette.actions_key", "value": "ctrl+shift+k"}),
    );
    assert_eq!(clash(&rt), 0);
    ok(
        &rt,
        "keys.bind",
        json!({"chord": "ctrl+shift+k", "action": "pane.zoom_toggle", "context": "palette"}),
    );
    assert_eq!(clash(&rt), 1, "a palette binding on the chord never runs");
    ok(
        &rt,
        "settings.set",
        json!({"key": "palette.favorite_key", "value": "ctrl+shift+k"}),
    );
    assert_eq!(
        clash(&rt),
        2,
        "the favorite key on the same chord never runs either"
    );
    ok(
        &rt,
        "settings.set",
        json!({"key": "palette.actions_key", "value": "alt+k"}),
    );
    assert_eq!(clash(&rt), 0);
}
