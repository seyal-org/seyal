//! What a mouse or a keyboard alone can reach in the view, and that nothing under a card is
//! pressed. Against the view's stand-in for Core.

use serde_json::{Value, json};
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::tests::{
    app_at, host, manage, named, opened_with, press_key, primary_mod, select_host, sent_named,
    stub_with,
};
use super::*;
use crate::app::cx::cards::{Card, Ctl};
use crate::app::gpu::UiScene;

/// The words drawn inside the window.
fn seen(app: &App) -> Vec<(String, UiRect)> {
    let mut scene = UiScene::default();
    let size = app.geometry().viewport;
    super::draw(app, &mut scene, size[2], size[3]);
    scene
        .texts()
        .iter()
        .filter(|t| t.rect[1] >= 0.0 && t.rect[1] + t.rect[3] <= size[3])
        .map(|t| (t.text.clone(), t.rect))
        .collect()
}

/// The words drawn inside the rail.
fn in_rail(app: &App) -> Vec<(String, UiRect)> {
    let rail = super::frame(app).rail.expect("a rail");
    seen(app)
        .into_iter()
        .filter(|(_, r)| super::contains(rail, [r[0], r[1]]))
        .collect()
}

fn point_at(app: &mut App, [x, y, w, h]: UiRect) {
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
}

fn press_at(app: &mut App, rect: UiRect) {
    point_at(app, rect);
    app.modifiers = ModifiersState::empty();
    super::click(app);
}

fn wheel(app: &mut App, lines: f32) {
    super::wheel(app, MouseScrollDelta::LineDelta(0.0, -lines));
}

fn grouped(groups: usize) -> Vec<Value> {
    (0..groups)
        .map(|i| {
            host(
                &format!("g{i}"),
                &format!("box-{i:02}"),
                Some(&format!("Team {i:02}")),
                json!({}),
            )
        })
        .collect()
}

/// What a screen reader is told has the keyboard.
fn lit(app: &App) -> Vec<String> {
    app.cx_accessible()
        .rows
        .into_iter()
        .filter(|row| row.2)
        .map(|row| row.1)
        .collect()
}

/// Tab until something whose words start with `words` has the keyboard.
fn tab_to(app: &mut App, words: &str) -> bool {
    (0..60).any(|_| {
        named(app, NamedKey::Tab);
        lit(app).iter().any(|w| w.starts_with(words))
    })
}

#[test]
fn the_wheel_over_the_rail_reaches_every_section() {
    let mut app = opened_with(stub_with(grouped(18)));
    let rail = super::frame(&app).rail.expect("a rail");
    // The pages are in the row above; the rail ends with the last group.
    assert!(!in_rail(&app).iter().any(|(t, _)| t == "Agent Access"));
    assert!(!in_rail(&app).iter().any(|(t, _)| t == "Team 17"));
    point_at(&mut app, rail);
    wheel(&mut app, 40.0);
    let at = in_rail(&app)
        .into_iter()
        .find(|(t, _)| t == "Team 17")
        .expect("the last section shows")
        .1;
    press_at(&mut app, at);
    assert_eq!(app.cx.view.page, Page::Group("team 17".into()));
    assert!(
        in_rail(&app).iter().any(|(t, _)| t == "Team 17"),
        "the press keeps the place"
    );
    // And back to the top.
    point_at(&mut app, rail);
    wheel(&mut app, -40.0);
    assert!(in_rail(&app).iter().any(|(t, _)| t == "All Hosts"));
}

#[test]
fn arrows_keep_the_rails_section_in_sight_after_the_wheel() {
    let mut app = opened_with(stub_with(grouped(18)));
    let rail = super::frame(&app).rail.expect("a rail");
    point_at(&mut app, rail);
    wheel(&mut app, 40.0);
    app.cx.view.focus = Column::Rail;
    named(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.cx.view.page, Page::Favorites);
    assert!(seen(&app).iter().any(|(t, _)| t == "Favorites"));
}

fn narrow_pages_menu() -> App {
    let mut app = app_at(600, stub_with(grouped(30)), manage());
    let at = rail::head(&app, &super::frame(&app))
        .page_menu
        .expect("menu button");
    press_at(&mut app, at);
    app
}

#[test]
fn the_wheel_reaches_the_last_row_of_the_page_menu() {
    let mut app = narrow_pages_menu();
    let view = super::view_area(&app);
    point_at(&mut app, view);
    assert!(!seen(&app).iter().any(|(t, _)| t == "Team 29"));
    wheel(&mut app, 60.0);
    let at = seen(&app)
        .into_iter()
        .find(|(t, r)| t == "Team 29" && r[1] + r[3] <= view[1] + view[3])
        .expect("the last row shows")
        .1;
    press_at(&mut app, at);
    assert_eq!(app.cx.view.page, Page::Group("team 29".into()));
}

#[test]
fn the_page_menus_lit_row_stays_in_sight() {
    let mut app = narrow_pages_menu();
    let view = super::view_area(&app);
    named(&mut app, NamedKey::ArrowUp); // from "All Hosts", round to the last row, the last group
    assert!(lit(&app)[0].starts_with("Team 29"), "{:?}", lit(&app));
    assert!(
        seen(&app)
            .iter()
            .any(|(t, r)| t == "Team 29" && r[1] + r[3] <= view[1] + view[3])
    );
}

#[test]
fn the_wheel_reaches_the_last_row_of_a_new_host_list() {
    let mut show = manage();
    show.new_host = true;
    let mut app = app_at(1488, stub_with(grouped(2)), show);
    let more = crate::app::cx::cards::rect_of(&app, Ctl::More).expect("More options");
    press_at(&mut app, more);
    let rows = (0..40)
        .map(|i| (format!("jump-{i:02}"), crate::app::cx::cards::Choice::None))
        .collect();
    crate::app::cx::cards::open_picker(&mut app, Ctl::Key, rows, 0);
    assert!(
        seen(&app).iter().any(|(t, _)| t == "jump-00"),
        "{:?}",
        seen(&app)
    );
    assert!(!seen(&app).iter().any(|(t, _)| t == "jump-39"));
    let view = super::view_area(&app);
    point_at(&mut app, view);
    wheel(&mut app, 60.0);
    assert!(seen(&app).iter().any(|(t, _)| t == "jump-39"));
    assert!(!seen(&app).iter().any(|(t, _)| t == "jump-00"));
    // The lit row came with the wheel, so Return has none out of sight and the arrows go on
    // from what shows.
    let chosen = |app: &App| app.cx.sheets.picker.as_ref().expect("open").sel;
    let shows = |app: &App, at: usize| seen(app).iter().any(|(t, _)| *t == format!("jump-{at:02}"));
    let before = chosen(&app);
    assert!(before > 0 && shows(&app, before), "{before}");
    named(&mut app, NamedKey::ArrowUp);
    assert_eq!(chosen(&app), before - 1);
    assert!(shows(&app, before - 1));
}

fn mark_two(app: &mut App) {
    press_key(
        app,
        ModifiersState::SHIFT,
        WinitKey::Named(NamedKey::ArrowDown),
        None,
    );
}

#[test]
fn tab_reaches_the_selection_bar() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    mark_two(&mut app);
    assert!(tab_to(&mut app, list::GROUP_BUTTON), "Group\u{2026}");
    named(&mut app, NamedKey::Enter);
    let form = app.form.as_ref().expect("the question");
    assert_eq!(form.preset["ids"].as_array().unwrap().len(), 2);
    app.form = None;
    app.overlay = Overlay::ConnectionsView;
    assert!(tab_to(&mut app, list::LABEL_BUTTON), "Label\u{2026}");
    named(&mut app, NamedKey::Space);
    assert_eq!(app.form.as_ref().expect("the question").title, "Label");
}

fn command_k(app: &mut App) {
    press_key(
        app,
        primary_mod(),
        WinitKey::Character("k".into()),
        Some("k"),
    );
}

fn menu_rows(app: &App) -> Vec<String> {
    app.cx
        .view
        .menu
        .as_ref()
        .map(|m| {
            menus::items(app, &m.kind)
                .into_iter()
                .map(|i| i.title)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn command_k_has_a_menu_for_several_hosts() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    mark_two(&mut app);
    command_k(&mut app);
    assert_eq!(menu_rows(&app), [list::GROUP_BUTTON, list::LABEL_BUTTON]);
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.form.as_ref().expect("the question").title, "Group");
}

#[test]
fn command_k_has_a_menu_for_a_typed_host() {
    let stub = stub_with(super::tests::fleet_hosts()).with(
        "host.typed_list",
        json!({"hosts": [{"id": "ty1", "display": "ssh ops@one.example", "last_ms": 5}]}),
    );
    let mut app = opened_with(stub);
    super::set_page(&mut app, Page::Recent);
    app.cx.view.cursor = Some(list::Cursor::Typed("ty1".into()));
    command_k(&mut app);
    assert_eq!(menu_rows(&app), [list::SAVE_AS, list::REMOVE]);
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        sent_named(&app, "host.typed_remove"),
        [&json!({"id": "ty1"})]
    );
}

#[test]
fn tab_reaches_the_remember_switch() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    super::set_page(&mut app, Page::Recent);
    assert!(tab_to(&mut app, list::SWITCH));
    named(&mut app, NamedKey::Space);
    assert_eq!(
        sent_named(&app, "settings.set")[0]["key"],
        "connections.remember_typed"
    );
}

#[test]
fn tab_reaches_the_rails_add_button() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    select_host(&mut app, "h3");
    assert!(tab_to(&mut app, "New group"));
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.form.as_ref().expect("the question").title, "Group");
}

fn node_of(app: &App, words: &str) -> accesskit::NodeId {
    let row = app
        .cx_accessible()
        .rows
        .into_iter()
        .find(|row| row.1.starts_with(words))
        .unwrap_or_else(|| panic!("no node {words}"));
    accesskit::NodeId(row.0)
}

#[test]
fn a_late_press_does_nothing_under_a_card_or_a_page() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    select_host(&mut app, "h5");
    let other = node_of(&app, "orders-db");
    let done = node_of(&app, rail::DONE);
    let connect = node_of(&app, "Connect");
    app.cx_card(Card::InstallKey {
        host_id: "h5".into(),
        key: None,
    });
    for node in [other, done, connect] {
        app.cx_accessible_click(node);
    }
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    assert_eq!(app.cx_selected_host().as_deref(), Some("h5"));
    assert!(sent_named(&app, "remote.open_session").is_empty());
    named(&mut app, NamedKey::Escape);
    crate::app::cx::cards::import::open_import(&mut app);
    for node in [other, done, connect] {
        app.cx_accessible_click(node);
    }
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    assert_eq!(app.cx_selected_host().as_deref(), Some("h5"));
    assert!(sent_named(&app, "remote.open_session").is_empty());
}

#[test]
fn esc_closes_after_the_search_was_emptied_in_a_wide_window() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    app.cx_text("a");
    named(&mut app, NamedKey::Backspace);
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn marks_keep_only_hosts_still_there_and_shown() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    super::set_page(&mut app, Page::Group("production".into()));
    mark_two(&mut app);
    assert_eq!(app.cx.view.marked, ["h1", "h2"]);
    // One leaves the group.
    let mut hosts = super::tests::fleet_hosts();
    hosts[1]["group"] = json!("Staging");
    let stub = app.cx.view.stub.as_mut().unwrap();
    stub.replies
        .insert("host.list".into(), Ok(Value::Array(hosts.clone())));
    super::core_event(&mut app, &json!({"kind": "host.changed", "data": {}}));
    assert_eq!(app.cx.view.marked, ["h1"]);
    // And the other is removed.
    hosts.remove(0);
    hosts[0]["group"] = json!("Production");
    let stub = app.cx.view.stub.as_mut().unwrap();
    stub.replies
        .insert("host.list".into(), Ok(Value::Array(hosts)));
    super::core_event(&mut app, &json!({"kind": "host.removed", "data": {}}));
    assert!(app.cx.view.marked.is_empty());
}

#[test]
fn tab_brings_an_install_keys_row_into_sight() {
    let mut app = opened_with(stub_with(super::tests::fleet_hosts()));
    let keys: Vec<Value> = (0..12)
        .map(|i| json!({"file": format!("/nowhere/.ssh/key_{i:02}"), "in_agent": false}))
        .collect();
    app.cx_answered("sshkey.list", &json!({ "keys": keys }));
    app.cx_card(Card::InstallKey {
        host_id: "h5".into(),
        key: None,
    });
    for _ in 0..11 {
        named(&mut app, NamedKey::Tab);
    }
    assert_eq!(app.cx.sheets.focus, Some(Ctl::KeyRow(11)));
    assert!(crate::app::cx::cards::rect_of(&app, Ctl::KeyRow(11)).is_some());
}

#[test]
fn the_lit_row_of_the_page_menu_stays_what_was_lit_when_groups_appear() {
    let mut app = narrow_pages_menu();
    named(&mut app, NamedKey::ArrowUp);
    assert!(lit(&app)[0].starts_with("Team 29"));
    let stub = app.cx.view.stub.as_mut().unwrap();
    stub.replies
        .insert("host.list".into(), Ok(Value::Array(grouped(40))));
    super::core_event(&mut app, &json!({"kind": "host.added", "data": {}}));
    assert!(lit(&app)[0].starts_with("Team 29"), "{:?}", lit(&app));
}
