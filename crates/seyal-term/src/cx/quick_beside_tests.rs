//! The Connections list beside the sidebar (F6): where it hangs, that it stays put and inside
//! the window, the rows a server holds, the keys, and what a screen reader hears.

use super::*;

fn room_of(app: &App) -> place::Room {
    place::room(app)
}

fn chip_of(app: &App) -> UiRect {
    let sidebar = app.geometry().left_panel.expect("the sidebar shows");
    app.panels.sidebar_view(sidebar).host
}

fn many(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| host(&format!("h{i}"), &format!("server-{i:02}"), json!({})))
        .collect()
}

#[test]
fn the_list_hangs_above_the_connections_row_inside_the_window() {
    let app = opened_with(hosts(&many(3)));
    let room = room_of(&app);
    let chip = chip_of(&app);
    assert!(room.beside);
    let [x, y, w, h] = room.rect;
    assert_eq!(x, chip[0], "it starts where the row does");
    assert_eq!(y + h, chip[1] - 8.0, "it ends just above the row");
    assert_eq!(w, 440.0);
    assert!(y >= 56.0 && h <= 520.0);
    // The card as drawn is that room and the panes are not dimmed.
    let layout = draw::layout(&app, &items(&app));
    assert_eq!(layout.card, room.rect);
    let mut scene = UiScene::default();
    draw(&app, &mut scene, 1280.0, 720.0);
    assert!(
        scene
            .shapes()
            .iter()
            .all(|s| s.rect != [0.0, 0.0, 1280.0, 720.0]),
        "nothing covers the panes"
    );
}

#[test]
fn with_the_sidebar_hidden_it_is_the_card_in_the_middle_and_dims_the_window() {
    let mut app = opened_with(hosts(&many(3)));
    app.panels.sidebar_on = false;
    let room = room_of(&app);
    assert!(!room.beside);
    assert_eq!(room.rect, card(1280.0, 720.0));
    let mut scene = UiScene::default();
    draw(&app, &mut scene, 1280.0, 720.0);
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.rect == [0.0, 0.0, 1280.0, 720.0]),
        "the middle card keeps its scrim"
    );
}

#[test]
fn on_the_rail_it_opens_to_the_right_of_the_tile() {
    let mut app = opened_with(hosts(&many(3)));
    app.panels.rail = true;
    let sidebar = app.geometry().left_panel.unwrap();
    let chip = chip_of(&app);
    let [x, y, _, h] = room_of(&app).rect;
    assert!(room_of(&app).beside);
    assert_eq!(x, chip[0] + chip[2] + 8.0);
    assert!(x > sidebar[0] + sidebar[2] - 1.0);
    assert!(y + h <= chip[1] + chip[3] + 0.5);
}

#[test]
fn it_keeps_its_place_and_size_while_hosts_come_and_go() {
    let mut app = opened_with(hosts(&many(2)));
    let before = draw::layout(&app, &items(&app));
    let first_row = before.lines[1].1;
    app.cx.quick.data.hosts = crate::app::cx::hosts::hosts_from(&Value::Array(many(9)));
    let after = draw::layout(&app, &items(&app));
    assert_eq!(before.card, after.card, "the card does not grow or move");
    assert_eq!(first_row, after.lines[1].1, "nor does a row it keeps");
}

#[test]
fn a_long_list_scrolls_inside_a_low_window() {
    let mut app = opened_with(hosts(&many(60)));
    for height in [760.0, 520.0, 440.0] {
        app.viewport_size = (1280, height as u32);
        let room = room_of(&app).rect;
        let layout = draw::layout(&app, &items(&app));
        assert_eq!(layout.card, room, "{height}");
        assert!(
            room[1] >= 0.0 && room[1] + room[3] <= height,
            "{height}: {room:?}"
        );
        assert!(layout.lines.len() < 60 && layout.total > layout.lines.len());
        for (_, rect) in &layout.lines {
            assert!(rect[1] + rect[3] <= room[1] + room[3], "{height}");
        }
    }
    // The wheel moves the window of rows, not the card.
    let card = draw::layout(&app, &items(&app)).card;
    app.cx_wheel(MouseScrollDelta::LineDelta(0.0, -5.0));
    let laid = draw::layout(&app, &items(&app));
    assert!(laid.first > 0);
    assert_eq!(laid.card, card);
}

/// A server with `panes` open, in the list.
fn with_panes(ids: &[&str]) -> App {
    let mut app = opened_with(hosts(&[host("h1", "orders-db", json!({}))]));
    panes_on(&mut app, "h1", "orders-db", ids);
    // The panes are in the tab that is shown.
    let tab = app.tab.clone();
    for row in &mut app.panels.rows {
        row.tab.clone_from(&tab);
    }
    app
}

#[test]
fn a_server_lists_its_open_panes_under_it_when_it_has_more_than_one() {
    // None, one and two panes.
    let none = opened_with(hosts(&[host("h1", "orders-db", json!({}))]));
    let none_items = items(&none);
    assert!(rows::rows(&none_items).all(|(_, r)| !matches!(r.target, Target::Pane { .. })));
    let one = with_panes(&["p7"]);
    assert_eq!(listed(&one), ["# Open now", "orders-db"]);
    let two = with_panes(&["p7", "p8"]);
    assert_eq!(listed(&two), ["# Open now", "orders-db", "t", "t"]);
    let items = items(&two);
    let rows: Vec<&Row> = rows::rows(&items).map(|(_, r)| r).collect();
    assert_eq!(
        rows[1].target,
        Target::Pane {
            host: "h1".into(),
            pane: "p7".into()
        }
    );
    assert!(rows[1].spoken.contains("in the tab"), "{}", rows[1].spoken);
    assert!(rows[1].cap.as_deref().is_some_and(|c| c.ends_with(" tab")));
    // What a screen reader hears of the server: name, label and its open panes.
    assert!(
        rows[0].spoken.contains("2 panes open"),
        "{}",
        rows[0].spoken
    );
}

#[test]
fn a_press_on_a_pane_under_a_server_goes_to_that_pane() {
    let mut app = with_panes(&["p7", "p8"]);
    let layout = draw::layout(&app, &items(&app));
    let target = Target::Pane {
        host: "h1".into(),
        pane: "p8".into(),
    };
    let rect = layout
        .hits
        .iter()
        .find(|(_, hit)| *hit == Hit::Row(target.clone()))
        .map(|(rect, _)| *rect)
        .expect("the pane row shows");
    app.pointer = (
        f64::from(rect[0] + rect[2] * 0.5) * f64::from(app.scale),
        f64::from(rect[1] + rect[3] * 0.5) * f64::from(app.scale),
    );
    click(&mut app);
    assert_eq!(acts(&app), [("pane.focus".into(), json!({"pane": "p8"}))]);
    assert!(app.overlay == Overlay::None);
}

/// F6.3: Return goes to the pane of an open server or opens a tab for a closed one; the
/// primary key with Return always opens a tab, Alt with Return always splits. On a pane row
/// Return goes there and the other two open the server again.
#[test]
fn the_keys_of_the_list_act_on_open_closed_and_pane_rows() {
    let rows: [(&str, &[&str], Option<&str>); 2] =
        [("open", &["p7", "p8"], None), ("closed", &[], None)];
    for (kind, ids, _) in rows {
        for (mods, want) in [
            (
                ModifiersState::empty(),
                if ids.is_empty() { "new_tab" } else { "pane" },
            ),
            (primary_mod(), "new_tab"),
            (ModifiersState::ALT, "split"),
        ] {
            let mut app = with_panes(ids);
            enter(&mut app, mods);
            let acted = acts(&app);
            assert_eq!(acted.len(), 1, "{kind} {mods:?}: {acted:?}");
            if want == "pane" {
                assert_eq!(acted[0], ("pane.focus".into(), json!({"pane": "p7"})));
            } else {
                assert_eq!(acted[0].0, "remote.open_session", "{kind} {mods:?}");
                assert_eq!(acted[0].1["placement"], want, "{kind} {mods:?}");
            }
        }
    }
    for (mods, want) in [
        (ModifiersState::empty(), "pane"),
        (primary_mod(), "new_tab"),
        (ModifiersState::ALT, "split"),
    ] {
        let mut app = with_panes(&["p7", "p8"]);
        named(&mut app, NamedKey::ArrowDown);
        enter(&mut app, mods);
        let acted = acts(&app);
        if want == "pane" {
            assert_eq!(acted, [("pane.focus".into(), json!({"pane": "p7"}))]);
        } else {
            assert_eq!(acted[0].0, "remote.open_session", "{mods:?}");
            assert_eq!(acted[0].1["placement"], want, "{mods:?}");
            assert_eq!(acted[0].1["host_id"], "h1");
        }
    }
}

#[test]
fn the_two_rows_under_the_list_say_what_they_do() {
    let app = opened_with(hosts(&many(2)));
    for words in [draw::NEW_CONNECTION, draw::MANAGE, draw::OPENS_TAB] {
        assert!(says(&app, words), "{words}: {:?}", drawn(&app));
    }
    let layout = draw::layout(&app, &items(&app));
    let new = layout.control_rect(&Hit::NewHost).expect("New Connection");
    let manage = layout.control_rect(&Hit::Manage).expect("Manage");
    assert_eq!(manage[1] - new[1], 30.0, "stacked, in that order");
    assert_eq!(new[0], manage[0]);
}

#[test]
fn nothing_is_edited_in_the_list_and_no_key_goes_behind_it() {
    let mut app = opened_with(hosts(&many(2)));
    let layout = draw::layout(&app, &items(&app));
    // The only controls are the field, the rows and their connect buttons, and the two rows.
    assert!(layout.hits.iter().all(|(_, hit)| matches!(
        hit,
        Hit::Row(_)
            | Hit::Button(..)
            | Hit::NewHost
            | Hit::Manage
            | Hit::SaveThese
            | Hit::ChooseConfig
    )));
    assert!(app.cx_open(), "the list has the keys while it is up");
    type_in(&mut app, "serv");
    assert_eq!(app.cx.quick.field, "serv");
}

#[test]
fn a_press_outside_or_on_the_row_again_or_esc_closes_the_list() {
    let mut app = opened_with(hosts(&many(2)));
    // Outside: on the panes.
    app.pointer = (900.0 * f64::from(app.scale), 300.0 * f64::from(app.scale));
    assert!(app.cx_press());
    assert!(app.overlay == Overlay::None);
    // The Connections row again.
    let mut app = opened_with(hosts(&many(2)));
    let chip = chip_of(&app);
    app.pointer = (
        f64::from(chip[0] + chip[2] * 0.5) * f64::from(app.scale),
        f64::from(chip[1] + chip[3] * 0.5) * f64::from(app.scale),
    );
    assert!(
        app.cx_press(),
        "the press is the list's, so the row does not open it again"
    );
    assert!(app.overlay == Overlay::None);
    // Esc.
    let mut app = opened_with(hosts(&many(2)));
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn every_row_shows_its_label_and_a_screen_reader_hears_it() {
    let prod_host = host("h1", "orders-db", json!({"environment_label": prod()}));
    let app = opened_with(hosts(&[prod_host]));
    let said: Vec<String> = accessible(&app).rows.into_iter().map(|r| r.1).collect();
    assert!(
        said.iter()
            .any(|s| s.contains("orders-db") && s.contains("prod")),
        "{said:?}"
    );
    assert!(said.iter().any(|s| s == draw::NEW_CONNECTION), "{said:?}");
    assert!(said.iter().any(|s| s == draw::MANAGE), "{said:?}");
}
