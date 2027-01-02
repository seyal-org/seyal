//! The window's side of the sidebar, the right panel and the bell, driven with real keys and
//! pointer positions against an in-process service.

use super::panels::{NavigatorRow, PanelFocus, RightMode};
use super::ui_tests::{app_with_real_tabs, pane_of_tab};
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

    // Select a pane row other than the focused one (workspace rows collapse instead).
    let (index, target) = app
        .panels
        .navigator
        .iter()
        .enumerate()
        .find_map(|(i, row)| match row {
            NavigatorRow::Pane(pane) if pane.id != app.focused => Some((i, pane.id.clone())),
            _ => None,
        })
        .expect("an unfocused pane row");
    app.panels.sidebar_sel = index;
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
    // Enter opens the file; a diff far longer than the panel must scroll by a page and come back.
    let mut diff = String::from("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,80 +1,80 @@\n");
    for i in 0..80 {
        diff.push_str(&format!("+line {i}\n"));
    }
    app.panels.changes = panels::parse_changes(
        "/repo",
        &json!({"files":[{"path":"a","status":"M"},{"path":"b","status":"M"}],"diff":diff}),
    );
    app.panels.selected = 0;
    app.panels.diff_first = 0;
    key(&mut app, NamedKey::Enter);
    key(&mut app, NamedKey::PageDown);
    assert!(app.panels.diff_first > 0, "the page key did not scroll");
    let paged = app.panels.diff_first;
    key(&mut app, NamedKey::PageDown);
    assert!(
        app.panels.diff_first > paged,
        "a second page did not scroll"
    );
    key(&mut app, NamedKey::PageUp);
    key(&mut app, NamedKey::PageUp);
    assert_eq!(app.panels.diff_first, 0);
}

#[test]
fn a_reading_of_changes_for_another_pane_or_a_stale_listing_is_ignored() {
    let mut app = panel_app(0);
    let before = app.panels.changes.clone();
    let pane = app.panels.focused_row().unwrap().pane.clone();
    app.panels.changes_request_id = 1;
    app.panels.changes_request_pane = Some(pane);
    app.apply_changes_response(
        1,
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
fn an_async_changes_response_from_another_pane_is_discarded_even_for_the_same_path() {
    let mut app = panel_app(1);
    let first = app.panels.focused_row().unwrap().pane.clone();
    let second = app
        .panels
        .rows
        .iter()
        .find(|row| row.pane != first)
        .unwrap()
        .pane
        .clone();
    app.panels.changes_request_id = 9;
    app.panels.changes_request_pane = Some(first);
    app.panels.loading = Some("/same/worktree".into());

    app.action("pane.focus", json!({"pane":second}));
    app.refresh_panels();
    let before = app.panels.changes.clone();
    app.apply_changes_response(
        9,
        "/same/worktree".into(),
        json!({"files":[{"path":"stale.rs","status":"M"}]}),
    );
    assert_eq!(app.panels.changes, before);
    assert!(app.panels.changes_request_id > 9);
}

#[test]
fn panel_refresh_waits_for_a_focused_window() {
    let app = panel_app(0);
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
    app.palette_agents = app
        .call("agent.list", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default();
    let extras = app.palette_extras();
    let names: Vec<&str> = extras.iter().filter_map(|e| e["name"].as_str()).collect();
    assert!(
        names.contains(&"Go to Tab: t0") && names.contains(&"Go to Tab: t1"),
        "{names:?}"
    );
    assert!(names.contains(&"Go to Agent: bot"), "{names:?}");
    let tab = extras
        .iter()
        .find(|e| e["name"] == "Go to Tab: t1")
        .unwrap();
    assert_eq!(tab["run"]["action"], "tab.activate");
    assert_eq!(tab["run"]["params"]["tab"], tabs[1].as_str());
    // A query lists them next to Core's rows while the palette is open.
    app.set_overlay(Overlay::Palette);
    app.query = "go to tab".into();
    app.refilter_now();
    assert!(
        app.filtered
            .iter()
            .any(|row| row["name"] == "Go to Tab: t1")
    );
    // An empty query puts every tab first, as jump rows, before the actions; nothing else is a
    // local `run` row.
    app.query.clear();
    app.refilter_now();
    let jumps: Vec<_> = app
        .filtered
        .iter()
        .skip_while(|row| {
            row["section"]
                .as_str()
                .is_some_and(|s| s.starts_with("For "))
        })
        .take_while(|row| row["tab"].is_object())
        .collect();
    assert_eq!(jumps.len(), 2, "{:?}", app.filtered);
    assert!(jumps.iter().all(|row| row["section"] == "Tabs"));
    assert!(
        app.filtered
            .iter()
            .skip_while(|row| row["section"]
                .as_str()
                .is_some_and(|s| s.starts_with("For ")))
            .skip(2)
            .all(|row| !row["tab"].is_object() && !row["run"].is_object())
    );
}

#[test]
fn the_bell_lists_blocked_agents_first_and_jumping_focuses_one() {
    let (mut app, _) = app_with_real_tabs(1);
    for name in ["idle-one", "waiting", "finished"] {
        app.call(
            "agent.start",
            // Placed in a pane: a detached agent has none to jump to.
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    app.call(
        "agent.report",
        json!({"agent":"idle-one","state":"working"}),
    );
    app.call("agent.report", json!({"agent":"finished","state":"done"}));
    app.call("agent.report", json!({"agent":"waiting","state":"blocked"}));
    app.refresh_agent_status();
    // The badge counts what needs the person: a waiting agent, plus unanswered requests. An
    // agent that works or finished does not.
    assert_eq!(app.attention_count(), 1);
    app.pending_total = 5;
    assert_eq!(app.attention_count(), 6);
    app.pending_total = 0;
    let names: Vec<String> = app
        .bell_items()
        .unwrap()
        .iter()
        .map(|a| a["agent"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(names, ["waiting", "idle-one", "finished"]);
    app.open_bell();
    assert!(app.overlay == Overlay::Bell);
    let groups: Vec<_> = app
        .inbox_entries()
        .into_iter()
        .map(|entry| entry.group)
        .collect();
    assert_eq!(
        groups,
        [super::panels::Group::NeedsYou, super::panels::Group::Done]
    );
    assert_eq!(app.selected, 0);
    app.bell_key(&WinitKey::Named(NamedKey::ArrowDown));
    app.bell_key(&WinitKey::Named(NamedKey::ArrowDown));
    app.bell_key(&WinitKey::Named(NamedKey::ArrowDown));
    assert_eq!(
        app.selected, 1,
        "the selection stops at the last visible row"
    );
    app.bell_key(&WinitKey::Named(NamedKey::ArrowUp));
    app.bell_key(&WinitKey::Named(NamedKey::ArrowUp));
    assert_eq!(app.selected, 0);
    app.bell_key(&WinitKey::Named(NamedKey::ArrowUp));
    assert_eq!(app.selected, 0);
    // Enter jumps to the selected agent's pane and closes the list.
    let pane = app.panels.bell[0]["pane"]
        .as_str()
        .map(str::to_owned)
        .expect("the blocked agent has a pane to jump to");
    assert_ne!(app.focused, pane, "the jump must have somewhere to go");
    app.bell_key(&WinitKey::Named(NamedKey::Enter));
    assert!(closed_or_closing(&app));
    assert_eq!(app.focused, pane);
    // A row that does not exist does nothing.
    app.panels.bell.clear();
    app.bell_activate(4);
    app.open_bell();
    app.bell_key(&WinitKey::Named(NamedKey::Escape));
    assert!(closed_or_closing(&app));
}

#[test]
fn an_open_bell_refreshes_mail_metadata_by_recipient_from_agent_list_events() {
    let (mut app, _) = app_with_real_tabs(1);
    app.overlay = Overlay::Bell;
    app.agents = json!([
        {"agent":"worker","state":"working","pane":"p1","session":"s1","run_id":"r1","mail":{
            "unread_count":2,"unwoken_count":1,"last_unwoken_reason":"hook_event_only"
        }}
    ]);
    assert_eq!(app.attention_count(), 1);
    app.panels.bell =
        vec![json!({"agent":"worker","state":"working","pane":"p1","session":"s1","run_id":"r1"})];
    app.refresh_open_bell_mail(&json!([
        {"agent":"worker","state":"working","pane":"p1","session":"s1","run_id":"r1","mail":{
            "unread_count":2,"unwoken_count":1,"last_unwoken_reason":"hook_event_only"
        }},
        {"agent":"idle-recipient","state":"idle","pane":"p2","session":"s2","run_id":"r2","mail":{
            "unread_count":1,"unwoken_count":1,"last_unwoken_reason":"off"
        }}
    ]));
    assert_eq!(app.panels.bell[0]["mail"]["unread_count"], 2);
    let idle = app
        .panels
        .bell
        .iter()
        .find(|row| row["agent"] == "idle-recipient")
        .expect("idle recipients with unread mail get a visible row");
    assert_eq!(idle["type"], "mail");
    assert_eq!(idle["pane"], "p2");
    assert_eq!(idle["mail"]["last_unwoken_reason"], "off");
    app.selected = app
        .inbox_entries()
        .iter()
        .position(|entry| {
            app.panels
                .bell
                .get(entry.source)
                .is_some_and(|row| row["agent"] == "idle-recipient")
        })
        .expect("the new mail row can be selected");
    app.refresh_open_bell_mail(&json!([
        {"agent":"worker","state":"working","pane":"p1","session":"s1","run_id":"r1","mail":{
            "unread_count":2,"unwoken_count":1,"last_unwoken_reason":"hook_event_only"
        }},
        {"agent":"idle-recipient","state":"idle","pane":"p2","session":"s2","run_id":"r2","mail":{
            "unread_count":0,"unwoken_count":0,"last_unwoken_reason":null
        }}
    ]));
    assert_eq!(
        app.selected,
        app.inbox_entries().len(),
        "acknowledgement removes the mail row without selecting another action"
    );
}

#[test]
fn bell_mail_refresh_uses_new_same_name_occupancy_as_a_distinct_row() {
    let (mut app, _) = app_with_real_tabs(1);
    app.overlay = Overlay::Bell;
    app.panels.bell = vec![
        json!({"type":"mail","agent":"worker","session":"s1","run_id":"r1","mail":{"unread_count":1,"unwoken_count":1}}),
    ];
    app.refresh_open_bell_mail(&json!([
        {"agent":"worker","state":"idle","pane":"p9","session":"s9","run_id":"r9","mail":{"unread_count":2,"unwoken_count":2,"last_unwoken_reason":"off"}}
    ]));
    let current = app
        .panels
        .bell
        .iter()
        .find(|row| row["type"] == "mail")
        .unwrap();
    assert_eq!(current["session"], "s9");
    assert_eq!(current["run_id"], "r9");
    assert_eq!(current["mail"]["unread_count"], 2);
}

#[test]
fn unread_mail_updates_the_bell_badge_focuses_its_pane_and_clears_after_ack() {
    use super::panels::Act;
    let (mut app, _) = app_with_real_tabs(1);
    let started = app.call(
        "agent.start",
        json!({"name":"mailer","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split","focus":false}),
    );
    let pane = started["pane"].as_str().unwrap().to_owned();
    assert_ne!(
        app.call("panel.state", json!({"processes":false}))["focused"]["pane"],
        pane,
        "the worker is not focused before Show"
    );
    let sent = app.call(
        "agent.mail_send",
        json!({"to":"mailer","body":"private test body"}),
    );
    app.refresh_agent_status();
    assert_eq!(
        app.attention_count(),
        1,
        "unread mail contributes to the bell badge"
    );

    app.open_bell();
    let (index, entry) = entry_for(&app, "mailer").expect("unread mail is visible");
    assert_eq!(entry.primary, Act::Show);
    assert_ne!(app.focused, pane);
    app.inbox_act(index, Act::Show);
    assert_eq!(
        app.focused, pane,
        "the mail row focuses its exact agent pane"
    );
    assert_eq!(
        app.call("panel.state", json!({"processes":false}))["focused"]["pane"],
        pane,
        "Core confirms the same exact pane is focused"
    );

    app.open_bell();
    app.call(
        "agent.mail_ack",
        json!({"agent":"mailer","ids":[sent["id"]]}),
    );
    app.refresh_agent_status();
    assert_eq!(
        app.attention_count(),
        0,
        "acknowledged mail leaves the badge"
    );
    assert!(
        !app.panels
            .bell
            .iter()
            .any(|row| row["type"] == "mail" && row["agent"] == "mailer"),
        "acknowledgement removes the mail-only row"
    );
    if let Some(lifecycle) = app.panels.bell.iter().find(|row| row["agent"] == "mailer") {
        assert_eq!(lifecycle["mail"]["unread_count"], 0);
    }
}

#[path = "panel_tests/bell_legacy.rs"]
mod bell_legacy;
#[path = "panel_tests/hidden_agent.rs"]
mod hidden_agent;

#[test]
fn clicking_the_sidebar_focuses_panes_adds_a_tab_and_takes_the_keyboard() {
    let mut app = panel_app(1);
    assert_eq!(app.panels.rows.len(), 2);
    let rect = app.geometry().left_panel.expect("a sidebar");
    let layout = app.panels.sidebar_view(rect);
    assert!(app.panel_contains(point_in(rect).into_logical()));

    // A pane row focuses its pane (workspace rows in the tree collapse or expand instead).
    let (row_rect, want) = layout
        .rows
        .iter()
        .find_map(|(rect, index)| match app.panels.navigator.get(*index) {
            Some(NavigatorRow::Pane(pane)) => Some((*rect, pane.id.clone())),
            _ => None,
        })
        .expect("a visible pane row");
    app.pointer = point_in(row_rect);
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.focused, want);

    // The add button creates a tab in the same workspace.
    let tabs = |app: &App| active_workspace_tabs(&app.last_layout).len();
    let before = tabs(&app);
    app.pointer = point_in(layout.add);
    assert!(app.panel_click_at_pointer());
    app.refresh_layout();
    assert_eq!(tabs(&app), before + 1);

    let rect = app.geometry().left_panel.unwrap();
    let layout = app.panels.sidebar_view(rect);

    // Blank sidebar space takes the keyboard for the sidebar.
    app.panels.focus = None;
    // The heading beside the add button: the label strip now overlaps the first row.
    app.pointer = (
        f64::from(layout.header[0] + 1.0),
        f64::from(layout.header[1] + 1.0),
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
    // A real repository with an observed change, because the diff pane is a real pager.
    let dir = std::fs::canonicalize(crate::test_support::root())
        .unwrap()
        .join(format!("seyal-panel-diff-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a"), "one\n").unwrap();
    std::fs::write(dir.join("b"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("b"), "one\ntwo\n").unwrap();
    let mut app = panel_app(0);
    app.set_panel("changes", true, false);
    app.panels.changes = panels::parse_changes(
        &dir.to_string_lossy(),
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
    // The click opened the file in the panel; O opens its diff in a pane.
    assert_eq!(app.panels.shown_file(), Some(1));
    let before = app.views.len();
    app.panels.keyboard_focus = true;
    assert!(app.panel_key(&WinitKey::Character("o".into())));
    app.refresh_layout();
    assert_eq!(app.views.len(), before + 1, "the diff did not open");
    let _ = crate::test_support::remove_own(&dir);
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
    assert_eq!(app.panels.diff_first, 0, "an empty diff cannot scroll");

    // Enough files and diff lines that both areas must scroll.
    let files: Vec<Value> = (0..60)
        .map(|i| json!({"path":format!("f{i}"),"status":"M"}))
        .collect();
    let mut diff = String::from("diff --git a/f0 b/f0\n--- a/f0\n+++ b/f0\n@@ -1,200 +1,200 @@\n");
    for i in 0..200 {
        diff.push_str(&format!("+line {i}\n"));
    }
    app.panels.changes = panels::parse_changes("/repo", &json!({"files":files,"diff":diff}));
    app.panels.selected = 0;
    app.open_changed_file(0);
    app.pointer = point_in(panels::panel_layout(rect, &app.panels).body);
    assert!(app.panel_wheel(2));
    assert_eq!(app.panels.diff_first, 2, "the diff did not scroll");
    assert_eq!(app.panels.first, 0, "the list moved with the diff");
    assert!(app.close_changed_file());
    app.pointer = point_in(panels::panel_layout(rect, &app.panels).list);
    assert!(app.panel_wheel(3));
    assert_eq!(app.panels.first, 3, "the list did not scroll");
    assert_eq!(app.panels.diff_first, 2, "the diff moved with the list");
    assert!(app.panel_wheel(-1));
    assert_eq!(app.panels.first, 2);
}

trait IntoLogical {
    fn into_logical(self) -> [f32; 2];
}
impl IntoLogical for (f64, f64) {
    fn into_logical(self) -> [f32; 2] {
        [self.0 as f32, self.1 as f32]
    }
}

#[test]
fn the_tab_strip_and_toolbar_list_only_the_selected_workspaces_tabs() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.last_layout = json!({"model":{"active_workspace":1,"workspaces":[
        {"id":"w1","name":"One","tabs":[{"id":"a1","name":"alpha"},{"id":"a2","name":"beta"}]},
        {"id":"w2","name":"Two","tabs":[{"id":"b1","name":"gamma"}]}
    ],"panes":[]}});
    let tabs = active_workspace_tabs(&app.last_layout);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0]["id"], "b1");
    app.last_layout["model"]["active_workspace"] = json!(0);
    let ids: Vec<_> = active_workspace_tabs(&app.last_layout)
        .iter()
        .map(|tab| tab["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(ids, ["a1", "a2"]);
}

#[test]
fn signal_motion_is_bounded_and_needs_full_signals_and_allowed_motion() {
    use crate::app::gpu::Motion;
    let mut app = App::with_runtime(None, Runtime::new());
    app.animations = true;
    app.reduced_motion = false;
    app.os_reduced_motion = false;
    app.os_high_contrast = false;
    app.signal_budget.set(App::SIGNAL_MOTION_PANES);
    // Quiet and classic never animate, and do not mark the frame as animating.
    assert_eq!(
        app.signal_motion(PaneSignals::Quiet, Motion::Sweep),
        Motion::None
    );
    assert!(!app.signal_animating.get());
    // Full animates up to the budget, then stands still.
    for _ in 0..App::SIGNAL_MOTION_PANES {
        assert_eq!(
            app.signal_motion(PaneSignals::Full, Motion::Pulse),
            Motion::Pulse
        );
    }
    assert_eq!(
        app.signal_motion(PaneSignals::Full, Motion::Pulse),
        Motion::None
    );
    assert!(app.signal_animating.get());
    // Reduced motion turns it all off, and an unfocused or hidden window draws no frames.
    app.signal_budget.set(App::SIGNAL_MOTION_PANES);
    app.reduced_motion = true;
    assert_eq!(
        app.signal_motion(PaneSignals::Full, Motion::Pulse),
        Motion::None
    );
    app.reduced_motion = false;
    app.window_focused = true;
    app.window_occluded = false;
    assert!(app.signal_frames_due());
    app.window_focused = false;
    assert!(!app.signal_frames_due());
    app.window_focused = true;
    app.window_occluded = true;
    assert!(!app.signal_frames_due());
    // With nothing animating the clock holds still.
    app.signal_animating.set(false);
    assert_eq!(app.signal_clock(), 0.0);
}

#[test]
fn the_sidebar_lists_only_the_active_workspaces_tabs() {
    let mut app = panel_app(0);
    let first = app.workspace.clone();
    let second = app.call("workspace.create", json!({"name":"Second"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":second, "argv":["/bin/sh","-i"]}),
    );
    app.refresh_layout();
    app.refresh_panels();
    let listed = |app: &App| {
        app.panels
            .navigator
            .iter()
            .filter_map(|row| match row {
                NavigatorRow::Tab(t) => Some(t.workspace.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    app.call("workspace.activate", json!({"workspace":second}));
    app.refresh_layout();
    app.refresh_panels();
    assert!(!listed(&app).is_empty());
    assert!(listed(&app).iter().all(|workspace| *workspace == second));
    app.call("workspace.activate", json!({"workspace":first}));
    app.refresh_layout();
    app.refresh_panels();
    assert!(!listed(&app).is_empty());
    assert!(listed(&app).iter().all(|workspace| *workspace == first));
}

#[test]
fn clicking_a_tab_row_selects_and_expands_it_and_a_second_click_folds_it() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.scale = 1.0;
    // Only a tab with several panes opens and folds.
    super::ui_tests::split_tabs(&mut app, &tabs);
    app.settings();
    app.refresh_panels();
    let tab_state = |app: &App, id: &str| {
        app.panels.navigator.iter().find_map(|row| match row {
            NavigatorRow::Tab(t) if t.id == id => Some((t.active, t.expanded)),
            _ => None,
        })
    };
    let body = |app: &App, id: &str| {
        let rect = app.geometry().left_panel.expect("a sidebar");
        let layout = app.panels.sidebar_view(rect);
        let (row, _) = *layout
            .rows
            .iter()
            .find(|(_, i)| matches!(app.panels.navigator.get(*i), Some(NavigatorRow::Tab(t)) if t.id == id))
            .expect("a visible tab row");
        (f64::from(row[0] + 90.0), f64::from(row[1] + row[3] / 2.0))
    };
    let settle = |app: &mut App| {
        app.refresh_layout();
        app.refresh_panels();
    };
    let other = tabs
        .iter()
        .find(|t| tab_state(&app, t) == Some((false, false)))
        .cloned();
    let other = other.expect("an inactive, folded tab");
    app.last_row_click = None;
    app.last_name_click = None;
    app.pointer = body(&app, &other);
    assert!(app.panel_click_at_pointer());
    settle(&mut app);
    assert_eq!(tab_state(&app, &other), Some((true, true)));
    app.last_row_click = None;
    app.last_name_click = None;
    app.pointer = body(&app, &other);
    assert!(app.panel_click_at_pointer());
    settle(&mut app);
    assert_eq!(tab_state(&app, &other), Some((true, false)));
    app.last_row_click = None;
    app.last_name_click = None;
    app.pointer = body(&app, &other);
    assert!(app.panel_click_at_pointer());
    settle(&mut app);
    assert_eq!(tab_state(&app, &other), Some((true, true)));
}

#[test]
fn closing_the_only_pane_of_a_workspaces_only_tab_closes_only_that_workspace() {
    let (mut app, tabs) = app_with_real_tabs(1);
    let workspace = app.workspace.clone();
    // A workspace that holds a pane, and one that is empty on purpose.
    let other = app.call("workspace.create", json!({"name":"Other"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":other,"name":"o","argv":["/bin/sh","-c","sleep 30"]}),
    );
    app.call("workspace.create", json!({"name":"Husk"}));
    app.call("workspace.activate", json!({"workspace":workspace}));
    app.call("settings.set", json!({"key":"confirm.pane","value":false}));
    app.refresh_layout();
    let names = |app: &App| -> Vec<String> {
        app.last_layout["model"]["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w["name"].as_str().map(str::to_owned))
            .collect()
    };
    let pane = pane_of_tab(&app, &tabs[0]).expect("a pane");
    // Emptying a workspace always asks, even with the pane question switched off, and the red
    // button is never the default. One strip, no card left over.
    app.open_confirm("pane.close", json!({"pane":pane}));
    assert!(app.confirm.is_none(), "one confirmation, none left over");
    let strip = app.strip.as_ref().expect("the workspace close asks");
    assert!(strip.irreversible && strip.focus == pane_close::Focus::Keep);
    app.strip_key(&WinitKey::Named(NamedKey::Tab));
    app.strip_key(&WinitKey::Named(NamedKey::Enter));
    assert!(app.strip.is_none());
    app.refresh_layout();
    let after = names(&app);
    assert!(
        !after.contains(&"W".to_owned()),
        "the emptied workspace is closed: {after:?}"
    );
    assert!(after.contains(&"Other".to_owned()));
    assert!(
        after.contains(&"Husk".to_owned()),
        "an unrelated empty workspace survives"
    );
    assert!(!app.close_window);
}

#[test]
fn a_trackpad_moves_a_panel_list_as_far_as_the_fingers_move() {
    use winit::dpi::PhysicalPosition;
    use winit::event::{MouseScrollDelta, TouchPhase};
    let mut app = panel_app(0);
    app.set_panel("changes", true, false);
    let rect = app.geometry().right_panel.unwrap();
    let files: Vec<Value> = (0..60)
        .map(|i| json!({"path":format!("f{i}"),"status":"M"}))
        .collect();
    let mut diff = String::from("diff --git a/f0 b/f0\n--- a/f0\n+++ b/f0\n@@ -1,200 +1,200 @@\n");
    for i in 0..200 {
        diff.push_str(&format!("+line {i}\n"));
    }
    app.panels.changes = panels::parse_changes("/repo", &json!({"files":files,"diff":diff}));
    app.panels.selected = 0;
    let layout = panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    let finger = |app: &mut App, to: (f64, f64), physical_dy: f64| {
        app.pointer = to;
        app.wheel_phased(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, physical_dy)),
            TouchPhase::Moved,
        );
    };
    let scale = f64::from(app.scale);
    // A list row is panels::LIST_ROW points tall: fingers moving three rows' height up
    // (natural scrolling gives a negative delta) move the list three rows toward its end.
    let three_rows = 3.0 * f64::from(panels::LIST_ROW) * scale;
    finger(&mut app, point_in(layout.list), -three_rows);
    assert_eq!(app.panels.first, 3);
    // Fingers moving the other way bring them back.
    finger(&mut app, point_in(layout.list), three_rows);
    assert_eq!(app.panels.first, 0);
    // The diff steps by its own, smaller line height.
    let four_lines = 4.0 * f64::from(panels::DIFF_LINE) * scale;
    app.open_changed_file(0);
    let body = panels::panel_layout(rect, &app.panels).body;
    finger(&mut app, point_in(body), -four_lines);
    assert_eq!(app.panels.diff_first, 4);
    assert_eq!(app.panels.first, 0, "the list moved with the diff");
}

#[test]
fn workspace_groups_switch_workspaces_activate_tabs_and_fold_through_core_actions() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.scale = 1.0;
    let first = app.workspace.clone();
    let second = app.call("workspace.create", json!({"name":"Second"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tabs: Vec<String> = (0..2)
        .map(|i| {
            app.call(
                "tab.create",
                json!({"workspace":second,"name":format!("s{i}"),"argv":["/bin/sh","-c","sleep 30"]}),
            )["tab"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    app.call("workspace.activate", json!({"workspace":first}));
    app.call(
        "settings.set",
        json!({"key":"ui.sidebar_mode","value":"workspaces"}),
    );
    app.settings();
    app.refresh_layout();
    app.refresh_panels();
    let settle = |app: &mut App| {
        app.refresh_layout();
        app.refresh_panels();
    };
    let header = |app: &App, id: &str| {
        app.panels.navigator.iter().find_map(|row| match row {
            NavigatorRow::Workspace(w) if w.id == id => Some((w.active, w.expanded)),
            _ => None,
        })
    };
    let point = |app: &App, x_from_right: Option<f32>, find: &dyn Fn(&NavigatorRow) -> bool| {
        let rect = app.geometry().left_panel.expect("a sidebar");
        let layout = app.panels.sidebar_view(rect);
        let (row, _) = *layout
            .rows
            .iter()
            .find(|(_, i)| app.panels.navigator.get(*i).is_some_and(find))
            .expect("a visible row");
        let x = x_from_right.map_or(row[0] + 90.0, |dx| row[0] + row[2] - dx);
        (f64::from(x), f64::from(row[1] + row[3] / 2.0))
    };
    let active_workspace = |app: &App| {
        let model = &app.last_layout["model"];
        let at = model["active_workspace"].as_u64().unwrap() as usize;
        model["workspaces"][at]["id"].as_str().unwrap().to_owned()
    };
    assert_eq!(header(&app, &first), Some((true, true)));
    assert_eq!(header(&app, &second), Some((false, false)));

    // A click on another workspace's header runs `workspace.activate` and opens its group.
    app.last_row_click = None;
    app.pointer = point(
        &app,
        None,
        &|r| matches!(r, NavigatorRow::Workspace(w) if w.id == second),
    );
    assert!(app.panel_click_at_pointer());
    settle(&mut app);
    assert_eq!(active_workspace(&app), second);
    assert_eq!(header(&app, &second), Some((true, true)));
    assert!(
        app.panels
            .navigator
            .iter()
            .any(|r| matches!(r, NavigatorRow::Tab(t) if t.id == tabs[0]))
    );

    // A click on a nested tab runs `tab.activate`.
    let inactive = app
        .panels
        .navigator
        .iter()
        .find_map(|r| match r {
            NavigatorRow::Tab(t) if t.workspace == second && !t.active => Some(t.id.clone()),
            _ => None,
        })
        .expect("an inactive tab in the group");
    app.last_row_click = None;
    app.last_name_click = None;
    app.pointer = point(
        &app,
        None,
        &|r| matches!(r, NavigatorRow::Tab(t) if t.id == inactive),
    );
    assert!(app.panel_click_at_pointer());
    settle(&mut app);
    assert!(
        app.panels
            .navigator
            .iter()
            .any(|r| matches!(r, NavigatorRow::Tab(t) if t.id == inactive && t.active))
    );

    // The workspace left behind is folded. Its disclosure opens and folds the group
    // (`workspace.collapse`) without switching to it.
    assert_eq!(header(&app, &first), Some((false, false)));
    for open in [true, false] {
        app.last_row_click = None;
        app.pointer = point(
            &app,
            Some(8.0),
            &|r| matches!(r, NavigatorRow::Workspace(w) if w.id == first),
        );
        assert!(app.panel_click_at_pointer());
        settle(&mut app);
        assert_eq!(active_workspace(&app), second);
        assert_eq!(header(&app, &first), Some((false, open)));
    }
    // Clicking the active header folds it, and again opens it.
    for open in [false, true] {
        app.last_row_click = None;
        app.pointer = point(
            &app,
            None,
            &|r| matches!(r, NavigatorRow::Workspace(w) if w.id == second),
        );
        assert!(app.panel_click_at_pointer());
        settle(&mut app);
        assert_eq!(header(&app, &second), Some((true, open)));
    }
    // Left and right fold and open the selected group from the keyboard.
    let at = app
        .panels
        .navigator
        .iter()
        .position(|r| matches!(r, NavigatorRow::Workspace(w) if w.id == second))
        .unwrap();
    app.panels.focus = Some(panels::PanelFocus::Sidebar);
    app.panels.sidebar_sel = at;
    assert!(key(&mut app, NamedKey::ArrowLeft));
    settle(&mut app);
    assert_eq!(header(&app, &second), Some((true, false)));
}

#[test]
fn only_a_verified_local_pane_folder_may_widen_the_file_roots() {
    use super::panels::pane_rows;
    let make = |row: serde_json::Value| pane_rows(&json!({"rows": [row]})).remove(0);
    // A pane on this machine whose directory the process table vouches for: trusted.
    assert!(
        make(json!({"pane":"p","cwd":"/work",
            "identity":{"connection":"local","cwd_source":"process"}}))
        .cwd_trusted_as_root(),
        "a process-vouched local folder may widen the roots"
    );
    // Claimed only by the shell (an OSC 7 path a remote host can forge): not trusted.
    assert!(
        !make(json!({"pane":"p","cwd":"/work",
            "identity":{"connection":"local","cwd_source":"shell_report"}}))
        .cwd_trusted_as_root(),
        "a shell-claimed folder must not widen the roots"
    );
    // A location Core has not classified is not a verified local one.
    for unclassified in [
        json!({"pane":"p","cwd":"/work",
            "identity":{"connection":"unknown","cwd_source":"process"}}),
        json!({"pane":"p","cwd":"/work","identity":{"cwd_source":"process"}}),
    ] {
        assert!(
            !make(unclassified).cwd_trusted_as_root(),
            "only a pane Core calls local may widen the roots"
        );
    }
    // A remote.session pane, a pane Core judged remote, and a pane Core could not place: none.
    for remote in [
        json!({"pane":"p","cwd":"/work","host":"box",
            "identity":{"connection":"remote","cwd_source":"process"}}),
        json!({"pane":"p","cwd":"/work",
            "identity":{"connection":"remote","cwd_source":"process"}}),
        json!({"pane":"p","cwd":"/work","endpoint":"unknown",
            "identity":{"connection":"local","cwd_source":"process"}}),
    ] {
        assert!(
            !make(remote).cwd_trusted_as_root(),
            "a remote or unplaced pane must not widen the roots"
        );
    }
}

/// Refreshes the panes until `pane`'s row satisfies `ok`, then returns that row.
fn pane_row_when(
    app: &mut App,
    pane: &str,
    ok: impl Fn(&super::panels::PaneRow) -> bool,
) -> super::panels::PaneRow {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.refresh_panels();
        if let Some(row) = app.panels.pane_metadata(pane).filter(|r| ok(r)) {
            return row.clone();
        }
        assert!(Instant::now() < deadline, "pane {pane} never matched");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn entry_for(app: &App, agent: &str) -> Option<(usize, super::panels::InboxEntry)> {
    app.inbox_entries()
        .into_iter()
        .enumerate()
        .find(|(_, e)| app.panels.bell[e.source]["agent"] == agent)
}

fn core_attention(app: &App, pane: &str) -> serde_json::Value {
    app.call("panel.state", json!({"processes": false}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pane"] == pane)
        .unwrap()["attention"]
        .clone()
}

#[test]
fn a_finished_agent_is_snoozed_or_cleared_from_the_bell_and_new_evidence_brings_it_back() {
    use super::panels::Act;
    let (mut app, _) = app_with_real_tabs(1);
    let started = app.call(
        "agent.start",
        json!({"name":"fin","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
    );
    let pane = started["pane"].as_str().unwrap().to_owned();
    app.call("agent.report", json!({"agent":"fin","state":"done"}));
    app.refresh_agent_status();
    let first = pane_row_when(&mut app, &pane, |r| r.attention.key.is_some())
        .attention
        .key
        .unwrap();

    app.open_bell();
    let (index, entry) = entry_for(&app, "fin").expect("the finished agent is listed");
    assert_eq!(entry.acts, [Act::Show, Act::Snooze, Act::Clear]);
    // A screen reader reaches each button.
    let spoken: Vec<String> = app
        .accessible_inbox()
        .rows
        .into_iter()
        .map(|(_, text, _)| text)
        .collect();
    for label in ["Snooze: fin", "Clear: fin"] {
        assert!(
            spoken.iter().any(|t| t.starts_with(label)),
            "{label} in {spoken:?}"
        );
    }

    app.inbox_act(index, Act::Clear);
    let core = core_attention(&app, &pane);
    assert_eq!(core["key"], first.as_str());
    assert!(
        core["hidden"].is_object() && core["hidden"]["until_ms"].is_null(),
        "{core}"
    );
    assert!(
        entry_for(&app, "fin").is_none(),
        "a cleared outcome leaves the bell"
    );
    assert!(
        app.panels
            .pane_metadata(&pane)
            .is_some_and(|r| r.attention.hidden.is_some())
    );
    assert!(app.outcome_hidden(Some(&pane)), "no pop-up for it");

    // The same state reported again is not news: it stays cleared.
    app.call("agent.report", json!({"agent":"fin","state":"done"}));
    assert!(
        app.outcome_hidden(Some(&pane)),
        "a repeated done is not news"
    );
    app.open_bell();
    assert!(
        entry_for(&app, "fin").is_none(),
        "and stays out of the bell"
    );
    // Another turn that ends is new evidence: listed again, with its own key, even before the
    // panes are read again (the bell asks Core, not the rows it saw before the news).
    app.call("agent.report", json!({"agent":"fin","state":"working"}));
    app.call("agent.report", json!({"agent":"fin","state":"done"}));
    assert!(
        !app.outcome_hidden(Some(&pane)),
        "the row seen before the news is not trusted to silence it"
    );
    assert!(
        app.panels
            .pane_metadata(&pane)
            .is_some_and(|r| r.attention.hidden.is_some()),
        "the cached row still says cleared"
    );
    app.open_bell();
    assert!(entry_for(&app, "fin").is_some(), "listed again at once");
    app.refresh_agent_status();
    let second = pane_row_when(&mut app, &pane, |r| {
        r.attention.key.as_deref().is_some_and(|k| k != first) && r.attention.hidden.is_none()
    });
    app.open_bell();
    let (index, _) = entry_for(&app, "fin").expect("listed again");

    // Snooze uses the configured length.
    app.call(
        "settings.set",
        json!({"key":"ui.attention_snooze_minutes","value":5}),
    );
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    app.inbox_act(index, Act::Snooze);
    let core = core_attention(&app, &pane);
    assert_eq!(core["key"].as_str(), second.attention.key.as_deref());
    let until = core["hidden"]["until_ms"].as_u64().expect("snoozed");
    assert!(
        until >= before + 5 * 60_000 && until < before + 6 * 60_000,
        "{until} vs {before}"
    );
    assert!(entry_for(&app, "fin").is_none());
    // The row says snoozed until then, not cleared.
    assert_eq!(
        app.panels.pane_metadata(&pane).map(|r| r.attention.hidden),
        Some(Some(Some(until)))
    );
}

fn start_agent(app: &mut App, name: &str, parent: Option<&str>, state: &str) {
    let mut params =
        json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"});
    if let Some(parent) = parent {
        params["parent"] = json!(parent);
    }
    app.call("agent.start", params);
    app.call("agent.report", json!({"agent":name,"state":state}));
}

fn rest_pointer_on_list(app: &mut App) {
    app.window_focused = true;
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let row = app.panels.sidebar_view(sidebar).agents.rows[0].0;
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((row[0] + row[2] * 0.5) * app.scale),
        f64::from((row[1] + row[3] * 0.5) * app.scale),
    ));
}

fn agent_names(app: &App) -> Vec<String> {
    app.panels
        .agent_rows()
        .into_iter()
        .filter_map(|item| item.agent())
        .map(|i| app.panels.activity.agents[i].name.clone())
        .collect()
}

#[test]
fn a_state_change_while_the_pointer_rests_on_the_agents_list_moves_no_row() {
    let mut app = panel_app(0);
    for (lead, child) in [("lead-a", "child-a"), ("lead-b", "child-b")] {
        start_agent(&mut app, lead, None, "working");
        start_agent(&mut app, child, Some(lead), "working");
    }
    app.refresh_panels();
    let before = agent_names(&app);
    assert_eq!(before.len(), 4);
    rest_pointer_on_list(&mut app);
    assert!(app.agent_list_held());
    // The last agent asks a question: Core would put its request first.
    app.call("agent.report", json!({"agent":"child-b","state":"blocked"}));
    app.refresh_panels();
    assert_eq!(agent_names(&app), before, "no row moved under the pointer");
    let asking = app
        .panels
        .activity
        .agents
        .iter()
        .find(|a| a.name == "child-b")
        .unwrap();
    assert!(
        super::panels::PanelsState::agent_status(asking).is_some_and(|s| s.needs_you()),
        "the row says so"
    );
    // The pointer leaves: the rows settle at once.
    app.cursor_moved(winit::dpi::PhysicalPosition::new(900.0, 400.0));
    assert!(!app.agent_list_held());
    assert_eq!(
        agent_names(&app)[0],
        "lead-b",
        "the asking request comes first now"
    );
}

#[test]
fn a_question_asked_under_the_pointer_is_pinned_once_the_pointer_has_left() {
    let mut app = panel_app(0);
    start_agent(&mut app, "boss", None, "working");
    for i in 1..=8 {
        start_agent(&mut app, &format!("kid{i}"), Some("boss"), "working");
    }
    app.refresh_panels();
    app.viewport_size = (1280, 420);
    rest_pointer_on_list(&mut app);
    assert!(app.agent_list_held());
    app.call("agent.report", json!({"agent":"kid8","state":"blocked"}));
    app.refresh_panels();
    app.cursor_moved(winit::dpi::PhysicalPosition::new(900.0, 400.0));
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let shown: Vec<String> = app
        .panels
        .sidebar_view(sidebar)
        .agents
        .rows
        .iter()
        .filter_map(|(_, item)| item.agent())
        .map(|i| app.panels.activity.agents[i].name.clone())
        .collect();
    assert!(shown.contains(&"kid8".to_string()), "{shown:?}");
    // And a later refresh with nothing new does not undo it.
    app.refresh_panels();
    assert!(
        app.panels.pinned_for_you(
            app.panels
                .activity
                .agents
                .iter()
                .find(|a| a.name == "kid8")
                .unwrap()
        )
    );
}

#[test]
fn the_hold_ends_with_a_click_typing_a_lost_focus_and_five_seconds() {
    let mut app = panel_app(0);
    start_agent(&mut app, "solo", None, "working");
    app.refresh_panels();
    rest_pointer_on_list(&mut app);
    let now = Instant::now();
    assert!(app.agent_list_held());
    // Five seconds without the pointer moving over the list.
    assert!(!app.agent_list_held_at(now + Duration::from_secs(6)));
    // Typing in a pane after the pointer moved.
    app.last_typed_at = Some(Instant::now() + Duration::from_millis(5));
    assert!(!app.agent_list_held_at(now + Duration::from_millis(10)));
    app.last_typed_at = None;
    assert!(app.agent_list_held());
    // A click.
    app.panels.end_pointer_hold();
    assert!(!app.agent_list_held());
    // The window loses the focus.
    rest_pointer_on_list(&mut app);
    assert!(app.agent_list_held());
    app.window_focus_changed(false);
    assert!(!app.agent_list_held());
}

#[test]
fn an_unchanged_refresh_of_the_agents_does_not_redraw() {
    let mut app = panel_app(0);
    for (lead, child) in [("l1", "c1"), ("l2", "c2")] {
        start_agent(&mut app, lead, None, "working");
        start_agent(&mut app, child, Some(lead), "working");
    }
    app.refresh_panels();
    app.refresh_panels();
    let mut redraws = 0;
    for _ in 0..10 {
        app.force_dirty = false;
        app.refresh_panels();
        redraws += usize::from(app.force_dirty);
    }
    assert_eq!(redraws, 0, "10 of 10 refreshes redrew");
}
