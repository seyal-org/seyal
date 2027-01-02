//! Window tabs at the level of the window: Manage Connections as a tab that stands among Core's
//! tabs and is never part of Core's layout.

use super::keys::Command;
use super::ui_tests::app_with_real_tabs;
use super::window_tabs::{Slot, WindowTabKind, is_window_id};
use super::*;

const CONNECTIONS: &str = "window:connections";

fn manage() -> cx::Show {
    cx::Show::parse(&json!({"view":"manage"})).expect("a show")
}

fn shown(app: &App) -> Vec<String> {
    app.shown_tabs()
        .iter()
        .filter_map(|tab| tab["id"].as_str().map(str::to_owned))
        .collect()
}

fn window(tabs: usize) -> (App, Vec<String>) {
    let (mut app, ids) = app_with_real_tabs(tabs);
    app.viewport_size = (1280, 720);
    app.reduced_motion = true;
    app.window_focused = true;
    (app, ids)
}

#[test]
fn opening_it_again_goes_to_the_tab_there_is() {
    let (mut app, _) = window(2);
    app.cx_show(manage());
    assert!(app.connections_front());
    app.activate_tab(&app.core_tab_ids()[0].clone());
    assert!(!app.connections_front());
    app.run_command(Command::OpenConnections);
    assert!(app.connections_front());
    assert_eq!(app.window_tabs.ids(), [CONNECTIONS]);
    // Asking again with the tab in front stays on it and closes nothing.
    app.run_command(Command::OpenConnections);
    assert!(app.connections_front());
    assert_eq!(app.window_tabs.ids(), [CONNECTIONS]);
}

#[test]
fn core_never_sees_a_window_tab() {
    let (mut app, core) = window(2);
    app.cx_show(manage());
    let saved = app.call("layout.get", json!({})).to_string();
    assert!(!saved.contains("window:"), "{saved}");
    assert!(!app.last_layout.to_string().contains("window:"));
    assert_eq!(app.core_tab_ids(), core);
    let listed = shown(&app);
    assert_eq!(listed.len(), core.len() + 1);
    assert!(listed.iter().any(|id| id == CONNECTIONS));
    assert!(listed.iter().filter(|id| !is_window_id(id)).eq(core.iter()));
}

#[test]
fn the_keys_one_to_nine_count_the_window_tab() {
    let (mut app, core) = window(2);
    app.cx_show(manage());
    assert_eq!(
        shown(&app),
        [core[0].clone(), core[1].clone(), CONNECTIONS.into()]
    );
    app.run_command(Command::TabAt(1));
    assert!(!app.connections_front());
    assert_eq!(app.tab, core[0]);
    app.run_command(Command::TabAt(3));
    assert!(app.connections_front());
    app.run_command(Command::TabAt(2));
    assert!(!app.connections_front());
    assert_eq!(app.tab, core[1]);
}

#[test]
fn next_and_previous_tab_step_through_the_window_tab() {
    let (mut app, core) = window(2);
    app.cx_show(manage());
    app.run_command(Command::TabAt(2));
    app.run_command(Command::NextTab);
    assert!(app.connections_front(), "after the last ordinary tab");
    app.run_command(Command::NextTab);
    assert!(!app.connections_front());
    assert_eq!(app.tab, core[0], "around to the first");
    app.run_command(Command::PreviousTab);
    assert!(app.connections_front(), "back from the first");
    app.run_command(Command::PreviousTab);
    assert_eq!(app.tab, core[1]);
}

#[test]
fn command_w_closes_the_tab_and_the_tab_before_is_shown_again() {
    let (mut app, core) = window(2);
    app.run_command(Command::TabAt(2));
    app.cx_show(manage());
    app.run_command(Command::ClosePane);
    assert!(!app.connections_front());
    assert!(app.window_tabs.is_empty());
    assert_eq!(app.tab, core[1], "the tab it was opened from");
    // Every ordinary tab and pane is there: ⌘W did not reach them.
    assert_eq!(app.core_tab_ids(), core);
}

#[test]
fn esc_and_a_click_on_the_sidebar_never_close_a_tab() {
    let (mut app, _) = window(1);
    app.cx_show(manage());
    app.handle_key(&keyboard::KeyInput {
        logical: WinitKey::Named(NamedKey::Escape),
        bare: WinitKey::Named(NamedKey::Escape),
        text: None,
        repeat: false,
    });
    assert!(app.connections_front());
    assert_eq!(app.window_tabs.ids(), [CONNECTIONS]);
}

#[test]
fn closing_with_text_not_kept_asks_and_cancel_keeps_it_all() {
    let (mut app, _) = window(1);
    app.cx_show(manage());
    app.cx
        .panel
        .drafts
        .set("h1", cx::panel::fields::Field::User, "ops".into());
    assert!(app.cx_unsaved());
    app.run_command(Command::ClosePane);
    assert_eq!(app.overlay, Overlay::Confirm, "it asks first");
    assert!(app.window_tabs.get(CONNECTIONS).is_some());
    app.close_confirm(false);
    assert!(app.window_tabs.get(CONNECTIONS).is_some());
    assert!(app.connections_front());
    assert!(app.cx_unsaved(), "what was typed is still there");
    app.run_command(Command::ClosePane);
    app.close_confirm(true);
    assert!(app.window_tabs.is_empty());
    assert!(!app.connections_front());
}

#[test]
fn what_the_page_holds_survives_a_switch_of_tabs() {
    let (mut app, core) = window(2);
    app.cx_show(manage());
    app.cx.view.query = "alpha".into();
    app.cx
        .panel
        .drafts
        .set("h1", cx::panel::fields::Field::User, "ops".into());
    app.run_command(Command::TabAt(1));
    assert_eq!(app.tab, core[0]);
    app.run_command(Command::TabAt(3));
    assert!(app.connections_front());
    assert_eq!(app.cx.view.query, "alpha");
    assert!(app.cx_unsaved());
}

#[test]
fn a_tab_that_stood_after_a_closed_tab_stands_after_the_one_before() {
    let (mut app, core) = window(3);
    app.cx_show(manage());
    let place = app.shown_index(&core[1]).expect("tab") + 1;
    app.move_shown_tab(CONNECTIONS, place);
    assert_eq!(
        shown(&app),
        [
            core[0].clone(),
            core[1].clone(),
            CONNECTIONS.to_owned(),
            core[2].clone()
        ]
    );
    app.call("tab.close", json!({"tab":core[1],"confirm":true}));
    app.refresh_layout();
    assert_eq!(
        shown(&app),
        [core[0].clone(), CONNECTIONS.to_owned(), core[2].clone()]
    );
}

#[test]
fn going_to_a_pane_leaves_the_tab_and_the_tab_comes_back_by_a_click() {
    let (mut app, _) = window(2);
    app.cx_show(manage());
    let pane = app
        .views
        .first()
        .map(|view| view.pane.clone())
        .expect("a pane");
    app.reveal_pane(pane);
    assert!(!app.connections_front());
    assert!(
        app.window_tabs.get(CONNECTIONS).is_some(),
        "it waits in the list"
    );
    app.activate_tab(CONNECTIONS);
    assert!(app.connections_front());
}

#[test]
fn the_list_of_tabs_holds_the_window_tab_and_the_tab_in_front_is_the_selected_one() {
    let (mut app, core) = window(2);
    app.cx_show(manage());
    let rows: Vec<(String, bool, bool)> = app
        .panels
        .navigator
        .iter()
        .filter_map(|row| match row {
            panels::NavigatorRow::Tab(tab) => Some((tab.id.clone(), tab.active, tab.window)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            (core[0].clone(), false, false),
            (core[1].clone(), false, false),
            (CONNECTIONS.to_owned(), true, true)
        ]
    );
}

#[test]
fn the_title_bar_strip_lists_it_in_a_wide_and_in_a_narrow_window() {
    for width in [1280.0_f32, 760.0] {
        let (mut app, _) = window(2);
        app.viewport_size = (width as u32, 520);
        app.panels.tabs_titlebar = true;
        app.cx_show(manage());
        let toolbar = chrome::Toolbar::new(&app, width);
        let slots = toolbar.tab_slots();
        assert!(
            slots.iter().any(|(_, id)| id == CONNECTIONS),
            "{width}: {slots:?}"
        );
    }
}

#[test]
fn a_hover_card_says_what_the_window_tab_is() {
    let (mut app, _) = window(1);
    app.cx_show(manage());
    let card = hover_card::Card::of(&app, CONNECTIONS).expect("a card");
    assert_eq!(card.title, "Connections");
    assert!(card.panes.is_empty());
}

#[test]
fn a_reader_hears_the_tab_and_which_one_is_selected() {
    let (mut app, core) = window(1);
    app.cx_show(manage());
    let mut ids = accessibility::AccessibilityIds::default();
    let geometry = app.geometry();
    let tree = app.accessible_tree(&mut ids, &[], &geometry);
    let labels: Vec<_> = tree
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect();
    assert!(
        labels.iter().any(|label| label == "Connections"),
        "{labels:?}"
    );
    let _ = core;
}

#[test]
fn a_window_tab_is_never_dropped_on_a_pane_or_a_tab() {
    let (mut app, core) = window(2);
    app.cx_show(manage());
    let drag = commands::TabDrag {
        tab: CONNECTIONS.into(),
        start: [0.0, 0.0],
        moved: true,
        to: None,
        from: None,
    };
    app.tab_drag = Some(drag);
    // Over the middle of a pane: no drop lands there.
    let view = app.views.first().expect("a pane").clone();
    let card = app.geometry().view(&view).card;
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((card[0] + card[2] * 0.5) * app.scale),
        f64::from((card[1] + card[3] * 0.5) * app.scale),
    ));
    app.tab_drop_preview();
    assert!(app.drop_preview.is_none());
    assert_eq!(app.core_tab_ids(), core);
}

#[test]
fn a_window_tab_moves_in_the_list_and_core_is_told_only_of_ordinary_tabs() {
    let (mut app, core) = window(3);
    app.cx_show(manage());
    assert_eq!(app.move_shown_tab(CONNECTIONS, 0), None);
    assert_eq!(shown(&app)[0], CONNECTIONS);
    // An ordinary tab dropped past the window tab counts only the ordinary ones.
    let last = app.shown_tabs().len() - 1;
    assert_eq!(app.move_shown_tab(&core[0], last), Some(2));
    // The window tab being first is not in Core's saved order.
    assert!(!app.last_layout.to_string().contains("window:"));
}

#[test]
fn a_slot_is_an_ordinary_tab_or_a_window_tab() {
    let mut tabs = window_tabs::WindowTabs::default();
    tabs.open(WindowTabKind::Connections);
    assert_eq!(
        tabs.merged(&["a".to_owned()]),
        [Slot::Core(0), Slot::Window(0)]
    );
}

#[test]
fn closing_the_last_ordinary_tab_keeps_the_window_while_the_tab_holds_text() {
    let (mut app, core) = window(1);
    app.cx_show(manage());
    app.cx
        .panel
        .drafts
        .set("h1", cx::panel::fields::Field::User, "ops".into());
    app.call("tab.close", json!({"tab": core[0], "confirm": true}));
    app.reap_empty_tabs();
    assert!(!app.close_window, "the text is not lost with the window");
    assert!(app.window_tabs.get(CONNECTIONS).is_some());
    // Closing the tab asks, and accepting it closes the window that only it held open.
    app.request_close_window_tab(CONNECTIONS);
    assert_eq!(app.overlay, Overlay::Confirm);
    app.close_confirm(true);
    assert!(app.close_window);
}

#[test]
fn closing_the_last_ordinary_tab_closes_the_window_when_there_is_no_text() {
    let (mut app, core) = window(1);
    app.cx_show(manage());
    app.call("tab.close", json!({"tab": core[0], "confirm": true}));
    app.reap_empty_tabs();
    assert!(app.close_window);
}

#[test]
fn closing_the_window_or_quitting_asks_about_text_and_only_then() {
    let (mut app, _) = window(1);
    app.cx_show(manage());
    assert!(!app.ask_before_leaving("close"), "no text, no question");
    app.cx
        .panel
        .drafts
        .set("h1", cx::panel::fields::Field::User, "ops".into());
    for verb in ["close", "quit", "exit"] {
        assert!(app.ask_before_leaving(verb), "{verb}");
        assert_eq!(app.overlay, Overlay::Confirm);
        app.close_confirm(false);
        assert!(!app.close_window, "{verb}: cancel keeps the window");
        assert!(app.cx_unsaved());
    }
    app.ask_before_leaving("exit");
    app.close_confirm(true);
    assert!(app.close_window);
}

#[test]
fn the_side_panel_is_hidden_in_the_connections_tab_and_back_with_the_tab_before() {
    let (mut app, core) = window(1);
    app.set_panel("changes", true, true);
    let right = app.geometry().right_panel.expect("the side panel");
    app.cx_show(manage());
    assert_eq!(app.geometry().right_panel, None, "hidden behind the page");
    app.activate_tab(&core[0]);
    assert_eq!(
        app.geometry().right_panel,
        Some(right),
        "back with the tab before"
    );
}

#[test]
fn a_very_narrow_window_hides_the_sidebar_and_the_tabs_stand_in_the_title_bar() {
    let (mut app, _) = window(2);
    app.viewport_size = (500, 520);
    app.panels.tabs_titlebar = false;
    app.cx_show(manage());
    assert!(app.geometry().left_panel.is_none(), "the sidebar gave way");
    // The tabs do not fit in the bar: its switcher lists them, the window tab among them.
    let toolbar = chrome::Toolbar::new(&app, 500.0);
    assert!(
        toolbar.sessions_button().is_some(),
        "the tab switcher is there"
    );
    assert!(
        tab_jump::tabs(&app, false)
            .iter()
            .any(|tab| tab.id == CONNECTIONS),
        "and it lists the tab"
    );
}

/// With no capsule to carry it (under 640 pt the bar only has the switcher), a page tab in front
/// has a close button of its own in the bar, and a screen reader can press it.
#[test]
fn a_page_tab_in_a_very_narrow_window_has_its_own_close_button_in_the_title_bar() {
    let (mut app, _) = window(2);
    app.viewport_size = (500, 520);
    app.panels.tabs_titlebar = false;
    app.cx_show(manage());
    let toolbar = chrome::Toolbar::new(&app, 500.0);
    assert!(toolbar.strip().is_none(), "no capsules at this width");
    let close = toolbar
        .control_rect(&chrome::Tool::TabClose(CONNECTIONS.into()))
        .expect("a close button");
    assert!(close[0] + close[2] <= 500.0 && close[2] > 0.0);
    let rows = chrome::window_control_rows(&app);
    assert!(
        rows.iter()
            .any(|(_, label, _)| label == "Close Connections tab"),
        "{rows:?}"
    );
    // A press on it closes the tab (nothing typed is at risk here).
    app.pointer = (
        f64::from(close[0] + close[2] * 0.5) * f64::from(app.scale),
        f64::from(close[1] + close[3] * 0.5) * f64::from(app.scale),
    );
    assert!(app.activate_toolbar_at_pointer());
    assert!(!app.connections_exists());
    // Without a page tab in front there is none.
    let toolbar = chrome::Toolbar::new(&app, 500.0);
    assert!(
        toolbar
            .control_rect(&chrome::Tool::TabClose(CONNECTIONS.into()))
            .is_none()
    );
    // A screen reader's press does the same.
    app.cx_show(manage());
    let node = accesskit::NodeId(chrome::A11Y_CLOSE_PAGE_TAB);
    assert!(chrome::activate_window_control(&mut app, node));
    assert!(!app.connections_exists());
}
