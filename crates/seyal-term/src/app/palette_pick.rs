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
        && row["more"] != true
        && !row["tab"].is_object()
        && !row["run"].is_object()
        && name.contains('.')
        && !OWN_COMMANDS.contains(&name)
}

impl App {
    /// Tab in the command list: a command that is one choice opens its choices, as Enter does.
    /// Any other row keeps Tab's old meaning, the switch for advanced commands.
    pub(super) fn palette_tab(&mut self) {
        let row = self.filtered.get(self.selected).cloned();
        let Some(row) = row.filter(can_probe) else {
            return self.toggle_palette_advanced();
        };
        self.probing = true;
        let name = row["name"].as_str().unwrap_or("").to_owned();
        self.start_palette_action(name, &row, true);
    }

    /// The command was not a pick after all: the list comes back as it was and Tab does its
    /// old job.
    pub(super) fn leave_probe(&mut self) {
        let saved = std::mem::take(&mut self.list_before);
        self.filtered = saved.rows;
        self.selected = saved.selected;
        self.toggle_palette_advanced();
    }

    pub(super) fn enter_pick(&mut self, chosen: pick::Pick) {
        self.query.clear();
        self.preedit.clear();
        self.pick = Some(chosen);
        self.show_pick_rows();
    }

    /// The rows for what is typed. With nothing typed the current choice is highlighted.
    fn show_pick_rows(&mut self) {
        let Some(chosen) = &self.pick else {
            return;
        };
        self.filtered = chosen.rows(&self.query);
        self.selected = if self.query.trim().is_empty() {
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
        let Some(option) = self
            .filtered
            .get(index)
            .and_then(|row| row["pick"].as_u64())
        else {
            return;
        };
        let Some(form) = self.pick.as_ref().and_then(|p| p.choose(option as usize)) else {
            return;
        };
        self.pick = None;
        self.run_form(form);
    }

    /// One level back: to the command list it was opened from, else the palette closes.
    pub(super) fn pick_back(&mut self) {
        let Some(chosen) = self.pick.take() else {
            return;
        };
        if !chosen.can_back {
            self.set_overlay(Overlay::None);
            return;
        }
        let saved = chosen.saved;
        self.query = saved.query;
        self.filtered = saved.rows;
        self.selected = saved.selected;
        if self.filtered.is_empty() {
            self.refilter();
        }
        self.force_dirty = true;
    }

    /// Typed or pasted text goes to the filter.
    pub(super) fn pick_text(&mut self, text: &str) {
        self.push_palette_query(text);
        self.show_pick_rows();
    }

    pub(super) fn pick_key(&mut self, key: &WinitKey, leader: bool) {
        if self.chord_held() {
            // A shortcut is never text; V pastes the first line into the filter.
            if matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("v"))
                && let Some(text) = self.clipboard_line()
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
            WinitKey::Named(NamedKey::Backspace) if self.query.is_empty() => self.pick_back(),
            WinitKey::Named(NamedKey::Backspace) => {
                self.query.pop();
                self.show_pick_rows();
            }
            // The key after the leader is a shortcut of its own, never text.
            WinitKey::Character(t) if !leader => self.pick_text(t),
            _ => {}
        }
        self.force_dirty = true;
    }
}
