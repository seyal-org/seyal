mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn ids(v: &Value) -> Vec<String> {
    v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_users_config_overrides_presentation_and_search_follows() {
    let r = Runtime::new();
    let path = seyal_core::userconfig::path().expect("config path under the private HOME");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[actions.\"pane.split\"]\ntitle = \"Slice Pane\"\nkeywords = [\"carve\"]\n\
         [actions.\"pane.close\"]\nvisibility = \"advanced\"\n",
    )
    .unwrap();
    let s = ok(&r, "actions.search", json!({"query": "carve"}));
    assert_eq!(ids(&s)[0], "pane.split", "{s}");
    assert_eq!(s["results"][0]["presentation"]["title"], "Slice Pane");
    let primary = ok(
        &r,
        "actions.search",
        json!({"query": "close pane", "visibility": ["primary"]}),
    );
    assert!(!ids(&primary).contains(&"pane.close".to_owned()));
    // The override table is not a settings problem.
    let check = ok(&r, "config.check", json!({}));
    assert!(
        !check.to_string().contains("actions"),
        "config.check reported the actions table: {check}"
    );
    common::remove_own(&path).unwrap();
}
