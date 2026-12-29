#![cfg(unix)]
//! Whole-window flows through the real window pipeline (the offscreen snapshot harness): default
//! shortcuts, typing into a second pane, and overlays that must change what is drawn. Each flow
//! runs `seyal-term --snapshot --script` with its own HOME, state and socket. Skipped, and
//! counted as skipped, when no GPU adapter exists; a software adapter proves the pipeline but
//! not GPU qualification.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// The default shortcut leader as the script's chord syntax spells it.
fn leader() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl+Shift"
    }
}

/// Runs the script; `None` (recorded as skipped) when there is no GPU adapter.
fn run(tag: &str, steps: Vec<Value>) -> Option<PathBuf> {
    run_in(common::unique_dir(tag), tag, steps)
}

fn run_in(dir: PathBuf, tag: &str, steps: Vec<Value>) -> Option<PathBuf> {
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args(["--snapshot"])
        .arg(dir.join("final.png"))
        .args(["--size", "1200x720", "--scale", "1", "--script"])
        .arg(dir.join("steps.json"))
        .env("HOME", &dir)
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .env_remove("SEYAL_PANE")
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_PANE_ROUTE")
        .env_remove("SEYAL_SESSION")
        .env_remove("SEYAL_SHELL_INTEGRATION")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if common::no_gpu(&stderr) {
        common::skipped(&format!("window flow {tag}: {stderr}"));
        return None;
    }
    assert!(out.status.success(), "{tag} failed:\n{stderr}");
    // Names the adapter the picture was drawn on (hardware or software).
    eprintln!("{tag}: {stderr}");
    Some(dir)
}

fn shell_pane(marker: &str) -> Value {
    json!({"action":"pane.restore","params":{"argv":["/bin/sh","-c",
        format!("printf '{marker}\\r\\n'; exec cat")]}})
}

fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn a_split_shortcut_opens_a_second_shell_that_takes_typed_input() {
    let split = format!("{}+D", leader());
    let Some(dir) = run(
        "flow-split",
        vec![
            shell_pane("first-pane-ready"),
            json!({"assert_pane_text":{"pane":0,"contains":"first-pane-ready"}}),
            json!({"assert_views":1}),
            json!({"key":split}),
            json!({"assert_views":2}),
            json!({"type":"text","session":"focused","text":"echo second-$((6*7))\n"}),
            json!({"assert_pane_text":{"pane":1,"contains":"second-42"}}),
            // The first pane is untouched by what was typed into the second.
            json!({"assert_pane_text":{"pane":0,"absent":"second-42"}}),
        ],
    ) else {
        return;
    };
    assert!(dir.join("final.png").exists());
}

#[test]
fn overlays_change_what_the_window_draws_and_escape_restores_it() {
    // The script handler matches exactly these two spellings, so the leader cannot be reused.
    let palette = if cfg!(target_os = "macos") {
        "Cmd+Shift+P"
    } else {
        "Ctrl+Shift+P"
    };
    let dir = common::unique_dir("flow-overlays");
    let shot = |name: &str| json!({"snapshot": dir.join(name).to_str().unwrap()});
    let Some(dir) = run_in(
        dir.clone(),
        "flow-overlays",
        vec![
            shell_pane("overlay-base"),
            json!({"assert_pane_text":{"pane":0,"contains":"overlay-base"}}),
            shot("plain.png"),
            shot("plain-again.png"),
            json!({"key":palette}),
            shot("palette.png"),
            json!({"key":"Escape"}),
            json!({"key":"Activity"}),
            shot("activity.png"),
            json!({"key":"Escape"}),
        ],
    ) else {
        return;
    };
    let plain = bytes(&dir.join("plain.png"));
    // With nothing changed two frames are identical, so a different frame below is the overlay.
    assert_eq!(
        plain,
        bytes(&dir.join("plain-again.png")),
        "frames are not stable"
    );
    assert_ne!(plain, bytes(&dir.join("palette.png")), "palette not drawn");
    assert_ne!(
        plain,
        bytes(&dir.join("activity.png")),
        "activity not drawn"
    );
    assert_ne!(
        bytes(&dir.join("palette.png")),
        bytes(&dir.join("activity.png")),
        "the two overlays drew the same picture"
    );
}
