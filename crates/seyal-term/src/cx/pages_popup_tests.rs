//! The small list a page opens, to pick a host from: it belongs to the page it opened on.

use serde_json::{Value, json};
use winit::event::MouseScrollDelta;
use winit::keyboard::ModifiersState;

use super::*;
use crate::app::cx::view::{Hit, tests::click_on};
use crate::app::cx::{Show, View};

/// The Forwards page with the list of its 14 hosts open.
fn open() -> App {
    let hosts: Vec<Value> = (0..14)
        .map(|i| host(&format!("h{i}"), &format!("box-{i:02}"), "disconnected", 0))
        .collect();
    let mut app = app_with(stub().with("host.list", json!(hosts)));
    app.overlay = crate::app::Overlay::ConnectionsView;
    app.cx.view.page = Page::Forwards;
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, NEW_FORWARD);
    assert!(up(&app));
    app
}

fn up(app: &App) -> bool {
    app.cx.pages.0.borrow().popup.is_some()
}

/// After the wheel, the lit row of the hosts to pick from is one that shows.
#[test]
fn the_wheel_leaves_the_lit_row_of_the_popup_in_sight() {
    let mut app = open();
    app.pointer = (0.0, 0.0);
    crate::app::cx::view::wheel(&mut app, MouseScrollDelta::LineDelta(0.0, -30.0));
    let popup = app.cx.pages.0.borrow().popup.clone().expect("hosts");
    assert!(popup.at >= popup.first, "{} {}", popup.at, popup.first);
}

/// A list left open behind goes with its page, and takes no wheel anywhere else.
#[test]
fn leaving_the_page_closes_its_list() {
    let mut app = open();
    // Even a list still set answers only where it opened.
    app.cx.view.page = Page::Keys;
    assert!(!popup_wheel(&mut app, 1));
    app.cx.view.page = Page::Forwards;
    assert!(popup_wheel(&mut app, 1));
    click_on(&mut app, &Hit::Rail(Page::All), ModifiersState::empty());
    assert!(!up(&app), "left");
    assert!(!popup_wheel(&mut app, 1));
    click_on(
        &mut app,
        &Hit::Rail(Page::Forwards),
        ModifiersState::empty(),
    );
    assert!(!up(&app), "not open on return");
}

#[test]
fn new_host_and_a_card_close_the_list() {
    let mut app = open();
    app.cx_show(Show {
        view: View::Manage,
        host_id: None,
        page: None,
        tab: None,
        group: None,
        new_host: true,
        text: None,
        refused: None,
    });
    assert!(!up(&app), "New Host");
    let mut app = open();
    app.cx_card(crate::app::cx::cards::Card::Test {
        host_id: "h0".into(),
    });
    assert!(!up(&app), "a card");
}
