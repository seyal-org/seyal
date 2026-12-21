//! No key runs an action that decides who may do what, however the binding got there: the same
//! rule, read from the policy table, covers `keys.bind`, the config file's `[keys]` and the saved
//! `keybindings.json` (#379).
mod common;

use std::{path::Path, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    policy::{self, Effect},
    runtime::{ACTIONS, Runtime},
};

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn runtime(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

/// Every action the policy table rates as changing authority, plus ones a person owns for another
/// reason (settings, the config file, the bindings themselves, dismissing a request).
fn refused() -> Vec<&'static str> {
    ACTIONS
        .iter()
        .filter(|a| policy::of(a).unwrap().effect == Effect::Authority)
        .map(|a| a.name)
        .chain([
            "settings.set",
            "settings.reset",
            "config.reload",
            "config.reload_if_changed",
            "config.init",
            "keys.bind",
            "keys.unbind",
            "keys.reset",
            "keys.preset",
            "request.cancel",
            "privacy.delete",
            "state.rollback",
            "core.stop",
            "core.shutdown",
        ])
        .collect()
}

#[test]
fn no_authority_action_can_be_bound_by_call_or_config_file() {
    let d = common::unique_dir("keys");
    let rt = runtime(&d);
    let names = refused();
    assert!(names.contains(&"plugin.activate") && names.contains(&"approval.request"));
    let bound: Vec<&str> = names
        .iter()
        .filter(|n| {
            let p = json!({"chord": "ctrl+alt+9", "action": n, "replace": true});
            rt.call("keys.bind", p).map_err(|e| e.code) != Err("denied".into())
        })
        .copied()
        .collect();
    assert!(bound.is_empty(), "keys.bind accepted {bound:?}");

    let f = d.join("config.toml");
    let lines: String = names
        .iter()
        .enumerate()
        .map(|(i, n)| format!("\"{n}\" = \"ctrl+k ctrl+alt+f{} {}\"\n", i % 24 + 1, i / 24))
        .collect();
    std::fs::write(
        &f,
        format!("version = 1\n[keys]\n{lines}\"pane.zoom\" = \"ctrl+alt+z\"\n"),
    )
    .unwrap();
    ok(&rt, "config.reload", json!({"path": f}));
    let listed = ok(&rt, "keys.list", json!({}));
    let from_file: Vec<&str> = listed["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["source"] == "config")
        .map(|b| b["action"].as_str().unwrap())
        .collect();
    assert_eq!(from_file, ["pane.zoom"], "an ordinary action still binds");
}

#[test]
fn a_saved_binding_for_a_refused_action_is_ignored_and_reported() {
    let d = common::unique_dir("saved-keys");
    let names = refused();
    // One context each, so every entry is otherwise valid.
    let mut items: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            json!({"context": format!("c{i}"), "chord": "ctrl+q",
                "binding": {"action": n, "params": {}}})
        })
        .collect();
    items.push(
        json!({"context": "global", "chord": "ctrl+alt+z", "binding": {"action": "pane.zoom"}}),
    );
    // Over a default chord: the default comes back, the refused action does not run.
    items.push(json!({"context": "global", "chord": "ctrl+shift+t",
        "binding": {"action": "settings.set", "params": {"key": "mcp.grant", "value": true}}}));
    std::fs::write(d.join("keybindings.json"), json!(items).to_string()).unwrap();

    let rt = runtime(&d);
    let listed = ok(&rt, "keys.list", json!({}));
    let all = listed["bindings"].as_array().unwrap();
    let bound: Vec<&str> = all
        .iter()
        .map(|b| b["action"].as_str().unwrap())
        .filter(|a| names.contains(a))
        .collect();
    assert!(bound.is_empty(), "loaded {bound:?}");
    let on = |chord: &str| all.iter().find(|b| b["chord"] == chord).unwrap().clone();
    assert_eq!(on("ctrl+alt+z")["source"], "user");
    assert_eq!(on("ctrl+shift+t")["action"], "tab.create");
    assert_eq!(on("ctrl+shift+t")["source"], "default");

    let doctor = ok(&rt, "keys.doctor", json!({})).to_string();
    for n in &names {
        assert!(
            doctor.contains(&format!(
                "a stored binding was ignored: {n} cannot be bound to a key"
            )),
            "{n}: {doctor}"
        );
    }
}

#[test]
fn every_preset_and_default_binding_is_allowed_by_the_rule() {
    let d = common::unique_dir("presets");
    for preset in ["prefix", "modal"] {
        let rt = runtime(&d);
        ok(&rt, "keys.preset", json!({"name": preset}));
        let before = ok(&rt, "keys.list", json!({}));
        drop(rt);
        // Read back from the saved file, through the filter.
        assert_eq!(ok(&runtime(&d), "keys.list", json!({})), before, "{preset}");
    }
}
