//! The header of the Connections view and its rail of sections. In a window that is not wide
//! the rail is a button in the header that opens the same list as a menu.

use super::list::{self, fill, words};
use super::{
    App, Column, Frame, Hit, Page, TITLE, UiRect, UiScene, Width, current_hosts, head_height,
};
use crate::app::appearance::ChromeColors;
use crate::app::chrome::{self, Icon};
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::menu_glyphs::{self, Glyph};
use crate::app::tokens;

pub(super) const DONE: &str = "Done";
pub(super) const NEW_HOST_BUTTON: &str = "New Host";
pub(super) const GROUPS: &str = "Groups";
pub(super) const MORE: &str = "More";
/// What the rail is to a screen reader.
pub(super) const SECTIONS: &str = "Connections sections";

const ITEM: f32 = 32.0;
const GAP: f32 = 1.0;
const SEARCH_W: f32 = 250.0;
const PAGE_MENU_TOP: f32 = 10.0;
const PAGE_MENU_HEIGHT: f32 = 28.0;
pub(super) const PAGE_MENU_LINE: f32 = PAGE_MENU_TOP + PAGE_MENU_HEIGHT + 4.0;
const DONE_SIZE: f32 = 13.0;
const ESC: &str = "esc";
const ESC_SIZE: f32 = 12.0;
const ICON: f32 = 28.0;

/// One line of the rail.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Entry {
    Section {
        page: Page,
        title: String,
        glyph: Glyph,
        /// Unknown counts are blank.
        count: Option<usize>,
        protected: bool,
    },
    /// The `Groups` caption, with its `+` (on only when hosts are selected).
    Groups {
        add: bool,
    },
    More,
}

impl Entry {
    fn height(&self) -> f32 {
        match self {
            Entry::Section { .. } => ITEM + GAP,
            Entry::Groups { .. } => 40.0,
            Entry::More => 37.0,
        }
    }
}

/// The rail's lines, top to bottom.
pub(super) fn entries(app: &App) -> Vec<Entry> {
    let hosts = current_hosts(app);
    let data = &app.cx.view.data;
    let known = |n: usize| data.hosts_known.then_some(n);
    let section = |page: Page, title: &str, glyph, count| Entry::Section {
        page,
        title: title.to_owned(),
        glyph,
        count,
        protected: false,
    };
    let count = |page: &Page| known(list::count(app, page, &hosts));
    let recent = count(&Page::Recent).filter(|_| data.typed_known);
    let mut out = vec![
        section(Page::All, "All Hosts", Glyph::Servers, count(&Page::All)),
        section(
            Page::Favorites,
            "Favorites",
            Glyph::Star,
            count(&Page::Favorites),
        ),
        section(Page::Recent, "Recent", Glyph::Clock, recent),
        section(Page::Open, "Open Now", Glyph::Prompt, count(&Page::Open)),
    ];
    out.push(Entry::Groups {
        add: !group_selection(app).is_empty(),
    });
    for (key, name, members) in list::groups(&hosts) {
        if key.is_empty() {
            continue;
        }
        out.push(Entry::Section {
            protected: list::protected_by(app, &key, &members).is_some(),
            count: Some(members.len()),
            page: Page::Group(key),
            title: name,
            glyph: Glyph::Folder,
        });
    }
    let forwards = hosts.iter().map(|h| h.forwards_open).sum();
    out.push(Entry::More);
    out.extend([
        section(Page::Kubernetes, "Kubernetes", Glyph::Kube, data.contexts),
        section(Page::Forwards, "Forwards", Glyph::Arrows, known(forwards)),
        section(Page::Keys, "SSH Keys", Glyph::Key, data.keys),
        section(Page::Activity, "Activity", Glyph::Clock, None),
        section(Page::Agents, "Agent Access", Glyph::Robot, data.grants),
    ]);
    out
}

/// The hosts `+` and `Group…` act on: those selected together, else the one selected.
pub(super) fn group_selection(app: &App) -> Vec<String> {
    if !app.cx.view.marked.is_empty() {
        return app.cx.view.marked.clone();
    }
    if !app.cx.view.page.lists_hosts() {
        return Vec::new();
    }
    match list::cursor(app) {
        Some(list::Cursor::Host(id)) => vec![id],
        _ => Vec::new(),
    }
}

/// Up and Down in the rail: the next section is shown.
pub(super) fn step(app: &mut App, down: bool) {
    let pages: Vec<Page> = entries(app)
        .into_iter()
        .filter_map(|e| match e {
            Entry::Section { page, .. } => Some(page),
            _ => None,
        })
        .collect();
    let at = pages.iter().position(|p| *p == app.cx.view.page);
    let next = match at {
        Some(at) if down => (at + 1).min(pages.len() - 1),
        Some(at) => at.saturating_sub(1),
        None => 0,
    };
    if let Some(page) = pages.get(next).cloned() {
        super::set_page(app, page);
    }
}

/// The header controls Tab stops at.
pub(super) fn header_stops(mode: Width) -> Vec<Hit> {
    match mode {
        Width::Full => vec![Hit::NewHost, Hit::More, Hit::Done],
        Width::Medium => vec![Hit::PageMenu, Hit::NewHost, Hit::More, Hit::Done],
        Width::Narrow => vec![
            Hit::PageMenu,
            Hit::SearchIcon,
            Hit::NewHost,
            Hit::More,
            Hit::Done,
        ],
    }
}

/// The header's stops now: under a narrow window's panel only the way back and what stays.
pub(super) fn stops(app: &App, mode: Width) -> Vec<Hit> {
    if panel_covers(app, mode) {
        vec![Hit::Back, Hit::More, Hit::Done]
    } else {
        header_stops(mode)
    }
}

fn panel_covers(app: &App, mode: Width) -> bool {
    mode == Width::Narrow && app.cx.view.panel_up && app.cx.view.page.lists_hosts()
}

/// The way back from a narrow window's panel.
pub(super) fn back_words(app: &App) -> String {
    format!("\u{2039} {}", page_title(app))
}

/// The name of the current page, as the menu button shows it.
pub(super) fn page_title(app: &App) -> String {
    entries(app)
        .into_iter()
        .find_map(|e| match e {
            Entry::Section { page, title, .. } if page == app.cx.view.page => Some(title),
            _ => None,
        })
        .unwrap_or_else(|| "All Hosts".to_owned())
}

/// Where the header's controls are.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Head {
    pub page_menu: Option<UiRect>,
    pub back: Option<UiRect>,
    pub search: Option<UiRect>,
    pub search_icon: Option<UiRect>,
    pub new_host: UiRect,
    pub more: UiRect,
    pub done: UiRect,
}

/// What the search field asks for: shorter where the header is short of room.
pub(super) fn search_words(page: &Page, mode: Width) -> Option<&'static str> {
    match page.search_words() {
        Some(_) if page.lists_hosts() && mode != Width::Full => Some("Find a host"),
        words => words,
    }
}

/// The `Done` link and, but in a narrow window, `esc` after it, at the right of the header.
pub(in crate::app::cx) fn done_rect(view: UiRect) -> UiRect {
    let [x, y, w, _] = view;
    let mode = super::width_of(view);
    let (esc, inset) = if mode == Width::Narrow {
        (0.0, 18.0)
    } else {
        (8.0 + kit::text_width(ESC, ESC_SIZE), 20.0)
    };
    let width = kit::text_width(DONE, DONE_SIZE) + esc;
    let top = y + (head_height(mode) - 24.0) * 0.5;
    [x + w - width - inset, top, width, 24.0]
}

fn page_menu_width(app: &App, room: f32) -> f32 {
    // Padding, the glyph, the words, the chevron.
    (10.0 + 14.0 + 7.0 + kit::text_width_w(&page_title(app), 12.5, Weight::Medium) + 24.0 + 6.0)
        .min(room)
}

pub(super) fn head(app: &App, frame: &Frame) -> Head {
    let [x, y, _, _] = frame.view;
    let mid = y + head_height(frame.mode) * 0.5;
    let done = done_rect(frame.view);
    let square = |right: f32| [right - ICON, mid - ICON * 0.5, ICON, ICON];
    let gap = if frame.mode == Width::Narrow {
        16.0
    } else {
        18.0
    };
    let more = square(done[0] - gap);
    let mut head = Head {
        done,
        more,
        ..Head::default()
    };
    if panel_covers(app, frame.mode) {
        let width = (kit::text_width_w(&back_words(app), 12.5, Weight::Medium) + 26.0)
            .min((more[0] - x - 20.0).max(0.0));
        head.back = Some([x + 12.0, mid - 14.0, width, 28.0]);
        return head;
    }
    if frame.mode == Width::Narrow {
        head.new_host = square(more[0] - 8.0);
        let icon = square(head.new_host[0] - 8.0);
        head.search_icon = Some(icon);
        let room = (icon[0] - x - 18.0).max(0.0);
        let menu = [x + 12.0, mid - 14.0, page_menu_width(app, room), 28.0];
        head.page_menu = Some(menu);
        if app.cx.view.searching && app.cx.view.page.search_words().is_some() {
            head.page_menu = None;
            head.search = Some([x + 12.0, mid - 17.0, room + 2.0, 34.0]);
        }
        return head;
    }
    let width = 13.0 + 14.0 + 7.0 + kit::text_width_w(NEW_HOST_BUTTON, 12.5, Weight::Medium) + 13.0;
    head.new_host = [more[0] - 10.0 - width, mid - 16.0, width, 32.0];
    let left = x + 16.0 + kit::text_width_w(TITLE, 15.0, Weight::Semibold) + 24.0;
    if frame.mode == Width::Medium {
        // Above the list, where the rail would be.
        let room = frame.list[2] - 24.0;
        let top = y + head_height(frame.mode) + PAGE_MENU_TOP;
        head.page_menu = Some([
            frame.list[0] + 12.0,
            top,
            page_menu_width(app, room),
            PAGE_MENU_HEIGHT,
        ]);
    }
    if app.cx.view.page.search_words().is_some() {
        let width = SEARCH_W.min(head.new_host[0] - left - 12.0);
        head.search = (width >= 80.0).then_some([left, mid - 17.0, width, 34.0]);
    }
    head
}

/// The room the rail's lines have, top and bottom.
fn room([_, y, _, h]: UiRect) -> (f32, f32) {
    (y + 10.0, y + h - 6.0)
}

/// The first line that shows: where the wheel left it, else scrolled only as far as the current
/// section needs.
pub(super) fn first(app: &App, rail: UiRect) -> usize {
    let all = entries(app);
    if let Some(at) = app.cx.view.rail_first {
        return at.min(last_first(&all, rail));
    }
    let (top, bottom) = room(rail);
    let current = all
        .iter()
        .position(|e| matches!(e, Entry::Section { page, .. } if *page == app.cx.view.page))
        .unwrap_or(0);
    let mut first = 0;
    while first < current
        && all[first..=current].iter().map(Entry::height).sum::<f32>() > bottom - top
    {
        first += 1;
    }
    first
}

/// The last place the rail can be scrolled to and still be full.
fn last_first(all: &[Entry], rail: UiRect) -> usize {
    let (top, bottom) = room(rail);
    let mut first = 0;
    while first + 1 < all.len()
        && all[first..].iter().map(Entry::height).sum::<f32>() > bottom - top
    {
        first += 1;
    }
    first
}

/// The wheel: whole lines.
pub(super) fn scroll(app: &mut App, by: isize) {
    let Some(rail) = super::frame(app).rail else {
        return;
    };
    let at = first(app, rail).saturating_add_signed(by);
    app.cx.view.rail_first = Some(at.min(last_first(&entries(app), rail)));
}

/// The rail's lines that show, and where.
fn placed(app: &App, rail: UiRect) -> Vec<(Entry, UiRect)> {
    let [x, _, w, _] = rail;
    let all = entries(app);
    let (top, bottom) = room(rail);
    let first = first(app, rail);
    let mut at = top;
    let mut out = Vec::new();
    for entry in all.into_iter().skip(first) {
        let height = entry.height();
        if at + height > bottom + GAP {
            break;
        }
        out.push((entry, [x + 8.0, at, w - 16.0, height]));
        at += height;
    }
    out
}

fn add_rect([x, y, w, _]: UiRect) -> UiRect {
    [x + w - 26.0, y + 14.0, 24.0, 24.0]
}

pub(super) fn hits(app: &App, frame: &Frame) -> Vec<(UiRect, Hit)> {
    let head = head(app, frame);
    let mut out = vec![(head.done, Hit::Done), (head.more, Hit::More)];
    if head.back.is_none() {
        out.push((head.new_host, Hit::NewHost));
    }
    out.extend(head.back.map(|r| (r, Hit::Back)));
    out.extend(head.page_menu.map(|r| (r, Hit::PageMenu)));
    out.extend(head.search_icon.map(|r| (r, Hit::SearchIcon)));
    out.extend(head.search.map(|r| (r, Hit::Search)));
    if let Some(rail) = frame.rail {
        for (entry, rect) in placed(app, rail) {
            match entry {
                Entry::Section { page, .. } => {
                    out.push(([rect[0], rect[1], rect[2], ITEM], Hit::Rail(page)));
                }
                Entry::Groups { add: true } => out.push((add_rect(rect), Hit::NewGroup)),
                _ => {}
            }
        }
    }
    out
}

fn hover(app: &App, scene: &mut UiScene, rect: UiRect, radius: f32, colors: ChromeColors) {
    if app.cx.view.menu.is_none() && super::contains(rect, app.logical_pointer()) {
        fill(scene, rect, radius, tokens::hover(colors.dark));
    }
}

/// The ring of the header control that has the keyboard.
fn ring(app: &App, scene: &mut UiScene, mode: Width, hit: &Hit, rect: UiRect, c: ChromeColors) {
    if let Column::Header(at) = app.cx.view.focus
        && app.cx.view.ring
        && stops(app, mode).get(usize::from(at)) == Some(hit)
    {
        kit::focus_ring(scene, rect, c);
    }
}

fn draw_search(app: &App, scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    let [x, y, w, h] = rect;
    let mode = super::frame(app).mode;
    let Some(placeholder) = search_words(&app.cx.view.page, mode) else {
        return;
    };
    fill(scene, rect, 9.0, tokens::field(colors.dark));
    let second = tokens::text_secondary(colors.dark);
    chrome::icon(scene, [x + 18.0, y + h * 0.5], Icon::Search, second);
    let typed = &app.cx.view.query;
    // The caret shows while typing goes here: always but from another column.
    let here = app.cx.view.focus == Column::List && app.cx.view.menu.is_none();
    let empty = typed.is_empty() && app.preedit.is_empty();
    let field = UiText {
        rect: [x + 33.0, y + (h - 19.0) * 0.5, (w - 42.0).max(0.0), 19.0],
        text: format!("{typed}{}", app.preedit),
        color: colors.text,
        size: 13.0,
        caret: here && !empty,
        caret_index: Some(typed.chars().count() + app.preedit.chars().count()),
        ellipsize_start: true,
        ..UiText::default()
    };
    if empty {
        words(
            scene,
            field.rect,
            kit::fit_end(placeholder, 13.0, Weight::Regular, field.rect[2]),
            13.0,
            second,
            Weight::Regular,
        );
    } else {
        scene.text(field);
    }
}

fn draw_page_menu(app: &App, scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    let [x, y, w, h] = rect;
    kit::pill_button(
        scene,
        rect,
        "",
        ButtonKind::Secondary,
        ButtonState {
            hot: super::contains(rect, app.logical_pointer()),
            ..ButtonState::default()
        },
        None,
        colors,
    );
    let mid = y + h * 0.5;
    let glyph = entries(app)
        .into_iter()
        .find_map(|e| match e {
            Entry::Section { page, glyph, .. } if page == app.cx.view.page => Some(glyph),
            _ => None,
        })
        .unwrap_or(Glyph::Servers);
    menu_glyphs::draw(scene, [x + 17.0, mid], glyph, colors.text);
    let room = (w - 31.0 - 26.0).max(0.0);
    words(
        scene,
        [x + 31.0, mid - 10.0, room + 1.0, 20.0],
        kit::fit_end(&page_title(app), 12.5, Weight::Medium, room),
        12.5,
        colors.text,
        Weight::Medium,
    );
    chrome::icon(
        scene,
        [x + w - 15.0, mid],
        Icon::ChevronDown,
        tokens::text_secondary(colors.dark),
    );
}

fn draw_head(app: &App, scene: &mut UiScene, frame: &Frame, colors: ChromeColors) {
    let head = head(app, frame);
    let [x, y, w, _] = frame.view;
    let height = head_height(frame.mode);
    let mid = y + height * 0.5;
    let second = tokens::text_secondary(colors.dark);
    let narrow = frame.mode == Width::Narrow;
    if !narrow {
        words(
            scene,
            [
                x + 16.0,
                mid - 10.0,
                kit::text_width_w(TITLE, 15.0, Weight::Semibold) + 4.0,
                20.0,
            ],
            TITLE,
            15.0,
            colors.text,
            Weight::Semibold,
        );
    }
    if let Some(rect) = head.back {
        kit::pill_button(
            scene,
            rect,
            &back_words(app),
            ButtonKind::Secondary,
            ButtonState {
                hot: super::contains(rect, app.logical_pointer()),
                ..ButtonState::default()
            },
            None,
            colors,
        );
        ring(app, scene, frame.mode, &Hit::Back, rect, colors);
    }
    if let Some(rect) = head.page_menu {
        draw_page_menu(app, scene, rect, colors);
        ring(app, scene, frame.mode, &Hit::PageMenu, rect, colors);
    }
    if let Some(rect) = head.search {
        draw_search(app, scene, rect, colors);
    }
    if let Some(rect) = head.search_icon {
        hover(app, scene, rect, 8.0, colors);
        chrome::icon(scene, [rect[0] + rect[2] * 0.5, mid], Icon::Search, second);
        ring(app, scene, frame.mode, &Hit::SearchIcon, rect, colors);
    }
    if head.back.is_none() {
        if narrow {
            hover(app, scene, head.new_host, 8.0, colors);
            chrome::icon(
                scene,
                [head.new_host[0] + ICON * 0.5, mid],
                Icon::Add,
                second,
            );
        } else {
            let [left, top, width, height] = head.new_host;
            scene.shape(list::raised(head.new_host, 9.0, colors.dark));
            hover(app, scene, head.new_host, 9.0, colors);
            chrome::icon(
                scene,
                [left + 20.0, top + height * 0.5],
                Icon::Add,
                colors.text,
            );
            words(
                scene,
                [left + 34.0, mid - 10.0, width - 36.0, 20.0],
                NEW_HOST_BUTTON,
                12.5,
                colors.text,
                Weight::Medium,
            );
        }
        ring(app, scene, frame.mode, &Hit::NewHost, head.new_host, colors);
    }
    hover(app, scene, head.more, 8.0, colors);
    chrome::icon(
        scene,
        [head.more[0] + ICON * 0.5, mid],
        Icon::Overflow,
        second,
    );
    ring(app, scene, frame.mode, &Hit::More, head.more, colors);
    let done = head.done;
    let label = kit::text_width(DONE, DONE_SIZE);
    let link = tokens::accent_ink(colors.accent, colors.dark);
    words(
        scene,
        [done[0], done[1] + 3.0, label + 2.0, 18.0],
        DONE,
        DONE_SIZE,
        link,
        Weight::Medium,
    );
    if !narrow {
        let left = done[0] + label + 8.0;
        words(
            scene,
            [left, done[1] + 4.0, done[0] + done[2] - left + 2.0, 17.0],
            ESC,
            ESC_SIZE,
            [link[0], link[1], link[2], 204],
            Weight::Regular,
        );
    }
    ring(app, scene, frame.mode, &Hit::Done, done, colors);
    fill(
        scene,
        [x, y + height, w, 0.5],
        0.0,
        tokens::line(colors.dark),
    );
}

fn draw_section(
    app: &App,
    scene: &mut UiScene,
    entry: &Entry,
    [x, y, w, _]: UiRect,
    colors: ChromeColors,
) {
    let second: UiColor = tokens::text_secondary(colors.dark);
    match entry {
        Entry::Section {
            page,
            title,
            glyph,
            count,
            protected,
        } => {
            let rect = [x, y, w, ITEM];
            let mid = y + ITEM * 0.5;
            if *page == app.cx.view.page {
                scene.shape(list::raised(rect, 9.0, colors.dark));
                if app.cx.view.ring && app.cx.view.focus == Column::Rail {
                    kit::row_focus_ring(scene, rect, colors);
                }
            } else {
                hover(app, scene, rect, 9.0, colors);
            }
            menu_glyphs::draw(scene, [x + 17.0, mid], *glyph, second);
            let mut right = x + w - 10.0;
            if let Some(count) = count {
                let text = count.to_string();
                let width = kit::text_width(&text, 12.0) + 2.0;
                right -= width;
                words(
                    scene,
                    [right, mid - 9.0, width, 18.0],
                    text,
                    12.0,
                    second,
                    Weight::Regular,
                );
                right -= 8.0;
            }
            if *protected {
                menu_glyphs::draw(scene, [right - 6.0, mid], Glyph::Lock, colors.danger);
                right -= 20.0;
            }
            let room = (right - x - 32.0).max(0.0);
            words(
                scene,
                [x + 32.0, mid - 10.0, room + 1.0, 20.0],
                kit::fit_end(title, 13.0, Weight::Regular, room),
                13.0,
                colors.text,
                Weight::Regular,
            );
        }
        Entry::Groups { add } => {
            words(
                scene,
                [x + 10.0, y + 17.0, w - 40.0, 18.0],
                GROUPS,
                12.0,
                second,
                Weight::Semibold,
            );
            let plus = add_rect([x, y, w, 40.0]);
            if *add {
                hover(app, scene, plus, 7.0, colors);
            }
            let ink = if *add {
                second
            } else {
                tokens::text_tertiary(colors.dark)
            };
            chrome::icon(scene, [plus[0] + 12.0, plus[1] + 12.0], Icon::Add, ink);
            if app.cx.view.ring && app.cx.view.focus == Column::Add {
                kit::focus_ring(scene, plus, colors);
            }
        }
        Entry::More => words(
            scene,
            [x + 10.0, y + 14.0, w - 20.0, 18.0],
            MORE,
            12.0,
            second,
            Weight::Semibold,
        ),
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, frame: &Frame, colors: ChromeColors) {
    draw_head(app, scene, frame, colors);
    let Some(rail) = frame.rail else {
        return;
    };
    for (entry, rect) in placed(app, rail) {
        draw_section(app, scene, &entry, rect, colors);
    }
    scene.shape(UiShape {
        rect: [rail[0] + rail[2] - 0.5, rail[1], 0.5, rail[3]],
        fill: tokens::line(colors.dark),
        ..UiShape::default()
    });
}
