//! The palette choosing one thing in place (`pick.rs` is the model): the token, the filter, the
//! keys, and the hand-off of a chosen row to the action. The rows are the palette's own list, so
//! drawing, hover and click need nothing new.

use super::palette_rows;
use super::*;

/// Action names the palette handles itself before it ever builds a form.
const OWN_COMMANDS: &[&str] = &[
    "agent.start",
    "workspace.create",
    "workspace.rename",
    "workspace.close",
    "tab.rename",
    "pane.title",
    "remote.open_session",
];

/// Whether Tab on `row` may try to open its choices: a plain Core action, not a jump, a "more
/// commands" row, a ready-made run or something the window does itself.
fn can_probe(row: &Value) -> bool {
    let name = row["name"].as_str().unwrap_or("");
    row["available"] != false
        && row["palette_destination"].is_null()
        && name != palette_rows::RECORDING_TOGGLE
        && row["more"] != true
        && !row["tab"].is_object()
        && !row["run"].is_object()
        && name.contains('.')
        && !OWN_COMMANDS.contains(&name)
}

/// Read choices from the same service as the action. Core checks names on create-only saves.
pub(super) fn fetch_choices(
    worker: &mut super::dispatch::ServiceWorker,
    ask: &str,
    known_layout: bool,
    cwd: Option<&str>,
    out: &mut Value,
) {
    if known_layout || ask == "layout.template.save" {
        out["layouts"] = worker
            .call("layout.template.list", json!({}))
            .unwrap_or(Value::Null);
    }
    for (command, lookup, key) in [
        ("theme.apply", "theme.list", "themes"),
        ("buffer.paste", "buffer.list", "buffers"),
    ] {
        if ask == command {
            out[key] = worker.call(lookup, json!({})).unwrap_or(Value::Null);
        }
    }
    super::form_build::choices::fetch(worker, ask, cwd, out);
    if ask == "settings.set" {
        out["settings"] = worker
            .call("settings.list", json!({"presentation":true, "limit":400}))
            .unwrap_or(Value::Null);
    }
}

impl App {
    /// The selected path is on the window's machine. Read it before sending the ordinary typed
    /// theme import to Core (which may be on a different machine).
    pub(super) fn import_palette_theme(&mut self, params: Value) {
        let name = "theme.import";
        self.set_overlay(Overlay::None);
        let Some(proxy) = self.proxy.clone() else {
            // Scripted captures and tests have no window event loop to post a reply to.
            match super::form_build::catalogue::theme_file(params) {
                Ok(params) => self.action(name, params),
                Err(error) => self.failed("Couldn’t import theme", error.to_string()),
            }
            return;
        };
        if !self.action_queue(name, &params).is_some_and(|queue| {
            queue.submit(move |worker| {
                let reply = match super::form_build::catalogue::theme_file(params) {
                    Ok(params) => worker.call(name, params).unwrap_or_else(
                        |err| json!({"error":{"code":err.code,"message":err.message}}),
                    ),
                    Err(error) => json!({"error":{"code":"file","message": error.to_string()}}),
                };
                let _ = proxy.send_event(UserEvent::ActionComplete(name.to_owned(), reply));
            })
        }) {
            self.failed("Couldn’t import theme", "The window is busy. Try again.");
        }
    }

    /// Tab in the command list: a command that is one choice opens its choices, as Enter does.
    /// On any other row Tab does nothing.
    pub(super) fn palette_tab(&mut self) {
        let row = self.filtered.get(self.selected).cloned();
        let Some(row) = row.filter(can_probe) else {
            return;
        };
        self.probing = true;
        let name = row["name"].as_str().unwrap_or("").to_owned();
        self.start_palette_action(name, &row, true);
    }

    /// The command was not a pick after all: the list comes back as it was.
    pub(super) fn leave_probe(&mut self) {
        let saved = std::mem::take(&mut self.list_before);
        self.filtered = saved.rows;
        self.selected = saved.selected;
        self.force_dirty = true;
    }

    pub(super) fn enter_pick(&mut self, chosen: pick::Pick) {
        self.clear_overlay_query();
        self.preedit.clear();
        self.query = chosen.initial_query().to_owned();
        self.pick = Some(chosen);
        self.show_pick_rows();
    }

    /// The rows for what is typed. With nothing typed the current choice is highlighted.
    pub(super) fn show_pick_rows(&mut self) {
        let Some(chosen) = &self.pick else {
            return;
        };
        self.filtered = chosen.rows(&self.query);
        self.selected = if self.scopes.unselected.as_deref() == Some(self.query.as_str()) {
            // Cut to fit: the person picks.
            self.filtered.len()
        } else if form::trim_spaces(&self.query).is_empty() {
            chosen.start_at(&self.filtered)
        } else {
            palette_rows::first_selectable(&self.filtered)
        };
        self.force_dirty = true;
    }

    /// What the empty list says (nothing exists, or nothing matches), while choosing.
    pub(super) fn pick_empty(&self) -> Option<(String, String)> {
        let chosen = self.pick.as_ref()?;
        self.filtered.is_empty().then(|| chosen.empty(&self.query))
    }

    /// Runs the choice shown in row `index`; a choice that cannot be picked does nothing.
    pub(super) fn pick_choose(&mut self, index: usize) {
        if self
            .filtered
            .get(index)
            .is_some_and(|row| row["setting_form"] == true)
        {
            self.form = self
                .pick
                .as_ref()
                .and_then(|pick| pick.setting_form(&self.query));
            self.force_dirty = true;
            return;
        }
        if self
            .filtered
            .get(index)
            .is_some_and(|row| row["settings_window"] == true)
        {
            let query = self.query.clone();
            self.pick = None;
            return self.open_settings(Some(&query));
        }
        if let Some(mover) = self.pick.as_ref().and_then(|pick| pick.mover.clone()) {
            return self.choose_move(&mover, index);
        }
        if let Some(closed) = self.pick.as_ref().and_then(|pick| pick.closed.clone()) {
            if let Some(row) = self.filtered.get(index).cloned() {
                self.activate_recently_closed(&closed, &row);
            }
            return;
        }
        if let Some(pick) = self.pick.as_ref().filter(|pick| pick.saves_layout()) {
            if let Some(form) = self
                .filtered
                .get(index)
                .and_then(|row| pick.save_layout(row))
            {
                self.pick = None;
                self.run_form(form);
            }
            return;
        }
        let Some(option) = self
            .filtered
            .get(index)
            .and_then(|row| row["pick"].as_u64())
        else {
            return;
        };
        if let Some(menu) = self.pick.as_ref().and_then(|p| p.menu.clone()) {
            return self.run_row_item(&menu, option as usize);
        }
        if let Some(form) = self
            .pick
            .as_ref()
            .and_then(|pick| pick.custom_quiet_duration(option as usize))
        {
            self.form = Some(form);
            self.force_dirty = true;
            return;
        }
        let Some(form) = self.pick.as_ref().and_then(|p| p.choose(option as usize)) else {
            return;
        };
        if form.action == "settings.set"
            && let Some(values) = self.pick.as_ref().and_then(|pick| {
                pick.setting_values(
                    option as usize,
                    pick::Saved {
                        query: self.query.clone(),
                        query_edit: self.query_edit.clone(),
                        rows: self.filtered.clone(),
                        selected: self.selected,
                    },
                )
            })
        {
            return self.enter_pick(values);
        }
        if form.action == "agent.snooze"
            && let Some(duration) = self.pick.as_ref().and_then(|pick| {
                pick.quiet_duration(
                    &form,
                    pick::Saved {
                        query: self.query.clone(),
                        query_edit: self.query_edit.clone(),
                        rows: self.filtered.clone(),
                        selected: self.selected,
                    },
                )
            })
        {
            return self.enter_pick(duration);
        }
        self.pick = None;
        self.run_form(form);
    }

    /// Themes are tried while you move: the highlighted theme is shown, nothing is saved.
    pub(super) fn pick_preview(&mut self) {
        let Some(option) = self
            .filtered
            .get(self.selected)
            .and_then(|row| row["pick"].as_u64())
        else {
            return;
        };
        let Some(name) = self
            .pick
            .as_ref()
            .and_then(|pick| pick.theme_to_try(option as usize))
        else {
            return;
        };
        if self.pick.as_ref().and_then(|p| p.previewing.as_deref()) == Some(name.as_str()) {
            return;
        }
        self.call("theme.preview", json!({"name": name}));
        if let Some(pick) = self.pick.as_mut() {
            pick.previewing = Some(name);
        }
    }

    /// A tried theme still showing while its picker is being dropped (the palette opened again,
    /// the window closing or the app quitting) is put back; Core keeps a preview otherwise.
    pub(super) fn revert_open_preview(&mut self) {
        if let Some(chosen) = self.pick.clone() {
            self.revert_theme_preview(&chosen);
            if let Some(open) = self.pick.as_mut() {
                open.previewing = None;
            }
        }
    }

    /// Esc (or closing) puts back exactly the colours that were in force.
    pub(super) fn revert_theme_preview(&mut self, chosen: &pick::Pick) {
        if chosen.previewing.is_some() {
            self.call("theme.revert", json!({}));
        }
    }

    /// One level back: to the command list it was opened from, else the palette closes.
    pub(super) fn pick_back(&mut self) {
        let Some(chosen) = self.pick.take() else {
            return;
        };
        self.revert_theme_preview(&chosen);
        if chosen.closed.is_some() {
            self.form_prep = None;
        }
        if !chosen.can_back {
            self.set_overlay(Overlay::None);
            return;
        }
        let saved = chosen.saved;
        self.query = saved.query;
        self.query_edit = saved.query_edit;
        self.filtered = saved.rows;
        self.selected = saved.selected;
        // A menu opened from a pick list returns to that list, as it was.
        if let Some(previous) = chosen.previous {
            self.pick = Some(*previous);
            self.force_dirty = true;
            return;
        }
        if self.filtered.is_empty() {
            self.refilter();
        }
        self.force_dirty = true;
    }

    /// Typed or pasted text goes to the filter.
    pub(super) fn pick_text(&mut self, text: &str) {
        self.type_palette_query(text);
    }

    pub(super) fn pick_key(&mut self, key: &WinitKey, leader: bool) {
        if self.pick.as_ref().is_some_and(|pick| pick.closed.is_some())
            && let Some((mods, reopen)) =
                keys::chord_of_command(cfg!(target_os = "macos"), keys::Command::ReopenClosed)
            && keyboard::key_chord(key, self.modifiers).as_deref()
                == Some(&palette_rows::chord_string(mods, reopen))
            && !self.user_binding_claims(key)
        {
            return self.reopen_last_closed();
        }
        if matches!(key, WinitKey::Named(NamedKey::Backspace)) && self.query.is_empty() {
            self.pick_back();
            self.force_dirty = true;
            return;
        }
        if let WinitKey::Named(named @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) = key
            && self.query.is_empty()
            && self.pick.as_ref().is_some_and(|p| p.mover.is_some())
        {
            let edge = if *named == NamedKey::ArrowLeft {
                "left"
            } else {
                "right"
            };
            self.move_beside_reference(edge);
            return;
        }
        if self.is_actions_key(key) {
            if let Some(pick) = self.pick.as_ref().filter(|pick| pick.saves_layout()) {
                let saved = pick::Saved {
                    query: self.query.clone(),
                    query_edit: self.query_edit.clone(),
                    rows: self.filtered.clone(),
                    selected: self.selected,
                };
                if let Some(replace) = pick.replace_layout(saved) {
                    self.enter_pick(replace);
                }
                return;
            }
            self.open_row_actions();
            self.force_dirty = true;
            return;
        }
        if self.palette_edit_key(key) {
            self.pick_preview();
            return;
        }
        if self.chord_held() {
            // A shortcut is never text; V pastes one line into the filter.
            if matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("v"))
                && let Some(text) = self.clipboard_text()
            {
                self.pick_text(&text);
            }
            return;
        }
        match key {
            WinitKey::Named(NamedKey::Escape) => self.pick_back(),
            WinitKey::Named(NamedKey::Enter) => self.pick_choose(self.selected),
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = (self.selected + 1).min(self.filtered.len().saturating_sub(1));
            }
            WinitKey::Named(NamedKey::ArrowUp) => self.selected = self.selected.saturating_sub(1),
            // The key after the leader is a shortcut of its own, never text.
            WinitKey::Character(t) if !leader => self.pick_text(t),
            _ => {}
        }
        self.pick_preview();
        self.force_dirty = true;
    }
}
