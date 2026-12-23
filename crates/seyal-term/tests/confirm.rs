#![cfg(unix)]
//! Closing a pane through the real window pipeline (the offscreen snapshot harness): an idle
//! pane closes at once and Cmd+Shift+T brings it back; a pane running a program asks in its
//! strip, where Keep is the default, Esc keeps and Tab then Enter closes. Skipped when no GPU
//! adapter is available.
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

fn split(argv: Option<&[&str]>) -> Vec<Value> {
    let mut params = json!({"dir":"right"});
    if let Some(argv) = argv {
        params["argv"] = json!(argv);
    }
    vec![
        json!({"action":"pane.split","params":params}),
        json!({"assert_views":2}),
        // The shell starts its program asynchronously; the strip is decided from what runs.
        json!({"wait_ms":1500}),
    ]
}

fn chord(mac: &str, other: &str) -> &'static str {
    if cfg!(target_os = "macos") {
        Box::leak(mac.to_owned().into_boxed_str())
    } else {
        Box::leak(other.to_owned().into_boxed_str())
    }
}

#[test]
fn closing_a_pane_running_a_program_asks_in_a_strip_and_keep_is_the_default() {
    let close = chord("Cmd+W", "Ctrl+Shift+W");
    let mut steps = split(Some(&["/bin/sh", "-c", "sleep 30"]));
    // Enter on the default button keeps the pane.
    steps.push(json!({"key": close}));
    steps.push(json!({"key": "Enter"}));
    steps.push(json!({"assert_views":2}));
    // Esc keeps too.
    steps.push(json!({"key": close}));
    steps.push(json!({"key": "Escape"}));
    steps.push(json!({"assert_views":2}));
    // Tab moves to Close pane; Enter then closes it.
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
fn closing_an_idle_pane_closes_at_once_and_reopen_brings_it_back() {
    let close = chord("Cmd+W", "Ctrl+Shift+W");
    let reopen = chord("Cmd+Shift+T", "Ctrl+Shift+Z");
    let mut steps = split(None);
    steps.push(json!({"key": close}));
    steps.push(json!({"wait_ms":500}));
    steps.push(json!({"assert_views":1}));
    steps.push(json!({"key": reopen}));
    steps.push(json!({"wait_ms":500}));
    steps.push(json!({"assert_views":2}));
    if let Err(e) = run("idle", steps) {
        panic!("{e}");
    }
}

#[test]
fn shift_tab_in_the_strip_goes_back_to_the_link_and_enter_there_leaves_the_pane_open() {
    let close = chord("Cmd+W", "Ctrl+Shift+W");
    let mut steps = split(Some(&["/bin/sh", "-c", "sleep 30"]));
    steps.push(json!({"key": close}));
    // Shift+Tab from Keep wraps to "Don't ask again"; Enter there opens Settings, not a close.
    steps.push(json!({"key": "Shift+Tab"}));
    steps.push(json!({"key": "Enter"}));
    steps.push(json!({"key": "Escape"}));
    steps.push(json!({"assert_views":2}));
    if let Err(e) = run("shift-tab", steps) {
        panic!("{e}");
    }
}

#[test]
fn closing_a_tab_still_asks_in_the_centred_card_cancel_keeps_and_accept_closes() {
    // Two tabs of one pane each, in the title bar; the shown tab's close button is at about (504, 27)
    // in a 800x500 window, where the title-bar search field is hidden because the tabs fit only
    // without it (the capsule's width follows the measured face, which differs a little between
    // the debug and release builds; 504 is the button's centre in the debug build the tests use).
    let steps = |last: Value| {
        vec![
            json!({"action":"settings.set","params":{"key":"ui.tabs","value":"titlebar"}}),
            // Named tabs: an unrenamed one shows its folder, whose length depends on where the
            // test runs, and the button's place depends on the capsule's width.
            json!({"action":"tab.rename","params":{"tab":"active","name":"Terminal 1"}}),
            json!({"action":"tab.create","params":{"workspace":"active","name":"Terminal 2"}}),
            json!({"wait_ms":500}),
            json!({"assert_panes":2}),
            json!({"mouse":"move","x":504,"y":27}),
            json!({"mouse":"down","x":504,"y":27}),
            json!({"mouse":"up","x":504,"y":27}),
            last,
            json!({"wait_ms":500}),
        ]
    };
    let mut cancel = steps(json!({"confirm_click": "cancel"}));
    cancel.push(json!({"assert_panes":2}));
    if let Err(e) = run("tab-cancel", cancel) {
        panic!("{e}");
    }
    let mut accept = steps(json!({"confirm_click": "accept"}));
    accept.push(json!({"assert_panes":1}));
    if let Err(e) = run("tab-accept", accept) {
        panic!("{e}");
    }
}
