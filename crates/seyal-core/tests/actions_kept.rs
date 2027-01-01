//! K2.2 and I9.4: nothing a person or an agent could run in 1.0.0 was removed. Every 1.0.0 action
//! id is still described by the registry (which is what the CLI and MCP dispatch from), and every
//! command the 1.0.0 palette listed still answers in search, naming where it went when it moved.

mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

fn ids(file: &str) -> Vec<String> {
    let path = format!("{}/tests/fixtures/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path)
        .unwrap()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_1_0_0_action_id_is_still_known_to_the_registry_the_cli_and_mcp_use() {
    let rt = Runtime::new();
    let listed = rt.call("actions.list", json!({"limit": 5000})).unwrap();
    let known: Vec<&str> = listed
        .as_array()
        .or(listed["actions"].as_array())
        .or(listed["results"].as_array())
        .unwrap_or_else(|| {
            panic!(
                "a list of actions: {}",
                listed.to_string().chars().take(200).collect::<String>()
            )
        })
        .iter()
        .filter_map(|a| a["name"].as_str().or(a["id"].as_str()))
        .collect();
    let missing: Vec<String> = ids("action-ids-1.0.0.txt")
        .into_iter()
        .filter(|id| !known.contains(&id.as_str()))
        .collect();
    assert!(missing.is_empty(), "removed since 1.0.0: {missing:?}");
}

#[test]
fn every_command_the_1_0_0_palette_listed_still_answers_in_search() {
    let rt = Runtime::new();
    let mut silent = Vec::new();
    for id in ids("palette-ids-1.0.0.txt") {
        let found = rt
            .call(
                "actions.search",
                json!({"query": id, "visibility": ["primary", "advanced", "automation"],
                    "limit": 20, "catalogued": true}),
            )
            .unwrap();
        let hit = found["results"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["id"] == id.as_str());
        if !hit {
            silent.push(id);
        }
    }
    assert!(silent.is_empty(), "no answer in search: {silent:?}");
}
