//! The written settings lists cannot drift from the registry: `docs/config.md` and the website's
//! settings reference list every setting with its shipped default, and `docs/config.example.toml`
//! (kept equal to the generated starter file by a unit test in `userconfig.rs`) names each one.
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const CONFIG_MD: &str = include_str!("../../../docs/config.md");
const EXAMPLE: &str = include_str!("../../../docs/config.example.toml");
const WEB_REFERENCE: &str =
    include_str!("../../../website/src/content/docs/configure/config-reference.md");

fn literal(v: &Value) -> String {
    v.to_string()
}

/// `| \`key\` | \`default\` |` rows of a markdown table: (key, default text, whole line).
fn rows(doc: &str) -> Vec<(String, String, String)> {
    doc.lines()
        .filter_map(|line| {
            let mut cells = line.strip_prefix("| `")?.splitn(3, "` | `");
            let key = cells.next()?;
            let default = cells.next()?.split("` |").next()?;
            let setting = key.contains('.')
                && key
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
            setting.then(|| (key.to_owned(), default.to_owned(), line.to_owned()))
        })
        .collect()
}

#[test]
fn every_registry_setting_is_in_the_config_doc_and_the_website_reference_with_its_default() {
    let r = Runtime::new();
    let all = r
        .call("settings.list", json!({"presentation": true}))
        .unwrap_or_else(|e| panic!("settings.list: {} {}", e.code, e.message));
    let all = all.as_array().unwrap();
    assert!(all.len() > 100, "the registry looks empty: {}", all.len());
    for (name, doc) in [
        ("docs/config.md", CONFIG_MD),
        ("website config-reference", WEB_REFERENCE),
    ] {
        let found = rows(doc);
        for row in all {
            let key = row["key"].as_str().unwrap();
            let want = literal(&row["default"]);
            let Some((_, got, line)) = found.iter().find(|(k, _, _)| k == key) else {
                panic!("{name} has no row for the setting {key}; add one with its default {want}");
            };
            assert_eq!(*got, want, "{name}: wrong default for {key}");
            if row["presentation"]["consent"] == true {
                assert!(
                    line.contains("approval") || line.contains("consent"),
                    "{name}: {key} needs consent and its row must say so: {line}"
                );
            }
        }
        for (key, _, _) in &found {
            assert!(
                all.iter().any(|row| row["key"] == key.as_str()),
                "{name} lists {key}, which is not a setting (renamed or removed?)"
            );
        }
        assert_eq!(found.len(), all.len(), "{name}: a setting is listed twice");
    }
}

#[test]
fn the_example_file_names_every_editable_setting() {
    let r = Runtime::new();
    let all = r
        .call("settings.list", json!({"presentation": true}))
        .unwrap_or_else(|e| panic!("settings.list: {} {}", e.code, e.message));
    for row in all.as_array().unwrap() {
        if row["presentation"]["readonly"] == true {
            continue; // Seyal writes these records; they are not file entries.
        }
        let key = row["key"].as_str().unwrap();
        let (section, name) = key.split_once('.').unwrap();
        let in_section = EXAMPLE
            .split("\n[")
            .find(|part| part.starts_with(&format!("{section}]")))
            .unwrap_or_else(|| panic!("config.example.toml has no [{section}] table"));
        assert!(
            in_section.contains(&format!("# {name} = ")),
            "config.example.toml has no entry for {key}"
        );
    }
}

/// The settings the window shows only as text to copy (`file_only` in the presentation) are the
/// ones the written lists name: the paragraph in `docs/config.md` and the website's Customize page.
#[test]
fn the_config_file_only_lists_match_the_registry() {
    const CUSTOMIZE: &str =
        include_str!("../../../website/src/content/docs/configure/customize.md");
    let r = Runtime::new();
    let all = r
        .call("settings.list", json!({"presentation": true}))
        .unwrap_or_else(|e| panic!("settings.list: {} {}", e.code, e.message));
    let mut only: Vec<String> = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["presentation"]["file_only"] == true)
        .map(|row| row["key"].as_str().unwrap().to_owned())
        .collect();
    only.sort();
    assert!(!only.is_empty());
    let named = |text: &str| -> Vec<String> {
        let mut keys: Vec<String> = text
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|t| {
                t.contains('.')
                    && all
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|row| row["key"].as_str() == Some(t))
            })
            .map(str::to_owned)
            .collect();
        keys.sort();
        keys.dedup();
        keys
    };
    let paragraph = CONFIG_MD
        .lines()
        .find(|l| l.starts_with("**Config file only.**"))
        .expect("docs/config.md has the Config file only paragraph");
    assert_eq!(
        named(paragraph),
        only,
        "docs/config.md Config file only paragraph"
    );
    let row = CUSTOMIZE
        .lines()
        .find(|l| l.starts_with("| Settings that suit text"))
        .expect("customize.md has the config-file-only row");
    assert_eq!(named(row), only, "website Customize config-file-only row");
}
