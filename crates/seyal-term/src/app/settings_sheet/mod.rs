//! The Settings window: an in-window modal sheet that is one more client of Core's typed settings
//! actions (`settings.list`, `settings.set`, `settings.reset`). It draws what the registry
//! describes (see `model`), applies changes immediately, and keeps no list of settings itself.

mod draw;
mod draw_extra;
mod measure;
mod model;
#[cfg(test)]
mod tests;

use crate::clipboard::Clipboard;
use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, NamedKey};

use self::draw::{Built, Env, Hit, build, parse_hex};
pub(in crate::app) use self::draw::{Hit as SheetHit, HitKind};
use self::draw_extra::PRESETS;
use self::model::{Ctl, Model, Setting};
use super::{App, Overlay, UiScene};

/// An interactive control of the sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Target {
    Search,
    Section(usize),
    Close,
    Names,
    ResetAll,
    Undo,
    Toggle(String),
    Option(String, usize),
    Step(String, i8),
    Select(String),
    Pick(usize),
    Swatch(String, usize),
    Reset(String),
    Text(String),
    Chip(usize),
    Hex,
    HexApply,
    UseDefault,
    ConsentCancel,
    ConsentAccept,
    PreviewCancel,
    PreviewApply,
}

impl Target {
    /// Controls of the scrolling rows (not the navigator, the footer or a popup).
    fn in_rows(&self) -> bool {
        matches!(
            self,
            Self::Toggle(_)
                | Self::Option(..)
                | Self::Step(..)
                | Self::Select(_)
                | Self::Swatch(..)
                | Self::Reset(_)
                | Self::Text(_)
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Change {
    pub key: String,
    pub label: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Popup {
    Select {
        key: String,
        highlight: usize,
    },
    Color {
        key: String,
        slot: usize,
        hex: String,
    },
    Consent {
        key: String,
        value: Value,
        focus: usize,
        /// Accepting resets the setting to its default instead of writing `value`.
        reset: bool,
    },
    ResetPreview {
        changes: Vec<Change>,
        focus: usize,
    },
}

/// What became of a value handed to Core from the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Commit {
    Applied,
    /// A confirmation card is open; nothing is changed yet.
    NeedsConsent,
    /// Core refused it; the message is in plain words and shown in the sheet.
    Rejected(String),
}

/// What "Undo" puts back after a reset of many settings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Undo {
    pub restore: Vec<(String, Value)>,
}

pub(super) struct SettingsSheet {
    pub(super) model: Model,
    pub(super) section: usize,
    pub(super) query: String,
    pub(super) results: Vec<String>,
    pub(super) show_names: bool,
    pub(super) scroll: usize,
    /// Pixels scrolled into the item at `scroll` (the trackpad moves by pixels).
    pub(super) scroll_px: f32,
    pub(super) focus: Target,
    pub(super) popup: Option<Popup>,
    pub(super) undo: Option<Undo>,
    pub(super) notice: Option<String>,
    pub(super) editing: Option<(String, String)>,
    /// The control under the pointer when the last frame was asked for.
    pub(super) hover: Option<Target>,
    /// Installed monospaced families, read when the font list is first opened.
    pub(super) fonts: Option<Vec<String>>,
}

impl SettingsSheet {
    pub(super) fn new(rows: &Value) -> Self {
        Self {
            model: Model::parse(rows),
            section: 0,
            query: String::new(),
            results: Vec::new(),
            show_names: false,
            scroll: 0,
            scroll_px: 0.0,
            focus: Target::Search,
            popup: None,
            undo: None,
            notice: None,
            editing: None,
            hover: None,
            fonts: None,
        }
    }

    pub(super) fn section_index(&self, label: &str) -> Option<usize> {
        self.model.sections().iter().position(|s| s.1 == label)
    }

    pub(super) fn font_label(&self) -> String {
        match self.model.get("term.font_family").map(|s| &s.value) {
            Some(Value::String(f)) if f != "monospace" && f != "auto" && !f.is_empty() => f.clone(),
            _ => "System monospace".to_owned(),
        }
    }

    /// The values a select or font list offers, with their labels.
    pub(super) fn select_options(&self, s: &Setting) -> Vec<(Value, String)> {
        if s.ctl == Ctl::Font {
            let mut list = vec![(json!("monospace"), "System monospace".to_owned())];
            list.extend(self.fonts.iter().flatten().map(|f| (json!(f), f.clone())));
            return list;
        }
        let mut list = s.options.clone();
        if !list.iter().any(|(v, _)| *v == s.value) {
            list.push((s.value.clone(), s.display_value()));
        }
        list
    }
}

/// A step that moves a wide range in about fifty presses.
fn step_for(range: (i64, i64)) -> i64 {
    let span = (range.1 - range.0).max(1) / 50;
    let mut step = 1;
    while step * 10 <= span {
        step *= 10;
    }
    step
}

/// Installed monospaced families, from the system's font database.
fn installed_monospace_families() -> Vec<String> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut names: Vec<String> = db
        .faces()
        .filter(|f| f.monospaced)
        .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

impl App {
    /// Every row with its presentation. The whole list fits one reply; it is still read in pages
    /// of 40 (a short page is the last) and the loop is bounded, so a server that ignores the
    /// offset cannot hold the window.
    fn settings_rows(&self) -> Result<Value, ErrorBody> {
        let mut all: Vec<Value> = Vec::new();
        for _ in 0..20 {
            let page = self.rt.call(
                "settings.list",
                json!({"presentation": true, "offset": all.len(), "limit": 40}),
            )?;
            let rows = page.as_array().cloned().unwrap_or_default();
            let last = rows.len() < 40;
            all.extend(rows);
            if last {
                break;
            }
        }
        Ok(Value::Array(all))
    }

    pub(super) fn open_settings(&mut self, query: Option<&str>) {
        let rows = self.settings_rows();
        let mut sheet = SettingsSheet::new(rows.as_ref().unwrap_or(&Value::Null));
        if let Err(e) = rows {
            sheet.notice = Some(format!(
                "The settings could not be loaded: {e}. Close and reopen this window to try again."
            ));
        }
        if let Some(q) = query {
            sheet.query = q.to_owned();
        }
        self.settings_sheet = Some(sheet);
        self.key_bindings = self.call("keys.list", json!({}))["bindings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.settings_search();
        self.set_overlay(Overlay::Settings);
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn close_settings(&mut self) {
        self.settings_sheet = None;
        self.set_overlay(Overlay::None);
        self.force_dirty = true;
        self.sync();
    }

    /// Reads every row again after a change, keeping the window's own state.
    fn settings_reload(&mut self) {
        let rows = self.settings_rows();
        if let Some(sheet) = &mut self.settings_sheet {
            match rows {
                Ok(rows) => sheet.model = Model::parse(&rows),
                Err(e) => {
                    sheet.notice = Some(format!(
                        "The settings could not be read again: {}.",
                        e.message
                    ));
                }
            }
        }
        self.settings_search();
    }

    /// Search is Core's: it ranks keys, labels and help.
    fn settings_search(&mut self) {
        let Some(query) = self.settings_sheet.as_ref().map(|s| s.query.clone()) else {
            return;
        };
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
                    if let Some(sheet) = &mut self.settings_sheet {
                        sheet.notice = Some(format!("Search is not available: {}", e.message));
                    }
                    Vec::new()
                }
            }
        };
        if let Some(sheet) = &mut self.settings_sheet {
            // File-only settings are not in the window, so a search never lists them.
            let results = results
                .into_iter()
                .filter(|k| sheet.model.get(k).is_some())
                .collect();
            sheet.results = results;
        }
    }

    fn settings_env(&self) -> Env<'_> {
        let [_, _, w, h] = self.geometry().viewport;
        Env {
            chrome: self.chrome_colors(),
            size: [w, h],
            pointer: Some(self.logical_pointer()),
            config_saves: self.saves_portable_preferences("settings.set"),
            bindings: &self.key_bindings,
        }
    }

    pub(super) fn settings_hits(&self) -> Vec<Hit> {
        self.settings_built().map_or_else(Vec::new, |b| b.hits)
    }

    /// What assistive technology sees: every control (also one a popup covers) and the notices.
    pub(super) fn settings_tree(&self) -> (Vec<Hit>, Vec<String>) {
        self.settings_built()
            .map_or_else(Default::default, |b| (b.tree, b.notes))
    }

    fn settings_built(&self) -> Option<Built> {
        let sheet = self.settings_sheet.as_ref()?;
        Some(build(sheet, &self.settings_env(), None))
    }

    pub(super) fn draw_settings(&self, scene: &mut UiScene) {
        if let Some(sheet) = &self.settings_sheet {
            build(sheet, &self.settings_env(), Some(scene));
        }
    }

    /// Applies a value the way every client does: `settings.set`, saved to the config file when
    /// the setting is portable and a config file is in use.
    fn settings_label(&self, key: &str) -> String {
        self.settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .map_or_else(|| key.to_owned(), |s| s.label.clone())
    }

    /// One `settings.set`, saved to the config file when the setting is portable.
    fn settings_write(&mut self, key: &str, value: Value) -> Result<(), ErrorBody> {
        let portable = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .is_some_and(|s| s.portable);
        let mut params = json!({"key": key, "value": value});
        if portable && self.saves_portable_preferences("settings.set") {
            params["config"] = json!(true);
        }
        self.rt.call("settings.set", params).map(|_| ())
    }

    /// An error message without the raw key name: the window speaks of labels.
    fn settings_plain(&self, key: &str, message: &str) -> String {
        let label = self.settings_label(key).to_lowercase();
        let file = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .map(|s| s.file_name());
        let mut text = message.replace(key, &label);
        if let Some(f) = file {
            text = text.replace(&f, &label);
        }
        text
    }

    /// Whether changing `key` to `value` asks first: a consent setting, unless it is a switch
    /// being turned off or the value is already set.
    fn needs_consent(&self, key: &str, value: &Value) -> bool {
        self.settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .is_some_and(|s| s.consent && s.value != *value && *value != false)
    }

    /// A change to a consent setting (anything but turning a switch off) is asked about first.
    fn settings_set(&mut self, key: &str, value: Value) -> Commit {
        if self.needs_consent(key, &value)
            && let Some(sheet) = self.settings_sheet.as_mut()
        {
            sheet.popup = Some(Popup::Consent {
                key: key.to_owned(),
                value,
                focus: 0,
                reset: false,
            });
            sheet.focus = Target::ConsentCancel;
            return Commit::NeedsConsent;
        }
        self.settings_set_confirmed(key, value)
    }

    fn settings_set_confirmed(&mut self, key: &str, value: Value) -> Commit {
        match self.settings_write(key, value) {
            Ok(()) => {
                self.settings_changed(None);
                Commit::Applied
            }
            Err(e) => {
                let label = self.settings_label(key);
                let why = self.settings_plain(key, &e.message);
                let message = format!("Could not change {label}: {why}");
                self.settings_changed(Some(message.clone()));
                Commit::Rejected(message)
            }
        }
    }

    /// What a Reset button does. It asks whenever changing the setting to its default would ask
    /// (a consent setting whose default is not a switch being off).
    fn settings_reset_request(&mut self, key: &str) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        if let Some(s) = sheet.model.get(key)
            && s.consent
            && s.value != s.default
            && s.default != false
        {
            sheet.popup = Some(Popup::Consent {
                key: key.to_owned(),
                value: s.default.clone(),
                focus: 0,
                reset: true,
            });
            sheet.focus = Target::ConsentCancel;
            return;
        }
        self.settings_reset(key);
    }

    /// Resets one setting, or every setting of its group, and offers Undo.
    fn settings_reset(&mut self, key: &str) {
        struct One {
            key: String,
            portable: bool,
            old: Value,
            changed: bool,
            consent: bool,
        }
        let Some(sheet) = &self.settings_sheet else {
            return;
        };
        let group = sheet.model.get(key).and_then(|s| s.group.clone());
        let ones: Vec<One> = sheet
            .model
            .settings
            .iter()
            .filter(|s| match &group {
                Some(g) => s.group.as_ref().map(|x| &x.0) == Some(&g.0),
                None => s.key == key,
            })
            .map(|s| One {
                key: s.key.clone(),
                portable: s.portable,
                old: s.value.clone(),
                changed: s.changed,
                consent: s.consent,
            })
            .collect();
        let title = match &group {
            Some(g) => format!("{} ({} settings)", g.1, ones.len()),
            None => self.settings_label(key),
        };
        let mut error = None;
        for one in &ones {
            let mut params = json!({"key": one.key});
            if one.portable && self.saves_portable_preferences("settings.reset") {
                params["config"] = json!(true);
            }
            if let Err(e) = self.rt.call("settings.reset", params) {
                let why = self.settings_plain(&one.key, &e.message);
                error = Some(format!("Could not reset {title}: {why}"));
            }
        }
        self.settings_changed(error);
        let restore: Vec<(String, Value)> = ones
            .iter()
            .filter(|o| o.changed)
            .map(|o| (o.key.clone(), o.old.clone()))
            .collect();
        // Putting a consent setting back ON is never done without the card, so it has no Undo.
        let undoable = !ones.iter().any(|o| o.changed && o.consent);
        if let Some(sheet) = &mut self.settings_sheet
            && sheet.notice.is_none()
        {
            // Say what the setting is now, not what to do next.
            sheet.notice = Some(match (&group, ones.as_slice()) {
                (None, [one]) => {
                    let now = sheet.model.get(&one.key).map_or_else(String::new, |s| {
                        // The model is read again after the reset, so this is the new value,
                        // kept as written (a path or font name keeps its case).
                        let shown = match &s.value {
                            Value::Bool(on) => if *on { "on" } else { "off" }.to_owned(),
                            other => s.display(other),
                        };
                        format!(" It is now {shown}.")
                    });
                    format!("Reset {title} to default.{now}")
                }
                _ => format!("Reset {title} to default."),
            });
            if undoable && !restore.is_empty() {
                sheet.undo = Some(Undo { restore });
            }
        }
    }

    fn settings_changed(&mut self, error: Option<String>) {
        self.settings();
        self.settings_reload();
        if let Some(sheet) = &mut self.settings_sheet {
            sheet.notice = error;
            sheet.undo = None;
        }
        self.force_dirty = true;
        self.sync();
    }

    fn open_reset_preview(&mut self) {
        let Some(sheet) = &mut self.settings_sheet else {
            return;
        };
        let changes: Vec<Change> = sheet
            .model
            .settings
            .iter()
            .filter(|s| s.changed && !s.consent && s.ctl != Ctl::ReadOnly)
            .map(|s| Change {
                key: s.key.clone(),
                label: s.label.clone(),
                from: s.display(&s.value),
                to: s.display(&s.default),
            })
            .collect();
        sheet.popup = Some(Popup::ResetPreview { changes, focus: 0 });
        sheet.focus = Target::PreviewCancel;
    }

    fn apply_reset_all(&mut self, changes: &[Change]) {
        let restore: Vec<(String, Value)> = changes
            .iter()
            .filter_map(|c| {
                let v = self
                    .settings_sheet
                    .as_ref()?
                    .model
                    .get(&c.key)?
                    .value
                    .clone();
                Some((c.key.clone(), v))
            })
            .collect();
        let mut error = None;
        for c in changes {
            let portable = self
                .settings_sheet
                .as_ref()
                .and_then(|s| s.model.get(&c.key))
                .is_some_and(|s| s.portable);
            let mut params = json!({"key": c.key});
            if portable && self.saves_portable_preferences("settings.reset") {
                params["config"] = json!(true);
            }
            if let Err(e) = self.rt.call("settings.reset", params) {
                let why = self.settings_plain(&c.key, &e.message);
                error = Some(format!("Could not reset {}: {why}", c.label));
            }
        }
        self.settings_changed(error);
        if let Some(sheet) = &mut self.settings_sheet
            && sheet.notice.is_none()
        {
            sheet.notice = Some(format!(
                "Reset {} setting{} to default.",
                changes.len(),
                if changes.len() == 1 { "" } else { "s" }
            ));
            sheet.undo = Some(Undo { restore });
        }
    }

    fn apply_undo(&mut self) {
        let Some(undo) = self.settings_sheet.as_mut().and_then(|s| s.undo.take()) else {
            return;
        };
        let mut failed = Vec::new();
        for (key, value) in undo.restore {
            if let Err(e) = self.settings_write(&key, value) {
                let why = self.settings_plain(&key, &e.message);
                failed.push(format!("{}: {why}", self.settings_label(&key)));
            }
        }
        let error =
            (!failed.is_empty()).then(|| format!("Could not put back {}", failed.join("; ")));
        let ok = error.is_none();
        self.settings_changed(error);
        if ok && let Some(sheet) = &mut self.settings_sheet {
            sheet.notice = Some("Restored the settings you reset.".to_owned());
        }
    }

    /// Saves an open text field and reports what became of it. Used when focus leaves the field, so
    /// what was typed is not lost or left taking keystrokes. A program or path that cannot be run,
    /// or a value Core refuses, keeps the field open with a plain message (Esc discards); a value
    /// that needs consent opens the card. Only `Applied` lets the caller move on.
    fn settings_commit_edit(&mut self) -> Commit {
        let Some((key, text)) = self.settings_sheet.as_ref().and_then(|s| s.editing.clone()) else {
            return Commit::Applied;
        };
        self.force_dirty = true;
        if let Some(problem) = program_problem(&key, &text) {
            let label = self.settings_label(&key);
            let message =
                format!("{label}: {problem} Fix it, or press Esc to discard what you typed.");
            if let Some(sheet) = &mut self.settings_sheet {
                sheet.notice = Some(message.clone());
            }
            return Commit::Rejected(message);
        }
        if let Some(sheet) = &mut self.settings_sheet {
            sheet.editing = None;
        }
        let same = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(&key))
            .is_some_and(|s| s.value.as_str() == Some(text.as_str()));
        if same {
            return Commit::Applied;
        }
        let outcome = self.settings_set(&key, json!(text));
        if matches!(outcome, Commit::Rejected(_))
            && let Some(sheet) = &mut self.settings_sheet
        {
            // Keep what was typed in view, next to the message.
            sheet.editing = Some((key, text));
        }
        outcome
    }

    /// Whether no edit is left open or unsettled (the caller may move focus or close).
    fn settings_edit_settled(&mut self) -> bool {
        self.settings_commit_edit() == Commit::Applied
    }

    /// Moves the keyboard focus through the controls in tab order (the navigator, every control
    /// of the page whether or not it is in view, then the footer). A control of the rows that is
    /// not wholly in view is scrolled into view by the pixels it needs, so focus is always
    /// visible and never goes back to the first control because the page moved.
    fn settings_move_focus(&mut self, delta: i32) {
        if !self.settings_edit_settled() {
            return;
        }
        let Some(sheet) = self.settings_sheet.as_ref() else {
            return;
        };
        let full = draw::build_with(sheet, &self.settings_env(), None, true);
        let order = &full.hits;
        if order.is_empty() {
            return;
        }
        let next = match order.iter().position(|h| h.target == sheet.focus) {
            Some(i) => (i as i32 + delta).rem_euclid(order.len() as i32) as usize,
            None if delta < 0 => order.len() - 1,
            None => 0,
        };
        let target = order[next].target.clone();
        let rect = order[next].rect;
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            if target.in_rows() {
                let top = rect[1] - full.rows_top;
                let total: f32 = built.heights.iter().sum();
                let max = (total - built.rows_h).max(0.0);
                // Room above for the row's own title and below for the focus ring.
                let to = if top - 48.0 < built.offset {
                    Some((top - 48.0).max(0.0))
                } else if top + rect[3] + 8.0 > built.offset + built.rows_h {
                    Some(top + rect[3] + 8.0 - built.rows_h)
                } else {
                    None
                };
                if let Some(to) = to {
                    let (item, px) = draw::position_of(&built.heights, to.clamp(0.0, max));
                    sheet.scroll = item;
                    sheet.scroll_px = px;
                }
            }
            sheet.focus = target;
        }
        self.force_dirty = true;
    }

    /// Scrolls the sheet by whole items (the arrow keys); positive moves toward the end.
    pub(super) fn settings_step(&mut self, rows: i32) {
        if !self.settings_edit_settled() {
            return;
        }
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = &mut self.settings_sheet {
            let current = draw::position_of(&built.heights, built.offset).0;
            sheet.scroll =
                (current as i64 + i64::from(rows)).clamp(0, built.last_item as i64) as usize;
            sheet.scroll_px = 0.0;
            sheet.hover = None;
        }
        self.settings_keep_focus_in_view(rows);
        self.force_dirty = true;
        self.sync();
    }

    /// After the page scrolled, a focused control of the rows that is no longer wholly in view
    /// hands focus to the nearest one that is (the first when moving toward the end, the last
    /// when moving back), so the focus ring is never off screen.
    fn settings_keep_focus_in_view(&mut self, rows: i32) {
        let Some(built) = self.settings_built() else {
            return;
        };
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        if !sheet.focus.in_rows() || built.hits.iter().any(|h| h.target == sheet.focus) {
            return;
        }
        let mut visible = built.hits.iter().filter(|h| h.target.in_rows());
        let pick = if rows >= 0 {
            visible.next()
        } else {
            visible.next_back()
        };
        // With no control of the rows in view (only the bindings list), focus goes to Search.
        sheet.focus = pick.map_or(Target::Search, |hit| hit.target.clone());
    }

    /// Scrolls the sheet by `dy` logical points (positive moves toward the end), clamped to the
    /// content. The trackpad gives pixels, so the content moves as far as the fingers do.
    pub(super) fn settings_wheel(&mut self, dy: f32) {
        if !dy.is_finite() || !self.settings_edit_settled() {
            return;
        }
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = &mut self.settings_sheet {
            let (item, px) =
                draw::scroll_position(&built.heights, sheet.scroll, sheet.scroll_px, built.rows_h);
            let before: f32 = built.heights[..item.min(built.heights.len())]
                .iter()
                .sum::<f32>()
                + px;
            let total: f32 = built.heights.iter().sum();
            let to = (before + dy).clamp(0.0, (total - built.rows_h).max(0.0));
            let (item, px) = draw::position_of(&built.heights, to);
            sheet.scroll = item;
            sheet.scroll_px = px;
            sheet.hover = None;
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Asks for a frame only when the hovered control changed.
    pub(super) fn settings_hover_moved(&mut self) {
        let point = self.logical_pointer();
        let Some(built) = self.settings_built() else {
            return;
        };
        let now = built
            .hits
            .iter()
            .rev()
            .find(|h| {
                point[0] >= h.rect[0]
                    && point[0] < h.rect[0] + h.rect[2]
                    && point[1] >= h.rect[1]
                    && point[1] < h.rect[1] + h.rect[3]
            })
            .map(|h| h.target.clone());
        if let Some(sheet) = &mut self.settings_sheet
            && sheet.hover != now
        {
            sheet.hover = now;
            self.force_dirty = true;
        }
    }

    pub(super) fn settings_click(&mut self) {
        let point = self.logical_pointer();
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(hit) = built.hits.iter().rev().find(|h| {
            point[0] >= h.rect[0]
                && point[0] < h.rect[0] + h.rect[2]
                && point[1] >= h.rect[1]
                && point[1] < h.rect[1] + h.rect[3]
        }) {
            self.settings_activate(hit.target.clone());
        } else if !self.settings_edit_settled() {
            return;
        } else if self
            .settings_sheet
            .as_ref()
            .is_some_and(|s| s.popup.is_some())
        {
            if let Some(sheet) = &mut self.settings_sheet {
                sheet.popup = None;
                sheet.focus = Target::Search;
            }
        } else {
            let p = built.panel;
            if !(point[0] >= p[0]
                && point[0] < p[0] + p[2]
                && point[1] >= p[1]
                && point[1] < p[1] + p[3])
            {
                self.close_settings();
                return;
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn settings_activate(&mut self, target: Target) {
        if self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.editing.as_ref())
            .is_some_and(|(k, _)| !matches!(&target, Target::Text(t) if t == k))
            && !self.settings_edit_settled()
        {
            return;
        }
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        sheet.focus = target.clone();
        match target {
            Target::Search => {}
            Target::Section(i) => {
                sheet.section = i;
                sheet.query.clear();
                sheet.results.clear();
                sheet.scroll = 0;
                sheet.scroll_px = 0.0;
            }
            Target::Close => self.close_settings(),
            Target::Names => sheet.show_names = !sheet.show_names,
            Target::ResetAll => self.open_reset_preview(),
            Target::Undo => self.apply_undo(),
            Target::Toggle(key) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let on = s.value != true;
                if on && s.consent && !s.consequence.is_empty() {
                    sheet.popup = Some(Popup::Consent {
                        key,
                        value: json!(true),
                        focus: 0,
                        reset: false,
                    });
                    sheet.focus = Target::ConsentCancel;
                } else {
                    self.settings_set(&key, json!(on));
                }
            }
            Target::Option(key, i) => {
                let value = sheet
                    .model
                    .get(&key)
                    .and_then(|s| s.options.get(i))
                    .map(|o| o.0.clone());
                if let Some(v) = value {
                    self.settings_set(&key, v);
                }
            }
            Target::Step(key, dir) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let (Some(range), Some(now)) = (s.range, s.value.as_i64()) else {
                    return;
                };
                let next = (now + i64::from(dir) * step_for(range)).clamp(range.0, range.1);
                if next != now {
                    self.settings_set(&key, json!(next));
                }
            }
            Target::Select(key) => {
                let Some(s) = sheet.model.get(&key).cloned() else {
                    return;
                };
                if s.ctl == Ctl::Font && sheet.fonts.is_none() {
                    sheet.fonts = Some(installed_monospace_families());
                }
                let list = sheet.select_options(&s);
                let highlight = list.iter().position(|(v, _)| *v == s.value).unwrap_or(0);
                sheet.popup = Some(Popup::Select { key, highlight });
            }
            Target::Pick(i) => {
                let Some(Popup::Select { key, .. }) = sheet.popup.clone() else {
                    return;
                };
                let value = sheet
                    .model
                    .get(&key)
                    .map(|s| sheet.select_options(s))
                    .and_then(|l| l.get(i).map(|o| o.0.clone()));
                sheet.popup = None;
                sheet.focus = Target::Select(key.clone());
                if let Some(v) = value {
                    self.settings_set(&key, v);
                }
            }
            Target::Swatch(key, slot) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let hex = if key == "ui.workspace_colors" {
                    s.value
                        .as_str()
                        .unwrap_or("")
                        .split(',')
                        .nth(slot)
                        .unwrap_or("")
                        .trim()
                        .to_owned()
                } else {
                    s.value.as_str().unwrap_or("").to_owned()
                };
                sheet.popup = Some(Popup::Color { key, slot, hex });
                sheet.focus = Target::Hex;
            }
            Target::Reset(key) => self.settings_reset_request(&key),
            Target::Text(key) => {
                let text = sheet
                    .model
                    .get(&key)
                    .and_then(|s| s.value.as_str())
                    .unwrap_or("")
                    .to_owned();
                sheet.editing = Some((key, text));
            }
            Target::Chip(i) => {
                if let Some(p) = PRESETS.get(i) {
                    self.settings_apply_color((*p).to_owned());
                }
            }
            Target::Hex => {}
            Target::HexApply => {
                if let Some(Popup::Color { hex, .. }) = &sheet.popup
                    && parse_hex(hex).is_some()
                {
                    let hex = hex.to_lowercase();
                    self.settings_apply_color(hex);
                }
            }
            Target::UseDefault => {
                let Some(Popup::Color { key, slot, .. }) = sheet.popup.clone() else {
                    return;
                };
                let default = sheet
                    .model
                    .get(&key)
                    .map(|s| s.default.as_str().unwrap_or("").to_owned())
                    .unwrap_or_default();
                let color = if key == "ui.workspace_colors" {
                    default.split(',').nth(slot).unwrap_or("").trim().to_owned()
                } else {
                    default
                };
                self.settings_apply_color(color);
            }
            Target::ConsentCancel => {
                sheet.popup = None;
                sheet.focus = Target::Search;
            }
            Target::ConsentAccept => {
                if let Some(Popup::Consent {
                    key, value, reset, ..
                }) = sheet.popup.take()
                {
                    sheet.focus = Target::Toggle(key.clone());
                    if reset {
                        self.settings_reset(&key);
                    } else {
                        self.settings_set_confirmed(&key, value);
                    }
                }
            }
            Target::PreviewCancel => {
                sheet.popup = None;
                sheet.focus = Target::ResetAll;
            }
            Target::PreviewApply => {
                if let Some(Popup::ResetPreview { changes, .. }) = sheet.popup.take() {
                    sheet.focus = Target::ResetAll;
                    self.apply_reset_all(&changes);
                }
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    fn settings_apply_color(&mut self, hex: String) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(Popup::Color { key, slot, .. }) = sheet.popup.take() else {
            return;
        };
        sheet.focus = Target::Swatch(key.clone(), slot);
        let value = if key == "ui.workspace_colors" {
            let current = sheet
                .model
                .get(&key)
                .and_then(|s| s.value.as_str())
                .unwrap_or("")
                .to_owned();
            let mut slots: Vec<String> = current.split(',').map(|c| c.trim().to_owned()).collect();
            if let Some(entry) = slots.get_mut(slot) {
                *entry = hex;
            }
            slots.join(",")
        } else {
            hex
        };
        self.settings_set(&key, json!(value));
    }

    /// Typed text goes to the search field, the open text field or the colour field.
    pub(super) fn settings_text(&mut self, text: &str) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let clean: String = text.chars().filter(|c| !hidden_char(*c)).collect();
        if clean.is_empty() {
            return;
        }
        if let Some(Popup::Color { hex, .. }) = &mut sheet.popup {
            // Add the '#', then cut to seven characters on a character boundary.
            let mut next = format!("{hex}{clean}");
            if !next.starts_with('#') {
                next.insert(0, '#');
            }
            *hex = take_room(&next, 7);
        } else if let Some((_, buffer)) = &mut sheet.editing {
            buffer.push_str(&take_room(&clean, 1024usize.saturating_sub(buffer.len())));
        } else if sheet.popup.is_none() && sheet.focus == Target::Search {
            sheet.query.push_str(&take_room(
                &clean,
                120usize.saturating_sub(sheet.query.len()),
            ));
            sheet.scroll = 0;
            sheet.scroll_px = 0.0;
            self.settings_search();
        }
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn settings_key(&mut self, key: &WinitKey, text: Option<&str>, shift: bool) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let popup = sheet.popup.clone();
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                if popup.is_some() {
                    sheet.popup = None;
                    sheet.focus = Target::Search;
                } else if sheet.editing.take().is_some() {
                } else if !sheet.query.is_empty() {
                    sheet.query.clear();
                    sheet.results.clear();
                } else {
                    self.close_settings();
                    return;
                }
            }
            WinitKey::Named(NamedKey::Tab) => self.settings_move_focus(if shift { -1 } else { 1 }),
            WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp)
                if matches!(popup, Some(Popup::Select { .. })) =>
            {
                let down = matches!(key, WinitKey::Named(NamedKey::ArrowDown));
                let n = match &sheet.popup {
                    Some(Popup::Select { key: k, .. }) => sheet
                        .model
                        .get(k)
                        .map_or(0, |s| sheet.select_options(s).len()),
                    _ => 0,
                };
                if let Some(Popup::Select { highlight, .. }) = &mut sheet.popup {
                    *highlight = if down {
                        (*highlight + 1).min(n.saturating_sub(1))
                    } else {
                        highlight.saturating_sub(1)
                    };
                }
            }
            WinitKey::Named(NamedKey::Enter) => {
                if sheet.editing.is_some() {
                    let _ = self.settings_commit_edit();
                    self.force_dirty = true;
                    self.sync();
                    return;
                }
                if let Some(Popup::Select { highlight, .. }) = popup {
                    self.settings_activate(Target::Pick(highlight));
                    return;
                }
                if matches!(popup, Some(Popup::Color { .. })) && sheet.focus == Target::Hex {
                    self.settings_activate(Target::HexApply);
                    return;
                }
                let focus = sheet.focus.clone();
                self.settings_activate(focus);
                return;
            }
            WinitKey::Named(NamedKey::Space)
                if sheet.focus != Target::Search
                    && sheet.editing.is_none()
                    && !matches!(popup, Some(Popup::Color { .. })) =>
            {
                let focus = sheet.focus.clone();
                self.settings_activate(focus);
                return;
            }
            WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
                if sheet.editing.is_none()
                    && sheet.focus != Target::Search
                    && sheet.focus != Target::Hex =>
            {
                let back = matches!(key, WinitKey::Named(NamedKey::ArrowLeft));
                self.settings_move_focus(if back { -1 } else { 1 });
            }
            WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => {
                let down = matches!(key, WinitKey::Named(NamedKey::ArrowDown));
                if let Target::Section(i) = sheet.focus {
                    let n = sheet.model.sections().len();
                    let next = if down {
                        (i + 1).min(n.saturating_sub(1))
                    } else {
                        i.saturating_sub(1)
                    };
                    self.settings_activate(Target::Section(next));
                    return;
                }
                self.settings_step(if down { 1 } else { -1 });
            }
            WinitKey::Named(NamedKey::Backspace) => {
                if let Some(Popup::Color { hex, .. }) = &mut sheet.popup {
                    hex.pop();
                } else if let Some((_, buffer)) = &mut sheet.editing {
                    buffer.pop();
                } else if sheet.popup.is_none() && sheet.focus == Target::Search {
                    sheet.query.pop();
                    sheet.scroll = 0;
                    sheet.scroll_px = 0.0;
                    self.settings_search();
                }
            }
            WinitKey::Named(NamedKey::Space) => self.settings_text(" "),
            WinitKey::Character(c) => {
                let typed = text.unwrap_or(c.as_str()).to_owned();
                self.settings_text(&typed);
                return;
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// A Command (or Control) chord while the sheet is open. It never types its letter:
    /// W closes the sheet, V pastes into the open field, anything else is ignored here (Quit is
    /// the system's, and does not pass through the sheet).
    pub(super) fn settings_chord(&mut self, bare: &str, clipboard: &mut dyn Clipboard) {
        match bare.to_ascii_lowercase().as_str() {
            "w" => {
                // An open edit is saved, or the sheet stays open and says why.
                if self.settings_edit_settled() {
                    self.close_settings();
                }
            }
            "v" => {
                if let Ok(text) = clipboard.get_text() {
                    let line = text.lines().next().unwrap_or("").to_owned();
                    self.settings_text(&line);
                }
            }
            _ => {}
        }
    }

    /// Whether the sheet is open and holds the keyboard.
    pub(super) fn settings_open(&self) -> bool {
        self.overlay == Overlay::Settings && self.settings_sheet.is_some()
    }
}

/// Characters that never belong in a setting value: everything `text_safe` removes, and also
/// the joiners, variation selectors and tag characters that names may carry but a typed value
/// has no use for (they would make a value look different from what is stored).
fn hidden_char(c: char) -> bool {
    super::text_safe::risky(c)
        || matches!(c, '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{200c}' | '\u{200d}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{e0020}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

/// The longest prefix of `text` that fits in `room` bytes, cut on a character boundary.
fn take_room(text: &str, room: usize) -> String {
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// A plain-words problem with a program or path setting that Core cannot check: the file must
/// exist and be runnable, or (for a bare name) be found on PATH. Empty means "use the default".
fn program_problem(key: &str, text: &str) -> Option<String> {
    let name = key.rsplit('.').next().unwrap_or("");
    if !matches!(name, "program" | "executable") || text.trim().is_empty() {
        return None;
    }
    let runnable = |p: &std::path::Path| {
        p.metadata().is_ok_and(|m| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                m.is_file() && m.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                m.is_file()
            }
        })
    };
    let text = text.trim();
    let found = if text.contains('/') || text.contains('\\') {
        runnable(std::path::Path::new(text))
    } else {
        std::env::var_os("PATH")
            .is_some_and(|paths| std::env::split_paths(&paths).any(|d| runnable(&d.join(text))))
    };
    (!found).then(|| format!("\u{201C}{text}\u{201D} is not a program that can be run here."))
}
