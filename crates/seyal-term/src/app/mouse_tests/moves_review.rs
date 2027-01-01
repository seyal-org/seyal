//! Review fixes for moves: the notice offers Undo only for a move that changed something, a
//! click that wobbles keeps the clicked tab, Escape cancels a drag, and a tab's only pane dropped
//! between tabs moves as the tab.

use super::*;
use crate::app::move_pick::Source;

fn sidebar_row(app: &App, tab: &str) -> [f32; 4] {
    let rect = app.geometry().left_panel.expect("sidebar");
    let layout = app.panels.sidebar_view(rect);
    layout
        .rows
        .iter()
        .find(|(_, i)| matches!(app.panels.navigator.get(*i), Some(panels::NavigatorRow::Tab(t)) if t.id == tab))
        .expect("the tab's row")
        .0
}

#[test]
fn a_move_that_changes_nothing_says_nothing_and_never_offers_another_edits_undo() {
    let mut app = window();
    app.call("tab.create", json!({"workspace":app.workspace}));
    app.refresh_layout();
    // An earlier edit is in the history.
    app.call(
        "workspace.rename",
        json!({"workspace":app.workspace,"name":"earlier"}),
    );
    let tabs = tab_ids(&app);
    let workspace = app.workspace.clone();
    let at = tabs.iter().position(|t| *t == app.tab).unwrap();
    let before = app.rt.call("edit.history", json!({})).unwrap()["revision"].clone();
    assert!(app.move_layout(
        &Source::Tab(app.tab.clone()),
        json!({"kind":"new_tab","workspace":workspace,"index":at}),
        "Moved",
    ));
    assert!(app.undo_toast.is_none(), "nothing moved, nothing said");
    assert_eq!(
        app.rt.call("edit.history", json!({})).unwrap()["revision"],
        before
    );
    // A move that changes the place offers exactly its own edit.
    let other = if at == 0 { 1 } else { 0 };
    assert!(app.move_layout(
        &Source::Tab(app.tab.clone()),
        json!({"kind":"new_tab","workspace":workspace,"index":other}),
        "Moved",
    ));
    let history = app.rt.call("edit.history", json!({})).unwrap();
    assert_eq!(
        toast_revision_of(&app),
        history["revision"].as_u64().unwrap()
    );
    assert_eq!(history["undo"]["label"], "Undo Move Tab");
}

fn toast_revision_of(app: &App) -> u64 {
    app.undo_toast
        .as_ref()
        .and_then(|t| t.edit)
        .expect("notice")
        .0
}

#[test]
fn a_click_on_a_tab_in_the_title_bar_with_a_little_movement_keeps_that_tab() {
    for wobble in [5.0_f32, 8.0, 15.0] {
        let mut app = window();
        ck!(app, tool_point(&app, |t| *t == Tool::NewTab));
        app.refresh_layout();
        let tabs = tab_ids(&app);
        let shown = app.tab.clone();
        let clicked = tabs.iter().find(|t| **t != shown).unwrap().clone();
        let slot = Toolbar::new(&app, app.geometry().viewport[2])
            .tab_slots()
            .into_iter()
            .find(|(_, id)| *id == clicked)
            .unwrap()
            .0;
        let start = [slot[0] + slot[2] * 0.4, slot[1] + slot[3] * 0.5];
        mv!(app, start);
        press(&mut app);
        assert_eq!(app.tab, clicked);
        mv!(app, [start[0] + wobble, start[1]]);
        release(&mut app);
        app.refresh_layout();
        assert_eq!(app.tab, clicked, "{wobble} points");
        assert_eq!(tab_ids(&app), tabs);
        assert!(app.undo_toast.is_none());
    }
}

#[test]
fn a_click_on_a_sidebar_tab_with_a_little_movement_keeps_that_tab() {
    for wobble in [5.0_f32, 8.0, 15.0] {
        let mut app = window();
        app.call("settings.set", json!({"key":"ui.tabs","value":"sidebar"}));
        app.read_panel_settings();
        let home = tab_ids(&app)[0].clone();
        let other = app.call("tab.create", json!({"workspace":app.workspace}))["tab"]
            .as_str()
            .unwrap()
            .to_owned();
        app.action("tab.activate", json!({"tab":home}));
        app.refresh_layout();
        app.refresh_navigator();
        let row = sidebar_row(&app, &other);
        let start = [row[0] + row[2] * 0.5, row[1] + row[3] * 0.5];
        mv!(app, start);
        press(&mut app);
        assert_eq!(app.tab, other);
        mv!(app, [start[0] + wobble, start[1]]);
        release(&mut app);
        app.refresh_layout();
        assert_eq!(app.tab, other, "{wobble} points");
        assert_eq!(tab_ids(&app).len(), 2);
    }
}

#[test]
fn a_tab_dragged_onto_a_pane_and_released_on_its_middle_stays_shown() {
    let mut app = window();
    app.call("tab.create", json!({"workspace":app.workspace}));
    app.refresh_layout();
    let tabs = tab_ids(&app);
    app.action("tab.activate", json!({"tab":tabs[0]}));
    app.refresh_layout();
    let slot = Toolbar::new(&app, app.geometry().viewport[2]).tab_slots()[1].0;
    mv!(app, [slot[0] + slot[2] * 0.5, slot[1] + slot[3] * 0.5]);
    press(&mut app);
    assert_eq!(app.tab, tabs[1]);
    mv!(app, [slot[0] + slot[2] * 0.5 + 10.0, slot[1] + 2.0]);
    let card = app.geometry().workspace;
    mv!(app, [card[0] + card[2] * 0.5, card[1] + card[3] * 0.5]);
    assert_eq!(app.tab, tabs[0], "over a pane the other tab is shown");
    release(&mut app);
    app.refresh_layout();
    assert_eq!(app.tab, tabs[1], "nothing moved: the clicked tab stays");
}

#[test]
fn escape_cancels_a_pane_drag_and_a_tab_drag_and_the_program_never_sees_it() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    let before = (tab_ids(&app), rect_of_pane(&app, &left));
    mv!(app, header_point(&app, &left));
    press(&mut app);
    let card = geometry_of(&app, &right).card;
    mv!(app, [card[0] + card[2] - 4.0, card[1] + card[3] * 0.5]);
    assert!(app.drop_preview.is_some());
    escape(&mut app);
    assert!(app.pane_drag.is_none() && app.drop_preview.is_none());
    release(&mut app);
    app.refresh_layout();
    assert_eq!((tab_ids(&app), rect_of_pane(&app, &left)), before);
    assert!(app.undo_toast.is_none());

    // A tab: pressed, carried onto a pane, Escape brings the view back.
    let mut app = window();
    app.call("tab.create", json!({"workspace":app.workspace}));
    app.refresh_layout();
    let tabs = tab_ids(&app);
    app.action("tab.activate", json!({"tab":tabs[0]}));
    app.refresh_layout();
    let slot = Toolbar::new(&app, app.geometry().viewport[2]).tab_slots()[1].0;
    mv!(app, [slot[0] + slot[2] * 0.5, slot[1] + slot[3] * 0.5]);
    press(&mut app);
    mv!(app, [slot[0] + slot[2] * 0.5 + 10.0, slot[1] + 2.0]);
    let area = app.geometry().workspace;
    mv!(app, [area[0] + area[2] * 0.5, area[1] + area[3] * 0.5]);
    escape(&mut app);
    assert!(app.tab_drag.is_none() && app.drop_preview.is_none());
    assert_eq!(app.tab, tabs[0], "the view is as before the press");
    release(&mut app);
    assert_eq!(tab_ids(&app), tabs);
    assert!(app.undo_toast.is_none());
}

fn rect_of_pane(app: &App, pane: &str) -> [f32; 4] {
    view(app, pane).rect
}

fn escape(app: &mut App) {
    let key = WinitKey::Named(NamedKey::Escape);
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
}

#[test]
fn a_tabs_only_pane_dropped_between_tabs_moves_the_tab_where_the_line_shows() {
    let mut app = window();
    for _ in 0..2 {
        app.call("tab.create", json!({"workspace":app.workspace}));
    }
    app.refresh_layout();
    let tabs = tab_ids(&app);
    app.call("tab.rename", json!({"tab":tabs[0],"name":"typed name"}));
    app.refresh_layout();
    let pane = active_workspace_tabs(&app.last_layout)
        .iter()
        .find(|t| t["id"] == tabs[0].as_str())
        .and_then(|t| {
            let mut panes = Vec::new();
            tabstrip::collect(&t["root"], &mut panes);
            panes.pop()
        })
        .expect("the first tab's pane");
    // The line after the last tab: index 3. The tab is first, so it lands at the end.
    let workspace = app.workspace.clone();
    app.drop_pane_on_tabs(&pane, &format!("{workspace}\u{1f}3"), "gap");
    app.refresh_layout();
    let now = tab_ids(&app);
    assert_eq!(now.len(), 3, "no tab was left empty or added");
    assert_eq!(now[2], tabs[0], "it lands where the line shows");
    let name = active_workspace_tabs(&app.last_layout)
        .iter()
        .find(|t| t["id"] == tabs[0].as_str())
        .map(|t| t["name"].clone());
    assert_eq!(name, Some(json!("typed name")), "the tab keeps its name");
    // Dropped at its own place it changes nothing.
    app.undo_toast = None;
    app.drop_pane_on_tabs(&pane, &format!("{workspace}\u{1f}2"), "gap");
    app.refresh_layout();
    assert_eq!(tab_ids(&app), now);
    assert!(app.undo_toast.is_none());
}

#[test]
fn a_new_workspace_from_a_pane_is_named_like_the_pane() {
    let mut app = window();
    let (left, _) = two_panes(&mut app);
    assert!(app.move_pane_name(&left).contains(", left"));
    app.open_move_picker(Source::Pane(left));
    let mover = app
        .pick
        .as_ref()
        .and_then(|p| p.mover.clone())
        .expect("picker");
    let name = mover
        .entries
        .iter()
        .find_map(|e| e.destination["name"].as_str())
        .expect("a new workspace");
    assert!(!name.contains(", "), "{name}");
}
