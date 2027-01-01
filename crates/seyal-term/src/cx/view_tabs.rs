//! The pages of Connections in one row under the header: Hosts, Kubernetes, Forwards, Keys,
//! Activity, Agent Access. Nothing is hidden in a menu; a narrow window makes the row tighter,
//! never a drop-down.

use super::list::{self, fill, words};
use super::{App, Column, Frame, Hit, Page, UiRect, UiScene, Width};
use crate::app::appearance::ChromeColors;
use crate::app::kit::{self, Weight};
use crate::app::tokens;

/// The height of the row.
pub(super) const TABS_H: f32 = 40.0;
const TAB_H: f32 = 28.0;
const SIZE: f32 = 12.5;
const GAP: f32 = 2.0;
/// What a screen reader calls the row.
pub(super) const ROW: &str = "Connections pages";

/// The pages, in the order of the row. The first stands for every page of hosts.
pub(super) fn pages() -> [(&'static str, Page); 6] {
    [
        ("Hosts", Page::All),
        ("Kubernetes", Page::Kubernetes),
        ("Forwards", Page::Forwards),
        ("Keys", Page::Keys),
        ("Activity", Page::Activity),
        ("Agent Access", Page::Agents),
    ]
}

/// Whether `tab` is the one `page` belongs to: every page of hosts is under Hosts.
pub(super) fn is_current(tab: &Page, page: &Page) -> bool {
    if *tab == Page::All {
        page.lists_hosts()
    } else {
        tab == page
    }
}

/// What a wide window keeps to the right of the row in the header: the search field at its
/// least, New Host, the more button and Done.
const KEEP_RIGHT: f32 = 425.0;

/// The height the row takes from the columns: none in a wide window, where it shares the header.
pub(super) fn height(mode: Width) -> f32 {
    if mode == Width::Full { 0.0 } else { TABS_H }
}

/// The place of the row: in the header after the title where the window is wide, else a line
/// of its own under it.
pub(super) fn strip([x, y, w, _]: UiRect, head: f32, mode: Width) -> UiRect {
    if mode == Width::Full {
        let left = 16.0 + kit::text_width_w(super::TITLE, 15.0, Weight::Semibold) + 12.0;
        [
            x + left - 12.0,
            y,
            (w - left - KEEP_RIGHT).max(0.0) + 24.0,
            head,
        ]
    } else {
        [x, y + head, w, TABS_H]
    }
}

/// Where each tab is. The row fits its room: spaces shrink first, then the words are cut.
pub(super) fn rects(strip: UiRect) -> Vec<(UiRect, Page)> {
    let [x, y, w, h] = strip;
    let all = pages();
    let room = (w - 24.0).max(0.0);
    let words_w: Vec<f32> = all
        .iter()
        .map(|(title, _)| kit::text_width_w(title, SIZE, Weight::Medium))
        .collect();
    let sum: f32 = words_w.iter().sum();
    let gaps = GAP * (all.len() - 1) as f32;
    let pad = ((room - sum - gaps) / (2.0 * all.len() as f32)).clamp(3.0, 16.0);
    let wanted = sum + gaps + 2.0 * pad * all.len() as f32;
    let shrink = if wanted > room { room / wanted } else { 1.0 };
    let mut at = x + 12.0;
    all.into_iter()
        .zip(words_w)
        .map(|((_, page), word)| {
            let width = (word + 2.0 * pad) * shrink;
            let rect = [at, y + (h - TAB_H) * 0.5, width, TAB_H];
            at += width + GAP * shrink;
            (rect, page)
        })
        .collect()
}

pub(super) fn hits(frame: &Frame) -> Vec<(UiRect, Hit)> {
    rects(frame.tabs)
        .into_iter()
        .map(|(rect, page)| (rect, Hit::Tab(page)))
        .collect()
}

/// A press on a tab shows its page; Hosts keeps the page of hosts already shown.
pub(super) fn press(app: &mut App, page: Page) {
    if !is_current(&page, &app.cx.view.page) {
        super::set_page(app, page);
    }
    app.cx.view.focus = Column::List;
}

/// Left and Right with the row: the next page.
pub(super) fn step(app: &mut App, right: bool) {
    let all = pages();
    let at = all
        .iter()
        .position(|(_, p)| is_current(p, &app.cx.view.page))
        .unwrap_or(0);
    let next = if right {
        (at + 1).min(all.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    if next != at {
        super::set_page(app, all[next].1.clone());
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, frame: &Frame, colors: ChromeColors) {
    let tabs = rects(frame.tabs);
    let (Some((first, _)), Some((last, _))) = (tabs.first(), tabs.last()) else {
        return;
    };
    let dark = colors.dark;
    let back = [
        first[0] - 3.0,
        first[1] - 3.0,
        last[0] + last[2] - first[0] + 6.0,
        TAB_H + 6.0,
    ];
    fill(scene, back, 11.0, tokens::field(dark));
    let titles = pages();
    for ((rect, page), (title, _)) in tabs.iter().zip(titles) {
        let on = is_current(page, &app.cx.view.page);
        if on {
            scene.shape(list::raised(*rect, 8.0, dark));
            if app.cx.view.ring && app.cx.view.focus == Column::Tabs {
                kit::row_focus_ring(scene, *rect, colors);
            }
        } else if app.cx.view.menu.is_none() && super::contains(*rect, app.logical_pointer()) {
            fill(scene, *rect, 8.0, tokens::hover(dark));
        }
        let [x, y, w, h] = *rect;
        let room = (w - 8.0).max(0.0);
        // Centred in its tab, cut only when the tab is narrower than the word.
        let shown = kit::fit_end(title, SIZE, Weight::Medium, room);
        let left =
            x + 4.0 + ((room - kit::text_width_w(&shown, SIZE, Weight::Medium)) * 0.5).max(0.0);
        let color = if on {
            colors.text
        } else {
            tokens::text_secondary(dark)
        };
        words(
            scene,
            [
                left,
                y + (h - 20.0) * 0.5,
                room + 1.0 - (left - x - 4.0),
                20.0,
            ],
            shown,
            SIZE,
            color,
            Weight::Medium,
        );
    }
}

/// What a screen reader is told of each tab.
pub(super) fn spoken(app: &App) -> Vec<String> {
    pages()
        .into_iter()
        .map(|(title, page)| {
            let on = is_current(&page, &app.cx.view.page);
            format!("{title}, tab{}", if on { ", selected" } else { "" })
        })
        .collect()
}
