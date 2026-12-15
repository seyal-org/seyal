#![cfg(unix)]
//! The confirmation card through the real window pipeline (the offscreen snapshot harness):
//! closing a pane asks first, Cancel is the default, Esc cancels, Tab then Enter closes. Skipped
//! when no GPU adapter is available.
mod common;

use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Runs the harness; Ok(false) when there is no GPU.
fn run(tag: &str, steps: Vec<Value>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join(format!("seyal-confirm-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            "800x500",
            "--scale",
            "1",
            "--script",
            dir.join("steps.json").to_str().unwrap(),
        ])
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let _ = common::remove_own(&dir);
    if out.status.success() {
        return Ok(true);
    }
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    if common::no_gpu(&err) {
        common::skipped(&format!("confirm GPU test: {err}"));
        return Ok(false);
    }
    Err(err)
}

fn split() -> Vec<Value> {
    vec![
        json!({"action":"pane.split","params":{"dir":"right"}}),
        json!({"assert_views":2}),
    ]
}

#[test]
fn closing_a_pane_asks_with_buttons_and_cancel_is_the_default() {
    let mut steps = split();
    // Cmd+W (Ctrl+Shift+W elsewhere) opens the card; Enter on the default button cancels.
    let close = if cfg!(target_os = "macos") {
        "Cmd+W"
    } else {
        "Ctrl+Shift+W"
    };
    steps.push(json!({"key": close}));
    steps.push(json!({"key": "Enter"}));
    steps.push(json!({"assert_views":2}));
    // Esc cancels too.
    steps.push(json!({"key": close}));
    steps.push(json!({"key": "Escape"}));
    steps.push(json!({"assert_views":2}));
    // Tab moves to the action; Enter then closes the pane.
    steps.push(json!({"key": close}));
    steps.push(json!({"key": "Tab"}));
    steps.push(json!({"key": "Enter"}));
    steps.push(json!({"wait_ms":500}));
    steps.push(json!({"assert_views":1}));
    if let Err(e) = run("keys", steps) {
        panic!("{e}");
    }
}

#[test]
fn a_click_on_the_close_button_closes_and_one_on_cancel_does_not() {
    // The card is centred in the 800x500 window: its buttons sit on the right of the bottom row.
    let close = if cfg!(target_os = "macos") {
        "Cmd+W"
    } else {
        "Ctrl+Shift+W"
    };
    let mut steps = split();
    steps.push(json!({"key": close}));
    steps.push(json!({"confirm_click": "cancel"}));
    steps.push(json!({"assert_views":2}));
    steps.push(json!({"key": close}));
    steps.push(json!({"confirm_click": "accept"}));
    steps.push(json!({"wait_ms":500}));
    steps.push(json!({"assert_views":1}));
    if let Err(e) = run("click", steps) {
        panic!("{e}");
    }
}
