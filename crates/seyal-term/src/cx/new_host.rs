//! `New Host`, in the panel's place inside Connections. One field is enough: Core reads an
//! address or a whole ssh line back as fields, which fill the rest until the person edits one.
//! Saving calls `host.add` and contacts nothing. A draft stays while the view is closed; only
//! `Cancel` (or saving) discards it.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::super::panel::fields::{self, Check, Field, Record};
use super::super::view::{self, Column, How};
use super::{App, Choice, Ctl, Pen, UiRect, UiScene, words};
use crate::app::chrome::Icon;
use crate::app::gpu::UiText;
use crate::app::kit::{self, ButtonKind, Weight};
use crate::app::tokens;

pub(super) const TITLE: &str = "New Host";
pub(super) const ADDRESS_HELP: &str =
    "An address, a name from your SSH config, or a whole ssh command.";
const ADDRESS_NEEDED: &str = "Type a host name or address.";
const NAME_NEEDED: &str = "Name the host before it is saved.";
pub(super) const NAME_HELP: &str = "Suggested from the address. Change it if you like.";
pub(super) const DISCLOSURE: &str = "Group, key, jump host and more";
pub(super) const NOT_SAVED_OPTIONS: &str = "Other options are not saved with the host.";
pub(super) const RELATIVE_KEY: &str = "Choose the key: its path was relative.";
pub(super) const CANCEL: &str = "Cancel";
pub(super) const SAVE: &str = "Save";
pub(super) const SAVE_CONNECT: &str = "Save and Connect";
const DEFAULT_KEY: &str = "Default (ssh decides)";
const FROM_GROUP: &str = "From group";
const NEW_GROUP: &str = "New group\u{2026}";

/// Most characters of a field other than the address. An insert that does not fit is refused
/// whole, so a cut value is never saved.
const FIELD_MAX: usize = fields::FIELD_MAX;

/// What Core read in the address.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Read {
    user: Option<String>,
    host: String,
    port: Option<u16>,
    jump: Option<String>,
    identity_file: Option<String>,
    identity_path: Option<String>,
    key_name: Option<String>,
    config_file: Option<String>,
    remote_command: bool,
    other_count: u64,
    suggested: String,
}

impl Read {
    fn from(reply: &Value) -> Option<Read> {
        // Saved as they are read: nothing is cut to fit.
        let used = [
            "user",
            "host",
            "jump",
            "identity_file",
            "identity_path",
            "config_file",
        ];
        if !crate::app::panels::intact(reply, &used) {
            return None;
        }
        let text = |key: &str| reply[key].as_str().map(crate::app::panels::path);
        Some(Read {
            user: text("user"),
            host: text("host").filter(|h| !h.is_empty())?,
            port: reply["port"].as_u64().and_then(|p| u16::try_from(p).ok()),
            jump: text("jump"),
            identity_file: text("identity_file"),
            identity_path: text("identity_path"),
            key_name: text("key_name"),
            config_file: text("config_file"),
            remote_command: reply["remote_command"] == true,
            other_count: reply["other_count"].as_u64().unwrap_or(0),
            suggested: text("suggested_name").unwrap_or_default(),
        })
    }

    /// The words of the read-back row, with the values apart so they can be bold.
    fn sentence(&self) -> Vec<(String, bool)> {
        let mut parts: Vec<(&str, &str)> = Vec::new();
        let port = self.port.map(|p| p.to_string());
        if let Some(user) = &self.user {
            parts.push(("user", user));
        }
        parts.push(("host", &self.host));
        if let Some(port) = &port {
            parts.push(("port", port));
        }
        if let Some(key) = &self.key_name {
            parts.push(("key", key));
        }
        if let Some(jump) = &self.jump {
            parts.push(("through", jump));
        }
        let mut out = vec![("Read as ".to_owned(), false)];
        for (i, (word, value)) in parts.iter().enumerate() {
            let lead = if i == 0 { "" } else { ", " };
            out.push((format!("{lead}{word} "), false));
            out.push(((*value).to_owned(), true));
        }
        match self.other_count {
            0 => {}
            1 => out.push((", and 1 other option".to_owned(), false)),
            n => out.push((format!(", and {n} other options"), false)),
        }
        out
    }

    /// What saving leaves behind, in words.
    fn not_saved(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(file) = &self.config_file {
            let leaf = fields::leaf(file);
            out.push(format!(
                "The config file {leaf} is not saved with the host."
            ));
        }
        if self.other_count > 0 || self.config_file.is_some() || self.remote_command {
            out.push(NOT_SAVED_OPTIONS.to_owned());
        }
        out
    }
}

/// Says in the form what saving it will leave behind.
pub(in crate::app::cx) fn note(app: &mut App, why: &'static str) {
    app.cx.sheets.add.note = Some(why);
}

/// What is typed and chosen. `None`: as the address says.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Draft {
    pub address: String,
    name: Option<String>,
    port: Option<String>,
    user: Option<String>,
    through: Option<String>,
    group: String,
    group_typed: bool,
    key: Option<Option<String>>,
    environment: Option<String>,
    tags: Vec<String>,
    tag: String,
    more: bool,
}

#[derive(Default)]
pub(in crate::app) struct State {
    open: bool,
    pub(super) draft: Draft,
    /// What Core made of the address: the fields, or why it is not one.
    read: Option<Result<Read, String>>,
    /// Why Core did not save it.
    refusal: Option<String>,
    /// What saving will leave behind that the address does not say.
    note: Option<&'static str>,
    caret: usize,
    selected: Option<Ctl>,
    scroll: f32,
}

impl State {
    /// Whether the form is up, wherever the view is.
    pub(in super::super) fn is_shown(&self) -> bool {
        self.open
    }

    pub(in crate::app::cx) fn clear_selection(&mut self) {
        self.selected = None;
    }
}

/// Whether the form takes the panel's place.
pub(in crate::app::cx) fn shown(app: &App) -> bool {
    app.cx.sheets.add.open && view::panel_rect(app).is_some()
}

/// The view was asked for: `new_host` shows the form, with `text` in Address.
pub(super) fn opened(app: &mut App) {
    let request = app.cx.request.clone();
    let add = &mut app.cx.sheets.add;
    add.open = request.as_ref().is_some_and(|r| r.new_host);
    if !add.open {
        return;
    }
    if let Some(text) = request.and_then(|r| r.text)
        && text != add.draft.address
    {
        *add = State {
            open: true,
            draft: Draft {
                address: text,
                ..Draft::default()
            },
            ..State::default()
        };
    }
    add.scroll = 0.0;
    add.refusal = None;
    // Said again by whoever opens the form with something to leave behind.
    add.note = None;
    add.caret = add.draft.address.chars().count();
    add.clear_selection();
    app.cx.sheets.focus = Some(Ctl::Address);
    view::set_focus(app, Column::Panel);
    read(app);
    // The form has a Key field.
    view::need_keys(app);
}

/// Leaves the form for now; what is in it stays.
pub(super) fn hide(app: &mut App) {
    if !std::mem::take(&mut app.cx.sheets.add.open) {
        return;
    }
    app.cx.sheets.add.clear_selection();
    app.cx.sheets.focus = None;
    app.cx.sheets.picker = None;
    if let Some(request) = app.cx.request.as_mut() {
        request.new_host = false;
    }
    app.force_dirty = true;
}

/// Put away by the person: a narrow window goes back to its list.
pub(super) fn dismiss(app: &mut App) {
    hide(app);
    view::back_to_list(app);
}

fn discard(app: &mut App) {
    hide(app);
    app.cx.sheets.add = State::default();
}

/// Asks Core what the address says.
fn read(app: &mut App) {
    let text = crate::app::form::trim_spaces(&app.cx.sheets.add.draft.address).to_owned();
    if super::super::over(&text) {
        app.cx.sheets.add.read = Some(Err(super::super::TOO_LONG.to_owned()));
        return;
    }
    let read = (!text.is_empty()).then(|| {
        match view::panel_call(app, "host.read_address", json!({"text": text})) {
            Ok(reply) => Read::from(&reply).ok_or_else(|| "That address is not valid.".to_owned()),
            Err(e) => Err(super::panels::plain(&e.message, 300)),
        }
    });
    app.cx.sheets.add.read = read;
}

fn found(add: &State) -> Option<&Read> {
    add.read.as_ref().and_then(|r| r.as_ref().ok())
}

/// What a typed field holds: what was typed, else what the address says.
pub(super) fn value(add: &State, ctl: Ctl) -> String {
    let draft = &add.draft;
    let read = found(add);
    let or =
        |typed: &Option<String>, from: Option<String>| typed.clone().or(from).unwrap_or_default();
    match ctl {
        Ctl::Address => draft.address.clone(),
        Ctl::Name => or(&draft.name, read.map(|r| r.suggested.clone())),
        Ctl::Port => or(
            &draft.port,
            read.and_then(|r| r.port).map(|p| p.to_string()),
        ),
        Ctl::User => or(&draft.user, read.and_then(|r| r.user.clone())),
        Ctl::Through => or(&draft.through, read.and_then(|r| r.jump.clone())),
        Ctl::Group => draft.group.clone(),
        Ctl::Tags => draft.tag.clone(),
        _ => String::new(),
    }
}

/// The key the host would be saved with: the one picked, else the address's absolute one.
fn key_path(add: &State) -> Option<String> {
    match &add.draft.key {
        Some(picked) => picked.clone(),
        None => found(add).and_then(|r| r.identity_path.clone()),
    }
}

/// The address named a key that cannot be saved as it is.
fn relative_key(add: &State) -> bool {
    add.draft.key.is_none()
        && found(add).is_some_and(|r| r.identity_file.is_some() && r.identity_path.is_none())
}

/// The rule a field breaks now, by the panel's own checks.
pub(super) fn rule(add: &State, ctl: Ctl) -> Option<&'static str> {
    let field = match ctl {
        Ctl::Port => Field::Port,
        Ctl::User => Field::User,
        Ctl::Tags => Field::Tags,
        _ => return None,
    };
    match fields::check(&Record::default(), field, &value(add, ctl)) {
        Check::Invalid(rule) => Some(rule),
        _ => None,
    }
}

fn blocked(add: &State) -> bool {
    found(add).is_none()
        || value(add, Ctl::Name).trim().is_empty()
        || [Ctl::Port, Ctl::User, Ctl::Tags]
            .into_iter()
            .any(|c| rule(add, c).is_some())
}

/// What `host.add` is given; `None` while the form cannot be saved.
fn params(add: &State) -> Option<Value> {
    if blocked(add) {
        return None;
    }
    let read = found(add)?;
    let text = |ctl: Ctl| {
        Some(crate::app::form::trim_spaces(&value(add, ctl)).to_owned()).filter(|v| !v.is_empty())
    };
    let mut params = json!({"label": text(Ctl::Name)?, "host": read.host});
    if let Some(user) = text(Ctl::User) {
        params["user"] = json!(user);
    }
    if let Some(port) = text(Ctl::Port).and_then(|p| p.parse::<u16>().ok()) {
        params["port"] = json!(port);
    }
    if let Some(key) = key_path(add) {
        params["identity_file"] = json!(key);
    }
    if let Some(jump) = text(Ctl::Through) {
        params["proxy_jump"] = json!(jump);
    }
    if let Some(group) = text(Ctl::Group) {
        params["group"] = json!(group);
    }
    if let Some(label) = &add.draft.environment {
        params["environment"] = json!(label);
    }
    let mut tags = add.draft.tags.clone();
    if let Some(tag) = text(Ctl::Tags) {
        tags.push(tag);
    }
    if !tags.is_empty() {
        params["tags"] = json!(tags);
    }
    Some(params)
}

/// Why the form cannot be saved: the first field that is in the way, and its rule.
fn first_bad(add: &State) -> Option<(Ctl, String)> {
    let said = |ctl: Ctl, why: &str| Some((ctl, why.to_owned()));
    if let Some(Err(why)) = &add.read {
        return said(Ctl::Address, why);
    }
    if found(add).is_none() {
        return said(Ctl::Address, ADDRESS_NEEDED);
    }
    if value(add, Ctl::Name).trim().is_empty() {
        return said(Ctl::Name, NAME_NEEDED);
    }
    [Ctl::Port, Ctl::User, Ctl::Tags]
        .into_iter()
        .find_map(|ctl| Some((ctl, rule(add, ctl)?.to_owned())))
}

/// A save that is refused says why at the field: it is unfolded, gets the keyboard and is said.
fn say_why(app: &mut App) {
    let Some((ctl, why)) = first_bad(&app.cx.sheets.add) else {
        return;
    };
    let add = &mut app.cx.sheets.add;
    if matches!(ctl, Ctl::Port | Ctl::User | Ctl::Tags) {
        add.draft.more = true;
    } else if ctl == Ctl::Name {
        // No rule stands under this field, so the reason stands over the buttons.
        add.refusal = Some(why.clone());
    }
    add.caret = value(add, ctl).chars().count();
    super::focus(app, ctl);
    app.announce(why);
    app.force_dirty = true;
}

fn save(app: &mut App, connect: bool) {
    let Some(params) = params(&app.cx.sheets.add) else {
        return say_why(app);
    };
    // A key the address named is never dropped: it is chosen, or left to ssh in so many words.
    if relative_key(&app.cx.sheets.add) {
        app.cx.sheets.add.draft.more = true;
        app.announce(RELATIVE_KEY.to_owned());
        super::focus(app, Ctl::Key);
        app.force_dirty = true;
        return;
    }
    match view::panel_call(app, "host.add", params) {
        Ok(reply) => {
            let id = words(&reply["host_id"], 32);
            discard(app);
            view::host_saved(app, &id);
            if connect {
                view::connect_host(app, &id, How::NewTab);
            }
        }
        Err(e) => {
            let why = super::panels::plain(&e.message, 300);
            app.announce(why.clone());
            app.cx.sheets.add.refusal = Some(why);
        }
    }
    app.force_dirty = true;
}

fn add_tag(app: &mut App) {
    let add = &mut app.cx.sheets.add;
    if rule(add, Ctl::Tags).is_some() {
        return;
    }
    let tag = crate::app::form::trim_spaces(&add.draft.tag).to_owned();
    if !tag.is_empty()
        && !add
            .draft
            .tags
            .iter()
            .any(|t| t.to_lowercase() == tag.to_lowercase())
    {
        add.draft.tags.push(tag);
    }
    add.draft.tag.clear();
    add.caret = 0;
}

fn typed_field(add: &State, ctl: Option<Ctl>) -> Option<Ctl> {
    ctl.filter(|c| {
        matches!(
            c,
            Ctl::Address | Ctl::Name | Ctl::Port | Ctl::User | Ctl::Through | Ctl::Tags
        ) || (*c == Ctl::Group && add.draft.group_typed)
    })
}

pub(super) fn stops(app: &App) -> Vec<Ctl> {
    let add = &app.cx.sheets.add;
    let mut out = vec![Ctl::Address, Ctl::Name, Ctl::More];
    if add.draft.more {
        out.extend([
            Ctl::User,
            Ctl::Port,
            Ctl::Group,
            Ctl::Environment,
            Ctl::Key,
            Ctl::Through,
            Ctl::ThroughPick,
            Ctl::Tags,
        ]);
    }
    out.push(Ctl::Cancel);
    if !blocked(add) {
        out.extend([Ctl::Save, Ctl::SaveConnect]);
    }
    out
}

/// Puts the keyboard in a field, the caret at its end.
pub(super) fn press_field(app: &mut App, ctl: Ctl) {
    app.cx.sheets.add.caret = value(&app.cx.sheets.add, ctl).chars().count();
    super::focus(app, ctl);
}

fn environment_rows(app: &App) -> Vec<(String, Choice)> {
    let mut out: Vec<(String, Choice)> = view::labels(app)
        .iter()
        .map(|l| (l.display.clone(), Choice::Value(l.name.clone())))
        .collect();
    out.push((FROM_GROUP.to_owned(), Choice::None));
    out
}

fn open_list(app: &mut App, ctl: Ctl) {
    let rows: Vec<(String, Choice)> = match ctl {
        Ctl::Key => {
            let mut rows: Vec<_> = super::super::panel::keys(app)
                .iter()
                .map(|k| {
                    (
                        format!("{}, {}", fields::leaf(&k.path), k.state),
                        Choice::Value(k.path.clone()),
                    )
                })
                .collect();
            let left = super::super::panel::keys_left(app);
            if let Some(words) = fields::left_out_words(left) {
                rows.push((words, Choice::Note));
            }
            rows.push((DEFAULT_KEY.to_owned(), Choice::None));
            rows
        }
        Ctl::Environment => environment_rows(app),
        Ctl::Group => {
            let mut rows: Vec<_> = view::group_names(app)
                .into_iter()
                .map(|g| (g.clone(), Choice::Value(g)))
                .collect();
            rows.push((NEW_GROUP.to_owned(), Choice::New));
            rows.push(("None".to_owned(), Choice::None));
            rows
        }
        Ctl::ThroughPick => view::hosts(app)
            .iter()
            .filter(|h| !h.readdressed)
            .map(|h| {
                let hop = view::hop_of(app, h);
                (h.label.clone(), Choice::Value(hop))
            })
            .collect(),
        _ => return,
    };
    super::open_picker(app, ctl, rows, 0);
}

pub(super) fn chosen(app: &mut App, at: Ctl, choice: Choice) {
    if choice == Choice::Note {
        return;
    }
    let add = &mut app.cx.sheets.add;
    add.refusal = None;
    let picked = match &choice {
        Choice::Value(v) => Some(v.clone()),
        _ => None,
    };
    match at {
        Ctl::Key => add.draft.key = Some(picked),
        Ctl::Environment => add.draft.environment = picked,
        Ctl::Group => {
            add.draft.group_typed = choice == Choice::New;
            add.draft.group = picked.unwrap_or_default();
            add.caret = 0;
        }
        Ctl::ThroughPick => {
            if let Some(hop) = picked {
                let so_far = value(add, Ctl::Through);
                let hops: Vec<&str> = so_far.split(',').filter(|h| !h.is_empty()).collect();
                if !hops.contains(&hop.as_str()) {
                    let mut hops = hops;
                    hops.push(&hop);
                    add.draft.through = Some(hops.join(","));
                }
            }
        }
        _ => {}
    }
}

pub(super) fn activate(app: &mut App, ctl: Ctl) {
    match ctl {
        Ctl::More => app.cx.sheets.add.draft.more = !app.cx.sheets.add.draft.more,
        Ctl::Key | Ctl::Environment | Ctl::ThroughPick => open_list(app, ctl),
        Ctl::Group => {
            if app.cx.sheets.add.draft.group_typed {
                press_field(app, ctl);
            } else {
                open_list(app, ctl);
            }
        }
        Ctl::Cancel => {
            discard(app);
            view::back_to_list(app);
        }
        Ctl::Save => save(app, false),
        Ctl::SaveConnect => save(app, true),
        _ => {}
    }
}

/// What a typed field now holds.
fn put(app: &mut App, ctl: Ctl, text: String) {
    let add = &mut app.cx.sheets.add;
    add.refusal = None;
    match ctl {
        Ctl::Address => {
            add.note = None;
            add.draft.address = text;
            read(app);
        }
        Ctl::Name => add.draft.name = Some(text),
        Ctl::Port => add.draft.port = Some(text),
        Ctl::User => add.draft.user = Some(text),
        Ctl::Through => add.draft.through = Some(text),
        Ctl::Group => add.draft.group = text,
        Ctl::Tags => add.draft.tag = text,
        _ => {}
    }
}

pub(super) fn refuse(app: &mut App, why: &str) {
    app.cx.sheets.add.refusal = Some(why.to_owned());
}

pub(super) fn text(app: &mut App, line: &str) {
    let Some(ctl) = typed_field(&app.cx.sheets.add, app.cx.sheets.focus) else {
        return;
    };
    let add = &app.cx.sheets.add;
    let current = if add.selected == Some(ctl) {
        String::new()
    } else {
        value(add, ctl)
    };
    let mut chars: Vec<char> = current.chars().collect();
    let caret = add.caret.min(chars.len());
    // All of an insert or none of it: a cut line must never be saved.
    let fits = if ctl == Ctl::Address {
        current.len() + line.len() <= super::super::HOLD_MAX
    } else {
        chars.len() + line.chars().count() <= FIELD_MAX
    };
    if !fits {
        app.cx.sheets.add.refusal = Some(super::super::NOT_ADDED.to_owned());
        app.force_dirty = true;
        return;
    }
    let added: Vec<char> = line.chars().collect();
    app.cx.sheets.add.clear_selection();
    app.cx.sheets.add.caret = caret + added.len();
    chars.splice(caret..caret, added);
    let whole: String = chars.into_iter().collect();
    if ctl == Ctl::Tags && whole.contains(',') {
        let mut parts: Vec<&str> = whole.split(',').collect();
        let rest = parts.pop().unwrap_or("").to_owned();
        for part in parts {
            app.cx.sheets.add.draft.tag = part.to_owned();
            add_tag(app);
        }
        app.cx.sheets.add.caret = rest.chars().count();
        app.cx.sheets.add.draft.tag = rest;
    } else {
        put(app, ctl, whole);
    }
    app.force_dirty = true;
}

pub(super) fn key(app: &mut App, key: &WinitKey, typed: Option<&str>, chorded: bool) {
    let focus = app.cx.sheets.focus;
    let field = typed_field(&app.cx.sheets.add, focus);
    let WinitKey::Named(named) = key else {
        let primary = if cfg!(target_os = "macos") {
            app.modifiers.super_key()
        } else {
            app.modifiers.control_key()
        };
        if primary && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("a")) {
            let add = &mut app.cx.sheets.add;
            add.selected = field.filter(|ctl| !value(add, *ctl).is_empty());
        } else if !chorded && let Some(typed) = typed {
            app.cx_text(typed);
        }
        return;
    };
    // Return and Space act on nothing out of sight: the control is brought back first.
    let pressing = *named == NamedKey::Enter || *named == NamedKey::Space && field.is_none();
    if pressing && out_of_sight(app).is_some() {
        reveal(app);
        return;
    }
    match named {
        NamedKey::Escape => dismiss(app),
        NamedKey::Enter => match focus {
            // A control that opens or chooses something does that; only the text fields and
            // Save and Connect save the host and connect.
            Some(
                ctl @ (Ctl::Cancel | Ctl::More | Ctl::Key | Ctl::Environment | Ctl::ThroughPick),
            ) => {
                activate(app, ctl);
            }
            Some(Ctl::Group) if !app.cx.sheets.add.draft.group_typed => activate(app, Ctl::Group),
            Some(Ctl::Save) => save(app, false),
            Some(Ctl::Tags) if !app.cx.sheets.add.draft.tag.trim().is_empty() => add_tag(app),
            _ => save(app, true),
        },
        NamedKey::Space if field.is_some() => {
            if let Some(typed) = typed {
                app.cx_text(typed);
            }
        }
        NamedKey::Space => {
            if let Some(ctl) = focus {
                activate(app, ctl);
            }
        }
        NamedKey::ArrowDown => match focus {
            Some(ctl @ (Ctl::Key | Ctl::Environment | Ctl::Group | Ctl::ThroughPick)) => {
                open_list(app, ctl);
            }
            _ => scroll(app, 40.0),
        },
        NamedKey::ArrowUp => scroll(app, -40.0),
        NamedKey::Backspace | NamedKey::Delete => {
            let Some(ctl) = field else {
                return;
            };
            if app.cx.sheets.add.selected == Some(ctl) {
                app.cx.sheets.add.clear_selection();
                app.cx.sheets.add.caret = 0;
                put(app, ctl, String::new());
                return;
            }
            let add = &app.cx.sheets.add;
            let mut chars: Vec<char> = value(add, ctl).chars().collect();
            let mut caret = add.caret.min(chars.len());
            if ctl == Ctl::Tags && chars.is_empty() && *named == NamedKey::Backspace {
                if !app.cx.held_key {
                    app.cx.sheets.add.draft.tags.pop();
                }
                return;
            }
            if *named == NamedKey::Backspace {
                if caret == 0 {
                    return;
                }
                caret -= 1;
            }
            if caret >= chars.len() {
                return;
            }
            chars.remove(caret);
            app.cx.sheets.add.caret = caret;
            put(app, ctl, chars.into_iter().collect());
        }
        NamedKey::ArrowLeft | NamedKey::ArrowRight => {
            if let Some(ctl) = field {
                let add = &mut app.cx.sheets.add;
                let length = value(add, ctl).chars().count();
                let caret = add.caret.min(length);
                let selected = add.selected == Some(ctl);
                add.clear_selection();
                add.caret = match (*named == NamedKey::ArrowRight, selected) {
                    (true, true) => length,
                    (false, true) => 0,
                    (true, false) => (caret + 1).min(length),
                    (false, false) => caret.saturating_sub(1),
                };
            }
        }
        NamedKey::Home => {
            app.cx.sheets.add.clear_selection();
            app.cx.sheets.add.caret = 0;
        }
        NamedKey::End => {
            app.cx.sheets.add.clear_selection();
            if let Some(ctl) = field {
                app.cx.sheets.add.caret = value(&app.cx.sheets.add, ctl).chars().count();
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- layout

const SIDE: f32 = 18.0;
const BOX: f32 = 34.0;
const CAP: f32 = 23.0;
const GAP: f32 = 12.0;
const HELP: f32 = 17.0;
const HEAD: f32 = 50.0;

fn footer_height(add: &State, width: f32) -> f32 {
    let refusal = add.refusal.as_ref().map_or(0.0, |why| {
        super::wrap(why, width - 2.0 * SIDE - 20.0, 12.0, Weight::Regular).len() as f32 * HELP + 8.0
    });
    57.0 + refusal
}

fn body_of(add: &State, [x, y, w, h]: UiRect) -> UiRect {
    [x, y + HEAD, w, (h - HEAD - footer_height(add, w)).max(0.0)]
}

/// Whether a control of the body at `rect` can be seen and pressed.
fn shows(body: UiRect, [_, y, _, h]: UiRect) -> bool {
    let mid = y + h * 0.5;
    mid >= body[1] && mid <= body[1] + body[3]
}

/// The control with the keyboard, when scrolling has taken it out of sight. The footer's
/// buttons stay put.
pub(in crate::app::cx) fn out_of_sight(app: &App) -> Option<Ctl> {
    let (rect, focus) = (view::panel_rect(app)?, app.cx.sheets.focus?);
    if !shown(app) || matches!(focus, Ctl::Cancel | Ctl::Save | Ctl::SaveConnect) {
        return None;
    }
    let body = body_of(&app.cx.sheets.add, rect);
    let (hits, _, _) = layout_all(app, None, rect);
    let (at, _) = hits.iter().find(|(_, c)| *c == focus)?;
    (!shows(body, *at)).then_some(focus)
}

pub(super) fn hits(app: &App) -> Vec<(UiRect, Ctl)> {
    view::panel_rect(app).map_or_else(Vec::new, |rect| layout(app, None, rect).0)
}

pub(super) fn scroll(app: &mut App, by: f32) {
    let Some(rect) = view::panel_rect(app) else {
        return;
    };
    let height = layout(app, None, rect).1;
    let room = body_of(&app.cx.sheets.add, rect)[3];
    let add = &mut app.cx.sheets.add;
    add.scroll = (add.scroll + by).clamp(0.0, (height - room).max(0.0));
    app.force_dirty = true;
}

/// Scrolls as little as needed for the control with the keyboard to show.
pub(super) fn reveal(app: &mut App) {
    if !shown(app) {
        return;
    }
    let (Some(rect), Some(focus)) = (view::panel_rect(app), app.cx.sheets.focus) else {
        return;
    };
    let body = body_of(&app.cx.sheets.add, rect);
    let (hits, _, _) = layout_all(app, None, rect);
    let Some((at, _)) = hits.iter().find(|(_, c)| *c == focus) else {
        return;
    };
    if matches!(focus, Ctl::Cancel | Ctl::Save | Ctl::SaveConnect) {
        return;
    }
    let above = body[1] + CAP - at[1];
    let below = at[1] + at[3] + 8.0 - (body[1] + body[3]);
    if above > 0.0 {
        scroll(app, -above);
    } else if below > 0.0 {
        scroll(app, below);
    }
}

fn caption(pen: &mut Pen<'_>, [x, y, w]: [f32; 3], text: &str) {
    let second = pen.second();
    pen.text([x, y, w, HELP], text, 12.0, second, Weight::Semibold);
}

/// A box that is typed into, with the caret while it has the keyboard.
fn entry(app: &App, pen: &mut Pen<'_>, ctl: Ctl, rect: UiRect, placeholder: &str) {
    let add = &app.cx.sheets.add;
    let here = view::focus(app) == Column::Panel
        && app.cx.sheets.focus == Some(ctl)
        && app.cx.sheets.picker.is_none();
    let invalid =
        rule(add, ctl).is_some() || (ctl == Ctl::Address && matches!(add.read, Some(Err(_))));
    pen.ground(ctl, rect, here, invalid);
    let [x, y, w, _] = rect;
    let line = [x + 11.0, y + 8.0, (w - 22.0).max(0.0), 18.0];
    let mono = matches!(ctl, Ctl::Address | Ctl::Port | Ctl::User | Ctl::Through);
    let size = if mono { 12.5 } else { 13.0 };
    let value = value(add, ctl);
    if value.is_empty() && !placeholder.is_empty() {
        let faint = tokens::text_tertiary(pen.colors.dark);
        let inset = if here { 3.0 } else { 0.0 };
        pen.cut(
            [line[0] + inset, line[1], line[2] - inset, line[3]],
            placeholder,
            size,
            faint,
            Weight::Regular,
        );
        if !here {
            return;
        }
    }
    let selected = here && add.selected == Some(ctl) && !value.is_empty();
    let composing = here && !app.preedit.is_empty();
    let caret = if selected {
        0
    } else {
        add.caret.min(value.chars().count())
    };
    if selected && !composing {
        let fill = tokens::accent_tint(tokens::popover_fill(pen.colors.dark), pen.colors.accent);
        pen.fill(line, 3.0, fill);
    }
    let text = if selected && composing {
        app.preedit.clone()
    } else if composing {
        let mut chars: Vec<char> = value.chars().collect();
        chars.splice(caret..caret, app.preedit.chars());
        chars.into_iter().collect()
    } else {
        value
    };
    let color = pen.colors.text;
    if let Some(scene) = pen.scene.as_deref_mut() {
        scene.text(UiText {
            rect: line,
            text,
            color,
            size,
            mono,
            caret: here && (!selected || composing),
            caret_index: here.then_some(caret + app.preedit.chars().count()),
            ellipsize_start: here,
            clip: Some(line),
            ..UiText::default()
        });
    }
}

/// A box whose value is chosen from a list.
fn pick(app: &App, pen: &mut Pen<'_>, ctl: Ctl, rect: UiRect, text: &str, mono: bool) {
    let here = view::focus(app) == Column::Panel && app.cx.sheets.focus == Some(ctl);
    pen.ground(ctl, rect, here, false);
    let [x, y, w, h] = rect;
    let second = pen.second();
    pen.icon([x + w - 17.0, y + h * 0.5], Icon::ChevronDown, second);
    let size = if mono { 12.5 } else { 13.0 };
    let color = pen.colors.text;
    let shown = kit::fit_end(text, size, Weight::Regular, w - 42.0);
    if let Some(scene) = pen.scene.as_deref_mut() {
        scene.text(UiText {
            rect: [x + 11.0, y + 8.0, (w - 40.0).max(0.0), 18.0],
            text: shown,
            color,
            size,
            mono,
            ..UiText::default()
        });
    }
}

/// The read-back row: a check and the sentence with the values bold, wrapped. Returns height.
fn read_back(pen: &mut Pen<'_>, [x, y, w]: [f32; 3], read: &Read) -> f32 {
    let (left, room) = (x + 33.0, (w - 44.0).max(20.0));
    // Words with their weight, wrapped.
    let mut lines: Vec<Vec<(String, bool, f32)>> = vec![Vec::new()];
    let mut at = 0.0;
    for (text, bold) in read.sentence() {
        let weight = if bold {
            Weight::Semibold
        } else {
            Weight::Regular
        };
        for word in text.split_inclusive(' ') {
            let width = kit::text_width_w(word, 12.0, weight) - 0.5;
            if at > 0.0 && at + width > room {
                lines.push(Vec::new());
                at = 0.0;
            }
            let word = if width > room {
                kit::fit_end(word, 12.0, weight, room)
            } else {
                word.to_owned()
            };
            at += width;
            if let Some(line) = lines.last_mut() {
                match line.last_mut() {
                    Some(last) if last.1 == bold => {
                        last.0.push_str(&word);
                        last.2 += width;
                    }
                    _ => line.push((word, bold, width)),
                }
            }
        }
    }
    let height = lines.len() as f32 * HELP + 18.0;
    pen.fill([x, y, w, height], 9.0, tokens::tray(pen.colors.dark));
    let ok = pen
        .colors
        .status_color(crate::app::appearance::Status::Succeeded);
    pen.check([x + 18.0, y + 17.0], ok);
    let color = pen.colors.text;
    for (i, line) in lines.into_iter().enumerate() {
        let mut across = left;
        for (text, bold, width) in line {
            let weight = if bold {
                Weight::Semibold
            } else {
                Weight::Regular
            };
            pen.text(
                [across, y + 9.0 + i as f32 * HELP, width + 6.0, HELP],
                &text,
                12.0,
                color,
                weight,
            );
            across += width;
        }
    }
    height
}

/// Everything that scrolls, from `y` down; returns its height.
fn details(app: &App, pen: &mut Pen<'_>, [x, y, w]: [f32; 3]) -> f32 {
    let add = &app.cx.sheets.add;
    let second = pen.second();
    let mut at = y;
    caption(pen, [x, at, w], Field::Address.label());
    at += CAP;
    entry(app, pen, Ctl::Address, [x, at, w, BOX], "");
    at += BOX + 6.0;
    if let Some(Err(why)) = &add.read {
        at += pen.warning([x, at, w], why) + 4.0;
    }
    at += pen.para([x, at, w], ADDRESS_HELP, 12.0, second) + GAP;
    if let Some(read) = found(add) {
        at += read_back(pen, [x, at, w], read) + 6.0;
        for line in read.not_saved() {
            at += pen.para([x, at, w], &line, 12.0, second);
        }
        at += GAP - 6.0;
    }
    if let Some(why) = add.note {
        at += pen.para([x, at, w], why, 12.0, second) + GAP;
    }
    caption(pen, [x, at, w], "Name");
    at += CAP;
    entry(app, pen, Ctl::Name, [x, at, w, BOX], "");
    at += BOX;
    if add.draft.name.is_none() && found(add).is_some() {
        at += 6.0;
        at += pen.para([x, at, w], NAME_HELP, 12.0, second);
    }
    at += GAP;
    let row = [x, at, w, 30.0];
    pen.hits.push((row, Ctl::More));
    let chevron = if add.draft.more {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    pen.icon([x + 7.0, at + 15.0], chevron, second);
    let ink = pen.colors.text;
    pen.cut(
        [x + 20.0, at + 6.0, w - 20.0, 18.0],
        DISCLOSURE,
        13.0,
        ink,
        Weight::Medium,
    );
    if pen.ring == Some(Ctl::More) {
        let colors = pen.colors;
        if let Some(scene) = pen.scene.as_deref_mut() {
            kit::focus_ring(scene, row, colors);
        }
    }
    at += 30.0;
    // A relative key is said even while its field is folded away.
    if relative_key(add) && !add.draft.more {
        at += 6.0;
        at += pen.para([x, at, w], RELATIVE_KEY, 12.0, second);
    }
    if !add.draft.more {
        return at + 8.0 - y;
    }
    at += GAP;
    let port = 72.0;
    let user = w - port - 8.0;
    caption(pen, [x, at, user], Field::User.label());
    caption(pen, [x + user + 8.0, at, port], Field::Port.label());
    at += CAP;
    entry(
        app,
        pen,
        Ctl::User,
        [x, at, user, BOX],
        "From your SSH config",
    );
    entry(app, pen, Ctl::Port, [x + user + 8.0, at, port, BOX], "22");
    at += BOX;
    for ctl in [Ctl::User, Ctl::Port] {
        if let Some(why) = rule(add, ctl) {
            at += 6.0;
            at += pen.warning([x, at, w], why);
        }
    }
    at += GAP;
    let half = (w - 8.0) * 0.5;
    caption(pen, [x, at, half], Field::Group.label());
    caption(pen, [x + half + 8.0, at, half], Field::Environment.label());
    at += CAP;
    if add.draft.group_typed {
        entry(app, pen, Ctl::Group, [x, at, half, BOX], "Group name");
    } else {
        let group = if add.draft.group.is_empty() {
            "None"
        } else {
            &add.draft.group
        };
        pick(app, pen, Ctl::Group, [x, at, half, BOX], group, false);
    }
    let label = environment_rows(app)
        .into_iter()
        .find(|(_, c)| match &add.draft.environment {
            Some(name) => matches!(c, Choice::Value(v) if v == name),
            None => *c == Choice::None,
        })
        .map(|(words, _)| words)
        .unwrap_or_default();
    pick(
        app,
        pen,
        Ctl::Environment,
        [x + half + 8.0, at, half, BOX],
        &label,
        false,
    );
    at += BOX + GAP;
    caption(pen, [x, at, w], Field::Key.label());
    at += CAP;
    let key = key_path(add);
    let name = match &key {
        Some(path) => fields::leaf(path).to_owned(),
        None if relative_key(add) => String::new(),
        None => DEFAULT_KEY.to_owned(),
    };
    pick(app, pen, Ctl::Key, [x, at, w, BOX], &name, key.is_some());
    at += BOX;
    if relative_key(add) {
        at += 6.0;
        at += pen.para([x, at, w], RELATIVE_KEY, 12.0, second);
    }
    at += GAP;
    caption(pen, [x, at, w], Field::Through.label());
    at += CAP;
    entry(app, pen, Ctl::Through, [x, at, w - 40.0, BOX], "");
    pick(
        app,
        pen,
        Ctl::ThroughPick,
        [x + w - 34.0, at, 34.0, BOX],
        "",
        false,
    );
    at += BOX + GAP;
    caption(pen, [x, at, w], Field::Tags.label());
    at += CAP;
    if !add.draft.tags.is_empty() {
        let mut across = x;
        for tag in &add.draft.tags {
            let width = (kit::text_width(tag, 11.5) + 16.0).min(w);
            if across > x && across + width > x + w {
                across = x;
                at += 26.0;
            }
            pen.fill(
                [across, at, width, 22.0],
                6.0,
                tokens::field(pen.colors.dark),
            );
            pen.cut(
                [across + 8.0, at + 3.0, width - 12.0, HELP],
                tag,
                11.5,
                second,
                Weight::Regular,
            );
            across += width + 4.0;
        }
        at += 28.0;
    }
    entry(app, pen, Ctl::Tags, [x, at, w, BOX], "");
    at += BOX;
    if let Some(why) = rule(add, Ctl::Tags) {
        at += 6.0;
        at += pen.warning([x, at, w], why);
    }
    at + 8.0 - y
}

/// Lays the form out, with every control where it is, clipped or not; and the body's height.
/// The form drawn and measured, with every control's place, the clipped ones too, so that the
/// keyboard finds them. The count is of those that scroll.
fn layout_all(
    app: &App,
    scene: Option<&mut UiScene>,
    rect: UiRect,
) -> (Vec<(UiRect, Ctl)>, f32, usize) {
    let add = &app.cx.sheets.add;
    let mut pen = Pen::new(app, scene);
    if !(view::ring(app) && view::focus(app) == Column::Panel) {
        pen.ring = None;
    }
    let [x, y, w, h] = rect;
    let body = body_of(add, rect);
    let start = pen.scene.as_deref().map_or(0, UiScene::len);
    let height = details(
        app,
        &mut pen,
        [x + SIDE, body[1] - add.scroll, w - 2.0 * SIDE],
    );
    if let Some(scene) = pen.scene.as_deref_mut() {
        scene.clip_rows_from(start, [x, body[1] - 4.0, w, body[3] + 4.0]);
    }
    let in_body = pen.hits.len();
    let ink = pen.colors.text;
    pen.text(
        [x + SIDE, y + 18.0, w - 2.0 * SIDE, 20.0],
        TITLE,
        16.0,
        ink,
        Weight::Semibold,
    );
    let top = y + h - footer_height(add, w);
    pen.hline(x, top, w);
    let mut row = top + 13.0;
    if let Some(why) = &add.refusal {
        row += pen.warning([x + SIDE, row, w - 2.0 * SIDE], why) + 8.0;
    }
    let cancel = [
        x + SIDE - 8.0,
        row,
        kit::button_width(CANCEL, None, false) - 10.0,
        32.0,
    ];
    pen.button(Ctl::Cancel, cancel, CANCEL, ButtonKind::Plain, false);
    let connect = format!("{SAVE_CONNECT} {}", kit::format_chord("enter", kit::MAC));
    let wide = kit::button_width(&connect, None, false);
    let right = x + w - SIDE;
    let blocked = blocked(add);
    let primary = [right - wide, row, wide, 32.0];
    pen.button(
        Ctl::SaveConnect,
        primary,
        &connect,
        ButtonKind::Primary,
        blocked,
    );
    let narrow = kit::button_width(SAVE, None, false);
    pen.button(
        Ctl::Save,
        [primary[0] - 8.0 - narrow, row, narrow, 32.0],
        SAVE,
        ButtonKind::Secondary,
        blocked,
    );
    (pen.hits, height, in_body)
}

pub(super) fn layout(
    app: &App,
    scene: Option<&mut UiScene>,
    rect: UiRect,
) -> (Vec<(UiRect, Ctl)>, f32) {
    let body = body_of(&app.cx.sheets.add, rect);
    let (all, height, in_body) = layout_all(app, scene, rect);
    // The clipped part of the body takes no press.
    let pressable = all
        .into_iter()
        .enumerate()
        .filter(|(i, (r, _))| *i >= in_body || shows(body, *r))
        .map(|(_, hit)| hit)
        .collect();
    (pressable, height)
}

pub(super) fn lines(app: &App) -> Vec<(Option<Ctl>, String)> {
    let add = &app.cx.sheets.add;
    let mut out = vec![(None, format!("{TITLE}, heading"))];
    let field = |ctl: Ctl, label: &str| {
        let value = value(add, ctl);
        let value = if value.is_empty() { "empty" } else { &value };
        match rule(add, ctl) {
            Some(why) => (Some(ctl), format!("{label}, invalid. {why}")),
            None => (Some(ctl), format!("{label}, {value}, text field")),
        }
    };
    match &add.read {
        // An address Core refused may hold a password: it is not read out.
        Some(Err(why)) => {
            out.push((Some(Ctl::Address), format!("Address, invalid. {why}")));
        }
        _ => out.push(field(Ctl::Address, Field::Address.label())),
    }
    out.push((None, ADDRESS_HELP.to_owned()));
    if let Some(read) = found(add) {
        out.push((None, read.sentence().into_iter().map(|(s, _)| s).collect()));
        out.extend(read.not_saved().into_iter().map(|line| (None, line)));
    }
    out.extend(add.note.map(|why| (None, why.to_owned())));
    out.push(field(Ctl::Name, "Name"));
    if add.draft.name.is_none() && found(add).is_some() {
        out.push((None, NAME_HELP.to_owned()));
    }
    let state = if add.draft.more {
        "expanded"
    } else {
        "collapsed"
    };
    out.push((Some(Ctl::More), format!("{DISCLOSURE}, {state}")));
    if relative_key(add) {
        out.push((None, RELATIVE_KEY.to_owned()));
    }
    if add.draft.more {
        out.push(field(Ctl::User, Field::User.label()));
        out.push(field(Ctl::Port, Field::Port.label()));
        let group = if add.draft.group.is_empty() {
            "None"
        } else {
            &add.draft.group
        };
        out.push((Some(Ctl::Group), format!("Group, {group}")));
        let environment = add.draft.environment.as_deref().unwrap_or(FROM_GROUP);
        out.push((
            Some(Ctl::Environment),
            format!("Environment, {environment}"),
        ));
        let key = key_path(add);
        let key = key.as_deref().map_or(DEFAULT_KEY, fields::leaf);
        out.push((Some(Ctl::Key), format!("Key, {key}")));
        out.push(field(Ctl::Through, Field::Through.label()));
        out.push((
            Some(Ctl::ThroughPick),
            "Choose a saved host, menu button".to_owned(),
        ));
        for tag in &add.draft.tags {
            out.push((None, format!("Tag {tag}")));
        }
        out.push(field(Ctl::Tags, Field::Tags.label()));
    }
    if let Some(why) = &add.refusal {
        out.push((None, why.clone()));
    }
    out.push((Some(Ctl::Cancel), format!("{CANCEL}, button")));
    let dim = if blocked(add) { ", dimmed" } else { "" };
    out.push((Some(Ctl::Save), format!("{SAVE}, button{dim}")));
    out.push((
        Some(Ctl::SaveConnect),
        format!("{SAVE_CONNECT}, button{dim}"),
    ));
    out
}

/// Whether `More` is unfolded, for the wheel table.
#[cfg(test)]
pub(in crate::app::cx) fn unfolded(app: &App) -> bool {
    app.cx.sheets.add.draft.more
}

#[cfg(test)]
pub(in crate::app::cx) fn unfold(app: &mut App) {
    app.cx.sheets.add.draft.more = true;
}
