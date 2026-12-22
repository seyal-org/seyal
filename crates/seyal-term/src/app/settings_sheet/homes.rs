//! The homes in Settings of commands that used to be typed into the palette. Each one calls the
//! command's own typed action (`keys.preset`, `keys.reset`, `keys.unbind`, `privacy.export`,
//! `history.clear`, `privacy.delete`, `hooks.install`, `hooks.uninstall`, `layout.scheme.set`);
//! nothing here decides anything Core does not.

use super::model::{HookState, Pick};
use super::*;

/// What puts key bindings back after a reset or a removal.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct KeysUndo {
    /// The preset that was in force.
    preset: Option<String>,
    /// Bindings of the person's own (`keys.list` rows), bound again with `replace`.
    bind: Vec<Value>,
    /// Defaults the person had removed: removed again.
    unbind: Vec<(String, String)>,
    /// Defaults that a removal took away: restored with `keys.reset` for that chord.
    reset: Vec<(String, String)>,
}

impl KeysUndo {
    /// What a reset changed, from the bindings before it and after it.
    fn between(before: &[Value], after: &[Value]) -> Self {
        let source = |b: &Value| b["source"].as_str().unwrap_or("").to_owned();
        let key = |b: &Value| {
            (
                b["chord"].as_str().unwrap_or("").to_owned(),
                b["context"].as_str().unwrap_or("global").to_owned(),
            )
        };
        let had: Vec<(String, String)> = before.iter().map(key).collect();
        Self {
            preset: before
                .iter()
                .find_map(|b| source(b).strip_prefix("preset:").map(str::to_owned)),
            bind: before
                .iter()
                .filter(|b| source(b) == "user")
                .cloned()
                .collect(),
            unbind: after.iter().map(key).filter(|k| !had.contains(k)).collect(),
            reset: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.preset.is_none()
            && self.bind.is_empty()
            && self.unbind.is_empty()
            && self.reset.is_empty()
    }
}

/// The preset whose bindings are in force ("standard" when none is).
pub(super) fn current_preset(bindings: &[Value]) -> String {
    bindings
        .iter()
        .find_map(|b| {
            b["source"]
                .as_str()?
                .strip_prefix("preset:")
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "standard".to_owned())
}

/// The split style of a tab, read from the layout the window holds.
pub(super) fn current_scheme(layout: &Value, tab: &str) -> Option<String> {
    layout["model"]["workspaces"]
        .as_array()?
        .iter()
        .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
        .find(|t| t["id"] == tab)
        .and_then(|t| t["insert_scheme"].as_str().map(str::to_owned))
}

impl App {
    fn homes_notice(&mut self, text: impl Into<String>, undo: Option<KeysUndo>) {
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.notice = Some(text.into());
            sheet.undo = undo.map(|keys| Undo {
                restore: Vec::new(),
                keys: Some(keys),
            });
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Reads the bindings again after a key change, for this window and the page.
    fn refresh_key_data(&mut self) {
        self.key_bindings = self.call("keys.list", json!({}))["bindings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.user_bindings = self.key_bindings.clone();
        self.settings_page_data();
    }

    /// A chip of Shortcut style or Split style.
    pub(super) fn settings_pick(&mut self, pick: Pick, i: usize) {
        let Some(sheet) = self.settings_sheet.as_ref() else {
            return;
        };
        let values = match pick {
            Pick::ShortcutStyle => &sheet.homes.presets,
            Pick::SplitStyle => &sheet.homes.schemes,
        };
        let Some(value) = values.get(i).cloned() else {
            return;
        };
        let (params, what) = match pick {
            Pick::ShortcutStyle => (json!({"name": value}), "Shortcut style"),
            Pick::SplitStyle => (json!({"tab": self.tab, "scheme": value}), "Split style"),
        };
        let shown = crate::app::form_build::humanize(&value);
        match self.rt.call(pick.action(), params) {
            Ok(reply) => {
                let mut text = format!("{what} is now {shown}.");
                match pick {
                    Pick::ShortcutStyle => {
                        self.refresh_key_data();
                        let kept = reply["skipped_conflicts"].as_array().map_or(0, Vec::len);
                        if kept > 0 {
                            text.push_str(&format!(
                                " {kept} of your own key{} kept.",
                                if kept == 1 { " was" } else { "s were" }
                            ));
                        }
                    }
                    Pick::SplitStyle => self.refresh_layout(),
                }
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    match pick {
                        Pick::ShortcutStyle => sheet.homes.preset = value,
                        Pick::SplitStyle => sheet.homes.scheme = Some(value),
                    }
                }
                self.homes_notice(text, None);
            }
            Err(e) => self.homes_notice(format!("Could not change {what}: {}", e.message), None),
        }
    }

    /// Reset shortcuts: every key back to its default, with Undo.
    pub(super) fn settings_reset_shortcuts(&mut self) {
        let list = |app: &mut Self| -> Vec<Value> {
            app.call("keys.list", json!({}))["bindings"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        let before = list(self);
        if let Err(e) = self.rt.call("keys.reset", json!({})) {
            return self.homes_notice(format!("Could not reset shortcuts: {}", e.message), None);
        }
        let after = list(self);
        let undo = KeysUndo::between(&before, &after);
        self.refresh_key_data();
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.homes.preset = "standard".to_owned();
        }
        if undo.is_empty() {
            self.homes_notice("Shortcuts were already the defaults.", None);
        } else {
            self.homes_notice("Reset shortcuts to the defaults.", Some(undo));
        }
    }

    /// The Remove button of a binding (`keys.unbind`), with Undo.
    pub(super) fn settings_remove_binding(&mut self, index: usize) {
        let Some(b) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.bindings.get(index).cloned())
        else {
            return;
        };
        let view = self
            .key_bindings
            .iter()
            .find(|k| k["chord"] == b.chord.as_str() && k["context"] == b.context.as_str())
            .cloned();
        let params = json!({"chord": b.chord, "context": b.context});
        if let Err(e) = self.rt.call("keys.unbind", params) {
            return self.homes_notice(format!("Could not remove {}: {}", b.title, e.message), None);
        }
        let mut undo = KeysUndo::default();
        match view {
            Some(v) if v["default"] == true => {
                undo.reset.push((b.chord.clone(), b.context.clone()));
            }
            Some(v) => undo.bind.push(v),
            None => {}
        }
        self.refresh_key_data();
        self.homes_notice(
            format!("Removed {} from {}.", rows::pretty_chord(&b.chord), b.title),
            Some(undo),
        );
    }

    /// What Undo does for key changes: bind and unbind again through the same typed actions.
    pub(super) fn apply_keys_undo(&mut self, undo: KeysUndo) {
        let mut problem = None;
        let mut run = |app: &mut Self, name: &str, params: Value| {
            if let Err(e) = app.rt.call(name, params) {
                problem = Some(e.message);
            }
        };
        if let Some(name) = &undo.preset {
            run(self, "keys.preset", json!({"name": name}));
        }
        for b in &undo.bind {
            let mut args = json!({"chord": b["chord"], "action": b["action"],
                "context": b["context"], "replace": true, "repeat": b["repeat"] == true});
            if !b["params"].is_null() {
                args["params"] = b["params"].clone();
            }
            run(self, "keys.bind", args);
        }
        for (chord, context) in &undo.unbind {
            run(
                self,
                "keys.unbind",
                json!({"chord": chord, "context": context}),
            );
        }
        for (chord, context) in &undo.reset {
            run(
                self,
                "keys.reset",
                json!({"chord": chord, "context": context}),
            );
        }
        self.refresh_key_data();
        let preset = current_preset(&self.key_bindings);
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.homes.preset = preset;
        }
        let text = match problem {
            Some(why) => format!("Could not put back every key: {why}"),
            None => "Put the shortcuts back.".to_owned(),
        };
        self.homes_notice(text, None);
    }

    /// The Agent status switch: add Seyal's status hook to every agent found, or take it away
    /// from all of them.
    pub(super) fn settings_agent_status(&mut self) {
        let Some(hooks) = self.settings_sheet.as_ref().map(|s| s.homes.hooks.clone()) else {
            return;
        };
        if hooks.is_empty() {
            return self.homes_notice("No agent was found that can report its status.", None);
        }
        let connect = !hooks.iter().all(|h| h.connected);
        let indexes: Vec<usize> = (0..hooks.len())
            .filter(|&i| hooks[i].connected != connect)
            .collect();
        self.set_hooks(&indexes, connect);
    }

    /// One agent's chip: connect or disconnect that agent alone.
    pub(super) fn settings_agent_chip(&mut self, i: usize) {
        let Some(connected) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.homes.hooks.get(i))
            .map(|h| h.connected)
        else {
            return;
        };
        self.set_hooks(&[i], !connected);
    }

    /// `hooks.install` or `hooks.uninstall` for the agents at `indexes`, written for real.
    fn set_hooks(&mut self, indexes: &[usize], connect: bool) {
        let action = if connect {
            "hooks.install"
        } else {
            "hooks.uninstall"
        };
        let mut done: Vec<String> = Vec::new();
        let mut problems: Vec<String> = Vec::new();
        let mut warning = None;
        for &i in indexes {
            let Some(HookState { kind, .. }) = self
                .settings_sheet
                .as_ref()
                .and_then(|s| s.homes.hooks.get(i).cloned())
            else {
                continue;
            };
            let name = draw::integration_name(&kind);
            match self
                .rt
                .call(action, json!({"agent": kind, "confirm": true}))
            {
                Ok(v) => {
                    warning = warning.or_else(|| v["warning"].as_str().map(str::to_owned));
                    done.push(name);
                    if let Some(h) = self
                        .settings_sheet
                        .as_mut()
                        .and_then(|s| s.homes.hooks.get_mut(i))
                    {
                        h.connected = connect;
                    }
                }
                Err(e) => problems.push(format!("{name}: {}", e.message)),
            }
        }
        let mut text = if done.is_empty() {
            String::new()
        } else if connect {
            format!("Status reporting added for {}.", done.join(", "))
        } else {
            format!("Status reporting removed for {}.", done.join(", "))
        };
        if !problems.is_empty() {
            text.push_str(&format!(" Could not change {}.", problems.join("; ")));
        }
        if let Some(w) = warning {
            text.push_str(&format!(" {w}"));
        }
        self.homes_notice(text.trim().to_owned(), None);
    }

    /// Clear command history and Delete stored data: the same cards the palette asks.
    pub(super) fn settings_data_action(&mut self, action: ConfigAction) {
        match action {
            ConfigAction::ClearHistory => {
                self.close_settings();
                self.open_confirm("history.clear", json!({"all": true}));
            }
            ConfigAction::DeleteData => {
                self.close_settings();
                self.open_palette_for("privacy.delete");
            }
            _ => {}
        }
    }

    /// Export my data: asks for a folder, then writes what `privacy.export` returns to a new file
    /// in it. The system's folder chooser runs here; a build or platform without one says so.
    pub(super) fn settings_export(&mut self) {
        #[cfg(all(target_os = "macos", not(test)))]
        let folder = super::super::folder_picker::choose("");
        #[cfg(any(not(target_os = "macos"), test))]
        let folder: Option<String> = None;
        match folder {
            Some(dir) => self.settings_export_to(std::path::Path::new(&dir)),
            None => self.homes_notice(
                "No folder was chosen. From a terminal, seyalctl privacy.export prints the same data.",
                None,
            ),
        }
    }

    /// Writes the export to a new file `seyal-export-<time>.json` in `dir`, readable by its owner
    /// only, and says where it went. An existing file is never overwritten.
    pub(super) fn settings_export_to(&mut self, dir: &std::path::Path) {
        let data = match self.rt.call("privacy.export", json!({})) {
            Ok(v) => v,
            Err(e) => {
                return self.homes_notice(format!("Could not export: {}", e.message), None);
            }
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = dir.join(format!("seyal-export-{stamp}.json"));
        let text = serde_json::to_string_pretty(&data).unwrap_or_default();
        let written = {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(&path)
                .and_then(|mut f| f.write_all(text.as_bytes()))
        };
        match written {
            Ok(()) => self.homes_notice(format!("Exported to {}.", path.display()), None),
            Err(e) => self.homes_notice(format!("Could not write {}: {e}.", path.display()), None),
        }
    }
}
