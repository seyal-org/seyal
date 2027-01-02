//! Settings rows carry presentation metadata (section, label, help, control) for any client.
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &std::sync::Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn settings_rows_carry_presentation_for_any_client() {
    let r = Runtime::new();
    // The whole presented list fits one reply (about 202 KB, 194.7 KB and 190 rows at v1.0.0; it grew by 7 rows of help text, far under the 512 KiB listing class).
    let all = ok(&r, "settings.list", json!({"presentation": true}));
    let all = all.as_array().unwrap().clone();
    assert!(all.len() > 100 && Value::from(all.clone()).to_string().len() < 230_000);
    // offset and limit are an option; there is no total, and a short page is the last.
    let page = ok(&r, "settings.list", json!({"offset": 3, "limit": 5}));
    assert_eq!(page.as_array().unwrap().len(), 5);
    let tail = ok(
        &r,
        "settings.list",
        json!({"offset": all.len() - 2, "limit": 5}),
    );
    assert_eq!(tail.as_array().unwrap().len(), 2);
    let plain = ok(&r, "settings.list", json!({}));
    assert_eq!(plain.as_array().unwrap().len(), all.len());
    assert!(plain[0].get("presentation").is_none(), "off unless asked");
    for row in &all {
        let p = &row["presentation"];
        assert!(p["label"].as_str().is_some_and(|l| !l.is_empty()), "{row}");
        assert!(p["help"].as_str().is_some_and(|l| l.len() >= 12), "{row}");
        assert!(
            p["section"].is_string() && p["control"].is_string(),
            "{row}"
        );
    }
    // settings.get is lean unless asked, like settings.list.
    let lean = ok(&r, "settings.get", json!({"key": "ui.pane_signals"}));
    assert!(lean.get("presentation").is_none(), "off unless asked");
    let get = |key: &str| {
        ok(
            &r,
            "settings.get",
            json!({"key": key, "presentation": true}),
        )
    };
    let signals = get("ui.pane_signals");
    assert_eq!(signals["presentation"]["control"], "segmented");
    assert_eq!(signals["presentation"]["options"][1]["label"], "Quiet");
    assert_eq!(signals["presentation"]["section"], "interface");
    assert_eq!(signals["presentation"]["card"], "Pane header");
    // The stored name of the rail is `collapsed`; people read Rail.
    let sidebar = get("ui.sidebar");
    let options = sidebar["presentation"]["options"].as_array().unwrap();
    let pair = |i: usize| (options[i]["value"].clone(), options[i]["label"].clone());
    assert_eq!(pair(1), (json!("collapsed"), json!("Rail")));
    let snaps = get("timeline.snapshots");
    assert_eq!(snaps["presentation"]["label"], "Screen history");
    assert_eq!(snaps["presentation"]["consent"], true);
    // A template or list with no good control is still a setting (get, set, tools, docs);
    // clients list it under Advanced, Configuration file only, and offer to reveal its key.
    let raw = get("term.title_template");
    assert_eq!(raw["presentation"]["file_only"], true);
    assert_eq!(raw["presentation"]["card"], "Configuration file only");
    // Memory sizes are presets in the window.
    let mem = get("term.scrollback_bytes");
    assert_eq!(mem["presentation"]["file_only"], false);
    assert_eq!(mem["presentation"]["control"], "select");
    assert_eq!(get("ui.pane_signals")["presentation"]["file_only"], false);
    // Search matches labels and help, not only keys and descriptions.
    let by_label = ok(
        &r,
        "settings.list",
        json!({"query": "screen history", "presentation": true}),
    );
    assert_eq!(by_label[0]["key"], "timeline.snapshots");
    let by_help = ok(
        &r,
        "settings.list",
        json!({"query": "rounded window corners"}),
    );
    assert!(
        by_help
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["key"] == "ui.window_inset")
    );
}

#[test]
fn search_ignores_spelling_of_colour_and_rejects_scattered_letters() {
    let r = Runtime::new();
    let keys = |q: &str| -> Vec<String> {
        ok(&r, "settings.list", json!({"query": q}))
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["key"].as_str().unwrap().to_owned())
            .collect()
    };
    let (color, colour) = (keys("color"), keys("colour"));
    assert!(color.len() > 3, "{color:?}");
    assert_eq!(color, colour, "one word, two spellings");
    // Letters that only appear in order somewhere in a sentence are not a match.
    assert!(keys("fnt").is_empty(), "{:?}", keys("fnt"));
    assert!(keys("tmlnsnp").is_empty());
}

#[test]
fn records_are_marked_read_only_and_consent_keys_say_so() {
    let r = Runtime::new();
    let get = |key: &str| {
        ok(
            &r,
            "settings.get",
            json!({"key": key, "presentation": true}),
        )
    };
    for key in [
        "integrations.auto_register_status",
        "update.last_check_status",
    ] {
        let p = &get(key)["presentation"];
        assert_eq!(p["control"], "readonly", "{key}");
        assert_eq!(p["readonly"], true, "{key}");
    }
    assert_eq!(get("ui.pane_signals")["presentation"]["readonly"], false);
    for key in [
        "update.release_source",
        "timeline.snapshot_interval_secs",
        "timeline.pane_bytes",
        "timeline.total_bytes",
    ] {
        assert_eq!(get(key)["presentation"]["consent"], true, "{key}");
    }
}

#[test]
fn the_section_filter_is_the_key_prefix_not_the_window_section() {
    let r = Runtime::new();
    let ui = ok(
        &r,
        "settings.list",
        json!({"section": "ui", "presentation": true}),
    );
    let rows = ui.as_array().unwrap();
    assert!(
        rows.iter()
            .all(|x| x["key"].as_str().unwrap().starts_with("ui."))
    );
    // ui.* settings are spread over several window sections.
    let windows: std::collections::BTreeSet<&str> = rows
        .iter()
        .map(|x| x["presentation"]["section"].as_str().unwrap())
        .collect();
    assert!(windows.len() > 1, "{windows:?}");
}

/// An agent can understand every key without the code: each row names what it does, what it
/// accepts and shows a line that sets it.
#[test]
fn every_setting_row_has_a_description_allowed_values_and_an_example() {
    let r = Runtime::new();
    let all = ok(&r, "settings.list", json!({}));
    for row in all.as_array().unwrap() {
        let key = row["key"].as_str().unwrap();
        assert!(row.get("default").is_some(), "{key} has no default");
        for field in ["description", "allowed", "example", "type"] {
            assert!(
                !row[field].is_null() && row[field] != json!(""),
                "{key} has no {field}"
            );
        }
        let (table, name) = key.split_once('.').unwrap();
        let example = row["example"].as_str().unwrap();
        assert!(
            example.contains(&format!("[{table}]")) && example.contains(name),
            "{key}: {example}"
        );
        assert!(
            seyal_core::userconfig::parse(&format!("version = 1\n{example}\n"))
                .problems
                .is_empty(),
            "{key}: its example is not valid in the config file: {example}"
        );
    }
}

/// Palette favorites (#145): a comma separated list of action ids an agent or the window sets
/// with `settings.set`, bounded; the chord that toggles one is a single chord in normal form.
#[test]
fn palette_favorites_and_their_key_round_trip_and_refuse_bad_values() {
    let r = Runtime::new();
    let get = |key: &str| ok(&r, "settings.get", json!({"key": key}))["value"].clone();
    assert_eq!(get("palette.favorites"), "");
    assert_eq!(get("palette.favorite_key"), "ctrl+d");
    ok(
        &r,
        "settings.set",
        json!({"key": "palette.favorites", "value": "pane.split#Split Right,agent.start"}),
    );
    assert_eq!(
        get("palette.favorites"),
        "pane.split#Split Right,agent.start"
    );
    let refused = |key: &str, value: Value| {
        let e = r
            .call("settings.set", json!({"key": key, "value": value}))
            .expect_err("refused");
        assert_eq!(e.code, "invalid_params", "{key}: {}", e.message);
    };
    let many: Vec<String> = (0..=seyal_core::settings::PALETTE_FAVORITES_MAX)
        .map(|i| format!("a{i}"))
        .collect();
    refused("palette.favorites", json!(many.join(",")));
    refused("palette.favorites", json!("a\u{7}b"));
    assert_eq!(
        get("palette.favorites"),
        "pane.split#Split Right,agent.start"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "palette.favorite_key", "value": "ctrl+shift+f"}),
    );
    assert_eq!(get("palette.favorite_key"), "ctrl+shift+f");
    refused("palette.favorite_key", json!("f"));
    refused("palette.favorite_key", json!("Shift+Ctrl+F"));
    refused("palette.favorite_key", json!("ctrl+b f"));
    refused("palette.favorite_key", json!("ctrl+nope"));
    for plain in ["enter", "escape", "down", "shift+tab", "f5"] {
        refused("palette.favorite_key", json!(plain));
    }
    assert_eq!(get("palette.favorite_key"), "ctrl+shift+f");
    let shown = ok(
        &r,
        "settings.get",
        json!({"key": "palette.favorites", "presentation": true}),
    );
    assert_eq!(shown["presentation"]["file_only"], true);
}
