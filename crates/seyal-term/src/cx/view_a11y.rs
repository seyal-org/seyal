//! What a screen reader is told about the Connections view, and its presses.

use super::super::{A11Y_VIEW, panels};
use super::rail::{self, Entry};
use super::{App, Column, Hit, cards, list, menus, pages, panel};

/// The node ids: fixed ones, then a block for the rail, the list (four per line) and the menu.
const DONE_ID: u64 = A11Y_VIEW + 1;
const NEW_ID: u64 = A11Y_VIEW + 2;
const MORE_ID: u64 = A11Y_VIEW + 3;
const SEARCH_ID: u64 = A11Y_VIEW + 4;
const PAGES_ID: u64 = A11Y_VIEW + 5;
const SECTIONS_ID: u64 = A11Y_VIEW + 6;
const ADD_GROUP_ID: u64 = A11Y_VIEW + 7;
const BAR_ID: u64 = A11Y_VIEW + 8;
const GROUP_ID: u64 = A11Y_VIEW + 9;
const LABEL_ID: u64 = A11Y_VIEW + 10;
const SWITCH_ID: u64 = A11Y_VIEW + 11;
const EMPTY_NEW_ID: u64 = A11Y_VIEW + 12;
const TABS_ID: u64 = A11Y_VIEW + 0x40;
const RAIL_ID: u64 = A11Y_VIEW + 0x100;
const MENU_ID: u64 = A11Y_VIEW + 0x2000;
const PAGE_ID: u64 = A11Y_VIEW + 0x3000;
const PANEL_ID: u64 = A11Y_VIEW + 0x4000;
const BACK_ID: u64 = A11Y_VIEW + 13;
const LINES_ID: u64 = A11Y_VIEW + 0x1_0000;
/// The nodes of a card, a page or New Host.
pub(in super::super) const SHEET_ID: u64 = A11Y_VIEW + 0x8_0000;
const STRIDE: u64 = 4;

pub(in super::super) fn accessible(app: &App) -> panels::AccessiblePanel {
    let view = &app.cx.view;
    let frame = super::frame(app);
    let head = rail::head(app, &frame);
    let mut out = Vec::new();
    let mut say = |id: u64, text: String, on: bool| out.push((id, text, on));
    if let Some(menu) = &view.menu {
        if let Some(title) = menus::caption(app, &menu.kind) {
            say(MENU_ID, format!("{title}, menu"), false);
        }
        for (i, item) in menus::items(app, &menu.kind).into_iter().enumerate() {
            let text = match item.hint {
                Some(hint) => format!("{}, {hint}", item.title),
                None => item.title,
            };
            say(MENU_ID + 1 + i as u64, text, menu.at == Some(i));
        }
    }
    let at = match view.focus {
        Column::Header(at) if view.ring => {
            rail::stops(app, frame.mode).get(usize::from(at)).cloned()
        }
        _ => None,
    };
    let idle = view.menu.is_none();
    if head.back.is_some() {
        say(
            BACK_ID,
            format!("{}, back button", rail::page_title(app)),
            at == Some(Hit::Back),
        );
    }
    if head.page_menu.is_some() {
        say(
            PAGES_ID,
            format!("{}, menu button", rail::page_title(app)),
            at == Some(Hit::PageMenu),
        );
    }
    say(TABS_ID, format!("{}, list", super::tabs::ROW), false);
    for (i, text) in super::tabs::spoken(app).into_iter().enumerate() {
        let here = view.focus == Column::Tabs
            && idle
            && super::tabs::is_current(&super::tabs::pages()[i].1, &view.page);
        say(TABS_ID + 1 + i as u64, text, here);
    }
    if let Some(words) = rail::search_words(&view.page, frame.mode) {
        let text = if view.query.is_empty() {
            format!("{words}, search field")
        } else {
            format!("{words}, search field: {}", view.query)
        };
        say(SEARCH_ID, text, false);
    }
    if head.back.is_none() {
        say(
            NEW_ID,
            rail::NEW_HOST_BUTTON.into(),
            at == Some(Hit::NewHost),
        );
    }
    say(MORE_ID, "More, menu button".into(), at == Some(Hit::More));
    say(DONE_ID, rail::DONE.into(), at == Some(Hit::Done));
    if frame.rail.is_some() {
        say(SECTIONS_ID, format!("{}, list", rail::SECTIONS), false);
        for (i, entry) in rail::entries(app).into_iter().enumerate() {
            let id = RAIL_ID + i as u64;
            match entry {
                Entry::Section {
                    page,
                    title,
                    count,
                    protected,
                    ..
                } => {
                    let mut text = title;
                    if let Some(count) = count {
                        text = format!("{text}, {count}");
                    }
                    if protected {
                        text.push_str(", protected");
                    }
                    let here = page == view.page && view.focus == Column::Rail && idle;
                    say(id, text, here);
                }
                Entry::Groups { add } => {
                    say(id, format!("{}, heading", rail::GROUPS), false);
                    if add {
                        let here = view.focus == Column::Add && idle;
                        say(ADD_GROUP_ID, "New group".into(), here);
                    }
                }
                Entry::More => say(id, format!("{}, heading", rail::MORE), false),
            }
        }
    }
    if view.page.lists_hosts() {
        let cursor = list::cursor(app);
        for (i, line) in list::lines(app).iter().enumerate() {
            let id = LINES_ID + i as u64 * STRIDE;
            let here = match (line, &cursor) {
                (list::Line::Header { key, .. }, Some(list::Cursor::Header(at))) => key == at,
                (list::Line::Host(host), Some(list::Cursor::Host(at))) => host.id == *at,
                (list::Line::Typed(t), Some(list::Cursor::Typed(at))) => t.id == *at,
                _ => false,
            };
            let selected = here && view.focus == Column::List && idle;
            say(id, list::line_spoken(app, line), selected);
            match line {
                list::Line::Typed(t) if here => {
                    say(id + 1, format!("{}: {}", list::SAVE_AS, t.shown()), false);
                    say(id + 2, format!("{}: {}", list::REMOVE, t.shown()), false);
                }
                list::Line::Empty | list::Line::NoMatch(_) => {
                    say(EMPTY_NEW_ID, list::NEW_HOST.into(), false);
                }
                list::Line::Card => {
                    let on = if view.data.remember { "on" } else { "off" };
                    let here = view.focus == Column::Switch && idle;
                    say(SWITCH_ID, format!("{}, switch, {on}", list::SWITCH), here);
                }
                _ => {}
            }
        }
        if !view.marked.is_empty() {
            say(BAR_ID, format!("{} selected", view.marked.len()), false);
            let here = |at| view.focus == Column::Bar(at) && idle;
            say(GROUP_ID, list::GROUP_BUTTON.into(), here(0));
            say(LABEL_ID, list::LABEL_BUTTON.into(), here(1));
        }
    } else {
        for (i, (_, text, on)) in pages::accessible(app, view.page.clone())
            .into_iter()
            .enumerate()
        {
            say(PAGE_ID + i as u64, text, on);
        }
    }
    if view.page.lists_hosts() {
        for (offset, text, on) in panel::accessible(app) {
            say(PANEL_ID + offset, text, on);
        }
    }
    let sheet = cards::accessible(app);
    // A card or a page covers the rest, so only it is told.
    if !sheet.is_empty() {
        if cards::modal(app) || cards::page_up(app) {
            out.clear();
        }
        out.extend(
            sheet
                .into_iter()
                .map(|(i, text, on)| (SHEET_ID + i, text, on)),
        );
    }
    app.cx.ids.bind(&mut out, keys(app));
    panels::AccessiblePanel {
        id: A11Y_VIEW,
        label: super::TITLE.into(),
        rows: out,
    }
}

/// Every node of the view that stands for a target, by its place now.
pub(in super::super) fn keys(app: &App) -> Vec<(u64, String)> {
    let view = &app.cx.view;
    let mut out = Vec::new();
    if let Some(menu) = view.menu.as_ref() {
        for (i, item) in menus::items(app, &menu.kind).into_iter().enumerate() {
            let key = format!("view menu {:?} {}", menu.kind, item.title);
            out.push((MENU_ID + 1 + i as u64, key));
        }
    }
    for (i, (_, page)) in super::tabs::pages().into_iter().enumerate() {
        out.push((TABS_ID + 1 + i as u64, format!("tab {page:?}")));
    }
    for (i, entry) in rail::entries(app).into_iter().enumerate() {
        if let Entry::Section { page, .. } = entry {
            out.push((RAIL_ID + i as u64, format!("rail {page:?}")));
        }
    }
    if view.page.lists_hosts() {
        for (i, line) in list::lines(app).iter().enumerate() {
            let id = LINES_ID + i as u64 * STRIDE;
            match line {
                list::Line::Header { key, .. } => out.push((id, format!("group {key}"))),
                list::Line::Host(host) => out.push((id, format!("host {}", host.id))),
                list::Line::Typed(t) => {
                    out.push((id, format!("typed {}", t.id)));
                    out.push((id + 1, format!("typed {} save", t.id)));
                    out.push((id + 2, format!("typed {} remove", t.id)));
                }
                _ => {}
            }
        }
        for (offset, key) in panel::a11y_keys(app) {
            out.push((PANEL_ID + offset, key));
        }
    } else {
        let lines = pages::a11y_keys(app, view.page.clone());
        for (i, key) in lines.into_iter().enumerate() {
            if let Some(key) = key {
                out.push((PAGE_ID + i as u64, key));
            }
        }
    }
    for (offset, key) in cards::keys(app) {
        out.push((SHEET_ID + offset, key));
    }
    out
}

pub(in super::super) fn accessible_click(app: &mut App, node: accesskit::NodeId) {
    // Its target where it is now, else nothing.
    if let Some(at) = app.cx.ids.place(node.0, keys(app)) {
        press_node(app, at);
    }
    panel::sync(app);
}

fn press_node(app: &mut App, id: u64) {
    if id >= SHEET_ID {
        cards::accessible_click(app, id - SHEET_ID);
        return;
    }
    // Nothing under a card or a page of its own is pressed.
    if cards::modal(app) || cards::page_up(app) {
        return;
    }
    if (PANEL_ID..LINES_ID).contains(&id) {
        panel::accessible_click(app, id - PANEL_ID);
        return;
    }
    if app.cx.view.menu.is_some() && (MENU_ID + 1..PAGE_ID).contains(&id) {
        menus::press_item(app, (id - MENU_ID - 1) as usize);
        return;
    }
    app.cx.view.menu = None;
    let hit = match id {
        DONE_ID => Some(Hit::Done),
        NEW_ID | EMPTY_NEW_ID => Some(Hit::NewHost),
        MORE_ID => Some(Hit::More),
        SEARCH_ID => Some(Hit::Search),
        PAGES_ID => Some(Hit::PageMenu),
        _ if (TABS_ID + 1..TABS_ID + 7).contains(&id) => Some(Hit::Tab(
            super::tabs::pages()[(id - TABS_ID - 1) as usize].1.clone(),
        )),
        BACK_ID => Some(Hit::Back),
        ADD_GROUP_ID => Some(Hit::NewGroup),
        GROUP_ID => Some(Hit::BarGroup),
        LABEL_ID => Some(Hit::BarLabel),
        SWITCH_ID => Some(Hit::Switch),
        _ if (RAIL_ID..MENU_ID).contains(&id) => {
            match rail::entries(app).into_iter().nth((id - RAIL_ID) as usize) {
                Some(Entry::Section { page, .. }) => Some(Hit::Rail(page)),
                _ => None,
            }
        }
        _ if id >= LINES_ID => {
            let slot = id - LINES_ID;
            let lines = list::lines(app);
            match lines.get((slot / STRIDE) as usize) {
                Some(list::Line::Header { key, .. }) => Some(Hit::Header(key.clone())),
                Some(list::Line::Host(host)) => Some(Hit::Row(list::Cursor::Host(host.id.clone()))),
                Some(list::Line::Typed(t)) => Some(match slot % STRIDE {
                    1 => Hit::Save(t.id.clone()),
                    2 => Hit::Remove(t.id.clone()),
                    _ => Hit::Row(list::Cursor::Typed(t.id.clone())),
                }),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(hit) = hit {
        super::press(app, hit);
    }
}
