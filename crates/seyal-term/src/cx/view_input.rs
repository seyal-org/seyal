//! The keys of the Connections view: which part has the keyboard, and what each key does there.

use winit::{keyboard::Key as WinitKey, keyboard::NamedKey};

use super::*;

/// The columns Tab goes round, in order.
fn columns(app: &App) -> Vec<Column> {
    let mode = frame(app).mode;
    let mut out = Vec::new();
    if mode == Width::Full {
        if !rail::group_selection(app).is_empty() {
            out.push(Column::Add);
        }
        out.push(Column::Rail);
    }
    out.push(Column::List);
    let covered = mode == Width::Narrow && app.cx.view.panel_up;
    if app.cx.view.page.lists_hosts() && !covered {
        if !app.cx.view.marked.is_empty() {
            out.extend([Column::Bar(0), Column::Bar(1)]);
        }
        if list::lines(app)
            .iter()
            .any(|l| matches!(l, list::Line::Card))
        {
            out.push(Column::Switch);
        }
    }
    if panel_shown(app) && (mode != Width::Narrow || app.cx.view.panel_up) {
        out.push(Column::Panel);
    }
    out.push(Column::Tabs);
    out.extend((0..rail::stops(app, mode).len()).map(|i| Column::Header(i as u8)));
    out
}

fn tab(app: &mut App, back: bool) {
    app.cx.view.held = None;
    let all = columns(app);
    let at = all
        .iter()
        .position(|c| *c == app.cx.view.focus)
        .unwrap_or(0);
    let step = if back { all.len() - 1 } else { 1 };
    app.cx.view.focus = all[(at + step) % all.len()];
    match app.cx.view.focus {
        Column::Panel => panel::entered(app, back),
        // Each is brought into sight as the keyboard enters it.
        Column::Rail => app.cx.view.rail_first = None,
        Column::Add => app.cx.view.rail_first = Some(0),
        Column::Switch => list::scroll(app, isize::MAX),
        Column::List => list::reveal(app),
        _ => {}
    }
}

// ---------------------------------------------------------------- input

/// The platform's command key is held.
pub(super) fn primary(app: &App) -> bool {
    if cfg!(target_os = "macos") {
        app.modifiers.super_key()
    } else {
        app.modifiers.control_key()
    }
}

/// A key. False leaves it to the shared keys (Esc closes).
pub(in super::super) fn key(app: &mut App, key: &WinitKey, text: Option<&str>) -> bool {
    let sheet = app
        .cx
        .view
        .menu
        .is_none()
        .then(|| cards::key(app, key, text))
        .flatten();
    let taken = sheet.unwrap_or_else(|| keyed(app, key, text));
    leave_bar(app);
    panel::sync(app);
    taken
}

fn keyed(app: &mut App, key: &WinitKey, text: Option<&str>) -> bool {
    if app.cx.view.menu.is_some() {
        menus::key(app, key);
        return true;
    }
    if panel::menu_open(app) {
        let chorded = app.modifiers.control_key() || app.modifiers.super_key();
        if !panel::key(app, key)
            && !chorded
            && let Some(text) = text
        {
            app.cx_text(text);
        }
        return true;
    }
    let page = app.cx.view.page.clone();
    if !page.lists_hosts()
        && app.cx.view.focus == Column::List
        && pages::key_with_text(app, page, key, text)
    {
        return true;
    }
    if app.cx.view.focus == Column::Panel && panel::key(app, key) {
        return true;
    }
    if app.cx.view.focus == Column::List
        && (page_search_active(app) || matches!(key, WinitKey::Named(NamedKey::Backspace)))
        && let Some(edit) = app.line_key(key, view_line(app).selected())
    {
        use crate::app::field_editor::LineKey;
        match edit {
            LineKey::Paste(text) => app.cx_text(&text),
            LineKey::Edit(command) => {
                let view = &mut app.cx.view;
                let changed_text = view.query_edit.with_editor(
                    &mut view.query,
                    false,
                    super::super::HOLD_MAX,
                    |editor| {
                        let before = editor.text().to_owned();
                        editor.apply(command);
                        editor.text() != before
                    },
                );
                if changed_text {
                    changed(app);
                }
            }
            LineKey::Consumed => {}
        }
        app.force_dirty = true;
        return true;
    }
    let favorite_chord = keyboard::key_chord(key, app.modifiers).as_deref()
        == Some(app.palette_favorite_key.as_str());
    if favorite_chord {
        if let Some(Cursor::Host(id)) = list::cursor(app) {
            favorite(app, &id);
        }
        return true;
    }
    let letter = |l: &str| matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case(l));
    if primary(app) && letter("k") {
        menus::open_for_cursor(app);
        return true;
    }
    if primary(app) && letter("i") {
        if matches!(list::cursor(app), Some(Cursor::Host(_))) && panel_shown(app) {
            app.cx.view.focus = Column::Panel;
            app.cx.view.ring = true;
            slide_up(app);
            panel::focus_address(app);
        }
        return true;
    }
    let chorded = app.modifiers.control_key() || app.modifiers.super_key();
    match key {
        WinitKey::Named(NamedKey::Tab) => {
            app.cx.view.ring = true;
            tab(app, app.modifiers.shift_key());
        }
        WinitKey::Named(NamedKey::ArrowDown) => arrow(app, true),
        WinitKey::Named(NamedKey::ArrowUp) => arrow(app, false),
        WinitKey::Named(side @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
            sideways(app, *side == NamedKey::ArrowRight);
        }
        WinitKey::Named(NamedKey::Enter) => enter(app),
        WinitKey::Named(NamedKey::Space)
            if matches!(
                app.cx.view.focus,
                Column::Header(_) | Column::Tabs | Column::Add | Column::Bar(_) | Column::Switch
            ) =>
        {
            enter(app);
        }
        WinitKey::Named(NamedKey::Escape) => return escape(app),
        WinitKey::Character(_) | WinitKey::Named(NamedKey::Space) if !chorded => {
            if let Some(text) = text {
                app.cx_text(text);
            }
        }
        _ => return false,
    }
    true
}

fn page_search_active(app: &App) -> bool {
    let view = &app.cx.view;
    view.page.search_words().is_some() && (view.searching || !view.query.is_empty())
}

/// Left and Right: a group header collapses or expands; in the header they move along it.
fn sideways(app: &mut App, right: bool) {
    match (app.cx.view.focus, list::cursor(app)) {
        (Column::List, Some(Cursor::Header(key))) => toggle(app, &key, Some(right)),
        (Column::Header(at), _) => {
            let n = rail::stops(app, frame(app).mode).len() as u8;
            app.cx.view.focus = Column::Header((at + if right { 1 } else { n - 1 }) % n);
        }
        (Column::Bar(_), _) => app.cx.view.focus = Column::Bar(u8::from(right)),
        (Column::Tabs, _) => tabs::step(app, right),
        _ => {}
    }
}

/// Esc goes one step back: the panel, the search, the selection, then (false) the view.
fn escape(app: &mut App) -> bool {
    let narrow = frame(app).mode == Width::Narrow;
    let view = &mut app.cx.view;
    if narrow && view.panel_up {
        view.panel_up = false;
        view.focus = Column::List;
    } else if !view.query.is_empty() {
        view.query.clear();
        view.searching = false;
        changed(app);
    } else if narrow && view.searching {
        view.searching = false;
    } else if !view.marked.is_empty() {
        view.marked.clear();
        view.anchor = None;
    } else {
        return false;
    }
    true
}

fn arrow(app: &mut App, down: bool) {
    app.cx.view.ring = true;
    app.cx.view.held = None;
    match app.cx.view.focus {
        Column::Rail => rail::step(app, down),
        Column::Tabs => tabs::step(app, down),
        Column::List if app.modifiers.shift_key() => extend(app, down),
        Column::List => step(app, down),
        _ => {}
    }
}

fn enter(app: &mut App) {
    match app.cx.view.focus {
        Column::Header(at) => {
            let stops = rail::stops(app, frame(app).mode);
            if let Some(hit) = stops.get(usize::from(at)).cloned() {
                press(app, hit);
            }
        }
        Column::Rail | Column::Tabs => app.cx.view.focus = Column::List,
        Column::Add => press(app, Hit::NewGroup),
        Column::Bar(0) => press(app, Hit::BarGroup),
        Column::Bar(_) => press(app, Hit::BarLabel),
        Column::Switch => press(app, Hit::Switch),
        _ => {
            let how = if app.modifiers.alt_key() {
                How::SplitRight
            } else if primary(app) {
                How::NewTab
            } else {
                How::Return
            };
            if let Some(cursor) = list::cursor(app) {
                connect(app, &cursor, how);
            } else if list::waits(app) {
                app.cx.view.held = Some((app.cx.view.query.clone(), how));
            }
        }
    }
}

pub(super) fn view_line(app: &App) -> crate::app::field_editor::Line<'_> {
    crate::app::field_editor::Line {
        text: &app.cx.view.query,
        edit: &app.cx.view.query_edit,
        preedit: (app.cx.view.focus == Column::List
            && menu_closed(app)
            && !(app.cx.view.page == Page::Kubernetes && kube_page::namespace_focused(app)))
        .then_some(&app.preedit),
    }
}

pub(in crate::app::cx) fn text(app: &mut App, line: &str) {
    if app.cx.view.menu.is_none() && (cards::text(app, line) || panel::text(app, line)) {
        return;
    }
    if app.cx.view.menu.is_some() || app.cx.view.page.search_words().is_none() {
        return;
    }
    if line.is_empty() {
        return;
    }
    let view = &mut app.cx.view;
    if !view
        .query_edit
        .insert(&mut view.query, line, super::super::HOLD_MAX)
    {
        return report(app, super::super::HOLD_LENGTH.to_owned());
    }
    app.cx.view.searching = true;
    changed(app);
}
