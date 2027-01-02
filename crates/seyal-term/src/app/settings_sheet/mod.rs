//! The Settings window: an in-window modal sheet that is one more client of Core's typed settings
//! actions (`settings.list`, `settings.set`, `settings.reset`). It draws what the registry
//! describes (see `model`), applies changes immediately, and keeps no list of settings itself.

mod bring;
mod draw;
mod draw_extra;
mod homes;
mod key_lookup;
mod rebind;
pub(in crate::app) use bring::BringTarget;
pub(in crate::app) use homes::SettingsReturn;
mod input;
mod measure;
mod model;
mod packs;
mod rows;
mod search;
mod search_input;
#[cfg(test)]
mod tests;

use crate::clipboard::Clipboard;
use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, NamedKey};

use self::draw::{Built, Env, Hit, build, parse_hex};
pub(in crate::app) use self::draw::{Hit as SheetHit, HitKind};
use self::draw_extra::PRESETS;
use self::model::{Binding, ConfigAction, Ctl, Found, Homes, Integration, Model, Pick, Setting};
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

pub(super) fn palette_settings(rows: &Value) -> Vec<(super::form::Choice, super::form::Form)> {
    Model::parse(rows).palette_choices()
}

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
    InspectKey,
    SystemKey(usize),
    OptionFilter,
    /// A chip of a row that runs a typed action (`Pick`), by position.
    Chosen(Pick, usize),
    /// The Agent status switch, and one agent's chip under it.
    AgentStatus,
    AgentChip(usize),
    /// The Remove button of a binding, by index.
    RemoveBinding(usize),
    /// A moved command in the search results, by position.
    Found(usize),
    /// A control of the "Bring your keys" screen.
    Bring(BringTarget),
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
                | Self::InspectKey
                | Self::SystemKey(_)
                | Self::Chosen(..)
                | Self::AgentStatus
                | Self::AgentChip(_)
                | Self::RemoveBinding(_)
                | Self::Found(_)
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
        /// Core asked for `confirm` first: what turning the pack off would stop, in words.
        /// Accepting then repeats the change with `confirm: true`.
        stop: Option<String>,
    },
    ResetPreview {
        changes: Vec<Change>,
        focus: usize,
    },
    /// The "Bring your keys" screen: a file of keys, the plan, what happened.
    Bring(Box<bring::Bring>),
}

/// A value that switches something off: `false`, or the word "off" of a switch stored as words.
fn off_value(value: &Value) -> bool {
    *value == false || *value == "off"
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
    /// Key changes to put back (a reset or a removed binding).
    pub keys: Option<homes::KeysUndo>,
}

pub(super) struct SettingsSheet {
    pub(super) model: Model,
    pub(super) section: usize,
    pub(super) query: String,
    pub(super) query_edit: crate::app::text_edit::TextEditState,
    binding_edit: crate::app::text_edit::TextEditState,
    popup_edit: crate::app::text_edit::TextEditState,
    value_edit: crate::app::text_edit::TextEditState,
    pub(super) results: Vec<String>,
    /// Commands that moved into Settings and match the search, with where they went.
    pub(super) found: Vec<Found>,
    pub(super) homes: Homes,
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
    /// What the chip rows declare and which agents report status, read on a worker (see
    /// `settings_homes_data`); the agents only once the Agents page is first shown.
    pub(super) homes_slot: std::sync::Arc<std::sync::Mutex<Option<HomesRaw>>>,
    pub(super) hooks_asked: bool,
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
    lookup: key_lookup::Lookup,
    /// Key bindings a file asked for that were not applied, one line each.
    pub(super) key_problems: Vec<String>,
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
    /// Core's note on each pack switch, by setting key (`packs.rs`).
    pub(super) pack_notes: std::collections::BTreeMap<String, String>,
}

impl SettingsSheet {
    pub(super) fn new(rows: &Value) -> Self {
        Self {
            model: Model::parse(rows),
            section: 0,
            query: String::new(),
            query_edit: Default::default(),
            binding_edit: Default::default(),
            popup_edit: Default::default(),
            value_edit: Default::default(),
            results: Vec::new(),
            found: Vec::new(),
            homes: Homes::default(),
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
            homes_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            hooks_asked: false,
            moved: false,
            keyboard_focus: false,
            anims: Vec::new(),
            history: vec![0],
            cursor: 0,
            integrations: Vec::new(),
            bindings: Vec::new(),
            lookup: key_lookup::Lookup::default(),
            key_problems: Vec::new(),
            binding_filter: String::new(),
            recording: None,
            record_note: None,
            drag: None,
            copied: None,
            theme_override: None,
            pack_notes: Default::default(),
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
        self.found.clear();
        self.scroll = 0;
        self.scroll_px = 0.0;
    }

    /// The id of the page shown.
    pub(in crate::app) fn page_id(&self) -> Option<String> {
        self.model
            .sections()
            .get(self.section)
            .map(|s| s.id.clone())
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
    use crate::clipboard::Clipboard;
    crate::clipboard::RealClipboard.set_text(text).is_ok()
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
    let q = crate::app::form::fold(crate::app::form::trim_spaces(filter));
    sheet
        .select_options(s)
        .into_iter()
        .filter(|(_, label)| q.is_empty() || crate::app::form::fold(label).contains(&q))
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

    /// Opens Settings on a page by its section id (the palette's Keyboard Shortcuts opens the
    /// Shortcuts page).
    pub(super) fn open_settings_page(&mut self, section: &str) {
        self.open_settings(None);
        if let Some(sheet) = self.settings_sheet.as_mut()
            && let Some(i) = sheet.model.sections().iter().position(|s| s.id == section)
        {
            sheet.go_to(i);
        }
        self.settings_want_hooks();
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
        // Keep the current list on a busy read rather than show an empty keybindings page (#420).
        if let Some(bindings) = self.read_bindings() {
            self.user_bindings = bindings.clone();
            self.key_bindings = bindings;
        }
        self.settings_page_data();
        self.settings_homes_data(false);
        self.settings_theme_override();
        self.settings_pack_status();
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

    /// Reads the values the chip rows declare once when the window opens and, the first time the
    /// Agents page (or an agent search result) is shown, which agents already report status: one
    /// dry run per installed agent, on a worker, and never again for this window (a change made
    /// here updates the state itself).
    pub(super) fn settings_homes_data(&mut self, hooks: bool) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        if hooks {
            if sheet.hooks_asked {
                return;
            }
            sheet.hooks_asked = true;
        }
        let slot = sheet.homes_slot.clone();
        let rt = self.rt.clone();
        let proxy = self.proxy.clone();
        let run = move |slot: &std::sync::Mutex<Option<HomesRaw>>| {
            let raw = fetch_homes(|m, p| rt.call_background(m, p), hooks);
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(raw);
            }
        };
        if proxy.is_none() {
            run(&slot);
            self.settings_poll();
            return;
        }
        std::thread::spawn(move || {
            run(&slot);
            if let Some(proxy) = proxy {
                let _ = proxy.send_event(crate::app::UserEvent::SettingsReady);
            }
        });
    }

    /// Takes the page data a worker finished, if any.
    pub(super) fn settings_poll(&mut self) {
        let homes = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.homes_slot.try_lock().ok().and_then(|mut v| v.take()));
        if let (Some(raw), Some(sheet)) = (homes, self.settings_sheet.as_mut()) {
            if let Some(presets) = raw.presets {
                sheet.homes.presets = presets;
            }
            if let Some(schemes) = raw.schemes {
                sheet.homes.schemes = schemes;
            }
            if let Some(hooks) = raw.hooks {
                sheet.homes.hooks = hooks;
            }
            self.force_dirty = true;
        }
        let Some(raw) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.page_slot.try_lock().ok().and_then(|mut v| v.take()))
        else {
            return;
        };
        let bindings = bindings_from(&self.displayed_bindings(), &raw.titles);
        let preset = homes::current_preset(&self.key_bindings);
        let scheme = homes::current_scheme(&self.last_layout, &self.tab);
        if let Some(sheet) = &mut self.settings_sheet {
            sheet.bindings = bindings;
            if let Some(integrations) = raw.integrations {
                sheet.integrations = integrations;
            }
            if let Some(problems) = raw.key_problems {
                sheet.key_problems = problems;
            }
            sheet.homes.preset = preset;
            sheet.homes.scheme = scheme;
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
    pub(super) fn settings_reload(&mut self) {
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
        self.settings_pack_status();
        self.settings_search();
    }

    /// What an open sheet says beside its rows.
    pub(in crate::app) fn settings_sheet_notes(&mut self) {
        if self.settings_sheet.is_some() {
            self.settings_theme_override();
            self.settings_pack_status();
            self.force_dirty = true;
        }
    }

    /// Asks Core whether the terminal colours follow the theme, and if not, why (in words that
    /// name the setting, so a person can find it in the file).
    fn settings_theme_override(&mut self) {
        let appearance = if self.os_dark { "dark" } else { "light" };
        let Some(resolved) = self.read_answer("theme.resolve", json!({"appearance": appearance}))
        else {
            self.reread_failed(crate::app::reread::what::SHEET);
            return;
        };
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

    fn settings_env(&self) -> Env<'_> {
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
            preedit: &self.preedit,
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
        self.settings_write_with(key, value, false)
    }

    /// As [`Self::settings_write`]; `confirm` repeats a change Core asked to have confirmed.
    fn settings_write_with(
        &mut self,
        key: &str,
        value: Value,
        confirm: bool,
    ) -> Result<(), ErrorBody> {
        let portable = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .is_some_and(|s| s.portable);
        let mut params = json!({"key": key, "value": value});
        if confirm {
            params["confirm"] = json!(true);
        }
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
            .is_some_and(|s| s.consent && s.value != *value && !off_value(value))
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
                stop: None,
            });
            sheet.focus = Target::ConsentCancel;
            return Commit::NeedsConsent;
        }
        self.settings_set_confirmed(key, value)
    }

    fn settings_set_confirmed(&mut self, key: &str, value: Value) -> Commit {
        match self.settings_write(key, value.clone()) {
            Ok(()) => {
                self.settings_changed(None);
                Commit::Applied
            }
            // Turning a pack off that runs work: Core wants a yes that names it.
            Err(e) if e.code == "confirm_required" && key.starts_with("packs.") => {
                self.open_pack_stop_card(key, value);
                Commit::NeedsConsent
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
                stop: None,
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
                sheet.undo = Some(Undo {
                    restore,
                    keys: None,
                });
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
            sheet.undo = Some(Undo {
                restore,
                keys: None,
            });
        }
    }

    fn apply_undo(&mut self) {
        let Some(undo) = self.settings_sheet.as_mut().and_then(|s| s.undo.take()) else {
            return;
        };
        if let Some(keys) = undo.keys {
            return self.apply_keys_undo(keys);
        }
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
            sheet.value_edit = Default::default();
            sheet.editing = Some((key, text));
        }
        outcome
    }

    /// Whether no edit is left open or unsettled (the caller may move focus or close).
    fn settings_edit_settled(&mut self) -> bool {
        self.settings_commit_edit() == Commit::Applied
    }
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
    integrations: Option<Vec<Integration>>,
    key_problems: Option<Vec<String>>,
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
        .map(|list| {
            list.iter()
                .filter_map(|h| {
                    Some(Integration {
                        kind: h["kind"].as_str()?.to_owned(),
                        installed: h["installed"] == true,
                        path: h["path"].as_str().unwrap_or("").to_owned(),
                        resume: h["resume"] == true,
                        hook_snippet: h["hook_snippet"] == true,
                    })
                })
                .collect()
        });
    let key_problems = call("keys.conflicts", json!({}))
        .ok()
        .and_then(|v| v["problems"].as_array().cloned())
        .map(|list| {
            list.iter()
                .map(super::overlay_rows::key_problem_text)
                .collect()
        });
    RawPageData {
        titles,
        integrations,
        key_problems,
    }
}

/// The chip rows' declared values and, when asked, which installed agents already report status.
#[derive(Default)]
pub(super) struct HomesRaw {
    presets: Option<Vec<String>>,
    schemes: Option<Vec<String>>,
    hooks: Option<Vec<model::HookState>>,
}

/// One read of the declared choices (`api.schema`), or one dry run of `hooks.install` per
/// installed agent: a dry run writes nothing and says whether the hook would change anything.
pub(super) fn fetch_homes(
    call: impl Fn(&str, Value) -> Result<Value, ErrorBody>,
    hooks: bool,
) -> HomesRaw {
    if !hooks {
        let declared = |action: &str, param: &str| -> Option<Vec<String>> {
            call("api.schema", json!({"action": action}))
                .ok()
                .and_then(|v| v["methods"].get(0).cloned())
                .map(|m| crate::app::confirm_generic::declared_kinds(Some(&m), param))
        };
        return HomesRaw {
            presets: declared("keys.preset", "name"),
            schemes: declared("layout.scheme.set", "scheme"),
            hooks: None,
        };
    }
    let Some(harnesses) = call("integration.inventory", json!({}))
        .ok()
        .and_then(|v| v["harnesses"].as_array().cloned())
    else {
        return HomesRaw::default();
    };
    let found: Vec<String> = harnesses
        .iter()
        .filter(|h| h["installed"] == true)
        .filter_map(|h| h["kind"].as_str().map(str::to_owned))
        .collect();
    let list = found
        .into_iter()
        .filter_map(|kind| {
            let v = call("hooks.install", json!({"agent": kind})).ok()?;
            Some(model::HookState {
                kind,
                connected: v["would_change"] == false,
            })
        })
        .collect();
    HomesRaw {
        hooks: Some(list),
        ..HomesRaw::default()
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
            let title = b["title"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| titles.get(&action).cloned())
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
