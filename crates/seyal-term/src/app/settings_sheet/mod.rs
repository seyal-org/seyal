//! The Settings window: an in-window modal sheet that is one more client of Core's typed settings
//! actions (`settings.list`, `settings.set`, `settings.reset`). It draws what the registry
//! describes (see `model`), applies changes immediately, and keeps no list of settings itself.

mod draw;
mod draw_extra;
mod model;
#[cfg(test)]
mod tests;

use serde_json::{Value, json};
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
    },
    ResetPreview {
        changes: Vec<Change>,
        focus: usize,
    },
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
    pub(super) focus: Target,
    pub(super) popup: Option<Popup>,
    pub(super) undo: Option<Undo>,
    pub(super) notice: Option<String>,
    pub(super) editing: Option<(String, String)>,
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
            focus: Target::Search,
            popup: None,
            undo: None,
            notice: None,
            editing: None,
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
            list.push((s.value.clone(), s.display(&s.value)));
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
    fn settings_rows(&self) -> Value {
        // A full list with presentation exceeds one protocol frame, so it is read in pages.
        let mut all: Vec<Value> = Vec::new();
        loop {
            let page = self.call(
                "settings.list",
                json!({"presentation": true, "offset": all.len(), "limit": 40}),
            );
            let rows = page.as_array().cloned().unwrap_or_default();
            let last = rows.len() < 40;
            all.extend(rows);
            if last {
                break;
            }
        }
        Value::Array(all)
    }

    pub(super) fn open_settings(&mut self, query: Option<&str>) {
        let mut sheet = SettingsSheet::new(&self.settings_rows());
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
            sheet.model = Model::parse(&rows);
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
            self.call("settings.list", json!({"query": query}))
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["key"].as_str().map(str::to_owned))
                .collect()
        };
        if let Some(sheet) = &mut self.settings_sheet {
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
    fn settings_set(&mut self, key: &str, value: Value) {
        let portable = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .is_some_and(|s| s.portable);
        let mut params = json!({"key": key, "value": value});
        if portable && self.saves_portable_preferences("settings.set") {
            params["config"] = json!(true);
        }
        match self.rt.call("settings.set", params) {
            Ok(_) => self.settings_changed(None),
            Err(e) => self.settings_changed(Some(format!("{key}: {}", e.message))),
        }
    }

    fn settings_reset(&mut self, key: &str) {
        let (portable, group) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .map(|s| (s.portable, s.group.as_ref().map(|g| g.0.clone())))
            .unwrap_or((false, None));
        let keys: Vec<(String, bool)> = match (&group, &self.settings_sheet) {
            (Some(g), Some(sheet)) => sheet
                .model
                .settings
                .iter()
                .filter(|s| s.group.as_ref().map(|x| &x.0) == Some(g))
                .map(|s| (s.key.clone(), s.portable))
                .collect(),
            _ => vec![(key.to_owned(), portable)],
        };
        let mut error = None;
        for (k, p) in keys {
            let mut params = json!({"key": k});
            if p && self.saves_portable_preferences("settings.reset") {
                params["config"] = json!(true);
            }
            if let Err(e) = self.rt.call("settings.reset", params) {
                error = Some(format!("{k}: {}", e.message));
            }
        }
        self.settings_changed(error);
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
            .filter(|s| s.changed && !s.consent)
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
                error = Some(format!("{}: {}", c.key, e.message));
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
        for (key, value) in undo.restore {
            self.settings_set(&key, value);
        }
        if let Some(sheet) = &mut self.settings_sheet {
            sheet.notice = Some("Restored the settings you reset.".to_owned());
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Moves the keyboard focus through the controls in tab order.
    fn settings_move_focus(&mut self, delta: i32) {
        for _ in 0..2 {
            let Some(built) = self.settings_built() else {
                return;
            };
            let Some(sheet) = self.settings_sheet.as_mut() else {
                return;
            };
            let hits = &built.hits;
            if hits.is_empty() {
                return;
            }
            let at = hits.iter().position(|h| h.target == sheet.focus);
            let next = match at {
                Some(i) => (i as i32 + delta).rem_euclid(hits.len() as i32) as usize,
                None => 0,
            };
            // Past the last row control, show more rows before leaving the rows.
            let leaving = at.is_some_and(|i| {
                hits[i].target.in_rows()
                    && (!hits[next].target.in_rows() || (delta > 0 && next <= i))
            });
            if leaving && delta > 0 && sheet.scroll + built.visible < built.total {
                sheet.scroll += built.visible.max(1);
                continue;
            }
            if at.is_some_and(|i| {
                i > 0 && hits[i].target.in_rows() && !hits[next].target.in_rows() && delta < 0
            }) && sheet.scroll > 0
            {
                sheet.scroll = sheet.scroll.saturating_sub(built.visible.max(1));
                continue;
            }
            sheet.focus = hits[next].target.clone();
            break;
        }
        self.force_dirty = true;
    }

    pub(super) fn settings_wheel(&mut self, lines: f32) {
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = &mut self.settings_sheet {
            let max = built.total.saturating_sub(built.visible.max(1));
            if lines > 0.0 {
                sheet.scroll = sheet.scroll.saturating_sub(1);
            } else if lines < 0.0 {
                sheet.scroll = (sheet.scroll + 1).min(max);
            }
        }
        self.force_dirty = true;
        self.sync();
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
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        sheet.focus = target.clone();
        sheet.editing = sheet
            .editing
            .take()
            .filter(|(k, _)| matches!(&target, Target::Text(t) if t == k));
        match target {
            Target::Search => {}
            Target::Section(i) => {
                sheet.section = i;
                sheet.query.clear();
                sheet.results.clear();
                sheet.scroll = 0;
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
            Target::Reset(key) => self.settings_reset(&key),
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
                if let Some(Popup::Consent { key, value, .. }) = sheet.popup.take() {
                    sheet.focus = Target::Toggle(key.clone());
                    self.settings_set(&key, value);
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
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        if let Some(Popup::Color { hex, .. }) = &mut sheet.popup {
            if hex.len() < 7 {
                hex.push_str(&clean);
                if !hex.starts_with('#') {
                    hex.insert(0, '#');
                }
            }
        } else if let Some((_, buffer)) = &mut sheet.editing {
            if buffer.len() < 1024 {
                buffer.push_str(&clean);
            }
        } else if sheet.popup.is_none() && sheet.focus == Target::Search && sheet.query.len() < 120
        {
            sheet.query.push_str(&clean);
            sheet.scroll = 0;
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
                if let Some((k, buffer)) = sheet.editing.take() {
                    self.settings_set(&k, json!(buffer));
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
                self.settings_wheel(if down { -1.0 } else { 1.0 });
            }
            WinitKey::Named(NamedKey::Backspace) => {
                if let Some(Popup::Color { hex, .. }) = &mut sheet.popup {
                    hex.pop();
                } else if let Some((_, buffer)) = &mut sheet.editing {
                    buffer.pop();
                } else if sheet.popup.is_none() && sheet.focus == Target::Search {
                    sheet.query.pop();
                    sheet.scroll = 0;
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

    /// Whether the sheet is open and holds the keyboard.
    pub(super) fn settings_open(&self) -> bool {
        self.overlay == Overlay::Settings && self.settings_sheet.is_some()
    }
}
