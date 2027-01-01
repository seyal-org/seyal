//! The SSH config pages of the Connections view: saving its hosts (`Save These Hosts…`) and
//! exporting the saved ones as a config. Both go through Core; Seyal never writes that file.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::super::view;
use super::{App, Choice, Ctl, Pen, UiRect, UiScene, words};
use crate::app::field_editor::{Line, LineKey};
use crate::app::gpu::UiText;
use crate::app::kit::{self, ButtonKind, Weight};
use crate::app::text_edit::TextEditState;
use crate::app::tokens;

const IMPORT: &str = "host.import_ssh_config";
const EXPORT: &str = "host.export_ssh_config";
pub(super) const EXPORT_TITLE: &str = "Export as SSH Config";
pub(super) const COPY: &str = "Copy";
pub(super) const SAVE_FILE: &str = "Save to a File\u{2026}";
pub(super) const DONE: &str = "Done";
const PREPARING: &str = "Preparing the export\u{2026}";
const NEW_GROUP: &str = "New group\u{2026}";
/// The most of an export that is shown and copied.
const TEXT_MAX: usize = 256 * 1024;
const GROUP_NAME_MAX: usize = 48;
const LINE: f32 = 18.0;

/// An export's text and each refused host with Core's reason, or why there is none.
type Exported = Result<(String, Vec<(String, String)>), String>;

pub(in crate::app) enum Page {
    Import {
        /// Which request of the config the page waits for.
        asked: u64,
        group: String,
        group_edit: TextEditState,
        /// The group's name is being typed.
        naming: bool,
        scroll: f32,
    },
    Export {
        /// Which export the page waits for.
        asked: u64,
        ids: Vec<String>,
        reply: Option<Exported>,
        /// The outcome of `Save to a File…`.
        saved: Option<Result<String, String>>,
        scroll: f32,
    },
}

/// The import page, with the dry run that lists what the config holds.
pub(in super::super) fn open_import(app: &mut App) {
    open_import_of(app, None);
}

/// The same for the file `path`; without one, the file Settings names.
pub(in super::super) fn open_import_of(app: &mut App, path: Option<&str>) {
    close(app);
    super::new_host::hide(app);
    let n = super::super::requests::next();
    app.cx.sheets.page = Some(Page::Import {
        asked: n,
        group: String::new(),
        group_edit: TextEditState::default(),
        naming: false,
        scroll: 0.0,
    });
    app.cx.sheets.focus = Some(Ctl::SaveHosts);
    app.ssh_import_page_begin();
    super::super::config_pages::start(app, "import", n, path, None, false);
    app.force_dirty = true;
}

fn export_params(ids: &[String]) -> Value {
    if ids.is_empty() {
        json!({})
    } else {
        json!({"host_ids": ids})
    }
}

/// The export of the selected hosts, else of all.
pub(in super::super) fn open_export(app: &mut App, ids: Vec<String>) {
    close(app);
    super::new_host::hide(app);
    let params = export_params(&ids);
    let n = super::super::requests::next();
    app.cx.sheets.page = Some(Page::Export {
        asked: n,
        ids,
        reply: None,
        saved: None,
        scroll: 0.0,
    });
    app.cx.sheets.focus = Some(Ctl::Done);
    let asked = super::super::requests::tag("export", n);
    view::panel_launch_asked(app, EXPORT, params, asked);
    app.force_dirty = true;
}

pub(super) fn close(app: &mut App) {
    if let Some(Page::Import { .. }) = app.cx.sheets.page.take() {
        app.ssh_import_page_end();
    }
    app.cx.sheets.focus = None;
    app.cx.sheets.picker = None;
    app.force_dirty = true;
}

pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    match (name, &app.cx.sheets.page) {
        (IMPORT, Some(Page::Import { asked, .. }))
            if super::super::requests::answers(value, "import", *asked) =>
        {
            // The next page of the dry run has been asked for.
            let Some(value) = super::super::config_pages::whole(app, "import", *asked, value)
            else {
                return true;
            };
            app.ssh_import_answered(&value);
            if let Some((saved, left)) = app.ssh_import_saved()
                && left == 0
            {
                close(app);
                view::reload(app);
                app.announce(match saved {
                    1 => "Saved 1 host".to_owned(),
                    n => format!("Saved {n} hosts"),
                });
            }
            true
        }
        (EXPORT, Some(Page::Export { asked, .. }))
            if super::super::requests::answers(value, "export", *asked) =>
        {
            exported(app, value);
            true
        }
        _ => false,
    }
}

fn exported(app: &mut App, value: &Value) {
    let error = value.get("error").map(|e| words(&e["message"], 300));
    let refused: Vec<(String, String)> = value["refused"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let id = words(&r["host_id"], 32);
            let name = view::hosts(app)
                .into_iter()
                .find(|h| h.id == id)
                .map_or(id, |h| h.label);
            (name, words(&r["reason"], 200))
        })
        .take(256)
        .collect();
    let Some(Page::Export { reply, saved, .. }) = app.cx.sheets.page.as_mut() else {
        return;
    };
    let said = if value["text"]
        .as_str()
        .is_some_and(|text| text.len() > TEXT_MAX)
    {
        // A cut export would be copied and used as if it were whole.
        let why = "The export is too long to copy here. Save it to a file.".to_owned();
        *reply = Some(Err(why.clone()));
        Some(why)
    } else if let Some(text) = value["text"].as_str() {
        let text: String = text
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        *reply = Some(Ok((text, refused)));
        None
    } else if let Some(path) = value["path"].as_str() {
        let line = format!("Saved to {}", super::panels::plain(path, 1024));
        *saved = Some(Ok(line.clone()));
        Some(line)
    } else {
        let why = error.unwrap_or_else(|| "Core did not answer".to_owned());
        // With text already shown, the refusal is of the file.
        if reply.is_some() {
            *saved = Some(Err(why.clone()));
        } else {
            *reply = Some(Err(why.clone()));
        }
        Some(why)
    };
    if let Some(said) = said {
        app.announce(said);
    }
}

fn exported_text(app: &App) -> Option<&str> {
    match &app.cx.sheets.page {
        Some(Page::Export {
            reply: Some(Ok((text, _))),
            ..
        }) => Some(text),
        _ => None,
    }
}

pub(super) fn stops(app: &App) -> Vec<Ctl> {
    match &app.cx.sheets.page {
        Some(Page::Import { naming, .. }) => {
            if app.ssh_import_saved().is_some() {
                return vec![Ctl::Done];
            }
            let mut out: Vec<Ctl> = app
                .ssh_import_page_rows()
                .iter()
                .enumerate()
                .filter(|(_, row)| row.1)
                .map(|(i, _)| Ctl::Row(i))
                .collect();
            if app.ssh_import_page_choosing() {
                out.push(Ctl::Group);
                if *naming {
                    out.push(Ctl::Name);
                }
            }
            out.push(Ctl::Cancel);
            if app.ssh_import_page_picked() > 0 || app.ssh_import_page_refused() {
                out.push(Ctl::SaveHosts);
            }
            out
        }
        Some(Page::Export { .. }) => {
            let mut out = Vec::new();
            if exported_text(app).is_some() {
                out.extend([Ctl::Copy, Ctl::SaveFile]);
            }
            out.push(Ctl::Done);
            out
        }
        None => Vec::new(),
    }
}

pub(super) fn step(app: &mut App, down: bool) {
    let all = stops(app);
    let at = app
        .cx
        .sheets
        .focus
        .and_then(|f| all.iter().position(|c| *c == f));
    let next = match at {
        Some(at) if down => (at + 1).min(all.len().saturating_sub(1)),
        Some(at) => at.saturating_sub(1),
        None => 0,
    };
    if matches!(app.cx.sheets.page, Some(Page::Export { .. })) {
        scroll(app, if down { LINE } else { -LINE });
    } else if let Some(ctl) = all.get(next) {
        app.cx.sheets.focus = Some(*ctl);
        reveal(app, *ctl);
    }
}

fn reveal(app: &mut App, ctl: Ctl) {
    let Ctl::Row(at) = ctl else {
        return;
    };
    let capacity = app.ssh_import_page_capacity(view::body_area(app));
    if let Some(Page::Import { scroll, .. }) = app.cx.sheets.page.as_mut() {
        let first = (*scroll / crate::app::cx::cards::IMPORT_ROW) as usize;
        let first = kit::keep_in_view(first, at, at + capacity, capacity);
        *scroll = first as f32 * crate::app::cx::cards::IMPORT_ROW;
    }
}

pub(super) fn scroll(app: &mut App, by: f32) {
    let area = view::body_area(app);
    let far = match &app.cx.sheets.page {
        Some(Page::Import { .. }) => {
            let rows = app.ssh_import_page_rows().len();
            rows.saturating_sub(app.ssh_import_page_capacity(area)) as f32
                * crate::app::cx::cards::IMPORT_ROW
        }
        _ => {
            let lines = exported_text(app).map_or(0, |t| t.lines().count());
            (lines as f32 * LINE - 120.0).max(0.0)
        }
    };
    if let Some(Page::Import { scroll, .. } | Page::Export { scroll, .. }) =
        app.cx.sheets.page.as_mut()
    {
        *scroll = (*scroll + by).clamp(0.0, far);
    }
    app.force_dirty = true;
}

/// After the wheel the row with the keyboard is one that shows: Space ticks it.
pub(super) fn keep_row_in_view(app: &mut App) {
    let Some(Page::Import { scroll, .. }) = &app.cx.sheets.page else {
        return;
    };
    let Some(Ctl::Row(at)) = app.cx.sheets.focus else {
        return;
    };
    let height = crate::app::cx::cards::IMPORT_ROW;
    let first = (scroll / height - 0.01).ceil().max(0.0) as usize;
    let shown = app.ssh_import_page_capacity(view::body_area(app)).max(1);
    let lit = crate::app::kit::lit_after_wheel(at, first, shown, None);
    app.cx.sheets.focus = Some(Ctl::Row(lit));
}

/// Keys of the page. False leaves Tab, Return and Esc to the shared ones.
pub(super) fn key(app: &mut App, key: &WinitKey, text: Option<&str>) -> bool {
    let naming = matches!(app.cx.sheets.page, Some(Page::Import { naming: true, .. }))
        && app.cx.sheets.focus == Some(Ctl::Name);
    if !naming {
        return false;
    }
    let selected = group_line(app).and_then(Line::selected);
    if let Some(edit) = app.line_key(key, selected) {
        match edit {
            LineKey::Paste(text) => app.cx_text(&text),
            LineKey::Edit(command) => {
                if let Some(Page::Import {
                    group, group_edit, ..
                }) = app.cx.sheets.page.as_mut()
                {
                    group_edit.apply(group, command, 4 * GROUP_NAME_MAX);
                }
                app.force_dirty = true;
            }
            LineKey::Consumed => {}
        }
        return true;
    }
    match key {
        WinitKey::Named(NamedKey::Enter) => activate(app, Ctl::SaveHosts),
        WinitKey::Named(NamedKey::Escape) => return false,
        _ => {
            if let Some(text) =
                text.or_else(|| (*key == WinitKey::Named(NamedKey::Space)).then_some(" "))
            {
                app.cx_text(text);
            }
        }
    }
    true
}

/// Typed text: the new group's name.
pub(super) fn text(app: &mut App, line: &str) {
    let focused = app.cx.sheets.focus == Some(Ctl::Name);
    if let Some(Page::Import {
        group,
        group_edit,
        naming: true,
        ..
    }) = app.cx.sheets.page.as_mut()
        && focused
    {
        // A group's name is saved: all of an insert or none of it.
        if !line.is_empty() && !group_edit.insert_chars(group, line, GROUP_NAME_MAX) {
            app.failed("Not added", format!("The group name can have at most {GROUP_NAME_MAX} characters. Nothing was added."));
        }
    }
    app.force_dirty = true;
}

fn group_line(app: &App) -> Option<Line<'_>> {
    let Page::Import {
        group, group_edit, ..
    } = app.cx.sheets.page.as_ref()?
    else {
        return None;
    };
    Some(Line {
        text: group,
        edit: group_edit,
        preedit: (app.cx.sheets.focus == Some(Ctl::Name) && app.cx.sheets.picker.is_none())
            .then_some(&app.preedit),
    })
}

pub(super) fn point_name(app: &mut App, rect: UiRect, x: f32) {
    let Some(line) = group_line(app) else { return };
    let at = line.hit(crate::app::connections::group_field_area(rect), 13.0, x);
    let extend = app.cx.sheets.focus == Some(Ctl::Name) && app.modifiers.shift_key();
    if let Some(Page::Import {
        group, group_edit, ..
    }) = app.cx.sheets.page.as_mut()
    {
        group_edit.with_editor(group, false, 4 * GROUP_NAME_MAX, |editor| {
            editor.point(at, false, extend);
        });
    }
    app.force_dirty = true;
}

fn group_rows(app: &App) -> Vec<(String, Choice)> {
    let mut rows: Vec<(String, Choice)> = view::group_names(app)
        .into_iter()
        .map(|g| (g.clone(), Choice::Value(g)))
        .collect();
    rows.push((NEW_GROUP.to_owned(), Choice::New));
    rows.push(("None".to_owned(), Choice::None));
    rows
}

pub(super) fn chosen(app: &mut App, choice: Choice) {
    if let Some(Page::Import {
        group,
        group_edit,
        naming,
        ..
    }) = app.cx.sheets.page.as_mut()
    {
        *group_edit = TextEditState::default();
        *naming = choice == Choice::New;
        *group = match choice {
            Choice::Value(name) => name,
            _ => String::new(),
        };
        if *naming {
            app.cx.sheets.focus = Some(Ctl::Name);
        }
    }
}

pub(super) fn activate(app: &mut App, ctl: Ctl) {
    match ctl {
        Ctl::Row(at) => app.ssh_import_page_toggle(at),
        Ctl::Group => {
            let rows = group_rows(app);
            super::open_picker(app, Ctl::Group, rows, 0);
        }
        Ctl::Cancel | Ctl::Done => close(app),
        Ctl::SaveHosts => {
            let Some(Page::Import { group, asked, .. }) = &app.cx.sheets.page else {
                return;
            };
            let (group, n) = (crate::app::form::trim_spaces(group).to_owned(), *asked);
            // One save at a time, the page closed and opened again too.
            let tag = super::super::requests::tag("import", n);
            let Some(asked) = app.cx.once.begin(IMPORT, "save", tag) else {
                return;
            };
            match app.ssh_import_page_request(&group) {
                Some(params) => view::panel_launch_asked(app, IMPORT, params, asked),
                None => app.cx.once.end(&asked),
            }
        }
        Ctl::Copy => {
            if let Some(text) = exported_text(app).map(str::to_owned) {
                let mut clipboard = crate::clipboard::RealClipboard;
                if app.copy_text(&mut clipboard, "The SSH config", &text) {
                    app.confirm("Copied");
                }
            }
        }
        Ctl::SaveFile => {
            let Some(Page::Export { ids, .. }) = &app.cx.sheets.page else {
                return;
            };
            let ids = ids.clone();
            view::ask_export_path(app, &ids);
        }
        _ => {}
    }
}

fn place_export(app: &App, pen: &mut Pen<'_>, [x, y, w, h]: UiRect) {
    let Some(Page::Export {
        reply,
        saved,
        scroll,
        ..
    }) = &app.cx.sheets.page
    else {
        return;
    };
    let ink = pen.colors.text;
    let second = pen.second();
    let (left, inner) = (x + 24.0, (w - 48.0).min(640.0));
    pen.cut(
        [left, y + 18.0, inner, 20.0],
        EXPORT_TITLE,
        16.0,
        ink,
        Weight::Semibold,
    );
    let buttons = y + h - 46.0;
    let mut bottom = buttons - 12.0;
    if let Some(outcome) = saved {
        let (words, bad) = match outcome {
            Ok(line) => (line, false),
            Err(why) => (why, true),
        };
        let lines = super::wrap(words, inner - 20.0, 12.0, Weight::Regular).len() as f32;
        bottom -= lines * 17.0 + 4.0;
        if bad {
            pen.warning([left, bottom + 4.0, inner], words);
        } else {
            pen.para([left, bottom + 4.0, inner], words, 12.0, second);
        }
    }
    match reply {
        None => {
            pen.para([left, y + 52.0, inner], PREPARING, 13.0, second);
        }
        Some(Err(why)) => {
            pen.warning([left, y + 52.0, inner], why);
        }
        Some(Ok((text, refused))) => {
            let shown = refused.len().min(4);
            let more = refused.len() - shown;
            bottom -= shown as f32 * 34.0 + if more > 0 { LINE } else { 0.0 };
            let mut at = bottom + 4.0;
            for (name, why) in refused.iter().take(shown) {
                pen.warning([left, at, inner], &format!("{name}: {why}"));
                at += 34.0;
            }
            if more > 0 {
                pen.warning([left, at, inner], &format!("and {more} more were left out"));
            }
            let top = y + 52.0;
            let tall = (bottom - top).max(40.0);
            pen.fill(
                [left, top, inner, tall],
                9.0,
                tokens::field(pen.colors.dark),
            );
            let area = [left + 12.0, top + 8.0, inner - 24.0, tall - 16.0];
            if let Some(scene) = pen.scene.as_deref_mut() {
                let first = (*scroll / LINE) as usize;
                let count = (area[3] / LINE) as usize;
                for (i, line) in text.lines().skip(first).take(count).enumerate() {
                    scene.text(UiText {
                        rect: [area[0], area[1] + i as f32 * LINE, area[2], LINE],
                        text: line.to_owned(),
                        color: ink,
                        size: 12.0,
                        mono: true,
                        clip: Some(area),
                        ..UiText::default()
                    });
                }
            }
        }
    }
    let mut right = left + inner;
    let mut put = |pen: &mut Pen<'_>, ctl, label: &str, kind| {
        let wide = kit::button_width(label, None, false);
        right -= wide;
        pen.button(ctl, [right, buttons, wide, 32.0], label, kind, false);
        right -= 8.0;
    };
    put(pen, Ctl::Done, DONE, ButtonKind::Secondary);
    if matches!(reply, Some(Ok(_))) {
        put(pen, Ctl::SaveFile, SAVE_FILE, ButtonKind::Secondary);
        put(pen, Ctl::Copy, COPY, ButtonKind::Primary);
    }
}

pub(super) fn layout(app: &App, scene: Option<&mut UiScene>, area: UiRect) -> Vec<(UiRect, Ctl)> {
    let mut pen = Pen::new(app, scene);
    if !view::ring(app) {
        pen.ring = None;
    }
    match &app.cx.sheets.page {
        Some(Page::Import { naming, scroll, .. }) => {
            if let Some(group) = group_line(app) {
                app.ssh_import_draw_in(&mut pen, area, group, *naming, *scroll);
            }
        }
        Some(Page::Export { .. }) => place_export(app, &mut pen, area),
        None => {}
    }
    pen.hits
}

pub(super) fn hits(app: &App) -> Vec<(UiRect, Ctl)> {
    layout(app, None, view::body_area(app))
}

pub(super) fn lines(app: &App) -> Vec<(Option<Ctl>, String)> {
    let mut out = Vec::new();
    match &app.cx.sheets.page {
        Some(Page::Import { group, naming, .. }) => {
            for (ctl, words) in app.ssh_import_page_lines() {
                out.push((ctl, words));
            }
            if app.ssh_import_page_choosing() {
                if *naming {
                    let name = format!("New group name, text field, {group}");
                    out.push((Some(Ctl::Name), name));
                }
                let group = if group.is_empty() { "None" } else { group };
                out.push((Some(Ctl::Group), format!("Put them in group, {group}")));
            }
            for ctl in stops(app) {
                let words = match ctl {
                    Ctl::Cancel => app.ssh_import_close_label().to_owned(),
                    Ctl::Done => DONE.to_owned(),
                    Ctl::SaveHosts => app.ssh_import_page_save_label(),
                    _ => continue,
                };
                out.push((Some(ctl), format!("{words}, button")));
            }
        }
        Some(Page::Export { reply, saved, .. }) => {
            out.push((None, format!("{EXPORT_TITLE}, heading")));
            match reply {
                None => out.push((None, PREPARING.to_owned())),
                Some(Err(why)) => out.push((None, why.clone())),
                Some(Ok((text, refused))) => {
                    out.push((None, super::panels::plain(text, 4096)));
                    for (name, why) in refused {
                        out.push((None, format!("{name}: {why}")));
                    }
                }
            }
            if let Some(Ok(line) | Err(line)) = saved {
                out.push((None, line.clone()));
            }
            for ctl in stops(app) {
                let words = match ctl {
                    Ctl::Copy => COPY,
                    Ctl::SaveFile => SAVE_FILE,
                    _ => DONE,
                };
                out.push((Some(ctl), format!("{words}, button")));
            }
        }
        None => {}
    }
    out
}
