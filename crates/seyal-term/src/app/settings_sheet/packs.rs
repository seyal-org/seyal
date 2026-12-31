//! The pack switches of Settings (General > Packs): what Core says about each one beyond its
//! value. A switch only moves when Core confirms the change, a change held for a person's
//! approval is said to be held, and turning one off while it runs work asks first, naming that
//! work. Nothing here knows the pack ids: rows come from Core's settings metadata and every
//! fact from `packs.list` and `config.issues`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{App, Popup, SettingsSheet, Target};

/// How many live objects the confirmation card names before saying "and N more".
const NAMED: usize = 5;

/// One line a row shows under its help: `packs.list` (locked, running) and the held or declined
/// changes `config.issues` lists for a `packs.*` key. A held change wins: it is what the person
/// has to answer.
pub(super) fn notes(list: &Value, issues: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pack in list["packs"].as_array().into_iter().flatten() {
        let Some(key) = pack["setting"].as_str() else {
            continue;
        };
        let live = pack["live_objects"].as_u64().unwrap_or(0);
        if pack["locked"] == true {
            out.insert(
                key.to_owned(),
                "Locked by an administrator. This window cannot change it.".to_owned(),
            );
        } else if pack["state"] == "running" && live > 0 {
            out.insert(
                key.to_owned(),
                format!(
                    "Running now: {live} live object{}. Turning it off stops {} after you confirm.",
                    if live == 1 { "" } else { "s" },
                    if live == 1 { "it" } else { "them" },
                ),
            );
        }
    }
    for issue in issues["issues"].as_array().into_iter().flatten() {
        let (Some(key), Some(held), Some(message)) = (
            issue["field"].as_str().filter(|f| f.starts_with("packs.")),
            issue["held"].as_str(),
            issue["message"].as_str(),
        ) else {
            continue;
        };
        if !matches!(held, "approval" | "declined") {
            continue;
        }
        let mut text = crate::app::text_safe::clean(message);
        if let Some(first) = text.get(..1) {
            let upper = first.to_uppercase();
            text.replace_range(..1, &upper);
        }
        out.insert(key.to_owned(), text);
    }
    out
}

/// "kind id" for each live object of the pack behind `key`, as a person reads it.
pub(super) fn live_lines(list: &Value, key: &str) -> Vec<String> {
    let Some(pack) = list["packs"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["setting"] == key)
    else {
        return Vec::new();
    };
    pack["live"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| {
            let kind = o["kind"].as_str().unwrap_or("object").replace('_', " ");
            let id = crate::app::text_safe::clean(o["id"].as_str().unwrap_or(""));
            let id: String = id.chars().take(40).collect();
            if id.is_empty() {
                kind
            } else {
                format!("{kind} {id}")
            }
        })
        .collect()
}

/// The words of the card that asks before a pack with live objects is turned off.
pub(super) fn stop_text(objects: &[String], count: usize) -> String {
    let named = objects
        .iter()
        .take(NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let listed = if named.is_empty() {
        format!("{count} live object{}", if count == 1 { "" } else { "s" })
    } else if objects.len() > NAMED {
        format!("{named} and {} more", objects.len() - NAMED)
    } else {
        named
    };
    format!("Turning it off stops what it is running: {listed}. Its saved data is kept.")
}

impl App {
    /// Reads what Core says about each pack switch (see [`notes`]).
    pub(super) fn settings_pack_status(&mut self) {
        let (Some(list), Some(issues)) = (
            self.read_answer("packs.list", json!({})),
            self.read_answer("config.issues", json!({})),
        ) else {
            self.reread_failed(crate::app::reread::what::SHEET);
            return;
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.pack_notes = notes(&list, &issues);
        }
    }

    /// Core said something changed (a pack switched, a held change was raised or answered):
    /// read the values and the notes again.
    pub(in crate::app) fn settings_reload_from_events(&mut self) {
        self.settings_reload();
        self.force_dirty = true;
    }

    /// Core asked for `confirm` before turning the pack behind `key` off: opens the card that
    /// names what it would stop. Nothing changes until that card is accepted.
    pub(super) fn open_pack_stop_card(&mut self, key: &str, value: Value) {
        let list = self.call("packs.list", json!({}));
        let objects = live_lines(&list, key);
        let count = list["packs"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["setting"] == key)
            .and_then(|p| p["live_objects"].as_u64())
            .unwrap_or(0) as usize;
        let text = stop_text(&objects, count.max(objects.len()));
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.popup = Some(Popup::Consent {
                key: key.to_owned(),
                value,
                focus: 0,
                reset: false,
                stop: Some(text),
            });
            sheet.focus = Target::ConsentCancel;
        }
    }
}

impl SettingsSheet {
    /// The line under the row of `key`, if Core has something to say about its switch.
    pub(super) fn pack_note(&self, key: &str) -> Option<&str> {
        self.pack_notes.get(key).map(String::as_str)
    }
}
