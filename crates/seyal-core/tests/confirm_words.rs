//! Every action that asks for a spoken word as `confirm` (rather than a flag) says which word in
//! its parameter schema, so a client can read it there and ask the person to type it.

use serde_json::json;
use seyal_core::runtime::Runtime;

/// (action, the word Core checks `confirm` against).
const WORDS: &[(&str, &str)] = &[
    ("privacy.delete", "delete"),
    ("pane.timeline_clear", "clear"),
    ("git.trust", "trust"),
    ("history.clear", "clear"),
    ("core.stop", "discard"),
];

fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_word_checked_as_confirm_is_declared_in_the_schema() {
    let rt = Runtime::new();
    for (action, word) in WORDS {
        let schema = rt.call("api.schema", json!({"action": action})).unwrap();
        let inputs = schema["methods"][0]["inputs"].as_array().unwrap();
        let confirm = inputs
            .iter()
            .find(|i| i["name"] == "confirm")
            .unwrap_or_else(|| panic!("{action} declares no confirm"));
        assert_eq!(
            confirm["type"],
            format!("'{word}'"),
            "{action} must declare its word"
        );
    }
}

/// A new word check without a row in `WORDS` fails here, so it cannot be added unnoticed.
#[test]
fn no_word_check_is_missing_from_the_table() {
    let mut files = vec![];
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut found: Vec<String> = vec![];
    for file in files {
        // The schema parser itself mentions the flag form; it is not a word check.
        if file.ends_with("schema.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines() {
            let t = line.trim();
            if t.contains("confirm")
                && (t.contains("!= Some(\"") || t.contains("[\"confirm\"] != \""))
            {
                let word = t
                    .split('"')
                    .nth(if t.contains("[\"confirm\"]") { 3 } else { 1 });
                if let Some(word) = word {
                    found.push(word.to_owned());
                }
            }
        }
    }
    found.sort();
    let mut declared: Vec<String> = WORDS.iter().map(|(_, w)| (*w).to_owned()).collect();
    declared.sort();
    assert_eq!(found, declared, "update WORDS and the action's params");
}

/// The kinds of stored data `privacy.delete` declares are the kinds its handler accepts, so a
/// client can list them from the schema and never from a list of its own.
#[test]
fn the_declared_kinds_of_data_are_the_kinds_the_handler_accepts() {
    let rt = Runtime::new();
    let schema = rt
        .call("api.schema", json!({"action": "privacy.delete"}))
        .unwrap();
    let what = schema["methods"][0]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "what")
        .expect("what");
    let declared = what["type"].as_str().unwrap();
    let kinds: Vec<&str> = declared
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split('|')
        .collect();
    assert_eq!(kinds.len(), 12, "{declared}");
    for kind in &kinds {
        let reply = rt.call(
            "privacy.delete",
            json!({"what": [kind], "confirm": "delete"}),
        );
        if let Err(e) = reply {
            assert!(
                !e.message.contains("cannot delete"),
                "{kind} is declared but refused as unknown: {}",
                e.message
            );
        }
    }
    let unknown = rt
        .call(
            "privacy.delete",
            json!({"what": ["not-a-kind"], "confirm": "delete"}),
        )
        .unwrap_err();
    assert!(unknown.message.contains("cannot delete"));
}
