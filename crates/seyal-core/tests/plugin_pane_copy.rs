//! A `plugin.pane` program's private copy lives exactly as long as its session.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A runtime with a linked plugin that declares one long-running pane, and a pane to open beside.
fn setup(name: &str) -> (Arc<Runtime>, PathBuf, String) {
    let d = std::env::temp_dir().join(format!("sypane-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    let src = d.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let manifest = json!({"name": "tui", "version": "1", "panes": [{"name": "main", "description": "demo",
        "argv": ["/bin/sh", "-c", "sleep 30"]}]});
    std::fs::write(src.join("plugin.json"), manifest.to_string()).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let link = ok(&r, "plugin.link", json!({"dir": src}));
    ok(
        &r,
        "request.answer",
        json!({"id": link["request"], "approve": true}),
    );
    ok(&r, "plugin.activate", json!({"name": "tui"}));
    let ws = ok(&r, "workspace.create", json!({"name": "w"}))["workspace"].clone();
    let p = json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]});
    let base = ok(&r, "tab.create", p)["pane"]
        .as_str()
        .unwrap()
        .to_string();
    (r, d, base)
}

fn open(r: &Arc<Runtime>, base: &str, placement: &str) -> String {
    let p = json!({"plugin": "tui", "entry": "main", "pane": base, "placement": placement});
    ok(r, "plugin.pane", p)["opened"]["pane"]
        .as_str()
        .unwrap()
        .to_string()
}

fn copies(d: &Path) -> usize {
    std::fs::read_dir(d.join("ext/plugins/tui/run")).map_or(0, |rd| {
        rd.flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pane-"))
            .count()
    })
}

fn gone_to(d: &Path, n: usize) {
    let end = Instant::now() + Duration::from_secs(20);
    while copies(d) != n {
        assert!(
            Instant::now() < end,
            "{} copies left, expected {n}",
            copies(d)
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_closed_pane_that_can_be_reopened_keeps_its_copy() {
    let (r, d, base) = setup("undo");
    let first = open(&r, &base, "right");
    ok(&r, "pane.close", json!({"pane": first, "confirm": true}));
    open(&r, &base, "tab");
    assert_eq!(copies(&d), 2, "the closed pane's program is still running");
    ok(&r, "pane.reopen", json!({}));
    assert_eq!(copies(&d), 2);
}

#[test]
fn the_copy_goes_when_the_session_ends() {
    let (r, d, base) = setup("end");
    let first = open(&r, &base, "right");
    open(&r, &base, "tab");
    assert_eq!(copies(&d), 2);
    ok(
        &r,
        "pane.terminate",
        json!({"pane": first, "confirm": true}),
    );
    gone_to(&d, 1);
}

#[test]
fn a_launch_that_opens_nothing_leaves_no_copy() {
    let (r, d, base) = setup("fail");
    let p = json!({"plugin": "tui", "entry": "main", "pane": base, "placement": "nowhere"});
    r.call("plugin.pane", p).unwrap_err();
    assert_eq!(copies(&d), 0);
}

#[test]
fn deleting_plugin_state_waits_for_the_pane_session() {
    let (r, d, base) = setup("unlink");
    let pane = open(&r, &base, "right");
    let error = r
        .call("plugin.unlink", json!({"name": "tui", "purge_state": true}))
        .unwrap_err();
    assert_eq!(common::code(error), "conflict");
    // Refusal leaves the plugin linked and usable; unlinking without a purge remains possible.
    let second = open(&r, &base, "tab");
    ok(&r, "plugin.unlink", json!({"name": "tui"}));
    assert_eq!(copies(&d), 2);

    let error = r
        .call("plugin.cleanup", json!({"name": "tui", "confirm": true}))
        .unwrap_err();
    assert_eq!(common::code(error), "conflict");
    assert_eq!(copies(&d), 2);

    for pane in [pane, second] {
        ok(&r, "pane.terminate", json!({"pane": pane, "confirm": true}));
    }
    gone_to(&d, 0);
    let cleaned = ok(
        &r,
        "plugin.cleanup",
        json!({"name": "tui", "confirm": true}),
    );
    assert_eq!(cleaned["removed"], true);
}
