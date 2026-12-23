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
fn an_alert_channel_nothing_delivers_is_refused_with_the_choices_that_work() {
    let (r, _d) = setup("channel");
    let error = r
        .call(
            "settings.set",
            json!({"key": "notify.channel", "value": "outer"}),
        )
        .expect_err("outer is not offered");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("in_app"), "{}", error.message);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "notify.channel"}))["value"],
        "in_app",
        "the default stays"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "notify.channel", "value": "system"}),
    );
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
fn theme_setting_follows_the_app_theme_and_only_deliberate_choices_override_it() {
    let (r, d) = setup("theme");
    let resolve = |p: Value| ok(&r, "theme.resolve", p);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.theme"}))["value"],
        "app",
        "the app's own theme is the default"
    );
    let app = resolve(json!({"appearance": "light"}));
    assert_eq!(app["source"], "app", "{app}");
    assert_eq!(app["override"], false, "{app}");
    assert_eq!(app["theme"]["background"], json!([255, 255, 255]), "{app}");
    // The values older Settings windows wrote (auto, dark, light) follow the app theme, which
    // here is Aurora for a dark appearance.
    ok(
        &r,
        "settings.set",
        json!({"key": "ui.dark_palette", "value": "aurora"}),
    );
    for older in ["auto", "dark", "light"] {
        ok(
            &r,
            "settings.set",
            json!({"key": "term.theme", "value": older}),
        );
        let themed = resolve(json!({"appearance": "dark"}));
        assert_eq!(
            (themed["source"].clone(), themed["override"].clone()),
            (json!("app"), json!(false)),
            "{older}: {themed}"
        );
        assert_eq!(
            themed["theme"]["background"],
            json!([0x13, 0x1c, 0x27]),
            "{older}"
        );
    }
    // `terminal_config` follows the user's terminal config, else the system appearance.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": "terminal_config"}),
    );
    let auto = resolve(json!({"appearance": "light"}));
    assert_eq!(auto["override"], true, "{auto}");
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
    // A built-in theme named on purpose pins its colours in every appearance.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": "porcelain"}),
    );
    let light = resolve(json!({"appearance": "dark"}));
    assert_eq!(light["source"], "setting");
    assert_eq!(light["override"], true);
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

#[test]
fn portable_settings_and_named_swatches_preserve_a_symlinked_toml() {
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    let (r, d) = setup("portable");
    let path = ok(&r, "config.path", json!({}))["path"]
        .as_str()
        .map(PathBuf::from)
        .unwrap();
    assert!(path.starts_with(common::root()));
    let target = d.join("preferences.toml");
    fs::write(&target, "# Dotfiles\nversion = 1\n[ui]\nappearance = 'dark' # keep this\n[term]\nfont_size = 18\n[keys]\nsplit_right = \"cmd+d\"\n").unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(&target, &path).unwrap();
    ok(&r, "config.reload_if_changed", json!({}));
    ok(
        &r,
        "settings.set",
        json!({"key":"term.font_size","value":20}),
    );
    ok(
        &r,
        "settings.set",
        json!({"key":"ui.appearance","value":"light","config":true}),
    );
    assert_eq!(fs::read_link(&path).unwrap(), target);
    // The edit lock does not outlive the edit, even beside a symlinked config.
    let stale: Vec<_> = fs::read_dir(target.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".seyal-lock"))
        .collect();
    assert!(stale.is_empty(), "{stale:?}");
    // A held lock makes the edit report busy, and the loser leaves the holder's file alone.
    let lock_path = d
        .canonicalize()
        .unwrap()
        .join(".preferences.toml.seyal-lock");
    let holder = fs::File::create(&lock_path).unwrap();
    holder.lock().unwrap();
    let e = r
        .call(
            "settings.set",
            json!({"key":"term.font_size","value":21,"config":true}),
        )
        .unwrap_err();
    assert_eq!(e.code, "busy");
    assert!(lock_path.exists());
    holder.unlock().unwrap();
    drop(holder);
    fs::remove_file(&lock_path).unwrap();
    let saved = fs::read_to_string(&target).unwrap();
    assert!(saved.contains("# Dotfiles"));
    assert!(saved.contains(r#"appearance = "light" # keep this"#));
    assert!(saved.contains("font_size = 18"));
    assert!(saved.contains(r#"split_right = "cmd+d""#));
    assert_eq!(
        ok(&r, "config.reload_if_changed", json!({}))["changed"],
        false
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key":"term.font_size"}))["value"],
        20
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key":"ui.appearance"}))["value"],
        "light"
    );

    let name = "Frontend.v2";
    let one = ok(&r, "workspace.create", json!({"name":name}))["workspace"].clone();
    ok(
        &r,
        "workspace.defaults",
        json!({"workspace":one,"color":"#abcdef"}),
    );
    ok(
        &r,
        "workspace.defaults",
        json!({"workspace":one,"color":"#123456","config":true}),
    );
    let other = Runtime::with_state(Some(d.join("another-state").join("layout.json")));
    ok(&other, "config.reload", json!({}));
    let two = ok(&other, "workspace.create", json!({"name":name}))["workspace"].clone();
    assert_eq!(
        ok(&other, "workspace.get", json!({"workspace":two}))["workspace"]["color"],
        "#123456"
    );
    assert_eq!(
        ok(&other, "layout.get", json!({}))["model"]["workspaces"][0]["color"],
        "#123456"
    );
    assert_eq!(
        ok(&other, "config.check", json!({}))["workspace_colors"][name],
        "#123456"
    );

    let swatch = |r: &Arc<Runtime>, id: &Value| {
        ok(r, "workspace.get", json!({"workspace":id}))["workspace"]["color"].clone()
    };
    assert_eq!(
        swatch(&r, &one),
        "#123456",
        "portable writes clear the old local override"
    );
    ok(
        &other,
        "workspace.defaults",
        json!({"workspace":two,"color":"#654321"}),
    );
    assert_eq!(swatch(&other, &two), "#654321");
    assert_eq!(
        ok(&other, "layout.get", json!({}))["model"]["workspaces"][0]["color"],
        "#654321"
    );

    ok(
        &r,
        "workspace.rename",
        json!({"workspace":one,"name":"Renamed"}),
    );
    assert!(
        swatch(&r, &one).is_null(),
        "the TOML entry follows the name"
    );
    ok(&r, "workspace.rename", json!({"workspace":one,"name":name}));
    assert_eq!(swatch(&r, &one), "#123456");

    drop(r);
    let r = Runtime::with_state(Some(d.join("layout.json")));
    assert!(
        swatch(&r, &one).is_null(),
        "no copy of a portable swatch is persisted in layout"
    );
    ok(&r, "config.reload", json!({}));
    assert_eq!(swatch(&r, &one), "#123456");
    let mut edited: toml_edit::DocumentMut = fs::read_to_string(&target).unwrap().parse().unwrap();
    edited["workspace_colors"]
        .as_table_mut()
        .unwrap()
        .remove(name);
    fs::write(&target, edited.to_string()).unwrap();
    ok(&r, "config.reload", json!({}));
    ok(&other, "config.reload", json!({}));
    assert!(
        swatch(&r, &one).is_null(),
        "deleting the entry restores the default"
    );
    assert_eq!(
        swatch(&other, &two),
        "#654321",
        "another layout keeps its local override"
    );

    ok(
        &other,
        "workspace.defaults",
        json!({"workspace":two,"color":"","config":true}),
    );
    assert!(
        swatch(&other, &two).is_null(),
        "the portable reset also clears the selected layout override"
    );
    ok(
        &r,
        "settings.reset",
        json!({"key":"ui.appearance","config":true}),
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key":"ui.appearance"}))["value"],
        "system"
    );
    assert!(
        !fs::read_to_string(&target)
            .unwrap()
            .contains("appearance =")
    );
    assert_eq!(
        r.call(
            "settings.set",
            json!({"key":"ui.appearance","value":"dark","client":"local","config":true})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(
        r.call(
            "settings.set",
            json!({"key":"mcp.grant","value":false,"config":true})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    let mut control = seyal_core::access::Caller::full();
    control.scopes.retain(|scope| scope != "approve");
    let before = fs::read(&target).unwrap();
    let denied = seyal_core::access::with_caller(Some(control), || {
        r.call(
            "workspace.defaults",
            json!({"workspace":one,"color":"#334455","config":true}),
        )
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    assert_eq!(fs::read(&target).unwrap(), before);

    portable_theme_clears_other_choices(&r, &d, &target);

    fs::write(&target, "[ui\n").unwrap();
    assert_eq!(
        r.call(
            "settings.set",
            json!({"key":"ui.appearance","value":"dark","config":true})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key":"ui.appearance"}))["value"],
        "system"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "[ui\n");
    fs::write(
        &target,
        r##"[ui]
appearance = "light"
[keys]
split_right = "cmd+d"
[workspace_colors]
"Frontend.v2" = "#112233"
"##,
    )
    .unwrap();
    ok(&r, "config.reload_if_changed", json!({}));
    assert_eq!(swatch(&r, &one), "#112233");
    assert_eq!(
        ok(&r, "settings.get", json!({"key":"ui.appearance"}))["value"],
        "light"
    );
    assert_eq!(binding(&r, "cmd+d").unwrap()["action"], "pane.split");
    common::remove_own(&path).unwrap();
    let reset = ok(&r, "config.reload_if_changed", json!({}));
    assert_eq!(reset["changed"], true);
    assert_eq!(reset["missing"], true);
    assert!(swatch(&r, &one).is_null());
    assert_eq!(
        ok(&r, "settings.get", json!({"key":"ui.appearance"}))["value"],
        "system"
    );
    assert!(binding(&r, "cmd+d").is_none());
    assert_eq!(
        ok(&r, "config.reload_if_changed", json!({}))["changed"],
        false
    );
    ok(
        &r,
        "workspace.defaults",
        json!({"workspace":one,"color":"#334455","config":true}),
    );
    assert_eq!(swatch(&r, &one), "#334455");
    common::remove_own(&path).unwrap();
    assert_eq!(
        ok(&r, "config.reload_if_changed", json!({}))["changed"],
        true
    );
    assert!(swatch(&r, &one).is_null());
}

fn portable_theme_clears_other_choices(
    r: &Arc<Runtime>,
    directory: &std::path::Path,
    config: &std::path::Path,
) {
    let file = directory.join("imported.conf");
    std::fs::write(&file, "foreground = #123456\nbackground = #654321\n").unwrap();
    let set = |key: &str, value: Value| {
        ok(
            r,
            "settings.set",
            json!({"key":key,"value":value,"config":true}),
        );
    };
    let current = |r: &Arc<Runtime>| ok(r, "theme.resolve", json!({"appearance":"dark"}));
    set("term.theme_file", json!(file));
    assert_eq!(current(r)["source"], "file");
    // The older follow mode with its default names (light, dark) changes nothing by itself.
    set("term.theme_mode", json!("auto"));
    assert_eq!(current(r)["source"], "file");
    set("term.theme_dark", json!("aurora"));
    assert_eq!(current(r)["source"], "saved");
    ok(r, "theme.preview", json!({"name":"dark"}));
    assert_eq!(current(r)["source"], "preview");
    ok(r, "theme.apply", json!({"name":"light","config":true}));
    let applied = current(r);
    assert_eq!(applied["mode"], "fixed");
    assert_eq!(applied["source"], "setting");
    assert_eq!(applied["theme"]["background"], json!([255, 255, 255]));
    let saved = std::fs::read_to_string(config).unwrap();
    // An explicit request for the older name pins what it meant: the light colours.
    assert!(saved.contains(r#"theme = "porcelain""#));
    assert!(saved.contains(r#"theme_mode = "fixed""#));
    assert!(!saved.contains("theme_file"));
    assert!(saved.contains(r#"split_right = "cmd+d""#));

    let fresh = Runtime::with_state(Some(directory.join("fresh-theme").join("layout.json")));
    ok(&fresh, "config.reload", json!({}));
    assert_eq!(current(&fresh), applied);
    ok(r, "theme.apply", json!({"name":"shell","config":true}));
    assert_eq!(current(r)["source"], "shell");
    ok(r, "theme.apply", json!({"name":"auto","config":true}));
    assert!(
        std::fs::read_to_string(config)
            .unwrap()
            .contains(r#"theme = "terminal_config""#)
    );
    assert!(matches!(
        current(r)["source"].as_str(),
        Some("system" | "terminal-config")
    ));
}

#[test]
fn an_oversized_config_file_is_listed_in_issues_and_changes_nothing() {
    let (r, d) = setup("oversized");
    let f = d.join("config.toml");
    std::fs::write(&f, "version = 1\n[term]\nfont_size = 18\n").unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    let big = format!("version = 1\n# {}\n", "x".repeat(64 * 1024));
    std::fs::write(&f, big).unwrap();
    let e = r.call("config.reload", json!({"path": f})).unwrap_err();
    assert_eq!(e.code, "too_large");
    let issues = ok(&r, "config.issues", json!({}));
    assert_eq!(issues["count"], 1);
    assert!(
        issues["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("65536"),
        "{issues}"
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.font_size"}))["value"],
        18
    );
    std::fs::write(&f, "version = 1\n[term]\nfont_size = 19\n").unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(ok(&r, "config.issues", json!({}))["count"], 0);
}

#[test]
fn config_path_help_names_every_location_it_resolves() {
    let (r, _d) = setup("pathhelp");
    let all = ok(&r, "actions.list", json!({}));
    let entry = all
        .as_array()
        .and_then(|a| a.iter().find(|a| a["id"] == "config.path"))
        .expect("config.path listed");
    let help = entry["description"].as_str().unwrap();
    assert!(help.contains("XDG_CONFIG_HOME"), "{help}");
}
