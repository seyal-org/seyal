//! Drops that move a pane or a tab: every one is a `layout.move` with an Undo notice, the
//! moved pane has the keys, programs keep running and no empty tab is left.

use super::*;

fn toast_revision(app: &App) -> u64 {
    app.undo_toast
        .as_ref()
        .and_then(|toast| toast.edit)
        .expect("the notice offers Undo")
        .0
}

fn rect_of(app: &App, pane: &str) -> [f32; 4] {
    view(app, pane).rect
}

#[test]
fn a_header_dropped_on_a_pane_edge_moves_it_keeps_the_keys_and_offers_undo_that_puts_it_back() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    let before = (rect_of(&app, &left), rect_of(&app, &right));
    mv!(app, header_point(&app, &left));
    press(&mut app);
    let card = geometry_of(&app, &right).card;
    mv!(app, [card[0] + card[2] - 4.0, card[1] + card[3] * 0.5]);
    release(&mut app);
    assert_eq!(app.focused, left, "the moved pane has the keys");
    assert!(rect_of(&app, &left)[0] > rect_of(&app, &right)[0]);
    let revision = toast_revision(&app);
    assert!(
        app.toast_undo_chord(app.undo_toast.as_ref().unwrap())
            .is_some()
    );
    app.rt
        .call("edit.undo", json!({"expected_revision":revision}))
        .expect("undo");
    app.refresh_layout();
    assert_eq!((rect_of(&app, &left), rect_of(&app, &right)), before);
}

#[test]
fn a_header_dropped_on_the_empty_bar_leaves_no_empty_tab_and_undo_restores_it() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    let tabs = tab_ids(&app);
    mv!(app, header_point(&app, &left));
    press(&mut app);
    mv!(app, empty_bar_point(&app));
    release(&mut app);
    app.refresh_layout();
    assert_eq!(tab_ids(&app).len(), tabs.len() + 1);
    for tab in active_workspace_tabs(&app.last_layout) {
        assert!(tab["root"].is_object(), "no tab without a pane");
    }
    assert_eq!(app.focused, left);
    let revision = toast_revision(&app);
    app.rt
        .call("edit.undo", json!({"expected_revision":revision}))
        .expect("undo");
    app.refresh_layout();
    assert_eq!(tab_ids(&app), tabs);
    assert!(app.views.iter().any(|v| v.pane == right));
}

#[test]
fn a_header_dropped_on_a_tab_joins_it_and_the_tab_it_left_closes_when_empty() {
    let mut app = window();
    let first = app.views[0].pane.clone();
    let second = app.call("tab.create", json!({"workspace":app.workspace}));
    app.refresh_layout();
    let target = second["tab"].as_str().unwrap().to_owned();
    app.action("tab.activate", json!({"tab":tab_ids(&app)[0]}));
    app.refresh_layout();
    let tabs = tab_ids(&app).len();
    mv!(app, header_point(&app, &first));
    press(&mut app);
    let slot = Toolbar::new(&app, app.geometry().viewport[2])
        .tab_slots()
        .into_iter()
        .find(|(_, id)| *id == target)
        .unwrap()
        .0;
    mv!(app, [slot[0] + slot[2] * 0.5, slot[1] + slot[3] * 0.5]);
    assert_eq!(app.drop_preview, Some((target.clone(), "tab".into())));
    release(&mut app);
    app.refresh_layout();
    assert_eq!(tab_ids(&app).len(), tabs - 1, "the emptied tab closed");
    assert_eq!(app.tab, target);
    assert!(app.views.iter().any(|v| v.pane == first));
}

#[test]
fn a_header_dropped_between_two_tabs_makes_a_new_tab_there() {
    let mut app = window();
    let (left, _) = two_panes(&mut app);
    app.call("tab.create", json!({"workspace":app.workspace}));
    app.refresh_layout();
    let tabs = tab_ids(&app);
    app.action("tab.activate", json!({"tab":tabs[0]}));
    app.refresh_layout();
    mv!(app, header_point(&app, &left));
    press(&mut app);
    let slots = Toolbar::new(&app, app.geometry().viewport[2]).tab_slots();
    let edge = slots[1].0;
    mv!(app, [edge[0] + 1.0, edge[1] + edge[3] * 0.5]);
    assert_eq!(app.drop_preview.as_ref().map(|p| p.1.as_str()), Some("gap"));
    release(&mut app);
    app.refresh_layout();
    let now = tab_ids(&app);
    assert_eq!(now.len(), tabs.len() + 1);
    assert_eq!(now[0], tabs[0]);
    assert_eq!(now[2], tabs[1], "the new tab sits before the second one");
}

#[test]
fn a_tab_dragged_from_the_sidebar_onto_a_pane_edge_joins_it_there_and_undo_returns_it() {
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
    let visible = app.views[0].pane.clone();
    let rect = app.geometry().left_panel.expect("sidebar");
    let layout = app.panels.sidebar_view(rect);
    let row = layout
        .rows
        .iter()
        .find(|(_, i)| matches!(app.panels.navigator.get(*i), Some(panels::NavigatorRow::Tab(t)) if t.id == other))
        .expect("the tab's row")
        .0;
    mv!(app, [row[0] + row[2] * 0.5, row[1] + row[3] * 0.5]);
    press(&mut app);
    assert!(app.tab_drag.is_some());
    // Moving within the sidebar keeps the tab that was pressed; over a pane the one that was
    // shown comes back.
    mv!(app, [row[0] + row[2] * 0.5 + 30.0, row[1] + row[3] * 0.5]);
    assert_eq!(app.tab, other);
    let area = app.geometry().workspace;
    mv!(app, [area[0] + area[2] * 0.5, area[1] + area[3] * 0.5]);
    assert_eq!(app.tab, home);
    let card = geometry_of(&app, &visible).card;
    mv!(app, [card[0] + card[2] - 4.0, card[1] + card[3] * 0.5]);
    assert_eq!(app.drop_preview, Some((visible.clone(), "right".into())));
    release(&mut app);
    app.refresh_layout();
    assert_eq!(app.views.len(), 2, "the dragged tab's pane joined");
    assert_eq!(tab_ids(&app).len(), 1, "the tab that lost its panes closed");
    let revision = toast_revision(&app);
    app.rt
        .call("edit.undo", json!({"expected_revision":revision}))
        .expect("undo");
    app.refresh_layout();
    assert_eq!(tab_ids(&app).len(), 2);
}

#[test]
fn escape_or_a_drop_outside_changes_nothing() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    let before = (tab_ids(&app), rect_of(&app, &left));
    mv!(app, header_point(&app, &left));
    press(&mut app);
    // Over the status area below everything: no target.
    let [x, y, w, h] = app.geometry().workspace;
    mv!(app, [x + w * 0.5, y + h + 200.0]);
    assert!(app.drop_preview.is_none());
    release(&mut app);
    app.refresh_layout();
    assert_eq!((tab_ids(&app), rect_of(&app, &left)), before);
    // Escape while over a real target: nothing moves and the drag is over.
    mv!(app, header_point(&app, &left));
    press(&mut app);
    let card = geometry_of(&app, &right).card;
    mv!(app, [card[0] + card[2] - 4.0, card[1] + card[3] * 0.5]);
    assert!(app.drop_preview.is_some());
    let key = WinitKey::Named(NamedKey::Escape);
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    assert!(app.pane_drag.is_none() && app.drop_preview.is_none());
    release(&mut app);
    app.refresh_layout();
    assert_eq!((tab_ids(&app), rect_of(&app, &left)), before);
    assert!(app.undo_toast.is_none());
}

fn right_click(app: &mut App, point: Point) {
    move_to(app, point);
    app.open_workspace_row_menu();
}

fn menu(app: &App) -> Vec<crate::app::panels::SidebarMenuAction> {
    app.panels
        .workspace_menu
        .as_ref()
        .expect("a menu")
        .actions
        .clone()
}

#[test]
fn a_right_click_in_a_pane_at_a_prompt_opens_the_terminal_menu_and_each_item_works() {
    use crate::app::panels::SidebarMenuAction::*;
    let mut app = window();
    let pane = app.views[0].pane.clone();
    {
        let at = cell_point(&app, &pane, 4, 3);
        right_click(&mut app, at);
    }
    assert!(app.overlay == Overlay::WorkspaceMenu);
    assert_eq!(
        menu(&app),
        [
            CopySelection,
            GiveToAgent,
            PasteText,
            FindInPane,
            SplitPaneRight,
            SplitPaneDown,
            MovePaneToTab,
            ZoomPane,
            ClosePane
        ]
    );
    for (action, chord) in [
        (CopySelection, "cmd+c"),
        (FindInPane, "cmd+f"),
        (SplitPaneRight, "cmd+d"),
        (MovePaneToTab, "cmd+i"),
        (ClosePane, "cmd+w"),
    ] {
        assert_eq!(
            action.chord().map(|c| c.replace("ctrl+shift", "cmd")),
            Some(chord.to_owned()),
            "{action:?}"
        );
    }
    // Keyboard: the menu takes arrows and Enter like every other menu.
    for _ in 0..4 {
        app.workspace_menu_key(&WinitKey::Named(NamedKey::ArrowDown));
    }
    app.workspace_menu_key(&WinitKey::Named(NamedKey::Enter));
    app.finish_workspace_menu(Some(4));
    app.refresh_layout();
    assert_eq!(app.views.len(), 2, "Split Right split the clicked pane");
}

#[test]
fn a_right_click_goes_to_a_program_that_asked_for_the_mouse_and_option_opens_the_menu() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(
        &mut app,
        "stty -icanon -echo; printf '\\033[?1000h\\033[?1006h'; cat -v",
    );
    wait_for(&mut app, "mouse reporting on", |a| {
        a.rt.screen(&session)
            .is_some_and(|(screen, _)| screen.mouse)
    });
    {
        let at = cell_point(&app, &pane, 4, 3);
        right_click(&mut app, at);
    }
    assert!(app.overlay == Overlay::None, "the program has the click");
    wait_for(&mut app, "the right press", |a| {
        screen_text_of(a).contains("[<2;5;4M")
    });
    app.modifiers = ModifiersState::ALT;
    {
        let at = cell_point(&app, &pane, 4, 3);
        right_click(&mut app, at);
    }
    assert!(
        app.overlay == Overlay::WorkspaceMenu,
        "Option opens Seyal's menu"
    );
    app.finish_workspace_menu(None);
    app.modifiers = ModifiersState::SHIFT;
    {
        let at = cell_point(&app, &pane, 4, 3);
        right_click(&mut app, at);
    }
    assert!(app.overlay == Overlay::WorkspaceMenu, "Shift opens it too");
    app.modifiers = ModifiersState::empty();
}

#[test]
fn a_tab_menu_has_rename_move_close_others_and_close() {
    use crate::app::panels::SidebarMenuAction::*;
    let mut app = window();
    app.call("tab.create", json!({"workspace":app.workspace}));
    app.refresh_layout();
    let slot = Toolbar::new(&app, app.geometry().viewport[2]).tab_slots()[0].0;
    right_click(&mut app, [slot[0] + slot[2] * 0.5, slot[1] + slot[3] * 0.5]);
    let items = menu(&app);
    for wanted in [RenameTab, MoveTab, CloseOtherTabs, CloseTab] {
        assert!(items.contains(&wanted), "{wanted:?}");
    }
    let at = items.iter().position(|a| *a == MoveTab).unwrap();
    app.finish_workspace_menu(Some(at));
    assert!(
        app.pick.as_ref().is_some_and(|p| p.mover.is_some()),
        "the picker for the tab"
    );
}

#[test]
fn the_move_key_opens_one_picker_that_works_by_keyboard_and_undo_follows_its_key() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    app.call("pane.focus", json!({"pane":left}));
    app.focused = left.clone();
    let tabs = tab_ids(&app).len();
    app.run_command(keys::Command::MovePane);
    app.settle_palette();
    let mover = app
        .pick
        .as_ref()
        .and_then(|p| p.mover.clone())
        .expect("the picker");
    assert!(mover.heading().starts_with("Move "));
    // Without the mouse: type to narrow, then Enter on the first row.
    for key in ["n", "e", "w"] {
        app.pick_key(&WinitKey::Character(key.into()), false);
    }
    assert_eq!(app.filtered[0]["title"], "New tab");
    app.pick_key(&WinitKey::Named(NamedKey::Enter), false);
    app.refresh_layout();
    assert!(app.pick.is_none(), "the picker is closed");
    assert_eq!(tab_ids(&app).len(), tabs + 1);
    assert_eq!(app.focused, left, "the moved pane has the keys");
    assert!(app.views.iter().all(|v| v.pane != right));
    assert!(
        app.toast_undo_chord(app.undo_toast.as_ref().unwrap())
            .is_some()
    );
    // Escape leaves everything where it was.
    let mut again = window();
    two_panes(&mut again);
    again.run_command(keys::Command::MovePane);
    again.settle_palette();
    again.pick_key(&WinitKey::Named(NamedKey::Escape), false);
    assert!(again.pick.is_none() && again.undo_toast.is_none());
}

#[test]
fn two_panes_with_one_name_are_told_apart_by_where_they_are() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    let (a, b) = (app.move_pane_name(&left), app.move_pane_name(&right));
    assert!(a.ends_with(", left"), "{a}");
    assert!(b.ends_with(", right"), "{b}");
    assert_eq!(a.trim_end_matches(", left"), b.trim_end_matches(", right"));
    // A pane alone in its name is just the name.
    let one = window();
    assert!(!one.move_pane_name(&one.views[0].pane.clone()).contains(','));
}

#[test]
fn an_arrow_in_the_picker_chooses_a_side_and_return_puts_the_pane_there() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    app.call("pane.focus", json!({"pane":left}));
    app.focused = left.clone();
    app.run_command(keys::Command::MovePane);
    app.settle_palette();
    let before = (rect_of(&app, &left), rect_of(&app, &right));
    app.pick_key(&WinitKey::Named(NamedKey::ArrowRight), false);
    app.refresh_layout();
    assert!(app.pick.is_some(), "the arrow only chooses the place");
    assert_eq!(before, (rect_of(&app, &left), rect_of(&app, &right)));
    app.pick_key(&WinitKey::Named(NamedKey::Enter), false);
    app.refresh_layout();
    assert!(app.pick.is_none());
    assert!(rect_of(&app, &left)[0] > rect_of(&app, &right)[0]);
    assert!(app.undo_toast.is_some());
}
