//! Move a shortcut through one Core action. The window also checks its own fixed chords.

use super::{App, key_lookup::has_window_default, rows};
use serde_json::json;

impl App {
    pub(super) fn settings_rebind(&mut self, index: usize, chord: &str) {
        let Some(binding) = self
            .settings_sheet
            .as_ref()
            .and_then(|sheet| sheet.bindings.get(index).cloned())
        else {
            return;
        };
        let pretty = rows::pretty_chord(chord);
        let notice = if binding.chord == chord {
            format!("{} is already {pretty}.", binding.title)
        } else if let Some(title) = self.shortcut_move_conflict(chord, &binding.context) {
            format!("Already used by {title}.")
        } else {
            let displayed = self.displayed_bindings();
            let Some(old) = displayed.iter().find(|key| {
                key["chord"] == binding.chord
                    && key["action"] == binding.action
                    && key["context"] == binding.context
            }) else {
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.notice = Some(format!("The shortcut for {} changed.", binding.title));
                }
                return;
            };
            let result = self.rt.call(
                "keys.bind",
                json!({
                    "chord": chord, "context": binding.context,
                    "move": {
                        "from_chord": binding.chord, "action": binding.action,
                        "params": old["params"], "repeat": old["repeat"] == true,
                        "window_default": old["window_default"] == true,
                        "disable_source_default": has_window_default(&binding.chord, &binding.context),
                    }
                }),
            );
            if let Some(bindings) = self.read_bindings() {
                self.key_bindings = bindings;
                self.user_bindings = self.key_bindings.clone();
                self.warm_param_cache();
            }
            self.settings_page_data();
            match result {
                Ok(reply) if reply["persisted"] == false => {
                    format!(
                        "{} is now {pretty}. Seyal couldn’t confirm the save.",
                        binding.title
                    )
                }
                Ok(_) => format!("{} is now {pretty}.", binding.title),
                Err(error) => format!("Could not change {}: {}", binding.title, error.message),
            }
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.notice = Some(notice);
            sheet.undo = None;
        }
    }
}
