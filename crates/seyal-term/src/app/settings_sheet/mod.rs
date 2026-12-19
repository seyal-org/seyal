//! The Settings window: an in-window modal sheet that is one more client of Core's typed settings
//! actions (`settings.list`, `settings.set`, `settings.reset`). It draws what the registry
//! describes (see `model`), applies changes immediately, and keeps no list of settings itself.

mod draw;
mod draw_extra;
mod measure;
mod model;
mod rows;
#[cfg(test)]
mod tests;

use crate::clipboard::Clipboard;
use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, NamedKey};

use self::draw::{Built, Env, Hit, build, parse_hex};
pub(in crate::app) use self::draw::{Hit as SheetHit, HitKind};
use self::draw_extra::PRESETS;
use self::model::{Binding, ConfigAction, Ctl, Integration, Model, Setting};
use std::time::Instant;

/// How many pages Back and Forward remember.
pub(super) const HISTORY_MAX: usize = 50;

/// How long a control's change takes to settle, in seconds.
pub(super) const ANIM_SECS: f32 = 0.18;

/// A fresh change that is still moving: the control, where it came from and when it started.
#[derive(Clone, Debug)]
pub(super) struct Anim {
    pub kind: &'static str,
    pub key: String,
    pub from: f32,
    pub at: Instant,
}

/// What a shortcut recorder is waiting for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Recording {
    /// A setting whose value is a chord (`keys.prefix`).
    Setting(String),
    /// A row of the bindings list, by index.
    Binding(usize),
}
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
    Slider(String),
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
    /// Reveals a setting as a line of the config file (copies it).
    CopyToml(String),
    ChipRemove(String, usize),
    ChipAdd(String),
    Record(String),
    RecordBinding(usize),
    ChooseFile(String),
    Config(ConfigAction),
    Link(String),
    Back,
    Forward,
    BindingFilter,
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
                | Self::Slider(_)
                | Self::CopyToml(_)
                | Self::ChipRemove(..)
                | Self::ChipAdd(_)
                | Self::Record(_)
                | Self::RecordBinding(_)
                | Self::ChooseFile(_)
                | Self::Config(_)
                | Self::Link(_)
                | Self::BindingFilter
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
        /// Typed letters that narrow a long list.
        filter: String,
    },
    /// A small chooser listing real files of a directory (where the system has no chooser).
    Files {
        key: String,
        dir: String,
        entries: Vec<(String, bool)>,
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
    /// Installed monospaced families, read on a thread the first time a font list opens;
    /// empty until the scan ends.
    pub(super) fonts: std::sync::Arc<std::sync::Mutex<Option<Vec<String>>>>,
    pub(super) fonts_started: bool,
    /// The shortcuts and agent programs, read on a worker; filled when it ends.
    pub(super) page_slot: std::sync::Arc<std::sync::Mutex<Option<RawPageData>>>,
    pub(super) page_loading: bool,
    /// The last frame drawn had something moving, so one more is due when it stops.
    pub(super) moved: bool,
    /// The last input was a key: focus rings show. A click hides them.
    pub(super) keyboard_focus: bool,
    pub(super) anims: Vec<Anim>,
    /// Sections visited, for Back and Forward.
    pub(super) history: Vec<usize>,
    pub(super) cursor: usize,
    pub(super) integrations: Vec<Integration>,
    pub(super) bindings: Vec<Binding>,
    pub(super) binding_filter: String,
    pub(super) recording: Option<Recording>,
    /// What the recorder said about the last chord (a clash, a missing modifier).
    pub(super) record_note: Option<String>,
    /// A slider being dragged: its key and the value under the pointer.
    pub(super) drag: Option<(String, i64)>,
    /// The last text this window put on the clipboard (a setting as TOML, the config path).
    pub(super) copied: Option<String>,
    /// Why the terminal colours are not the theme's (Core's `theme.resolve` says they are
    /// overridden), shown on the Themes page with a way back.
    pub(super) theme_override: Option<String>,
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
            fonts: std::sync::Arc::new(std::sync::Mutex::new(None)),
            fonts_started: false,
            page_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            page_loading: false,
            moved: false,
            keyboard_focus: false,
            anims: Vec::new(),
            history: vec![0],
            cursor: 0,
            integrations: Vec::new(),
            bindings: Vec::new(),
            binding_filter: String::new(),
            recording: None,
            record_note: None,
            drag: None,
            copied: None,
            theme_override: None,
        }
    }

    pub(super) fn recording_key(&self, key: &str) -> bool {
        self.recording == Some(Recording::Setting(key.to_owned()))
    }

    pub(super) fn recording_binding(&self, index: usize) -> bool {
        self.recording == Some(Recording::Binding(index))
    }

    /// Notes that a control changed, so it can move from `from` to its new place. Finished
    /// movements are dropped here, so the list stays as short as what is still moving.
    pub(super) fn note_anim(&mut self, kind: &'static str, key: &str, from: f32) {
        let now = Instant::now();
        self.anims
            .retain(|a| now.saturating_duration_since(a.at).as_secs_f32() < ANIM_SECS);
        self.anims.push(Anim {
            kind,
            key: key.to_owned(),
            from,
            at: now,
        });
    }

    pub(super) fn animating(&self) -> bool {
        let now = Instant::now();
        self.anims
            .iter()
            .any(|a| now.saturating_duration_since(a.at).as_secs_f32() < ANIM_SECS)
    }

    /// The installed monospaced families found so far (none until the scan ends).
    pub(super) fn fonts(&self) -> Vec<String> {
        self.fonts
            .try_lock()
            .ok()
            .and_then(|f| f.clone())
            .unwrap_or_default()
    }

    /// Whether the font scan has started and not ended.
    pub(super) fn fonts_loading(&self) -> bool {
        self.fonts_started && self.fonts.try_lock().is_ok_and(|f| f.is_none())
    }

    /// Starts reading the installed fonts off the UI thread, once.
    fn start_font_scan(&mut self) {
        if self.fonts_started {
            return;
        }
        self.fonts_started = true;
        let slot = self.fonts.clone();
        std::thread::spawn(move || {
            let found = installed_monospace_families();
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(found);
            }
        });
    }

    /// Goes to a section and remembers it for Back and Forward.
    pub(super) fn go_to(&mut self, index: usize) {
        if self.history.get(self.cursor) != Some(&index) {
            self.history.truncate(self.cursor + 1);
            self.history.push(index);
            if self.history.len() > HISTORY_MAX {
                self.history.remove(0);
            }
            self.cursor = self.history.len() - 1;
        }
        self.section = index;
        self.query.clear();
        self.results.clear();
        self.scroll = 0;
        self.scroll_px = 0.0;
    }

    pub(super) fn section_index(&self, label: &str) -> Option<usize> {
        self.model.sections().iter().position(|s| s.label == label)
    }

    /// The terminal font as the preview and the font row show it.
    pub(super) fn font_label(&self) -> String {
        self.font_label_for("term.font_family")
    }

    /// The font chosen by `key` (the terminal's or the interface's): its family, or the label of
    /// that setting's default (the system monospace face, the system interface face).
    pub(super) fn font_label_for(&self, key: &str) -> String {
        let default = if key == "ui.font" {
            "System"
        } else {
            "System monospace"
        };
        match self.model.get(key).map(|s| &s.value) {
            Some(Value::String(f))
                if !["monospace", "auto", "system"].contains(&f.as_str()) && !f.is_empty() =>
            {
                f.clone()
            }
            _ => default.to_owned(),
        }
    }

    /// The values a select or font list offers, with their labels.
    pub(super) fn select_options(&self, s: &Setting) -> Vec<(Value, String)> {
        if s.ctl == Ctl::Font {
            let mut list = if s.key == "ui.font" {
                vec![(json!("system"), "System".to_owned())]
            } else {
                vec![(json!("monospace"), "System monospace".to_owned())]
            };
            list.extend(self.fonts().into_iter().map(|f| (json!(f), f.clone())));
            return list;
        }
        if s.ctl == Ctl::Chips {
            let chosen = s.list();
            return self
                .fonts()
                .into_iter()
                .filter(|f| !chosen.contains(f))
                .map(|f| (json!(f), f.clone()))
                .collect();
        }
        let mut list = s.options.clone();
        if !list.iter().any(|(v, _)| *v == s.value) {
            list.push((s.value.clone(), s.display_value()));
        }
        list
    }
}

/// A step that moves a wide range in about fifty presses.
/// Puts text on the system clipboard. Tests never touch the real one.
fn copy_to_clipboard(text: &str) -> bool {
    #[cfg(test)]
    {
        let _ = text;
        true
    }
    #[cfg(not(test))]
    {
        arboard::Clipboard::new()
            .and_then(|mut c| c.set_text(text.to_owned()))
            .is_ok()
    }
}

fn action_title(action: &str) -> String {
    let mut c = action.replace(['.', '_'], " ");
    if let Some(first) = c.get(..1) {
        let upper = first.to_uppercase();
        c.replace_range(..1, &upper);
    }
    c
}

fn step_for(range: (i64, i64)) -> i64 {
    let span = (range.1 - range.0).max(1) / 50;
    let mut step = 1;
    while step * 10 <= span {
        step *= 10;
    }
    step
}

/// The choices of a select that match what was typed (all of them when nothing was).
pub(super) fn filtered_options(
    sheet: &SettingsSheet,
    s: &Setting,
    filter: &str,
) -> Vec<(Value, String)> {
    let q = filter.trim().to_lowercase();
    sheet
        .select_options(s)
        .into_iter()
        .filter(|(_, label)| q.is_empty() || label.to_lowercase().contains(&q))
        .collect()
}

/// The entries of a directory for the file chooser: the way up, folders, then files, each sorted.
/// Only what the process may read is listed; hidden entries are left out.
pub(super) fn file_popup(key: &str, dir: &std::path::Path) -> Popup {
    let mut folders: Vec<(String, bool)> = Vec::new();
    let mut files: Vec<(String, bool)> = Vec::new();
    for entry in std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .take(2000)
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let is_dir = entry.path().is_dir();
        if is_dir {
            folders.push((name, true));
        } else {
            files.push((name, false));
        }
    }
    folders.sort_by_key(|(n, _)| n.to_lowercase());
    files.sort_by_key(|(n, _)| n.to_lowercase());
    let mut entries = Vec::new();
    if dir.parent().is_some() {
        entries.push(("..".to_owned(), true));
    }
    entries.extend(folders);
    entries.extend(files);
    Popup::Files {
        key: key.to_owned(),
        dir: dir.display().to_string(),
        entries,
        highlight: 0,
    }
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
    fn settings_rows(&self, presentation: bool) -> Result<Value, ErrorBody> {
        const PAGE: usize = 400;
        let mut all: Vec<Value> = Vec::new();
        for _ in 0..5 {
            let page = self.rt.call(
                "settings.list",
                json!({"presentation": presentation, "offset": all.len(), "limit": PAGE}),
            )?;
            let rows = page.as_array().cloned().unwrap_or_default();
            let last = rows.len() < PAGE;
            all.extend(rows);
            if last {
                break;
            }
        }
        Ok(Value::Array(all))
    }

    pub(super) fn open_settings(&mut self, query: Option<&str>) {
        let rows = self.settings_rows(true);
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
        self.settings_page_data();
        self.settings_theme_override();
        self.settings_search();
        self.set_overlay(Overlay::Settings);
        self.force_dirty = true;
        self.sync();
    }

    /// Starts reading what the Shortcuts and Agents pages show beyond the registry (the titles of
    /// the key bindings and the agent programs found) on a worker, so no click waits for it. The
    /// pages say "Loading" until `settings_poll` picks the answer up.
    pub(super) fn settings_page_data(&mut self) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        sheet.page_loading = true;
        let slot = sheet.page_slot.clone();
        let rt = self.rt.clone();
        let proxy = self.proxy.clone();
        if proxy.is_none() {
            // No event loop to wake (a capture or a test): read it now.
            let raw = fetch_page_data(|m, p| rt.call_background(m, p));
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(raw);
            }
            self.settings_poll();
            return;
        }
        std::thread::spawn(move || {
            let raw = fetch_page_data(|m, p| rt.call_background(m, p));
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(raw);
            }
            if let Some(proxy) = proxy {
                let _ = proxy.send_event(crate::app::UserEvent::SettingsReady);
            }
        });
    }

    /// Takes the page data a worker finished, if any.
    pub(super) fn settings_poll(&mut self) {
        let Some(raw) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.page_slot.try_lock().ok().and_then(|mut v| v.take()))
        else {
            return;
        };
        let bindings = bindings_from(&self.key_bindings, &raw.titles);
        if let Some(sheet) = &mut self.settings_sheet {
            sheet.bindings = bindings;
            sheet.integrations = raw.integrations;
            sheet.page_loading = false;
        }
        self.force_dirty = true;
    }

    /// Whether the settings scene must be rebuilt for the next frame: something is moving, or it
    /// moved on the last one and has to be drawn once more in its resting state.
    pub(super) fn settings_frame_due(&mut self) -> bool {
        let moving = self.settings_animating();
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return false;
        };
        let due = moving || sheet.moved;
        sheet.moved = moving;
        due
    }

    pub(super) fn close_settings(&mut self) {
        self.set_overlay(Overlay::None);
        // The sheet stays until it has faded out; it takes no input meanwhile (`settings_open`).
        if self.overlay != Overlay::Settings {
            self.settings_sheet = None;
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Reads every row again after a change, keeping the window's own state.
    fn settings_reload(&mut self) {
        // What a change can move is the values, never the labels and choices, so one read
        // without the presentation (the larger part of a row) is enough.
        let rows = self.settings_rows(false);
        if let Some(sheet) = &mut self.settings_sheet {
            match rows {
                Ok(rows) => {
                    if !sheet.model.update_values(&rows) {
                        sheet.notice = Some(
                            "The settings changed under this window. Close and reopen it."
                                .to_owned(),
                        );
                    }
                }
                Err(e) => {
                    sheet.notice = Some(format!(
                        "The settings could not be read again: {}.",
                        e.message
                    ));
                }
            }
        }
        self.settings_theme_override();
        self.settings_search();
    }

    /// Asks Core whether the terminal colours follow the theme, and if not, why (in words that
    /// name the setting, so a person can find it in the file).
    fn settings_theme_override(&mut self) {
        let appearance = if self.os_dark { "dark" } else { "light" };
        let resolved = self.call("theme.resolve", json!({"appearance": appearance}));
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let value = |key: &str| {
            sheet
                .model
                .get(key)
                .and_then(|s| s.value.as_str().map(str::to_owned))
                .unwrap_or_default()
        };
        sheet.theme_override = (resolved["override"] == true).then(|| {
            match resolved["source"].as_str().unwrap_or("") {
                "terminal-config" | "system" => "term.theme is terminal_config: the panes follow your terminal's config file or the system instead.".to_owned(),
                "shell" => "term.theme is shell: the panes use the terminal engine's own colours.".to_owned(),
                "file" => "term.theme_file names a theme file: the panes use its colours.".to_owned(),
                "saved" => "term.theme_mode is auto: the panes switch between term.theme_light and term.theme_dark.".to_owned(),
                _ => format!(
                    "term.theme is {}: the panes always use those colours.",
                    value("term.theme")
                ),
            }
        });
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
            // A key the window does not know (a newer Core) is not listed.
            let results = results
                .into_iter()
                .filter(|k| sheet.model.get(k).is_some())
                .collect();
            sheet.results = results;
        }
    }

    fn settings_env(&self) -> Env {
        let [_, _, w, h] = self.geometry().viewport;
        Env {
            chrome: self.chrome_colors(),
            size: [w, h],
            pointer: Some(self.logical_pointer()),
            config_saves: self.saves_portable_preferences("settings.set"),
            now: Instant::now(),
            motion: self.motion_allowed(),
            scale: self.scale,
            cursor_on: self.cursor_visible,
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
        // A placement row also resets the other settings its options write.
        let together: Vec<String> = sheet
            .model
            .get(key)
            .into_iter()
            .flat_map(|s| {
                s.placement
                    .iter()
                    .flat_map(|p| p.sets.iter().map(|(k, _)| k.clone()))
            })
            .collect();
        let ones: Vec<One> = sheet
            .model
            .settings
            .iter()
            .filter(|s| match &group {
                Some(g) => s.group.as_ref().map(|x| &x.0) == Some(&g.0),
                None => s.key == key || together.contains(&s.key),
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
            sheet.note_anim("scroll", "thumb", 0.0);
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Asks for a frame only when the hovered control changed.
    pub(super) fn settings_hover_moved(&mut self) {
        if self
            .settings_sheet
            .as_ref()
            .is_some_and(|s| s.drag.is_some())
        {
            self.settings_drag_moved();
            return;
        }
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
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.keyboard_focus = false;
        }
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
            if let Target::Slider(key) = &hit.target {
                if self.settings_edit_settled() {
                    self.settings_slider_press(&key.clone(), hit.rect, point[0]);
                }
            } else {
                self.settings_activate(hit.target.clone());
            }
        } else if !self.settings_edit_settled() {
            return;
        } else if self.settings_cancel_recording() {
            // A click on nothing only ends the recorder.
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
        // A recorder waits for keys only until the user does anything else.
        let keeps_recording = match (&sheet.recording, &target) {
            (Some(Recording::Setting(r)), Target::Record(k)) => r == k,
            (Some(Recording::Binding(r)), Target::RecordBinding(i)) => r == i,
            _ => false,
        };
        if !keeps_recording {
            sheet.recording = None;
            sheet.record_note = None;
        }
        sheet.focus = target.clone();
        match target {
            Target::Search => {}
            Target::Section(i) => {
                let from = sheet.section;
                sheet.go_to(i);
                self.settings_page_changed(from);
                return;
            }
            Target::Back | Target::Forward => {
                let from = sheet.section;
                let next = if target == Target::Back {
                    sheet.cursor.checked_sub(1)
                } else {
                    Some(sheet.cursor + 1).filter(|n| *n < sheet.history.len())
                };
                if let Some(n) = next {
                    sheet.cursor = n;
                    sheet.section = sheet.history[n];
                    sheet.query.clear();
                    sheet.results.clear();
                    sheet.scroll = 0;
                    sheet.scroll_px = 0.0;
                    self.settings_page_changed(from);
                }
                return;
            }
            Target::Link(id) => {
                let from = sheet.section;
                if let Some(i) = sheet.model.sections().iter().position(|s| s.id == id) {
                    sheet.go_to(i);
                    self.settings_page_changed(from);
                }
                return;
            }
            Target::Close => self.close_settings(),
            Target::Names => sheet.show_names = !sheet.show_names,
            Target::ResetAll => self.open_reset_preview(),
            Target::Config(action) => self.settings_config_action(action),
            Target::BindingFilter => {}
            Target::CopyToml(key) => {
                let Some(toml) = sheet.model.row_toml(&key) else {
                    return;
                };
                let copied = copy_to_clipboard(&toml);
                sheet.copied = Some(toml.clone());
                sheet.notice = Some(if copied {
                    format!("Copied to the clipboard: {}", toml.replace('\n', " "))
                } else {
                    format!(
                        "Could not reach the clipboard. The line is: {}",
                        toml.replace('\n', " ")
                    )
                });
            }
            Target::Slider(_) => {}
            Target::Undo => self.apply_undo(),
            Target::Toggle(key) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let on = !s.is_on();
                self.settings_anim("toggle", &key, if on { 0.0 } else { 1.0 });
                let Some(sheet) = self.settings_sheet.as_mut() else {
                    return;
                };
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let written = s.switch_value(on);
                if on && s.consent && !s.consequence.is_empty() {
                    sheet.popup = Some(Popup::Consent {
                        key,
                        value: written,
                        focus: 0,
                        reset: false,
                    });
                    sheet.focus = Target::ConsentCancel;
                } else {
                    self.settings_set(&key, written);
                }
            }
            Target::Option(key, i) => {
                let placed = sheet
                    .model
                    .get(&key)
                    .filter(|s| !s.placement.is_empty())
                    .map(|s| s.placement.get(i).map(|p| p.sets.clone()));
                if let Some(sets) = placed {
                    // One control over several settings: each option writes its own typed changes.
                    let (kind, from) = self.settings_option_anim(&key);
                    self.settings_anim(kind, &key, from);
                    for (k, v) in sets.into_iter().flatten() {
                        if self.settings_set(&k, v) != Commit::Applied {
                            break;
                        }
                    }
                    return;
                }
                let value = sheet
                    .model
                    .get(&key)
                    .and_then(|s| s.options.get(i))
                    .map(|o| o.0.clone());
                if let Some(v) = value {
                    let (kind, from) = self.settings_option_anim(&key);
                    self.settings_anim(kind, &key, from);
                    if self.settings_set(&key, v) == Commit::Applied && kind == "tile" {
                        self.settings_anim("tile", &format!("{key}:{i}"), 0.0);
                    }
                }
            }
            Target::Step(key, dir) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let (Some(range), Some(now)) = (s.range, s.value.as_i64()) else {
                    return;
                };
                let next = (now + i64::from(dir) * step_for(range))
                    .min(range.1)
                    .max(range.0); // a reversed range must not panic
                if next != now {
                    self.settings_anim("slider", &key, now as f32);
                    self.settings_set(&key, json!(next));
                }
            }
            Target::Select(key) | Target::ChipAdd(key) => {
                let Some(s) = sheet.model.get(&key).cloned() else {
                    return;
                };
                if matches!(s.ctl, Ctl::Font | Ctl::Chips) {
                    sheet.start_font_scan();
                }
                let list = sheet.select_options(&s);
                let highlight = list.iter().position(|(v, _)| *v == s.value).unwrap_or(0);
                sheet.popup = Some(Popup::Select {
                    key,
                    highlight,
                    filter: String::new(),
                });
            }
            Target::Pick(i) => {
                if let Some(Popup::Files { .. }) = &sheet.popup {
                    self.settings_pick_file(i);
                    return;
                }
                let Some(Popup::Select { key, filter, .. }) = sheet.popup.clone() else {
                    return;
                };
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let value = filtered_options(sheet, s, &filter)
                    .get(i)
                    .map(|o| o.0.clone());
                let chips = s.ctl == Ctl::Chips;
                let mut list = s.list();
                sheet.popup = None;
                sheet.focus = if chips {
                    Target::ChipAdd(key.clone())
                } else {
                    Target::Select(key.clone())
                };
                if let Some(v) = value {
                    if chips {
                        if let Some(name) = v.as_str() {
                            list.push(name.to_owned());
                        }
                        self.settings_set(&key, json!(list.join(",")));
                    } else {
                        self.settings_set(&key, v);
                    }
                }
            }
            Target::ChipRemove(key, i) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let mut list = s.list();
                if i < list.len() {
                    list.remove(i);
                    self.settings_set(&key, json!(list.join(",")));
                }
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.focus = Target::ChipAdd(key);
                }
            }
            Target::Record(key) => {
                sheet.recording = Some(Recording::Setting(key));
                sheet.record_note = None;
            }
            Target::RecordBinding(i) => {
                sheet.recording = Some(Recording::Binding(i));
                sheet.record_note = None;
            }
            Target::ChooseFile(key) => self.settings_choose_file(&key),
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
                    sheet.focus = sheet
                        .model
                        .get(&key)
                        .map_or(Target::Search, Setting::control_target);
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
        } else if let Some(Popup::Select {
            filter, highlight, ..
        }) = &mut sheet.popup
        {
            filter.push_str(&take_room(&clean, 60usize.saturating_sub(filter.len())));
            *highlight = 0;
        } else if sheet.popup.is_none() && sheet.focus == Target::BindingFilter {
            sheet.binding_filter.push_str(&take_room(
                &clean,
                60usize.saturating_sub(sheet.binding_filter.len()),
            ));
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
        sheet.keyboard_focus = true;
        let popup = sheet.popup.clone();
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                if sheet.recording.take().is_some() {
                    sheet.record_note = None;
                } else if popup.is_some() {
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
                if matches!(popup, Some(Popup::Select { .. } | Popup::Files { .. })) =>
            {
                let down = matches!(key, WinitKey::Named(NamedKey::ArrowDown));
                let n = match &sheet.popup {
                    Some(Popup::Select { key: k, filter, .. }) => sheet
                        .model
                        .get(k)
                        .map_or(0, |s| filtered_options(sheet, s, filter).len()),
                    _ => 0,
                };
                let n = match &sheet.popup {
                    Some(Popup::Files { entries, .. }) => entries.len(),
                    _ => n,
                };
                if let Some(Popup::Select { highlight, .. } | Popup::Files { highlight, .. }) =
                    &mut sheet.popup
                {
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
                if let Some(Popup::Select { highlight, .. } | Popup::Files { highlight, .. }) =
                    popup
                {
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
                if matches!(sheet.focus, Target::Slider(_)) && popup.is_none() =>
            {
                let Target::Slider(k) = sheet.focus.clone() else {
                    return;
                };
                let dir = if matches!(key, WinitKey::Named(NamedKey::ArrowLeft)) {
                    -1
                } else {
                    1
                };
                self.settings_activate(Target::Step(k.clone(), dir));
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.focus = Target::Slider(k);
                }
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
                } else if let Some(Popup::Select {
                    filter, highlight, ..
                }) = &mut sheet.popup
                {
                    filter.pop();
                    *highlight = 0;
                } else if sheet.popup.is_none() && sheet.focus == Target::BindingFilter {
                    sheet.binding_filter.pop();
                    sheet.scroll = 0;
                    sheet.scroll_px = 0.0;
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

    /// Records a fresh change for the renderer to move through, when motion is allowed.
    fn settings_anim(&mut self, kind: &'static str, key: &str, from: f32) {
        if !self.motion_allowed() {
            return;
        }
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.note_anim(kind, key, from);
        }
    }

    /// The motion a choice makes: tiles ring in, a segmented pill slides from the old segment.
    fn settings_option_anim(&self, key: &str) -> (&'static str, f32) {
        let Some(s) = self.settings_sheet.as_ref().and_then(|x| x.model.get(key)) else {
            return ("segment", 0.0);
        };
        let from = s
            .options
            .iter()
            .position(|(v, _)| *v == s.value)
            .unwrap_or(0);
        if s.ctl == Ctl::Tiles {
            ("tile", 1.0)
        } else {
            ("segment", from as f32)
        }
    }

    /// A page was left for another: slide the selection and fade the new page in.
    fn settings_page_changed(&mut self, from: usize) {
        self.settings_anim("nav", "selection", from as f32);
        self.settings_anim("page", "fade", 0.0);
        self.force_dirty = true;
        self.sync();
    }

    /// Whether a frame is due only because a control is still moving (idle means no frames).
    /// Whether the open sheet shows the cursor preview with blinking on: the page that holds it
    /// is up (no search over it) and the setting is on.
    pub(super) fn settings_cursor_preview_blinks(&self) -> bool {
        self.settings_sheet.as_ref().is_some_and(|sheet| {
            sheet.query.is_empty()
                && sheet
                    .model
                    .sections()
                    .get(sheet.section)
                    .is_some_and(|s| s.id == "terminal")
                && sheet
                    .model
                    .get("term.cursor_blink")
                    .is_some_and(|s| s.is_on())
        })
    }

    pub(super) fn settings_animating(&self) -> bool {
        // Frames while a font list waits for its scan, so it fills in when the scan ends.
        self.settings_sheet.as_ref().is_some_and(|s| {
            (s.fonts_loading() && matches!(s.popup, Some(Popup::Select { .. })))
                || (self.motion_allowed() && s.animating())
        })
    }

    /// The buttons of the "Configuration file" card: each runs the same typed action every
    /// other client uses.
    fn settings_config_action(&mut self, action: ConfigAction) {
        let notice = match action {
            ConfigAction::ResetAll => {
                self.open_reset_preview();
                return;
            }
            ConfigAction::CopyPath => match self.rt.call("config.path", json!({})) {
                Ok(v) => {
                    let path = v["path"].as_str().unwrap_or("").to_owned();
                    if path.is_empty() {
                        "There is no config file in use.".to_owned()
                    } else if copy_to_clipboard(&path) {
                        format!("Copied the config file location: {path}")
                    } else {
                        format!("Your config file is at {path}")
                    }
                }
                Err(e) => format!("Could not find the config file: {}", e.message),
            },
            ConfigAction::Reload => match self.rt.call("config.reload", json!({})) {
                Ok(_) => {
                    self.settings_reload();
                    "Read the config file again.".to_owned()
                }
                Err(e) => format!("Could not reload: {}", e.message),
            },
            ConfigAction::UseThemeColours => {
                let mut params = json!({"name": "app"});
                if self.saves_portable_preferences("theme.apply") {
                    params["config"] = json!(true);
                }
                let error = self
                    .rt
                    .call("theme.apply", params)
                    .err()
                    .map(|e| format!("Could not use the theme colours: {}", e.message));
                self.settings_changed(error);
                return;
            }
            ConfigAction::UseSystemFont => {
                // Saving windows remove the file's line; a window that does not save sets the
                // default over it for this run.
                let result = if self.saves_portable_preferences("settings.reset") {
                    self.rt
                        .call("settings.reset", json!({"key": "ui.font", "config": true}))
                } else {
                    self.rt
                        .call("settings.set", json!({"key": "ui.font", "value": "system"}))
                };
                let error = result
                    .err()
                    .map(|e| format!("Could not use the system font: {}", e.message));
                self.settings_changed(error);
                return;
            }
            ConfigAction::Check => match self.rt.call("config.check", json!({})) {
                Ok(v) => {
                    let errors = v["errors"].as_array().map_or(0, Vec::len);
                    if v["missing"] == true {
                        "There is no config file; every default applies.".to_owned()
                    } else if errors == 0 {
                        "No problems found in the config file.".to_owned()
                    } else {
                        format!(
                            "{errors} problem{} found: run seyalctl config check for the lines.",
                            if errors == 1 { "" } else { "s" }
                        )
                    }
                }
                Err(e) => format!("Could not check: {}", e.message),
            },
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.notice = Some(notice);
            sheet.undo = None;
        }
    }

    /// Opens a file chooser for a setting: the system's where there is one, else a small list of
    /// the real files in a directory.
    fn settings_choose_file(&mut self, key: &str) {
        let start = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .and_then(|s| s.value.as_str())
            .unwrap_or("")
            .to_owned();
        #[cfg(all(target_os = "macos", not(test)))]
        {
            if let Some(path) = super::folder_picker::choose_file(&start) {
                self.settings_set(key, json!(path));
            }
        }
        #[cfg(any(not(target_os = "macos"), test))]
        {
            let dir = std::path::Path::new(&start)
                .parent()
                .filter(|p| p.is_dir())
                .map(|p| p.to_path_buf())
                .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
                .unwrap_or_else(|| std::path::PathBuf::from("/"));
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.popup = Some(file_popup(key, &dir));
            }
        }
    }

    /// An entry of the file list: a folder opens, a file is chosen.
    fn settings_pick_file(&mut self, i: usize) {
        let Some(Popup::Files {
            key, dir, entries, ..
        }) = self.settings_sheet.as_ref().and_then(|s| s.popup.clone())
        else {
            return;
        };
        let Some((name, is_dir)) = entries.get(i).cloned() else {
            return;
        };
        let target = if name == ".." {
            std::path::Path::new(&dir)
                .parent()
                .map_or_else(|| std::path::PathBuf::from(&dir), |p| p.to_path_buf())
        } else {
            std::path::Path::new(&dir).join(&name)
        };
        if is_dir {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.popup = Some(file_popup(&key, &target));
            }
        } else {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.popup = None;
                sheet.focus = Target::ChooseFile(key.clone());
            }
            self.settings_set(&key, json!(target.display().to_string()));
        }
    }

    /// Ends a shortcut recorder that is waiting; true when there was one.
    fn settings_cancel_recording(&mut self) -> bool {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return false;
        };
        let was = sheet.recording.take().is_some();
        sheet.record_note = None;
        was
    }

    /// Whether a shortcut recorder is waiting for a chord (it takes the next key).
    pub(super) fn settings_recording(&self) -> bool {
        self.settings_sheet
            .as_ref()
            .is_some_and(|s| s.recording.is_some())
    }

    /// The chord of the next key while recording. Escape cancels; a chord needs Ctrl, Alt or Cmd
    /// so a plain letter can never become a shortcut; one already in use asks to press again.
    pub(super) fn settings_record_key(&mut self, key: &WinitKey) {
        if matches!(key, WinitKey::Named(NamedKey::Escape)) {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.recording = None;
                sheet.record_note = None;
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        let Some(chord) = super::keyboard::key_chord(key, self.modifiers) else {
            return;
        };
        let m = self.modifiers;
        let held = m.control_key() || m.alt_key() || m.super_key();
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(recording) = sheet.recording.clone() else {
            return;
        };
        if !held {
            sheet.record_note = Some("Add Ctrl, Alt or Cmd to the key.".to_owned());
            self.force_dirty = true;
            self.sync();
            return;
        }
        let clash = sheet
            .bindings
            .iter()
            .enumerate()
            .find(|(i, b)| {
                b.chord == chord
                    && match &recording {
                        Recording::Binding(me) => me != i,
                        Recording::Setting(_) => true,
                    }
            })
            .map(|(_, b)| b.title.clone());
        let confirmed = sheet.record_note.as_deref()
            == Some(&format!(
                "Already used by {}. Press the same keys again to take it.",
                clash.clone().unwrap_or_default()
            ));
        if let Some(title) = &clash
            && !confirmed
        {
            sheet.record_note = Some(format!(
                "Already used by {title}. Press the same keys again to take it."
            ));
            self.force_dirty = true;
            self.sync();
            return;
        }
        sheet.recording = None;
        sheet.record_note = None;
        match recording {
            Recording::Setting(k) => {
                self.settings_set(&k, json!(chord));
            }
            Recording::Binding(i) => self.settings_rebind(i, &chord),
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Moves a binding to another chord: bind the new one (taking it from whatever held it),
    /// then free the old one.
    fn settings_rebind(&mut self, index: usize, chord: &str) {
        let Some(b) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.bindings.get(index).cloned())
        else {
            return;
        };
        // The same chord again changes nothing; binding then unbinding it would delete it.
        if b.chord == chord {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.notice = Some(format!(
                    "{} is already {}.",
                    b.title,
                    rows::pretty_chord(chord)
                ));
            }
            return;
        }
        let params = self
            .key_bindings
            .iter()
            .find(|k| k["chord"] == b.chord.as_str() && k["action"] == b.action.as_str())
            .map_or(Value::Null, |k| k["params"].clone());
        let repeat = self
            .key_bindings
            .iter()
            .find(|k| k["chord"] == b.chord.as_str() && k["action"] == b.action.as_str())
            .is_some_and(|k| k["repeat"] == true);
        let mut args = json!({"chord": chord, "action": b.action, "context": b.context, "replace": true, "repeat": repeat});
        if !params.is_null() {
            args["params"] = params;
        }
        let result = self.rt.call("keys.bind", args).and_then(|_| {
            self.rt.call(
                "keys.unbind",
                json!({"chord": b.chord, "context": b.context}),
            )
        });
        self.key_bindings = self.call("keys.list", json!({}))["bindings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.user_bindings = self.key_bindings.clone();
        self.settings_page_data();
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.notice = Some(match result {
                Ok(_) => format!("{} is now {}.", b.title, rows::pretty_chord(chord)),
                Err(e) => format!("Could not change {}: {}", b.title, e.message),
            });
            sheet.undo = None;
        }
    }

    /// A press on a slider: takes the value under the pointer and starts a drag.
    pub(super) fn settings_slider_press(&mut self, key: &str, rect: [f32; 4], x: f32) {
        self.settings_slider_move_to(key, rect, x);
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.focus = Target::Slider(key.to_owned());
        }
    }

    fn settings_slider_move_to(&mut self, key: &str, rect: [f32; 4], x: f32) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(range) = sheet.model.get(key).and_then(|s| s.range) else {
            return;
        };
        let (x0, x1) = (rect[0] + 10.0, rect[0] + rect[2] - 10.0);
        let frac = ((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
        let span = range.1 - range.0;
        let snap = if span <= 1000 {
            1
        } else {
            (step_for(range) / 10).max(1)
        };
        let raw = range.0 + (frac * span as f32).round() as i64;
        let value = (range.0 + (raw - range.0 + snap / 2) / snap * snap)
            .min(range.1)
            .max(range.0); // a reversed range must not panic
        sheet.drag = Some((key.to_owned(), value));
        self.force_dirty = true;
        self.sync();
    }

    /// The pointer moved while a slider is held.
    pub(super) fn settings_drag_moved(&mut self) {
        let Some((key, _)) = self.settings_sheet.as_ref().and_then(|s| s.drag.clone()) else {
            return;
        };
        let x = self.logical_pointer()[0];
        let rect = self.settings_built().and_then(|b| {
            b.hits
                .iter()
                .find(|h| h.target == Target::Slider(key.clone()))
                .map(|h| h.rect)
        });
        if let Some(rect) = rect {
            self.settings_slider_move_to(&key, rect, x);
        }
    }

    /// The pointer was released: a held slider writes its value.
    pub(super) fn settings_release(&mut self) {
        let Some((key, value)) = self.settings_sheet.as_mut().and_then(|s| s.drag.take()) else {
            return;
        };
        let now = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(&key))
            .and_then(|s| s.value.as_i64());
        if now != Some(value) {
            self.settings_set(&key, json!(value));
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Whether the sheet is open and holds the keyboard.
    pub(super) fn settings_open(&self) -> bool {
        self.overlay == Overlay::Settings
            && self.settings_sheet.is_some()
            && !matches!(self.popover_transition, Some((_, false)))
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

/// What the worker reads for the Shortcuts and Agents pages.
pub(super) struct RawPageData {
    titles: std::collections::HashMap<String, String>,
    integrations: Vec<Integration>,
}

/// The two reads behind those pages, through whatever calls the service.
pub(super) fn fetch_page_data(
    call: impl Fn(&str, Value) -> Result<Value, ErrorBody>,
) -> RawPageData {
    let titles = call("actions.search", json!({"query": "", "limit": 500}))
        .ok()
        .map(|v| {
            v["results"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| {
                    let title = a["presentation"]["title"]
                        .as_str()
                        .or(a["title"].as_str())?;
                    Some((a["id"].as_str()?.to_owned(), title.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    let integrations = call("integration.inventory", json!({}))
        .ok()
        .and_then(|v| v["harnesses"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|h| {
            Some(Integration {
                kind: h["kind"].as_str()?.to_owned(),
                installed: h["installed"] == true,
                path: h["path"].as_str().unwrap_or("").to_owned(),
                resume: h["resume"] == true,
                hook_snippet: h["hook_snippet"] == true,
            })
        })
        .collect();
    RawPageData {
        titles,
        integrations,
    }
}

/// The key bindings with their action titles, in the order the page lists them.
fn bindings_from(
    key_bindings: &[Value],
    titles: &std::collections::HashMap<String, String>,
) -> Vec<Binding> {
    let mut bindings: Vec<Binding> = key_bindings
        .iter()
        .filter(|b| b["available"] != false)
        // A key sequence (a chord, a space, then more) is set in the config file: the window
        // lists the chords that run an action at once.
        .filter(|b| b["chord"].as_str().is_some_and(|c| !c.contains(' ')))
        .filter_map(|b| {
            let action = b["action"].as_str()?.to_owned();
            let title = titles
                .get(&action)
                .cloned()
                .unwrap_or_else(|| action_title(&action));
            Some(Binding {
                chord: b["chord"].as_str()?.to_owned(),
                context: b["context"].as_str().unwrap_or("global").to_owned(),
                action,
                title,
            })
        })
        .collect();
    bindings.sort_by_key(|b| (b.title.to_lowercase(), b.chord.clone()));
    bindings
}
