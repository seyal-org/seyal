use super::preferences::appearance_palette_entries;
use crate::app::{App, palette_rows};
use serde_json::{Value, json};

impl App {
    /// The palette's rows for the tabs and agents there are right now: each runs a Core action.
    pub(in crate::app) fn palette_extras(&self) -> Vec<Value> {
        let mut out = Vec::new();
        // Every tab of every workspace: a jump to it.
        for tab in super::super::tab_jump::tabs(self, true) {
            out.push(palette_rows::jump_row(&tab));
        }
        for agent in &self.palette_agents {
            let Some(name) = agent["agent"].as_str() else {
                continue;
            };
            let name = super::super::panels::plain(name, 48);
            let projected = agent.get("state_word");
            let word = projected
                .unwrap_or(&agent["state"])
                .as_str()
                .map(|word| super::super::panels::plain(word, 32));
            let detail = word.map_or_else(
                || "Focus this agent.".to_owned(),
                |word| format!("Focus this agent ({word})."),
            );
            out.push(palette_rows::local_row(
                &format!("Go to Agent: {name}"),
                &detail,
                "Agents",
                json!({"action":"agent.focus","params":{"agent":agent["agent"]}}),
            ));
        }
        if self.first_steps_shown() {
            out.push(crate::app::first_steps::palette_row());
        }
        out.push(palette_rows::local_row(
            super::super::move_flow::TAB_ROW,
            "Put this tab beside a pane, into another tab or into its own workspace.",
            "Tabs",
            json!({"action": super::super::move_flow::TAB_ROW_ACTION, "params": {}}),
        ));
        out.extend(self.transfer_rows());
        out.extend(self.review_palette_rows());
        out.push(palette_rows::local_row(
            "Give to Agent\u{2026}",
            "Give the selected text, or the last command's output, to an agent with a sentence.",
            "Agents",
            serde_json::Value::Null,
        ));
        let mut open = palette_rows::local_row(
            "Open Command Output\u{2026}",
            "Read one command's output.",
            "Terminal",
            serde_json::Value::Null,
        );
        open["keywords"] = json!("output result log read view command last");
        if !self.output_available() {
            open["available"] = json!(false);
            open["description"] = json!(
                "No command has reported here."
            );
        }
        out.push(open);
        if self.waiting_agent(&self.focused).is_some() {
            out.push(palette_rows::local_row(
                "Waiting Messages\u{2026}",
                "Show the messages waiting for this agent: edit, send now or remove them.",
                "Agents",
                serde_json::Value::Null,
            ));
        }
        out.push(palette_rows::settings_row());
        out.push(palette_rows::shortcuts_row());
        out.push(palette_rows::local_row(
            "Check for Updates",
            "Look for a newer Seyal release.",
            "Help",
            json!({"action": super::super::update::ACTION, "params": {}}),
        ));
        out
    }

    pub(in crate::app) fn preset_rows(&self) -> Vec<Value> {
        let portable_settings = self.action_accepts_param("settings.set", "config");
        let portable_themes = self.saves_portable_preferences("theme.apply");
        let legacy =
            (!portable_settings).then(|| self.call("settings.list", json!({"section":"ui"})));
        appearance_palette_entries(portable_settings && !self.snapshot_mode, portable_themes)
            .filter(|preset| {
                let key = &preset["run"]["params"]["key"];
                key.is_null()
                    || legacy.as_ref().is_none_or(|settings| {
                        settings
                            .as_array()
                            .is_some_and(|rows| rows.iter().any(|row| row["key"] == *key))
                    })
            })
            .map(|mut row| {
                row["title"] = row["name"].clone();
                row["group"] = json!("Appearance and settings");
                row["description"] = json!("");
                row["available"] = json!(true);
                row
            })
            .collect()
    }

    /// Opens the palette: the form and query are cleared and the list is asked for.
    pub(in crate::app) fn reset_palette_items(&mut self) {
        self.scopes_reset();
        self.form = None;
        self.revert_open_preview();
        self.pick = None;
        self.probing = false;
        self.pending_action = None;
        self.param_fields.clear();
        self.palette_presets = self.preset_rows();
        // The person's own opening: what the rows before it were is nothing to compare with.
        self.scopes.listed = String::from("\n");
        self.cx.quick.moved.by_person();
        self.refilter();
    }
}
