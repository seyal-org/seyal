//! The row of pages (F1.1): all six visible at every width, no drop-down for pages.

use winit::keyboard::{ModifiersState, NamedKey};

use super::tests::{app_at, click_on, manage, named, stub_with};
use super::*;

fn app(width: u32) -> App {
    app_at(width, stub_with(Vec::new()), manage())
}

#[test]
fn the_pages_are_one_row_in_the_pictured_order() {
    let titles: Vec<&str> = tabs::pages().iter().map(|(t, _)| *t).collect();
    assert_eq!(
        titles,
        [
            "Hosts",
            "Kubernetes",
            "Forwards",
            "Keys",
            "Activity",
            "Agent Access"
        ]
    );
}

#[test]
fn every_width_shows_every_page_and_no_page_has_a_drop_down() {
    for width in [1488, 1100, 900, 500, 440] {
        let mut app = app(width);
        for page in [Page::Forwards, Page::Keys, Page::Kubernetes] {
            super::set_page(&mut app, page);
            let frame = super::frame(&app);
            let head = rail::head(&app, &frame);
            assert!(head.page_menu.is_none(), "{width}: a menu for pages");
            let rects = tabs::rects(frame.tabs);
            assert_eq!(rects.len(), 6);
            let [vx, _, vw, _] = frame.view;
            let mut right = vx;
            for (rect, _) in &rects {
                assert!(rect[0] >= right - 0.01, "{width}: tabs overlap");
                right = rect[0] + rect[2];
            }
            assert!(right <= vx + vw, "{width}: the row runs off the window");
            assert!(frame.page[1] >= frame.tabs[1] + frame.tabs[3]);
        }
    }
}

#[test]
fn a_press_on_a_tab_shows_its_page_and_hosts_keeps_the_page_of_hosts() {
    let mut app = app(1488);
    click_on(
        &mut app,
        &Hit::Tab(Page::Kubernetes),
        ModifiersState::empty(),
    );
    assert_eq!(app.cx.view.page, Page::Kubernetes);
    click_on(&mut app, &Hit::Tab(Page::All), ModifiersState::empty());
    assert_eq!(app.cx.view.page, Page::All);
    super::set_page(&mut app, Page::Favorites);
    click_on(&mut app, &Hit::Tab(Page::All), ModifiersState::empty());
    assert_eq!(app.cx.view.page, Page::Favorites);
}

#[test]
fn the_keyboard_walks_the_row() {
    let mut app = app(1488);
    app.cx.view.focus = Column::Tabs;
    named(&mut app, NamedKey::ArrowRight);
    assert_eq!(app.cx.view.page, Page::Kubernetes);
    named(&mut app, NamedKey::ArrowRight);
    named(&mut app, NamedKey::ArrowRight);
    assert_eq!(app.cx.view.page, Page::Keys);
    named(&mut app, NamedKey::ArrowLeft);
    assert_eq!(app.cx.view.page, Page::Forwards);
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.cx.view.focus, Column::List);
}

#[test]
fn a_screen_reader_hears_the_row_and_the_chosen_page() {
    let app = app(1488);
    let spoken = tabs::spoken(&app);
    assert_eq!(spoken[0], "Hosts, tab, selected");
    assert_eq!(spoken[5], "Agent Access, tab");
}
