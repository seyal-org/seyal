//! The TOML config file through the registry: reload, per-entry fallback, issues, key bindings.
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn setup(name: &str) -> (Arc<Runtime>, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("sycfg-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn binding(r: &Arc<Runtime>, chord: &str) -> Option<Value> {
    ok(r, "keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["chord"] == chord)
        .cloned()
}

#[test]
fn a_bad_entry_is_reported_and_skipped_while_the_rest_apply() {
    let (r, d) = setup("partial");
    let f = d.join("config.toml");
    std::fs::write(
        &f,
        "version = 1\n[term]\nfont_size = 18\ncursor_style = \"wavy\"\n[mux]\nundo_close_secs = 20\n",
    )
    .unwrap();
    let a = ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(a["applied"], true);
    assert_eq!(a["errors"][0]["field"], "term.cursor_style");
    assert_eq!(a["errors"][0]["line"], 4);
    let get = |k: &str| ok(&r, "settings.get", json!({"key": k}))["value"].clone();
    assert_eq!(get("term.font_size"), 18);
    assert_eq!(get("mux.undo_close_secs"), 20);
    assert_eq!(get("term.cursor_style"), "block", "default stays");
    let issues = ok(&r, "config.issues", json!({}));
    assert_eq!(issues["count"], 1);
    assert_eq!(issues["issues"][0]["field"], "term.cursor_style");
    // A syntax error changes nothing and is reported.
    std::fs::write(&f, "version = 1\n[term\nfont_size = 30\n").unwrap();
    let b = ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(b["applied"], false);
    assert_eq!(get("term.font_size"), 18);
    assert_eq!(ok(&r, "config.issues", json!({}))["count"], 1);
    // A runtime change beats the file until the file changes again.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.font_size", "value": 22}),
    );
    assert_eq!(get("term.font_size"), 22);
    let p = ok(&r, "config.print", json!({"changed": true}));
    let row = p["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "mux.undo_close_secs")
        .unwrap();
    assert_eq!(row["source"], "config");
    assert_eq!(row["line"], 6);
}

#[test]
fn keys_table_binds_disables_and_clears_with_the_file() {
    let (r, d) = setup("keys");
    let f = d.join("config.toml");
    assert!(binding(&r, "ctrl+shift+z").is_some(), "default exists");
    std::fs::write(
        &f,
        "version = 1\n[keys]\nsplit_right = \"cmd+d\"\nzoom_pane = \"none\"\nnew_tab = \"cmd+d\"\nnope = \"cmd+x\"\n",
    )
    .unwrap();
    let a = ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(a["errors"].as_array().unwrap().len(), 2, "{a}");
    let b = binding(&r, "cmd+d").expect("bound from the file");
    assert_eq!(b["action"], "pane.split");
    assert_eq!(b["params"], json!({"dir": "right"}));
    assert_eq!(b["source"], "config");
    assert_eq!(
        b["default"], false,
        "the terminal dispatches non-default bindings"
    );
    assert!(
        binding(&r, "ctrl+shift+z").is_none(),
        "\"none\" switches the default off"
    );
    // The user's own binding wins over the file; reset brings the file's back.
    ok(
        &r,
        "keys.bind",
        json!({"chord": "cmd+d", "action": "pane.zoom", "replace": true}),
    );
    assert_eq!(binding(&r, "cmd+d").unwrap()["action"], "pane.zoom");
    ok(&r, "keys.reset", json!({"chord": "cmd+d"}));
    assert_eq!(binding(&r, "cmd+d").unwrap()["action"], "pane.split");
    // Dropping the table gives the defaults back.
    std::fs::write(&f, "version = 1\n").unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    assert!(binding(&r, "cmd+d").is_none());
    assert!(binding(&r, "ctrl+shift+z").is_some());
}

#[test]
fn init_never_overwrites_and_check_lists_every_problem() {
    let (r, d) = setup("init");
    let f = d.join("config.toml");
    let a = ok(&r, "config.init", json!({"path": f}));
    assert_eq!(a["created"], true);
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(text.contains("version = 1"));
    std::fs::write(&f, "version = 1\n[term]\nfont_size = 1\nx = 2\n").unwrap();
    let b = ok(&r, "config.init", json!({"path": f}));
    assert_eq!(b["created"], false);
    assert!(
        std::fs::read_to_string(&f)
            .unwrap()
            .contains("font_size = 1")
    );
    let c = ok(&r, "config.check", json!({"path": f}));
    assert_eq!(c["ok"], false);
    assert_eq!(c["errors"].as_array().unwrap().len(), 2);
}

#[test]
fn theme_setting_auto_follows_shell_applies_none_and_explicit_choices_win() {
    let (r, d) = setup("theme");
    let resolve = |p: Value| ok(&r, "theme.resolve", p);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.theme"}))["value"],
        "auto",
        "following the user's terminal theme is the default"
    );
    let auto = resolve(json!({"appearance": "light"}));
    assert!(
        matches!(auto["source"].as_str(), Some("terminal-config" | "system")),
        "{auto}"
    );
    assert!(auto["theme"]["ansi"].as_array().unwrap().len() == 16);
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": "shell"}),
    );
    let shell = resolve(json!({}));
    assert_eq!(
        (shell["theme"].clone(), shell["source"].clone()),
        (Value::Null, json!("shell"))
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": "light"}),
    );
    let light = resolve(json!({"appearance": "dark"}));
    assert_eq!(light["source"], "setting");
    assert_eq!(light["theme"]["background"], json!([255, 255, 255]));
    // An explicit theme file beats the choice.
    let mut custom = light["theme"].clone();
    custom["background"] = json!([1, 2, 3]);
    let f = d.join("t.json");
    std::fs::write(&f, custom.to_string()).unwrap();
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme_file", "value": f.display().to_string()}),
    );
    let file = resolve(json!({}));
    assert_eq!(
        (file["source"].clone(), file["theme"]["background"].clone()),
        (json!("file"), json!([1, 2, 3]))
    );
}
