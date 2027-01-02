//! Settings search: one field over the settings (ranked by Core) and the commands that moved
//! into Settings (found through the action catalogue, so an old palette name finds the new home).

use super::model::Found;
use super::*;

/// The control a moved command lives at, if the window has one for it.
fn home_target(action: &str, sheet: &SettingsSheet) -> Option<Target> {
    let at = |values: &[String], current: Option<&str>| {
        values
            .iter()
            .position(|v| Some(v.as_str()) == current)
            .unwrap_or(0)
    };
    Some(match action {
        "keys.preset" => Target::Chosen(
            Pick::ShortcutStyle,
            at(&sheet.homes.presets, Some(&sheet.homes.preset)),
        ),
        "layout.scheme.set" => Target::Chosen(
            Pick::SplitStyle,
            at(&sheet.homes.schemes, sheet.homes.scheme.as_deref()),
        ),
        "keys.reset" => Target::Config(ConfigAction::ResetShortcuts),
        "keys.import" => Target::Config(ConfigAction::BringKeys),
        "keys.unbind" => Target::BindingFilter,
        "history.clear" => Target::Config(ConfigAction::ClearHistory),
        "privacy.export" => Target::Config(ConfigAction::ExportData),
        "privacy.delete" => Target::Config(ConfigAction::DeleteData),
        "dispatch.policy" => Target::Config(ConfigAction::DispatchPolicy),
        "hooks.install" | "hooks.uninstall" => Target::AgentStatus,
        _ => return None,
    })
}

/// The words of a title without its trailing ellipsis.
fn plain_title(title: &str) -> String {
    title.trim_end_matches(['\u{2026}', '.', ' ']).to_owned()
}

impl SettingsSheet {
    /// Turns the catalogue rows of `actions.search` into results: only commands that name a home
    /// here, one per control, with their section path ahead of what the command does.
    pub(super) fn found_from(&self, rows: &Value, query: &str) -> Vec<Found> {
        let sections = self.model.sections();
        let mut out: Vec<Found> = Vec::new();
        for row in rows.as_array().into_iter().flatten() {
            let p = &row["presentation"];
            let Some((section, card)) = p["settings_home"].as_str().and_then(|h| h.split_once(':'))
            else {
                continue;
            };
            let (Some(action), Some(title)) = (row["id"].as_str(), p["title"].as_str()) else {
                continue;
            };
            let (Some(target), Some(sec)) = (
                home_target(action, self),
                sections.iter().find(|s| s.id == section),
            ) else {
                continue;
            };
            if out.iter().any(|f| f.target == target) {
                continue;
            }
            // The two hook commands are one switch here, and the result reads as that switch.
            let on_switch = target == Target::AgentStatus;
            let what = if on_switch {
                draw::STATUS_HELP
            } else {
                p["description"]
                    .as_str()
                    .or(row["description"].as_str())
                    .unwrap_or("")
            };
            let path = format!("{} \u{203a} {card}", sec.label);
            out.push(Found {
                title: if on_switch {
                    "Agent status".to_owned()
                } else {
                    plain_title(title)
                },
                help: if what.is_empty() {
                    path
                } else {
                    format!("{path} \u{b7} {what}")
                },
                target,
                section: section.to_owned(),
            });
        }
        // A command whose own name holds the query comes first (the Agent status switch for
        // "agent status"); the rest keep the catalogue's order.
        let q = crate::app::form::fold(crate::app::form::trim_spaces(query));
        out.sort_by_key(|f| !crate::app::form::fold(&f.title).contains(&q));
        out
    }
}

impl App {
    /// Search is Core's for settings (it ranks keys, labels and help) and the catalogue's for the
    /// commands that moved here.
    pub(super) fn settings_search(&mut self) {
        let Some(query) = self.settings_sheet.as_ref().map(|s| s.query.clone()) else {
            return;
        };
        let mut notice = None;
        let results: Vec<String> = if query.is_empty() {
            Vec::new()
        } else {
            match self.rt.call("settings.list", json!({"query": query})) {
                Ok(rows) => rows
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r["key"].as_str().map(str::to_owned))
                    .collect(),
                Err(e) => {
                    notice = Some(format!("Search is not available: {}", e.message));
                    Vec::new()
                }
            }
        };
        let commands = if query.is_empty() {
            Value::Null
        } else {
            self.rt
                .call(
                    "actions.search",
                    json!({"query": query, "limit": 40, "visibility": ["primary", "advanced"]}),
                )
                .map(|v| v["results"].clone())
                .unwrap_or(Value::Null)
        };
        if let Some(sheet) = &mut self.settings_sheet {
            if notice.is_some() {
                sheet.notice = notice;
            }
            // A key the window does not know (a newer Core) is not listed.
            sheet.results = results
                .into_iter()
                .filter(|k| sheet.model.get(k).is_some())
                .collect();
            sheet.found = sheet.found_from(&commands, &query);
        }
        self.settings_want_hooks();
    }
}
