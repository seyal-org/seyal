//! Key bindings that were asked for and not applied reach a client through `keys.conflicts`
//! (#145): bad entries of the saved bindings file and of the config file's `[keys]` table.
mod common;

use std::path::PathBuf;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn keys_conflicts_lists_bad_entries_of_the_bindings_file_and_the_config_keys_table() {
    let dir = common::unique_dir("keys-problems");
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("keybindings.json"),
        json!([
            {"context": "global", "chord": "ctrl+alt+k", "binding": {"action": "pane.zoom_toggle", "params": null, "repeat": false}},
            {"context": "global", "chord": "ctrl+alt+j", "binding": {"action": "no.such_action", "params": null, "repeat": false}},
            {"context": "global", "chord": "Ctrl+Nope", "binding": {"action": "pane.close", "params": null, "repeat": false}},
        ])
        .to_string(),
    )
    .unwrap();
    let file = PathBuf::from(std::env::var_os("SEYAL_CONFIG").expect("common sets SEYAL_CONFIG"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "version = 1\n[keys]\nsplit_right = \"ctrl+alt+r\"\nbogus_command = \"ctrl+alt+x\"\nrepeat_ms = \"soon\"\n",
    )
    .unwrap();
    let rt = Runtime::with_state(Some(state.join("layout.json")));
    rt.call("config.reload", json!({})).unwrap();
    // A bad key *setting* in the same table is a config issue under the setting's own key, and
    // not a shortcut that was not applied.
    let issues = rt.call("config.issues", json!({})).unwrap();
    assert!(
        issues["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["field"] == "keys.repeat_ms"),
        "{issues}"
    );
    let c = rt.call("keys.conflicts", json!({})).unwrap();
    let problems = c["problems"].as_array().expect("problems listed");
    let saved: Vec<_> = problems
        .iter()
        .filter(|p| p["source"] == "keybindings")
        .collect();
    assert_eq!(saved.len(), 2, "{problems:?}");
    assert!(
        saved.iter().any(|p| p["chord"] == "ctrl+alt+j"
            && p["message"].as_str().unwrap().contains("no longer exists")),
        "{saved:?}"
    );
    assert!(saved.iter().any(|p| p["chord"] == "Ctrl+Nope"), "{saved:?}");
    let config: Vec<_> = problems
        .iter()
        .filter(|p| p["source"] == "config")
        .collect();
    assert_eq!(config.len(), 1, "{problems:?}");
    assert_eq!(config[0]["field"], "keys.bogus_command");
    assert_eq!(config[0]["line"], 4);
    // The good entries still apply, and the conflict list is unchanged in shape.
    assert!(c["conflicts"].is_array());
    let bound = rt.call("keys.list", json!({})).unwrap()["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["chord"] == "ctrl+alt+k" && b["action"] == "pane.zoom_toggle");
    assert!(bound);
    // With the file fixed, its problems are gone.
    std::fs::write(&file, "version = 1\n[keys]\nsplit_right = \"ctrl+alt+r\"\n").unwrap();
    rt.call("config.reload", json!({})).unwrap();
    let c = rt.call("keys.conflicts", json!({})).unwrap();
    assert!(
        c["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["source"] != "config")
    );

    // The palette's favorite key over a palette-context binding is reported, and only then.
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+d", "action": "pane.zoom_toggle", "context": "palette"}),
    )
    .unwrap();
    let clash = |rt: &std::sync::Arc<Runtime>| {
        rt.call("keys.conflicts", json!({})).unwrap()["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["source"] == "setting" && p["field"] == "palette.favorite_key")
            .count()
    };
    assert_eq!(clash(&rt), 1);
    rt.call(
        "settings.set",
        json!({"key": "palette.favorite_key", "value": "ctrl+shift+f"}),
    )
    .unwrap();
    assert_eq!(clash(&rt), 0);
}
