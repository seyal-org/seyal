//! The menus of the Connections view (`···`, a group's, the narrow rail), the questions it asks
//! (the group and label of several hosts, a group's new name, forgetting typed hosts). A host's
//! own menu is the panel's (`panel_menu.rs`).

use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::super::hosts::Host;
use super::rail::{self, Entry};
use super::{
    App, Frame, Overlay, Page, UiRect, UiScene, call, cards, contains, list, panel, read_hosts,
    read_labels, refused,
};
use crate::app::appearance::ChromeColors;
use crate::app::confirm::{Confirm, Rich};
use crate::app::form::{Choice, Control, Field, Form};
use crate::app::kit::{self, Leading, RowSpec, RowState};
use crate::app::menu_glyphs::Glyph;
use crate::app::tokens;

pub(super) const IMPORT: &str = "Save Hosts from SSH Config\u{2026}";
pub(super) const EXPORT: &str = "Export as SSH Config\u{2026}";
pub(super) const CHOOSE: &str = "Choose SSH Config File\u{2026}";
pub(super) const LABELS: &str = "Environment Labels\u{2026}";
pub(super) const RENAME: &str = "Rename Group\u{2026}";
pub(super) const SETTINGS: &str = "Settings";
const NONE_LABEL: &str = "None (use the group\u{2019}s)";

/// The names the view's forms and cards submit under; they are not Core's.
pub(super) const SET_GROUP: &str = "cx.view.group";
pub(super) const SET_LABEL: &str = "cx.view.label";
const RENAME_GROUP: &str = "cx.view.rename";

/// The narrowest a menu is.
const MENU_W: f32 = 280.0;
const ITEM: f32 = 34.0;
const CAPTION: f32 = 28.0;
const PAD: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuKind {
    More,
    /// The rail, where there is no room for it.
    Pages,
    Group(String),
    /// Several hosts selected together.
    Selection(Vec<String>),
    /// A typed host that is remembered.
    Typed(String),
}

/// The open menu.
#[derive(Clone, Debug)]
pub(super) struct Menu {
    pub kind: MenuKind,
    /// The lit row; none when a press opened the menu and nothing has moved since.
    pub at: Option<usize>,
    /// Where the pointer asked for it.
    point: Option<[f32; 2]>,
    /// The first row that shows, where they do not all fit.
    first: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Act {
    Import,
    Export,
    Choose,
    Labels,
    Rename(String),
    /// `Protected by the … label`, with its link to Settings.
    Protected,
    Page(Page),
    Group,
    Label,
    Save(String),
    Remove(String),
}

pub(super) struct Item {
    pub title: String,
    pub hint: Option<String>,
    glyph: Glyph,
    pub act: Act,
}

fn item(title: impl Into<String>, hint: Option<String>, glyph: Glyph, act: Act) -> Item {
    Item {
        title: title.into(),
        hint,
        glyph,
        act,
    }
}

/// The name of the group `key` as its hosts write it.
fn group_name(app: &App, key: &str) -> Option<String> {
    app.cx
        .view
        .data
        .hosts
        .iter()
        .filter_map(|h| h.group.as_deref())
        .find(|g| g.to_lowercase() == key)
        .map(str::to_owned)
}

pub(super) fn items(app: &App, kind: &MenuKind) -> Vec<Item> {
    match kind {
        MenuKind::More => vec![
            item(
                IMPORT,
                app.cx.view.data.unsaved.map(|n| format!("{n} unsaved")),
                Glyph::Download,
                Act::Import,
            ),
            item(EXPORT, None, Glyph::Upload, Act::Export),
            item(CHOOSE, None, Glyph::Lines, Act::Choose),
            item(LABELS, Some(SETTINGS.to_owned()), Glyph::Info, Act::Labels),
        ],
        MenuKind::Pages => rail::entries(app)
            .into_iter()
            .filter_map(|e| match e {
                Entry::Section { page, .. } if !page.lists_hosts() => None,
                Entry::Section {
                    page,
                    title,
                    glyph,
                    count,
                    ..
                } => Some(item(
                    title,
                    count.map(|n| n.to_string()),
                    glyph,
                    Act::Page(page),
                )),
                _ => None,
            })
            .collect(),
        MenuKind::Selection(ids) if *ids == app.cx.view.marked => vec![
            item(list::GROUP_BUTTON, None, Glyph::Folder, Act::Group),
            item(list::LABEL_BUTTON, None, Glyph::Lock, Act::Label),
        ],
        MenuKind::Typed(id) if app.cx.view.data.typed.iter().any(|t| t.id == *id) => vec![
            item(list::SAVE_AS, None, Glyph::Servers, Act::Save(id.clone())),
            item(list::REMOVE, None, Glyph::Trash, Act::Remove(id.clone())),
        ],
        MenuKind::Selection(_) | MenuKind::Typed(_) => Vec::new(),
        MenuKind::Group(key) => {
            if key.is_empty() || key == list::OPEN_NOW {
                return Vec::new();
            }
            let mut out = vec![item(RENAME, None, Glyph::Pen, Act::Rename(key.clone()))];
            let members: Vec<&Host> = app
                .cx
                .view
                .data
                .hosts
                .iter()
                .filter(|h| list::group_key(h.group.as_deref()) == *key)
                .collect();
            if let Some(label) = list::protected_by(app, key, &members) {
                out.push(item(
                    format!("Protected by the {label} label"),
                    Some(SETTINGS.to_owned()),
                    Glyph::Lock,
                    Act::Protected,
                ));
            }
            out
        }
    }
}

pub(super) fn caption(app: &App, kind: &MenuKind) -> Option<String> {
    match kind {
        MenuKind::Group(key) => group_name(app, key),
        _ => None,
    }
}

pub(super) fn open(app: &mut App, kind: MenuKind, point: Option<[f32; 2]>) {
    if items(app, &kind).is_empty() {
        return;
    }
    let at = match &kind {
        MenuKind::Pages => items(app, &kind)
            .iter()
            .position(|i| i.act == Act::Page(app.cx.view.page.clone()))
            .unwrap_or(0),
        _ => 0,
    };
    // How many hosts of the config are not saved: a local dry run, asked when the menu opens.
    if kind == MenuKind::More {
        let n = super::super::requests::next();
        app.cx.view.awaiting_config = Some(n);
        app.cx.view.data.unsaved = None;
        super::super::config_pages::start(app, "view", n, None, None, true);
    }
    app.cx.view.menu = Some(Menu {
        kind,
        at: Some(at),
        point,
        first: 0,
    });
    reveal(app);
}

/// What the lit row does, by which it is found again when the rows change by themselves.
pub(super) fn lit(app: &App) -> Option<Act> {
    let menu = app.cx.view.menu.as_ref()?;
    let at = menu.at?;
    items(app, &menu.kind)
        .into_iter()
        .nth(at)
        .map(|item| item.act)
}

/// Lights the row that does `act` where it is now; none when it is gone.
pub(super) fn relight(app: &mut App, act: Option<Act>) {
    let Some(kind) = app.cx.view.menu.as_ref().map(|m| m.kind.clone()) else {
        return;
    };
    let at = act.and_then(|act| items(app, &kind).iter().position(|i| i.act == act));
    if let Some(menu) = app.cx.view.menu.as_mut() {
        menu.at = at;
    }
    reveal(app);
}

/// Scrolls as little as needed for the lit row to show.
fn reveal(app: &mut App) {
    let Some((_, rows)) = placed(app, &super::frame(app)) else {
        return;
    };
    let Some(kind) = app.cx.view.menu.as_ref().map(|m| m.kind.clone()) else {
        return;
    };
    let count = items(app, &kind).len();
    if let Some(menu) = app.cx.view.menu.as_mut()
        && let Some(at) = menu.at
    {
        menu.first = kit::keep_in_view(menu.first, at, count, rows.len());
    }
}

/// The wheel over an open menu: whole rows.
pub(super) fn scroll(app: &mut App, by: isize) {
    let Some((_, rows)) = placed(app, &super::frame(app)) else {
        return;
    };
    let Some(kind) = app.cx.view.menu.as_ref().map(|m| m.kind.clone()) else {
        return;
    };
    let count = items(app, &kind).len();
    let point = app.logical_pointer();
    let under = rows.iter().position(|r| contains(*r, point));
    if let Some(menu) = app.cx.view.menu.as_mut() {
        menu.first = kit::wheel_window(menu.first, count, rows.len(), by);
        let (first, shown) = (menu.first, rows.len());
        let under = under.map(|at| first + at);
        // A menu with no lit row has none for Return: it lights only what the pointer is on.
        menu.at = match menu.at {
            Some(at) => Some(kit::lit_after_wheel(at, first, shown, under)),
            None => under,
        };
    }
}

/// ⌘K: the menu of what the cursor is on.
pub(super) fn open_for_cursor(app: &mut App) {
    if !app.cx.view.marked.is_empty() {
        let ids = app.cx.view.marked.clone();
        return open(app, MenuKind::Selection(ids), None);
    }
    match list::cursor(app) {
        Some(list::Cursor::Typed(id)) => open(app, MenuKind::Typed(id), None),
        Some(list::Cursor::Header(key)) => open(app, MenuKind::Group(key), None),
        Some(list::Cursor::Host(id)) => panel::open_host_menu(app, &id, None),
        _ => {}
    }
}

// ---------------------------------------------------------------- drawing and input of a menu

/// The menu's surface and the rectangles of the rows that show.
fn placed(app: &App, frame: &Frame) -> Option<(UiRect, Vec<UiRect>)> {
    let menu = app.cx.view.menu.as_ref()?;
    let count = items(app, &menu.kind).len();
    let head = if caption(app, &menu.kind).is_some() {
        CAPTION
    } else {
        0.0
    };
    let [x, y, w, h] = frame.view;
    // As wide as its longest row: the icon, the words, the hint and the row's paddings.
    let wanted = items(app, &menu.kind)
        .iter()
        .map(|item| {
            let hint = item
                .hint
                .as_ref()
                .map_or(0.0, |h| kit::text_width(h, 12.0) + 22.0);
            kit::text_width_w(&item.title, 13.0, kit::Weight::Medium) + hint + 68.0 + 2.0 * PAD
        })
        .fold(MENU_W, f32::max);
    let width = wanted.min(w - 2.0 * PAD);
    let tall = head + count as f32 * ITEM + 2.0 * PAD;
    let [ax, ay] = menu.point.unwrap_or_else(|| {
        let head = rail::head(app, frame);
        match &menu.kind {
            MenuKind::More => [head.more[0] + head.more[2] - width, head.more[1] + 32.0],
            MenuKind::Pages => head
                .page_menu
                .map_or([x + PAD, y + 44.0], |r| [r[0], r[1] + r[3] + 4.0]),
            _ => [frame.list[0] + 24.0, frame.list[1] + 24.0],
        }
    });
    let left = ax.clamp(x + PAD, (x + w - width - PAD).max(x + PAD));
    let top = ay.clamp(y + PAD, (y + h - tall - PAD).max(y + PAD));
    let surface = [left, top, width, tall.min(h - 2.0 * PAD)];
    let fit = ((surface[3] - head - 2.0 * PAD) / ITEM).floor().max(1.0) as usize;
    let rows = (0..count.min(fit))
        .map(|i| {
            [
                left + PAD,
                top + PAD + head + i as f32 * ITEM,
                width - 2.0 * PAD,
                ITEM,
            ]
        })
        .collect();
    Some((surface, rows))
}

pub(super) fn draw(app: &App, scene: &mut UiScene, frame: &Frame, colors: ChromeColors) {
    let Some(menu) = app.cx.view.menu.as_ref() else {
        return;
    };
    let Some((surface, rows)) = placed(app, frame) else {
        return;
    };
    kit::popover_surface(scene, surface, kit::Radius::Popover, colors);
    if let Some(title) = caption(app, &menu.kind) {
        list::words(
            scene,
            [
                surface[0] + PAD + 10.0,
                surface[1] + PAD + 5.0,
                surface[2] - 40.0,
                18.0,
            ],
            kit::fit_end(&title, 12.0, kit::Weight::Semibold, surface[2] - 40.0),
            12.0,
            tokens::text_secondary(colors.dark),
            kit::Weight::Semibold,
        );
    }
    let start = scene.len();
    let all = items(app, &menu.kind);
    let (first, shown) = (first_row(menu, all.len(), rows.len()), rows.len());
    for ((i, item), rect) in all.iter().enumerate().skip(first).zip(rows.clone()) {
        let mut spec = RowSpec::new(&item.title);
        spec.hint = item.hint.as_deref();
        spec.leading = Leading::Glyph(item.glyph);
        let state = if menu.at == Some(i) {
            RowState::Selected
        } else {
            RowState::Normal
        };
        kit::menu_row(scene, rect, &spec, state, colors);
    }
    scene.clip_from(start, surface);
    if let (Some(top), Some(end)) = (rows.first(), rows.last()) {
        let area = [top[0], top[1], top[2], end[1] + end[3] - top[1]];
        kit::scroll_affordance(scene, area, first, shown, all.len(), colors.surface, colors);
    }
}

/// The first row that shows of `count`, where `fit` do.
fn first_row(menu: &Menu, count: usize, fit: usize) -> usize {
    menu.first.min(count.saturating_sub(fit))
}

fn close(app: &mut App) {
    app.cx.view.menu = None;
}

fn choose(app: &mut App, act: Act) {
    close(app);
    match act {
        Act::Page(page) => {
            super::set_page(app, page);
            app.cx.view.focus = super::Column::List;
        }
        Act::Import => cards::import::open_import(app),
        Act::Export => {
            let ids = app.cx.view.marked.clone();
            cards::import::open_export(app, ids);
        }
        Act::Choose => choose_config(app),
        Act::Labels | Act::Protected => {
            app.cx_close();
            app.open_settings(Some("Connections"));
        }
        Act::Rename(key) => ask_rename(app, &key),
        Act::Group => super::press(app, super::Hit::BarGroup),
        Act::Label => super::press(app, super::Hit::BarLabel),
        Act::Save(id) => super::press(app, super::Hit::Save(id)),
        Act::Remove(id) => super::press(app, super::Hit::Remove(id)),
    }
}

/// The system's file chooser where there is one, else the Settings row of the setting it sets.
fn choose_config(app: &mut App) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let Some(path) = crate::app::folder_picker::choose_file("") else {
            return;
        };
        let set = json!({"key": "remote.ssh_config_path", "value": path});
        match call(app, "settings.set", set) {
            Ok(_) => cards::import::open_import(app),
            Err(e) => refused(app, &e),
        }
    }
    #[cfg(any(not(target_os = "macos"), test))]
    {
        app.cx_close();
        app.open_settings(Some("SSH config to import from"));
    }
}

pub(super) fn key(app: &mut App, key: &WinitKey) {
    let Some(menu) = app.cx.view.menu.clone() else {
        return;
    };
    let all = items(app, &menu.kind);
    let count = all.len().max(1);
    let moved = |down: bool| match menu.at {
        Some(at) => (at + if down { 1 } else { count - 1 }) % count,
        None if down => 0,
        None => count - 1,
    };
    match key {
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::Tab) => {
            if let Some(open) = app.cx.view.menu.as_mut() {
                open.at = Some(moved(true));
            }
            reveal(app);
        }
        WinitKey::Named(NamedKey::ArrowUp) => {
            if let Some(open) = app.cx.view.menu.as_mut() {
                open.at = Some(moved(false));
            }
            reveal(app);
        }
        WinitKey::Named(NamedKey::Enter) => {
            if let Some(item) = menu.at.and_then(|at| all.get(at)) {
                choose(app, item.act.clone());
            }
        }
        WinitKey::Named(NamedKey::Escape) => close(app),
        _ => {}
    }
}

fn row_at(app: &App, point: [f32; 2]) -> Option<usize> {
    let (_, rows) = placed(app, &super::frame(app))?;
    let menu = app.cx.view.menu.as_ref()?;
    let first = first_row(menu, items(app, &menu.kind).len(), rows.len());
    let at = rows.iter().position(|r| contains(*r, point))?;
    Some(first + at)
}

pub(super) fn click(app: &mut App, point: [f32; 2]) {
    let at = row_at(app, point);
    let inside = placed(app, &super::frame(app)).is_some_and(|(s, _)| contains(s, point));
    match at {
        Some(at) => press_item(app, at),
        None if !inside => close(app),
        None => {}
    }
}

/// Chooses item `at` of the open menu.
pub(super) fn press_item(app: &mut App, at: usize) {
    let Some(menu) = app.cx.view.menu.as_ref() else {
        return;
    };
    if let Some(item) = items(app, &menu.kind.clone()).get(at) {
        choose(app, item.act.clone());
    }
}

pub(super) fn hover(app: &mut App) {
    if let Some(at) = row_at(app, app.logical_pointer())
        && let Some(menu) = app.cx.view.menu.as_mut()
    {
        menu.at = Some(at);
    }
}

// ---------------------------------------------------------------- questions

/// A one-question form of the palette, over the view.
fn ask(app: &mut App, form: Form) {
    app.cx_keep_under();
    app.query.clear();
    app.pick = None;
    app.set_overlay(Overlay::Palette);
    app.form = Some(form);
    app.force_dirty = true;
}

/// The hosts the form or card is about, kept with it.
fn with_ids(mut form: Form, ids: &[String]) -> Form {
    form.preset.insert("ids".into(), json!(ids));
    form
}

/// `Group…`: a name for the selected hosts; empty takes them out of their group.
pub(super) fn ask_group(app: &mut App) {
    let ids = rail::group_selection(app);
    if ids.is_empty() {
        return;
    }
    let mut field = Field::new("group", "Group", Control::Text);
    field.optional = true;
    field.hint = Some("string".to_owned());
    let names: Vec<String> = list::groups(&app.cx.view.data.hosts)
        .into_iter()
        .filter(|(key, ..)| !key.is_empty())
        .map(|(_, name, _)| name)
        .collect();
    field.help = Some(if names.is_empty() {
        "Leave empty for no group.".to_owned()
    } else {
        format!(
            "Leave empty for no group. Existing: {}",
            kit::fit_end(&names.join(", "), 12.0, kit::Weight::Regular, 360.0)
        )
    });
    let form = Form::new(SET_GROUP, "Group", "Set Group", vec![field]);
    ask(app, with_ids(form, &ids));
}

/// `Label…`: one of the labels, or the group's.
pub(super) fn ask_label(app: &mut App) {
    let ids = app.cx.view.marked.clone();
    if ids.is_empty() {
        return;
    }
    let mut choices: Vec<Choice> = app
        .cx
        .view
        .data
        .labels
        .iter()
        .map(|l| Choice::new(l.name.clone(), l.display.clone()))
        .collect();
    choices.push(Choice::new("", NONE_LABEL));
    let mut field = Field::new("environment", "Label", Control::Pick(choices));
    field.unset = true;
    let form = Form::new(SET_LABEL, "Label", "Set Label", vec![field]);
    ask(app, with_ids(form, &ids));
}

/// `Save to a File…` of the export page: where. Core never overwrites a file.
pub(super) fn ask_export(app: &mut App, ids: &[String]) {
    let mut field = Field::new("path", "Save to", Control::Text);
    field.hint = Some("string".to_owned());
    field.placeholder = Some("~/hosts.ssh_config".to_owned());
    field.help = Some("A new file. An existing file is never overwritten.".to_owned());
    let mut form = Form::new(
        "host.export_ssh_config",
        "Export as SSH Config",
        "Export",
        vec![field],
    );
    if !ids.is_empty() {
        form.preset.insert("host_ids".into(), json!(ids));
    }
    ask(app, form);
}

/// `Rename Group…`.
fn ask_rename(app: &mut App, key: &str) {
    let Some(name) = group_name(app, key) else {
        return;
    };
    let mut field = Field::new("to", "New name", Control::Text);
    field.hint = Some("string".to_owned());
    field.text.clone_from(&name);
    let mut form = Form::new(RENAME_GROUP, "Rename Group", "Rename", vec![field]);
    form.preset.insert("from".into(), json!(name));
    ask(app, form);
}

/// The switch of the Recent page. Turning it off with hosts remembered asks about them.
pub(super) fn switch(app: &mut App) {
    let on = !app.cx.view.data.remember;
    let kept = app.cx.view.data.typed.len();
    let mut params = json!({"key": "connections.remember_typed", "value": on});
    if app.saves_portable_preferences("settings.set")
        && app.is_portable_setting("connections.remember_typed")
    {
        params["config"] = json!(true);
    }
    if let Err(e) = call(app, "settings.set", params) {
        refused(app, &e);
        return;
    }
    app.cx.view.data.remember = on;
    super::read_typed(app);
    if !on && kept > 0 {
        let detail = if kept == 1 {
            "1 remembered host is kept until you remove it.".to_owned()
        } else {
            format!("{kept} remembered hosts are kept until you remove them.")
        };
        card(
            app,
            "Stop remembering hosts you type?",
            detail,
            "host.typed_remove",
            json!({"all": true}),
            "Remove All",
        );
    }
}

/// A question card over the view; its first button (the default) does nothing.
fn card(app: &mut App, title: &str, detail: String, action: &str, params: Value, label: &str) {
    app.cx_keep_under();
    app.confirm = Some(Confirm {
        title: title.to_owned(),
        subject: String::new(),
        detail: detail.clone(),
        agents: None,
        action: action.to_owned(),
        params,
        label: label.to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: Some(Rich {
            lead: detail,
            rows: Vec::new(),
            note: None,
            typed: None,
            review: None,
        }),
    });
    app.set_overlay(Overlay::Confirm);
    app.force_dirty = true;
}

/// The hosts of `params` that `label` (`None`: their group's) would take out of a protected
/// label, and that label as it shows.
pub(super) fn losing_protection(
    app: &App,
    ids: &[String],
    own: Option<Option<&str>>,
    group: Option<Option<&str>>,
) -> Option<(usize, String)> {
    let data = &app.cx.view.data;
    let of_group = |group: Option<&str>| {
        let group = group?;
        data.labels.iter().find(|l| {
            l.groups
                .iter()
                .any(|g| g.to_lowercase() == group.to_lowercase())
        })
    };
    let mut count = 0;
    let mut name = None;
    for host in data.hosts.iter().filter(|h| ids.contains(&h.id)) {
        let Some(now) = host.env.as_ref().filter(|e| e.protected) else {
            continue;
        };
        let own = own.unwrap_or_else(|| data.own_label.get(&host.id).map(String::as_str));
        let group = group.unwrap_or(host.group.as_deref());
        let then = match own {
            Some(own) => data.labels.iter().find(|l| l.name == own),
            None => of_group(group),
        };
        if !then.is_some_and(|l| l.protected) {
            count += 1;
            name.get_or_insert_with(|| now.display.clone());
        }
    }
    Some((count, name?))
}

fn ask_to_unprotect(app: &mut App, count: usize, label: &str, action: &str, params: Value) {
    let hosts = if count == 1 { "host" } else { "hosts" };
    let detail = if count == 1 {
        "It will no longer be protected."
    } else {
        "They will no longer be protected."
    };
    card(
        app,
        &format!("Remove the {label} label from {count} {hosts}?"),
        detail.to_owned(),
        action,
        params,
        "Remove Label",
    );
}

pub(in crate::app::cx) fn set_group(app: &mut App, id: &str, group: Option<&str>) {
    settings_choice(app, id, panel::Field::Group, group, false);
}

pub(in crate::app::cx) fn set_environment(app: &mut App, id: &str, label: Option<&str>) {
    settings_choice(app, id, panel::Field::Environment, label, false);
}

pub(in crate::app::cx) fn undo_choice(app: &mut App, id: &str, field: panel::Field, saved: &Value) {
    let key = if field == panel::Field::Group {
        "group"
    } else {
        "environment"
    };
    settings_choice(app, id, field, saved[key].as_str(), true);
}

fn settings_choice(app: &mut App, id: &str, field: panel::Field, value: Option<&str>, undo: bool) {
    let (action_name, key) = if field == panel::Field::Group {
        (SET_GROUP, "group")
    } else {
        (SET_LABEL, "environment")
    };
    let mut params = json!({"ids": [id], "settings_undo": undo});
    params[key] = json!(value.unwrap_or(""));
    action(app, action_name, &params);
}

/// `host.edit` for each host; the first refusal is shown.
fn edit_each(app: &mut App, ids: &[String], key: &str, value: &Value, undo: Option<bool>) {
    // Every refusal names its host.
    let mut failed: Vec<(String, ErrorBody)> = Vec::new();
    for id in ids {
        let mut params = json!({"host_id": id});
        params[key] = value.clone();
        let (field, old) = if key == "group" {
            let old = app
                .cx
                .view
                .data
                .hosts
                .iter()
                .find(|h| &h.id == id)
                .and_then(|h| h.group.as_deref());
            (panel::Field::Group, json!(old))
        } else {
            (
                panel::Field::Environment,
                json!(app.cx.view.data.own_label.get(id)),
            )
        };
        match call(app, "host.edit", params) {
            Ok(_) if undo == Some(true) => panel::choice_undone(app, id, field),
            Ok(_) if undo == Some(false) && old != *value => {
                let mut before = json!({});
                before[key] = old;
                panel::remember_choice(app, id, field, before);
            }
            Ok(_) => {}
            Err(e) => failed.push((id.clone(), e)),
        }
    }
    read_hosts(app);
    read_labels(app);
    for id in ids {
        panel::seal_undo(app, id);
    }
    app.cx.view.error = None;
    if failed.is_empty() {
        return;
    }
    let hosts = &app.cx.view.data.hosts;
    let name = |id: &str| {
        let host = hosts.iter().find(|h| h.id == id);
        host.map_or_else(|| id.to_owned(), |h| h.label.clone())
    };
    let why: Vec<String> = failed
        .iter()
        .map(|(id, e)| {
            let said = crate::app::panels::plain(&e.message, 200);
            format!("{}: {said}", name(id))
        })
        .collect();
    let why = why.join("; ");
    app.announce(why.clone());
    app.cx.view.error = Some(why);
}

/// What a form or card of this view submitted, and what a row menu launched over it.
pub(super) fn action(app: &mut App, name: &str, params: &Value) -> bool {
    // A pane opened from the row menu would be hidden under the view.
    if matches!(
        name,
        "remote.open_session" | "remote.open_typed" | "kube.open_pane"
    ) && app.overlay == Overlay::ConnectionsView
    {
        app.cx_close();
        return false;
    }
    let ids: Vec<String> = params["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let confirmed = params["confirmed"] == true;
    let undo = params["settings_undo"].as_bool();
    match name {
        SET_GROUP => {
            let group = params["group"].as_str().map(str::trim).unwrap_or("");
            let to = (!group.is_empty()).then_some(group);
            match losing_protection(app, &ids, None, Some(to)) {
                Some((count, label)) if !confirmed => {
                    let mut params = params.clone();
                    params["confirmed"] = json!(true);
                    ask_to_unprotect(app, count, &label, SET_GROUP, params);
                }
                _ => edit_each(app, &ids, "group", &json!(to), undo),
            }
        }
        SET_LABEL => {
            let label = params["environment"].as_str().unwrap_or("");
            let own = (!label.is_empty()).then_some(label);
            match losing_protection(app, &ids, Some(own), None) {
                Some((count, shown)) if !confirmed => {
                    let mut params = params.clone();
                    params["confirmed"] = json!(true);
                    ask_to_unprotect(app, count, &shown, SET_LABEL, params);
                }
                _ => edit_each(app, &ids, "environment", &json!(own), undo),
            }
        }
        RENAME_GROUP => {
            let from = params["from"].as_str().unwrap_or("");
            let to = crate::app::form::trim_spaces(params["to"].as_str().unwrap_or(""));
            let asked = json!({"from": from, "to": to});
            app.cx.view.error = None;
            match call(app, "host.rename_group", asked) {
                Ok(_) => {
                    let (old, new) = (from.to_lowercase(), to.to_lowercase());
                    if app.cx.view.page == Page::Group(old) {
                        app.cx.view.page = Page::Group(new);
                    }
                    read_hosts(app);
                }
                Err(e) => refused(app, &e),
            }
        }
        _ => return false,
    }
    app.force_dirty = true;
    true
}
