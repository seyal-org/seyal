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
    let all = ok(&r, "settings.list", json!({}));
    for row in all.as_array().unwrap() {
        let p = &row["presentation"];
        assert!(p["label"].as_str().is_some_and(|l| !l.is_empty()), "{row}");
        assert!(p["help"].as_str().is_some_and(|l| l.len() >= 12), "{row}");
        assert!(
            p["section"].is_string() && p["control"].is_string(),
            "{row}"
        );
    }
    let signals = ok(&r, "settings.get", json!({"key": "ui.pane_signals"}));
    assert_eq!(signals["presentation"]["control"], "segmented");
    assert_eq!(signals["presentation"]["options"][1]["label"], "Quiet");
    assert_eq!(signals["presentation"]["section"], "agents");
    let snaps = ok(&r, "settings.get", json!({"key": "timeline.snapshots"}));
    assert_eq!(snaps["presentation"]["label"], "Screen history");
    assert_eq!(snaps["presentation"]["consent"], true);
    // Unmapped settings fall into Advanced with their registry description as help.
    let raw = ok(&r, "settings.get", json!({"key": "term.scrollback_bytes"}));
    assert_eq!(raw["presentation"]["section"], "advanced");
    // Search matches labels and help, not only keys and descriptions.
    let by_label = ok(&r, "settings.list", json!({"query": "screen history"}));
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
