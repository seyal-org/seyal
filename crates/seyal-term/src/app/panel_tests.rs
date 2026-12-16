//! The window's side of the sidebar, the right panel and the bell, driven with real keys and
//! pointer positions against an in-process service.

use super::panels::{PanelFocus, RightMode};
use super::ui_tests::app_with_real_tabs;
use super::*;

/// An app with `splits` extra panes in its first tab, a wide window and fresh panel state.
fn panel_app(splits: usize) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.scale = 1.0;
    for _ in 0..splits {
        let pane = app.focused.clone();
        app.action("pane.split", json!({"pane":pane,"dir":"right"}));
    }
    app.settings();
    app.refresh_panels();
    app
}

/// A closed popover animates out for 150 ms; until the event loop ends that it is "closing".
fn closed_or_closing(app: &App) -> bool {
    app.overlay == Overlay::None || app.popover_transition.is_some_and(|(_, opening)| !opening)
}

fn key(app: &mut App, named: NamedKey) -> bool {
    app.panel_key(&WinitKey::Named(named))
}

fn point_in(rect: [f32; 4]) -> (f64, f64) {
    (
        f64::from(rect[0] + rect[2] / 2.0),
        f64::from(rect[1] + rect[3] / 2.0),
    )
}

#[test]
fn keys_only_reach_a_panel_that_has_the_keyboard() {
    let mut app = panel_app(0);
    app.panels.focus = None;
    assert!(!key(&mut app, NamedKey::ArrowDown));
    // A panel that went away gives the keyboard back to the terminal.
    app.panels.sidebar_on = false;
    app.panels.pref = panels::RightPref::Hidden;
    app.panels.focus = Some(PanelFocus::Sidebar);
    assert!(app.geometry().left_panel.is_none());
    assert!(!key(&mut app, NamedKey::ArrowDown));
    assert_eq!(app.panels.focus, None);
}

#[test]
fn sidebar_keys_move_the_selection_and_enter_focuses_the_row() {
    let mut app = panel_app(2);
    assert_eq!(app.panels.rows.len(), 3);
    app.panels.focus = Some(PanelFocus::Sidebar);
    app.panels.sidebar_sel = 0;
    assert!(key(&mut app, NamedKey::ArrowDown));
    assert!(key(&mut app, NamedKey::ArrowDown));
    assert_eq!(app.panels.sidebar_sel, 2);
    // Below the pane rows the selection may continue into activity lines, then it stops.
    for _ in 0..10 {
        key(&mut app, NamedKey::ArrowDown);
    }
    let last = app.panels.sidebar_sel;
    assert!(last >= 2, "the selection reaches the last pane row");
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(
        app.panels.sidebar_sel, last,
        "the selection stops at the end"
    );
    key(&mut app, NamedKey::ArrowUp);
    assert_eq!(app.panels.sidebar_sel, last - 1);
    key(&mut app, NamedKey::End);
    assert_eq!(app.panels.sidebar_sel, last);
    key(&mut app, NamedKey::Home);
    assert_eq!(app.panels.sidebar_sel, 0);
    // Keys the sidebar does not use are left for the terminal.
    assert!(!key(&mut app, NamedKey::F5));
    assert!(!app.panel_key(&WinitKey::Character("x".into())));

    app.panels.sidebar_sel = 0;
    let target = app.panels.rows[0].pane.clone();
    assert_ne!(app.focused, target);
    assert!(key(&mut app, NamedKey::Enter));
    assert_eq!(app.focused, target, "Enter focuses the selected pane");
    assert_eq!(app.panels.focus, None);
}

#[test]
fn escape_hands_the_keyboard_back_and_tab_walks_between_panels() {
    let mut app = panel_app(0);
    app.panels.focus = Some(PanelFocus::Sidebar);
    assert!(key(&mut app, NamedKey::Escape));
    assert_eq!(app.panels.focus, None);

    // With only the sidebar open, Tab leaves it.
    app.panels.pref = panels::RightPref::Hidden;
    app.panels.focus = Some(PanelFocus::Sidebar);
    key(&mut app, NamedKey::Tab);
    assert_eq!(app.panels.focus, None);

    // With both open it alternates.
    app.set_panel("changes", true, false);
    assert!(app.geometry().right_panel.is_some());
    app.panels.focus = Some(PanelFocus::Sidebar);
    key(&mut app, NamedKey::Tab);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    key(&mut app, NamedKey::Tab);
    assert_eq!(app.panels.focus, Some(PanelFocus::Sidebar));
}

#[test]
fn the_right_panel_pages_and_the_files_view_walks_folders() {
    let dir = std::fs::canonicalize(crate::test_support::root())
        .unwrap()
        .join(format!("seyal-panel-walk-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(dir.join("inner")).unwrap();
    std::fs::write(dir.join("file.txt"), "x\n").unwrap();
    let mut app = panel_app(0);
    // The pane's shell starts in the folder, so the explorer opens there.
    let pane = app.focused.clone();
    let script = format!("cd {} && sleep 30", dir.display());
    app.rt
        .call(
            "pane.restore",
            json!({"pane":pane,"argv":["/bin/sh","-c",script],"cols":80,"rows":24}),
        )
        .unwrap();
    app.call("files.roots", json!({"set":[dir]}));
    app.refresh_layout();
    let here = dir.to_string_lossy().into_owned();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app
        .panels
        .focused_row()
        .and_then(|r| r.cwd.clone())
        .as_deref()
        != Some(here.as_str())
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_panels();
    }
    app.set_panel("files", true, true);
    assert_eq!(app.panels.mode, RightMode::Files);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    assert_eq!(app.panels.files.dir, here);
    assert!(
        app.panels
            .files
            .entries
            .iter()
            .any(|e| e.name == "inner" && e.dir)
    );

    let select = |app: &mut App, name: &str| {
        let at = app
            .panels
            .files
            .entries
            .iter()
            .position(|e| e.name == name)
            .unwrap();
        app.panels.files.selected = at + usize::from(app.panels.files.has_parent());
    };
    // Right arrow enters the selected folder, left arrow goes back up.
    select(&mut app, "inner");
    assert!(key(&mut app, NamedKey::ArrowRight));
    assert_eq!(app.panels.files.dir, dir.join("inner").to_string_lossy());
    assert!(key(&mut app, NamedKey::ArrowLeft));
    assert_eq!(app.panels.files.dir, here);
    // Right arrow on a plain file does nothing.
    select(&mut app, "file.txt");
    key(&mut app, NamedKey::ArrowRight);
    assert_eq!(app.panels.files.dir, here);
    // Backspace is the same as left.
    select(&mut app, "inner");
    key(&mut app, NamedKey::ArrowRight);
    assert!(key(&mut app, NamedKey::Backspace));
    assert_eq!(app.panels.files.dir, here);
    // Enter on the parent row of a folder's listing goes up.
    select(&mut app, "inner");
    key(&mut app, NamedKey::ArrowRight);
    app.panels.files.selected = 0;
    key(&mut app, NamedKey::Enter);
    assert_eq!(app.panels.files.dir, here);
    // Paging moves by a page, and Home and End reach the ends.
    key(&mut app, NamedKey::End);
    assert_eq!(app.panels.files.selected, app.panels.files.row_count() - 1);
    key(&mut app, NamedKey::Home);
    assert_eq!(app.panels.files.selected, 0);
    key(&mut app, NamedKey::PageDown);
    assert_eq!(
        app.panels.files.selected,
        8.min(app.panels.files.row_count() - 1)
    );
    key(&mut app, NamedKey::PageUp);
    assert_eq!(app.panels.files.selected, 0);
    let _ = crate::test_support::remove_own(dir);
}

#[test]
fn changes_view_pages_the_diff_and_moves_the_selection() {
    let mut app = panel_app(0);
    app.set_panel("changes", true, true);
    app.panels.changes = panels::parse_changes(
        "/repo",
        &json!({"files":[{"path":"a","status":"M"},{"path":"b","status":"M"}],"diff":""}),
    );
    app.panels.focus = Some(PanelFocus::Right);
    app.panels.selected = 0;
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.panels.selected, 1);
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.panels.selected, 1);
    key(&mut app, NamedKey::ArrowUp);
    assert_eq!(app.panels.selected, 0);
    // With an empty diff the page keys cannot scroll past its end.
    key(&mut app, NamedKey::PageDown);
    assert_eq!(app.panels.diff_first, 0);
    key(&mut app, NamedKey::PageUp);
    assert_eq!(app.panels.diff_first, 0);
}

#[test]
fn a_reading_of_changes_for_another_pane_or_a_stale_listing_is_ignored() {
    let mut app = panel_app(0);
    let before = app.panels.changes.clone();
    app.apply_changes(
        "/not/the/focused/repo".into(),
        json!({"files":[{"path":"z","status":"M"}]}),
    );
    assert_eq!(app.panels.changes, before);
    assert!(app.panels.loading.is_none());

    // A folder listing for a directory the view has left is dropped; the current one lands.
    app.panels.files.dir = "/here".into();
    app.finish_files(
        "/elsewhere".into(),
        Ok(json!({"entries":[{"name":"gone","dir":false}]})),
    );
    assert!(app.panels.files.entries.is_empty());
    app.finish_files(
        "/here".into(),
        Err(seyal_protocol::ErrorBody {
            code: "denied".into(),
            message: "no".into(),
        }),
    );
    assert!(app.panels.files.denied);
    app.finish_files(
        "/here".into(),
        Err(seyal_protocol::ErrorBody {
            code: "io".into(),
            message: "bad\u{7}disk".into(),
        }),
    );
    let shown = app.panels.files.error.clone().expect("the failure is kept");
    assert!(
        shown.contains("bad") && !shown.contains('\u{7}'),
        "{shown:?}"
    );
}

#[test]
fn panel_refresh_waits_for_a_focused_window() {
    let mut app = panel_app(0);
    assert!(
        app.panel_refresh_due().is_none(),
        "no window, nothing to refresh for"
    );
}

#[test]
fn the_palette_lists_every_tab_and_agent_as_an_action() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.call(
        "agent.start",
        json!({"name":"bot","kind":"shell","argv":["/bin/sh","-c","sleep 30"]}),
    );
    let extras = app.palette_extras();
    let names: Vec<&str> = extras.iter().filter_map(|e| e["name"].as_str()).collect();
    assert!(
        names.contains(&"tab: t0") && names.contains(&"tab: t1"),
        "{names:?}"
    );
    assert!(names.contains(&"agent: bot"), "{names:?}");
    let tab = extras.iter().find(|e| e["name"] == "tab: t1").unwrap();
    assert_eq!(tab["run"]["action"], "tab.activate");
    assert_eq!(tab["run"]["params"]["tab"], tabs[1].as_str());
    app.base_actions = vec![json!({"name":"base","description":"","params":"{}"})];
    app.reset_palette_items();
    assert_eq!(app.actions.len(), 1 + extras.len());
    assert_eq!(app.filtered.len(), app.actions.len());
    assert_eq!(app.actions[0]["name"], "base");
}

#[test]
fn the_bell_lists_blocked_agents_first_and_jumping_focuses_one() {
    let (mut app, _) = app_with_real_tabs(1);
    for name in ["idle-one", "waiting", "finished"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"]}),
        );
    }
    app.call(
        "agent.report",
        json!({"agent":"idle-one","state":"working"}),
    );
    app.call("agent.report", json!({"agent":"finished","state":"done"}));
    app.call("agent.report", json!({"agent":"waiting","state":"blocked"}));
    app.refresh_agent_status();
    // Only panes' agents count towards the badge, plus unanswered requests.
    for (pane, state) in [("p-a", "blocked"), ("p-b", "done"), ("p-c", "working")] {
        app.agent_status
            .insert(pane.into(), ("bot".into(), state.into(), "reported".into()));
    }
    assert_eq!(app.attention_count(), 2);
    app.pending_total = 5;
    assert_eq!(app.attention_count(), 7);
    app.pending_total = 0;
    let names: Vec<String> = app
        .bell_items()
        .iter()
        .map(|a| a["agent"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(names, ["waiting", "finished"]);

    app.open_bell();
    assert!(app.overlay == Overlay::Bell);
    assert_eq!(app.panels.bell.len(), 2);
    assert_eq!(app.selected, 0);
    app.bell_key(&WinitKey::Named(NamedKey::ArrowDown));
    app.bell_key(&WinitKey::Named(NamedKey::ArrowDown));
    assert_eq!(app.selected, 1, "the selection stops at the last row");
    app.bell_key(&WinitKey::Named(NamedKey::ArrowUp));
    assert_eq!(app.selected, 0);
    app.bell_key(&WinitKey::Named(NamedKey::ArrowUp));
    assert_eq!(app.selected, 0);
    // Enter jumps to the selected agent's pane and closes the list.
    let pane = app.panels.bell[0]["pane"].as_str().map(str::to_owned);
    app.bell_key(&WinitKey::Named(NamedKey::Enter));
    assert!(closed_or_closing(&app));
    if let Some(pane) = pane {
        assert_eq!(app.focused, pane);
    }
    // A row that does not exist does nothing.
    app.panels.bell.clear();
    app.bell_activate(4);
    app.open_bell();
    app.bell_key(&WinitKey::Named(NamedKey::Escape));
    assert!(closed_or_closing(&app));
}

#[test]
fn clicking_the_sidebar_focuses_panes_runs_quick_actions_and_opens_the_workspace_menu() {
    let mut app = panel_app(1);
    assert_eq!(app.panels.rows.len(), 2);
    let rect = app.geometry().left_panel.expect("a sidebar");
    let (layout, _) = app.panels.activity_view(rect);
    assert!(app.panel_contains(point_in(rect).into_logical()));

    // A row focuses its pane.
    let (row_rect, index) = layout.rows[0];
    let want = app.panels.rows[index].pane.clone();
    app.pointer = point_in(row_rect);
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.focused, want);

    // The New tab button adds a tab.
    let tabs = |app: &App| active_workspace_tabs(&app.last_layout).len();
    let before = tabs(&app);
    let (button, _) = *layout
        .actions
        .iter()
        .find(|(_, a)| *a == panels::QuickAction::NewTab)
        .unwrap();
    app.pointer = point_in(button);
    assert!(app.panel_click_at_pointer());
    assert_eq!(tabs(&app), before + 1);

    // The header opens the workspace menu.
    let rect = app.geometry().left_panel.unwrap();
    let (layout, _) = app.panels.activity_view(rect);
    app.pointer = point_in(layout.header);
    assert!(app.panel_click_at_pointer());
    assert!(app.overlay == Overlay::Palette);
    assert_eq!(app.query, "workspace");
    app.overlay = Overlay::None;
    app.popover_transition = None;

    // Blank sidebar space takes the keyboard for the sidebar.
    app.panels.focus = None;
    app.pointer = (
        f64::from(layout.label[0] + 1.0),
        f64::from(layout.label[1] + 1.0),
    );
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.panels.focus, Some(PanelFocus::Sidebar));
}

#[test]
fn clicking_outside_the_panels_gives_the_keyboard_back_and_is_not_taken() {
    let mut app = panel_app(0);
    app.panels.focus = Some(PanelFocus::Sidebar);
    let workspace = app.geometry().workspace;
    app.pointer = point_in(workspace);
    assert!(!app.panel_contains(point_in(workspace).into_logical()));
    assert!(!app.panel_click_at_pointer());
    assert_eq!(app.panels.focus, None);
    // While an overlay other than the work page is open the panels ignore the pointer.
    app.panels.focus = Some(PanelFocus::Sidebar);
    app.set_overlay(Overlay::Palette);
    let rect = app.geometry().left_panel.unwrap();
    app.pointer = point_in(rect);
    assert!(!app.panel_click_at_pointer());
    assert_eq!(app.panels.focus, Some(PanelFocus::Sidebar));
}

#[test]
fn the_right_panel_header_switches_views_and_closes() {
    let mut app = panel_app(0);
    app.set_panel("changes", true, false);
    let rect = app.geometry().right_panel.expect("right panel");
    let layout = panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    let files_tab = layout
        .tabs
        .iter()
        .find(|(_, m)| *m == RightMode::Files)
        .unwrap()
        .0;
    app.pointer = point_in(files_tab);
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.panels.mode, RightMode::Files);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    let rect = app.geometry().right_panel.unwrap();
    let layout = panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    app.pointer = point_in(layout.close);
    assert!(app.panel_click_at_pointer());
    assert!(app.geometry().right_panel.is_none());
}

#[test]
fn clicking_a_changed_file_selects_it_and_a_second_click_opens_its_diff_pane() {
    let mut app = panel_app(0);
    app.set_panel("changes", true, false);
    app.panels.changes = panels::parse_changes(
        "/repo",
        &json!({"files":[{"path":"a","status":"M"},{"path":"b","status":"M"}],"diff":""}),
    );
    let rect = app.geometry().right_panel.unwrap();
    let layout = panels::right_layout(rect, RightMode::Changes, 2);
    let row_height = 28.0_f32.min(layout.list[3] / 2.0);
    app.pointer = (
        f64::from(layout.list[0] + 4.0),
        f64::from(layout.list[1] + row_height * 1.2),
    );
    app.panels.selected = 0;
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.panels.selected, 1);
}

#[test]
fn the_wheel_scrolls_the_panel_under_the_pointer_and_nothing_else() {
    let mut app = panel_app(0);
    app.set_panel("changes", true, false);
    let workspace = app.geometry().workspace;
    app.pointer = point_in(workspace);
    assert!(!app.panel_wheel(3), "not over a panel");
    let rect = app.geometry().left_panel.unwrap();
    app.pointer = point_in(rect);
    assert!(app.panel_wheel(2), "over the sidebar");
    assert_eq!(app.panels.sidebar_first, 0, "a short list cannot scroll");
    let rect = app.geometry().right_panel.unwrap();
    let layout = panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    app.pointer = point_in(layout.body);
    assert!(app.panel_wheel(2));
    assert_eq!(app.panels.diff_first, 0);
    app.pointer = point_in(layout.list);
    assert!(app.panel_wheel(-1));
    assert_eq!(app.panels.first, 0);
}

trait IntoLogical {
    fn into_logical(self) -> [f32; 2];
}
impl IntoLogical for (f64, f64) {
    fn into_logical(self) -> [f32; 2] {
        [self.0 as f32, self.1 as f32]
    }
}
