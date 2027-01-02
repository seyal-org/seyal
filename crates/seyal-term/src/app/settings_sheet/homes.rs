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
    pub(super) preset: Option<String>,
    /// Bindings of the person's own (`keys.list` rows), bound again with `replace`.
    pub(super) bind: Vec<Value>,
    /// Defaults the person had removed: removed again.
    pub(super) unbind: Vec<(String, String)>,
    /// Defaults that a removal took away: restored with `keys.reset` for that chord.
    pub(super) reset: Vec<(String, String)>,
    /// The bindings right after the change this undoes (see `fingerprint`): Undo replays only
    /// while the keys still are exactly these, so it never overwrites a newer change.
    after: Vec<String>,
    /// The edit history's revision right after the change, so Undo undoes only it.
    revision: Option<u64>,
}

/// The chords, contexts and actions of a `keys.list`, sorted, to tell whether keys changed.
pub(super) fn fingerprint(bindings: &[Value]) -> Vec<String> {
    let mut list: Vec<String> = bindings
        .iter()
        .map(|b| {
            format!(
                "{}|{}|{}|{}",
                b["chord"].as_str().unwrap_or(""),
                b["context"].as_str().unwrap_or("global"),
                b["action"].as_str().unwrap_or(""),
                b["params"]
            )
        })
        .collect();
    list.sort();
    list
}

impl KeysUndo {
    /// What a reset changed, from the bindings before it and after it.
    pub(super) fn between(before: &[Value], after: &[Value]) -> Self {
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
            unbind: before
                .iter()
                .filter(|b| b["disabled"] == true)
                .map(key)
                .chain(after.iter().map(key).filter(|k| !had.contains(k)))
                .collect(),
            reset: Vec::new(),
            after: Vec::new(),
            revision: None,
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

/// Settings stepped aside for the shared confirmation of one of its commands.
#[derive(Clone, Debug)]
pub(in crate::app) struct SettingsReturn {
    section: String,
    action: String,
    /// The card or form has been on screen.
    saw_other: bool,
    /// The command was launched; the answer brings the window back.
    waiting: bool,
}

impl App {
    /// Closes Settings for the confirmation of `action` and remembers the page to return to.
    fn step_aside_for(&mut self, action: &str) {
        let section = self
            .settings_sheet
            .as_ref()
            .and_then(SettingsSheet::page_id)
            .unwrap_or_default();
        self.close_settings();
        self.settings_return = Some(SettingsReturn {
            section,
            action: action.to_owned(),
            saw_other: false,
            waiting: false,
        });
    }

    /// The card or form is on screen now.
    fn settings_return_seen(&mut self) {
        if let Some(r) = self.settings_return.as_mut() {
            r.saw_other = true;
        }
    }

    /// The command was started: its answer is what brings Settings back.
    pub(in crate::app) fn settings_action_started(&mut self, name: &str) {
        if let Some(r) = self.settings_return.as_mut()
            && r.action == name
        {
            r.waiting = true;
        }
    }

    /// The command's answer: back to the same page with the result shown there.
    pub(in crate::app) fn settings_action_done(&mut self, name: &str, reply: &Value) {
        if !self
            .settings_return
            .as_ref()
            .is_some_and(|r| r.waiting && r.action == name)
        {
            return;
        }
        let text = match reply["error"]["message"].as_str() {
            Some(why) => format!("Could not finish: {why}"),
            None if name == "history.clear" => "Command history cleared.".to_owned(),
            None => "Stored data deleted.".to_owned(),
        };
        self.settings_come_back(Some(text));
    }

    /// Called after input: a card or form closed without running anything (cancelled), so
    /// Settings returns as it was.
    pub(in crate::app) fn settings_return_check(&mut self) {
        let Some(r) = self.settings_return.as_mut() else {
            return;
        };
        if r.waiting {
            return;
        }
        if matches!(self.overlay, Overlay::Confirm | Overlay::Palette)
            || self.pending_action.is_some()
        {
            r.saw_other = true;
        } else if r.saw_other && self.overlay == Overlay::None {
            self.settings_come_back(None);
        }
    }

    fn settings_come_back(&mut self, notice: Option<String>) {
        let Some(r) = self.settings_return.take() else {
            return;
        };
        self.open_settings_page(&r.section);
        if let (Some(text), Some(sheet)) = (notice, self.settings_sheet.as_mut()) {
            sheet.notice = Some(text);
        }
    }

    /// The revision of the edit history: what an Undo asks for, so it never undoes a later change.
    pub(super) fn edit_revision(&self) -> Option<u64> {
        self.rt.call("edit.history", json!({})).ok()?["revision"].as_u64()
    }

    fn homes_notice(&mut self, text: impl Into<String>, mut undo: Option<KeysUndo>) {
        if let Some(keys) = undo.as_mut() {
            keys.revision = self.edit_revision();
        }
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
        // Keep the current bindings on a non-answering (busy) read rather than clear every custom
        // shortcut while a slow action holds the connection (#420).
        if let Some(bindings) = self.read_bindings() {
            self.key_bindings = bindings;
            self.user_bindings = self.key_bindings.clone();
            self.warm_param_cache();
        }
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
        let list = |app: &Self| -> Option<Vec<Value>> {
            app.read_answer("keys.list", json!({"include_disabled":true}))?["bindings"]
                .as_array()
                .cloned()
        };
        let Some(before) = list(self) else {
            return self.homes_notice(
                "The shortcuts could not be read, so nothing was reset.",
                None,
            );
        };
        if let Err(e) = self.rt.call("keys.reset", json!({})) {
            return self.homes_notice(format!("Could not reset shortcuts: {}", e.message), None);
        }
        let Some(after) = list(self) else {
            self.refresh_key_data();
            return self.homes_notice(
                "Shortcuts were reset. The new shortcuts could not be read for Undo.",
                None,
            );
        };
        let mut undo = KeysUndo::between(&before, &after);
        self.refresh_key_data();
        undo.after = fingerprint(&self.key_bindings);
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
        let view = self.displayed_bindings().into_iter().find(|k| {
            k["chord"] == b.chord && k["context"] == b.context && k["action"] == b.action
        });
        // No chord field: an older service fails before it can unbind its own unrelated default.
        let params = if super::key_lookup::has_window_default(&b.chord, &b.context) {
            json!({"disable_default": b.chord, "context": b.context})
        } else {
            json!({"chord": b.chord, "context": b.context})
        };
        if let Err(e) = self.rt.call("keys.unbind", params) {
            return self.homes_notice(format!("Could not remove {}: {}", b.title, e.message), None);
        }
        let mut undo = KeysUndo::default();
        match view {
            Some(v) if v["default"] == true || v["source"] == "config" => {
                undo.reset.push((b.chord.clone(), b.context.clone()));
            }
            Some(v) => undo.bind.push(v),
            None => {}
        }
        self.refresh_key_data();
        undo.after = fingerprint(&self.key_bindings);
        self.homes_notice(
            format!("Removed {} from {}.", rows::pretty_chord(&b.chord), b.title),
            Some(undo),
        );
    }

    /// What Undo does for key changes: bind and unbind again through the same typed actions.
    pub(super) fn apply_keys_undo(&mut self, undo: KeysUndo) {
        // Keys changed since (a config reload, another window, a script): replaying would
        // overwrite that newer change, so nothing is replayed.
        let Some(listed) = self.read_answer("keys.list", json!({"include_disabled":true})) else {
            return self.homes_notice(
                "The shortcuts could not be read, so nothing was undone.",
                Some(undo),
            );
        };
        let now = listed["bindings"].as_array().cloned().unwrap_or_default();
        if fingerprint(&now) != undo.after {
            self.refresh_key_data();
            return self.homes_notice(
                "The shortcuts changed since, so Undo would overwrite a newer change.",
                None,
            );
        }
        // The edit history holds the exact keys from before, so Undo here is that step and not a
        // replay of typed actions (which gives a person with the old prefix style the new keys).
        let last = self
            .rt
            .call("edit.history", json!({}))
            .ok()
            .and_then(|h| h["undo"]["label"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let ours = [
            "Change Shortcut",
            "Remove Shortcut",
            "Reset Keyboard Shortcuts",
            "Change Shortcut Style",
            "Bring Your Keys",
        ]
        .iter()
        .any(|label| last.ends_with(label));
        let mut problem = None;
        if ours {
            let params = match undo.revision {
                Some(r) => json!({"expected_revision": r}),
                None => json!({}),
            };
            if let Err(e) = self.rt.call("edit.undo", params) {
                problem = Some(if e.code == "conflict" {
                    "another change came after it: use Undo in the Edit menu".to_owned()
                } else {
                    e.message
                });
            }
        } else {
            problem = Some("another change came after it: use Undo in the Edit menu".to_owned());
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
                self.step_aside_for("history.clear");
                self.open_confirm("history.clear", json!({"all": true}));
                self.settings_return_seen();
            }
            ConfigAction::DeleteData => {
                self.step_aside_for("privacy.delete");
                self.open_palette_for("privacy.delete");
                self.settings_return_seen();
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
