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

#[test]
fn a_page_name_is_centred_in_its_tab() {
    for width in [1488, 900, 760] {
        let mut checked = 0;
        let app = app(width);
        let frame = super::frame(&app);
        let mut scene = crate::app::gpu::UiScene::default();
        let size = app.geometry().viewport;
        super::draw(&app, &mut scene, size[2], size[3]);
        let texts = scene.texts();
        for (rect, page) in tabs::rects(frame.tabs) {
            let title = tabs::pages()
                .into_iter()
                .find(|(_, p)| *p == page)
                .map(|(t, _)| t)
                .unwrap();
            let Some(text) = texts
                .iter()
                .find(|t| t.text == title && t.rect[1] >= rect[1] && t.rect[1] < rect[1] + rect[3])
            else {
                continue;
            };
            let word = crate::app::kit::text_width_w(
                &text.text,
                text.size,
                crate::app::kit::Weight::Medium,
            );
            checked += 1;
            let mid = text.rect[0] + word * 0.5;
            assert!(
                (mid - (rect[0] + rect[2] * 0.5)).abs() <= 1.5,
                "{width}: {title} is off centre: {mid} against {}",
                rect[0] + rect[2] * 0.5
            );
        }
        assert!(checked >= 5, "{width}: only {checked} names found");
    }
}

#[test]
fn the_rail_does_not_repeat_the_pages_of_the_row() {
    let app = app(1488);
    let rail: Vec<String> = rail::entries(&app)
        .into_iter()
        .filter_map(|e| match e {
            rail::Entry::Section { title, .. } => Some(title),
            _ => None,
        })
        .collect();
    for page in [
        "Kubernetes",
        "Forwards",
        "SSH Keys",
        "Activity",
        "Agent Access",
    ] {
        assert!(
            !rail.iter().any(|t| t == page),
            "{page} is in the rail: {rail:?}"
        );
    }
    let spoken = app.cx_accessible().rows;
    let named = |want: &str| {
        spoken
            .iter()
            .filter(|(_, t, _)| t.starts_with(want))
            .count()
    };
    assert_eq!(named("Kubernetes"), 1, "{spoken:#?}");
    assert_eq!(named("Agent Access"), 1);
}
