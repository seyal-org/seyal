//! `workspace.create` without a name generates an adjective-noun name that no workspace uses.
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn names(rt: &std::sync::Arc<Runtime>) -> Vec<String> {
    let layout = rt.call("layout.get", json!({})).unwrap();
    layout["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["name"].as_str().unwrap().to_owned())
        .collect()
}

fn make(rt: &std::sync::Arc<Runtime>, params: Value) -> String {
    let id = rt.call("workspace.create", params).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let layout = rt.call("layout.get", json!({})).unwrap();
    layout["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == id)
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_nameless_create_gets_a_generated_name_from_the_default_lists() {
    let rt = Runtime::new();
    let name = make(&rt, json!({}));
    let (adjective, noun) = name.split_once('-').expect("adjective-noun");
    assert!(!adjective.is_empty() && !noun.is_empty(), "{name}");
    assert!(name.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
    // An empty name counts as no name.
    let other = make(&rt, json!({"name": ""}));
    assert!(other.contains('-'));
}

#[test]
fn generated_names_are_unique_even_when_the_lists_allow_one_pair() {
    let rt = Runtime::new();
    for (key, value) in [
        ("workspace.name_adjectives", "quiet"),
        ("workspace.name_nouns", "harbor"),
    ] {
        rt.call("settings.set", json!({"key": key, "value": value}))
            .unwrap();
    }
    let first = make(&rt, json!({}));
    let second = make(&rt, json!({}));
    let third = make(&rt, json!({}));
    assert_eq!(first, "quiet-harbor");
    assert_eq!(second, "quiet-harbor-2");
    assert_eq!(third, "quiet-harbor-3");
    let all = names(&rt);
    let unique: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(unique.len(), all.len());
}

#[test]
fn a_given_name_is_kept_and_unique_name_still_numbers_it() {
    let rt = Runtime::new();
    assert_eq!(make(&rt, json!({"name": "build"})), "build");
    assert_eq!(
        make(&rt, json!({"name": "build", "unique_name": true})),
        "build 2"
    );
}

#[test]
fn the_action_schema_marks_the_name_optional() {
    let rt = Runtime::new();
    let schema = rt.call("api.schema", json!({})).unwrap();
    let text = schema.to_string();
    assert!(text.contains("workspace.create"));
    let method = schema["methods"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["name"] == "workspace.create"))
        .unwrap_or_else(|| panic!("no method in {text}"));
    let name = method["inputs"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "name"))
        .unwrap_or_else(|| panic!("no name param in {method}"));
    assert_eq!(name["required"], false);
}
