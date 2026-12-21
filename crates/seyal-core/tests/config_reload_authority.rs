//! Managed config reloads may apply settings, but cannot change bindings that later run with the
//! window's authority.
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::{client::Client, runtime::Runtime, server};

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let sock = common::unique_socket("config-reload-authority");
    let path = sock.clone();
    thread::spawn(move || server::serve_with(rt, &path, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

fn configured_bindings(rt: &Arc<Runtime>) -> Vec<(String, String)> {
    rt.call("keys.list", json!({})).unwrap()["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|binding| binding["source"] == "config")
        .map(|binding| {
            (
                binding["chord"].as_str().unwrap().to_owned(),
                binding["action"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn config(chord: &str, font_size: u32) -> String {
    format!("version = 1\n[term]\nfont_size = {font_size}\n[keys]\nclose_pane = \"{chord}\"\n")
}

#[test]
fn token_reload_paths_preserve_bindings_while_applying_settings() {
    let dir = common::unique_dir("config-reload-authority");
    let file = dir.join("config.toml");
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    // SAFETY: this is the only test in this binary; set the config path before constructing the
    // runtime, socket server or watcher threads, and this test process is isolated.
    unsafe { std::env::set_var("SEYAL_CONFIG", &file) };
    let rt = Runtime::with_state(Some(state.join("layout.json")));
    std::fs::write(&file, config("ctrl+alt+k", 16)).unwrap();
    let initial = rt.call("config.reload", json!({})).unwrap();
    assert_eq!(initial["keys_applied"], true);
    let before = configured_bindings(&rt);
    assert_eq!(before, [("ctrl+alt+k".into(), "pane.close".into())]);

    let grant = rt
        .call(
            "token.issue",
            json!({
                "label": "config reload regression",
                "kind": "agent",
                "subject": "test",
                "ttl_secs": 600,
                "scopes": ["read", "control"]
            }),
        )
        .unwrap();
    let sock = serve(rt.clone());
    let mut client = Client::connect(&sock).unwrap();
    client
        .call("core.auth", json!({"token": grant["token"]}))
        .unwrap();

    // The watcher-style action reads the default config and updates unrelated settings, but must
    // not replace the already-loaded key layer.
    std::fs::write(&file, config("ctrl+alt+shift+l", 17)).unwrap();
    let watched = client.call("config.reload_if_changed", json!({})).unwrap();
    assert_eq!(watched["changed"], true);
    assert_eq!(watched["keys_applied"], false);
    assert_eq!(configured_bindings(&rt), before);
    assert_eq!(
        client
            .call("settings.get", json!({"key": "term.font_size"}))
            .unwrap()["value"],
        17
    );
    let repeated = client.call("config.reload_if_changed", json!({})).unwrap();
    assert_eq!(repeated["changed"], false);
    assert_eq!(repeated["keys_applied"], false);
    // An explicit reload also cannot replace the key layer, while its unrelated setting change
    // remains available to the authorized caller.
    std::fs::write(&file, config("ctrl+alt+shift+cmd+l", 18)).unwrap();
    let direct = client.call("config.reload", json!({})).unwrap();
    assert_eq!(direct["keys_applied"], false);
    assert_eq!(configured_bindings(&rt), before);
    assert_eq!(
        client
            .call("settings.get", json!({"key": "term.font_size"}))
            .unwrap()["value"],
        18
    );

    // The managed reload remembered the settings stamp but left the key layer pending. The actual
    // config watcher still applies that layer.
    rt.start_config_watcher(Duration::from_millis(50));
    let expected = [("ctrl+alt+shift+cmd+l".into(), "pane.close".into())];
    let deadline = Instant::now() + Duration::from_secs(5);
    while configured_bindings(&rt) != expected {
        assert!(
            Instant::now() < deadline,
            "the config watcher did not apply the pending key binding"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let unchanged = rt.call("config.reload_if_changed", json!({})).unwrap();
    assert_eq!(unchanged["changed"], false);
    assert_eq!(unchanged["keys_applied"], false);
}
