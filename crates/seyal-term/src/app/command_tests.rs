//! `App::run_command`: every default-key command run against a real in-process service, with
//! the effect read back from the layout, the settings or the rendered screen.

use super::keys::Command;
use super::ui_tests::{
    app_with_real_tabs, render_until, screen_text_of, serve_for_window_tests, window_on,
};
use super::*;

fn tab_ids(app: &App) -> Vec<String> {
    active_workspace_tabs(&app.last_layout)
        .iter()
        .filter_map(|t| t["id"].as_str().map(str::to_owned))
        .collect()
}

fn pane_count(app: &App) -> usize {
    app.last_layout["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len)
}

fn font_setting(app: &App) -> i64 {
    app.call("settings.get", json!({"key":"term.font_size"}))["value"]
        .as_i64()
        .unwrap_or(0)
}

fn toast_text(app: &App) -> String {
    app.notices
        .latest()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

#[test]
fn a_queued_initial_task_prompt_is_shown_as_waiting_not_delivered() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, _) = app_with_real_tabs(1);
    let fixture_dir = crate::test_support::unique_dir("initial-prompt-profile");
    let executable = fixture_dir.join("fixture-agent");
    std::fs::write(&executable, "#!/bin/sh\nprintf '> '\nexec cat\n").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    app.call(
        "agent.manifest_load",
        json!({"json":json!({"version":1,"kinds":{"fixture-agent":{"command":[executable]}}}).to_string()}),
    );
    let presets = app.call("agent.presets", json!({}));
    let form = agent_form::start_agent(
        presets.as_array().unwrap().clone(),
        &app.form_context(),
        None,
        "run the requested task",
    );
    app.run_form(form);
    let message = toast_text(&app);
    assert_eq!(message, "Task is waiting for the agent to be ready.");
    app.call("agent.close", json!({"agent":"fixture-agent"}));
    crate::test_support::remove_own(&fixture_dir).unwrap();
}

#[test]
fn new_tab_and_tab_at_activate_the_tab_asked_for() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.run_command(Command::TabAt(1));
    assert_eq!(app.tab, tabs[0]);
    app.run_command(Command::TabAt(2));
    assert_eq!(app.tab, tabs[1]);
    // A position past the last tab does nothing.
    app.run_command(Command::TabAt(9));
    assert_eq!(app.tab, tabs[1]);
    app.run_command(Command::NewTab);
    assert_eq!(tab_ids(&app).len(), 3);
}

#[test]
fn next_and_previous_tab_walk_the_tab_strip() {
    let (mut app, tabs) = app_with_real_tabs(3);
    app.run_command(Command::TabAt(1));
    app.run_command(Command::NextTab);
    assert_eq!(app.tab, tabs[1]);
    app.run_command(Command::NextTab);
    assert_eq!(app.tab, tabs[2]);
    app.run_command(Command::PreviousTab);
    assert_eq!(app.tab, tabs[1]);
    app.run_command(Command::PreviousTab);
    app.run_command(Command::PreviousTab);
    assert_ne!(
        app.tab, tabs[0],
        "the strip wraps from the first tab to the last"
    );
    assert_eq!(app.tab, tabs[2]);
}

#[test]
fn new_workspace_creates_one_immediately_without_a_prompt() {
    let (mut app, _) = app_with_real_tabs(1);
    let workspaces = |app: &App| {
        app.last_layout["model"]["workspaces"]
            .as_array()
            .map(Vec::len)
    };
    let before = workspaces(&app);
    app.run_command(Command::NewWorkspace);
    assert!(app.overlay == Overlay::None);
    assert_eq!(app.pending_action, None);
    app.refresh_layout();
    assert_eq!(workspaces(&app), before.map(|n| n + 1));
}

#[test]
fn workspace_slots_switch_between_workspaces() {
    let (mut app, _) = app_with_real_tabs(1);
    let first = app.workspace.clone();
    let second = app.call("workspace.create", json!({"name":"Second"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":second,"name":"s","argv":["/bin/sh","-c","sleep 30"]}),
    );
    app.call("workspace.slot", json!({"workspace":first,"slot":1}));
    app.call("workspace.slot", json!({"workspace":second,"slot":2}));
    app.run_command(Command::WorkspaceSlot(2));
    assert_eq!(app.workspace, second);
    app.run_command(Command::WorkspaceSlot(1));
    assert_eq!(app.workspace, first);
}

#[test]
fn split_and_pane_cycling_move_focus_between_panes() {
    let (mut app, _) = app_with_real_tabs(1);
    let original = app.focused.clone();
    app.run_command(Command::SplitRight);
    assert_eq!(pane_count(&app), 2);
    app.run_command(Command::SplitDown);
    assert_eq!(pane_count(&app), 3);
    let start = app.focused.clone();
    app.run_command(Command::NextPane);
    assert_ne!(app.focused, start);
    app.run_command(Command::PreviousPane);
    assert_eq!(app.focused, start);
    // Three steps forward come back around.
    for _ in 0..3 {
        app.run_command(Command::NextPane);
    }
    assert_eq!(app.focused, start);
    assert!(!app.focused.is_empty() && !original.is_empty());
}

#[test]
fn close_pane_closes_an_idle_pane_at_once_in_silence_and_reopen_brings_the_closed_pane_back() {
    let (mut app, _) = app_with_real_tabs(1);
    app.run_command(Command::SplitRight);
    assert_eq!(pane_count(&app), 2);
    app.run_command(Command::ClosePane);
    // The split is an idle shell: it closes at once and says nothing; Reopen is in the menu.
    assert!(app.strip.is_none() && app.overlay == Overlay::None);
    app.refresh_layout();
    assert_eq!(pane_count(&app), 1);
    assert!(
        app.undo_toast.is_none(),
        "an idle shell closes without a notice"
    );
    app.run_command(Command::ReopenClosed);
    assert_eq!(pane_count(&app), 2);
}

#[test]
fn reopen_with_nothing_closed_reports_it() {
    let (mut app, _) = app_with_real_tabs(1);
    app.run_command(Command::ReopenClosed);
    assert!(
        toast_text(&app).to_lowercase().contains("no closed pane"),
        "{}",
        toast_text(&app)
    );
    assert_eq!(pane_count(&app), 1);
}

#[test]
fn font_commands_step_the_shared_setting_and_the_window_follows() {
    let (mut app, _) = app_with_real_tabs(1);
    app.run_command(Command::FontReset);
    let base = font_setting(&app);
    assert!(base > 0);
    app.run_command(Command::FontLarger);
    assert_eq!(font_setting(&app), base + 1);
    assert_eq!(app.font_size, (base + 1) as f32);
    assert_eq!(toast_text(&app), format!("Font size {}", base + 1));
    app.run_command(Command::FontLarger);
    app.run_command(Command::FontSmaller);
    assert_eq!(font_setting(&app), base + 1);
    app.run_command(Command::FontReset);
    assert_eq!(app.font_size, base as f32);
    assert_eq!(toast_text(&app), format!("Font size {base}"));
}

#[test]
fn panel_commands_show_and_hide_the_sidebar_and_the_right_panel() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.settings();
    let on = app.panels.sidebar_on;
    app.run_command(Command::ToggleSidebar);
    assert_eq!(app.panels.sidebar_on, !on);
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.sidebar"}))["value"] == "hidden",
        on,
        "the choice is stored in the shared settings"
    );
    app.run_command(Command::ToggleSidebar);
    assert_eq!(app.panels.sidebar_on, on);
    assert_eq!(app.panels.focus, Some(super::panels::PanelFocus::Sidebar));

    app.run_command(Command::ToggleFiles);
    assert!(app.panels.right_shown());
    assert_eq!(app.panels.mode, super::panels::RightMode::Files);
    assert_eq!(app.panels.focus, Some(super::panels::PanelFocus::Right));
    app.run_command(Command::ToggleChanges);
    assert_eq!(app.panels.mode, super::panels::RightMode::Changes);
    app.run_command(Command::ToggleChanges);
    assert!(!app.panels.right_shown());
}

#[test]
fn activity_opens_the_right_panel_on_its_activity_segment() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.settings();
    assert!(
        !app.panels.right_shown(),
        "the panel is closed until opened"
    );
    app.run_command(Command::Activity);
    assert!(app.overlay == Overlay::None, "no activity column any more");
    assert!(app.panels.right_shown());
    assert_eq!(app.panels.mode, super::panels::RightMode::Activity);
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.right_panel"}))["value"],
        "activity"
    );
    assert!(app.geometry().right_panel.is_some());
    app.run_command(Command::Activity);
    assert!(
        !app.panels.right_shown(),
        "the same command closes it again"
    );
}

#[test]
fn the_right_panel_is_closed_by_default() {
    let (app, _) = app_with_real_tabs(1);
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.right_panel"}))["value"],
        "hidden"
    );
    assert!(!app.panels.right_shown());
}

#[test]
fn find_command_needs_a_pane_and_opens_the_find_bar() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.run_command(Command::Find);
    assert!(app.overlay == Overlay::Find);
    assert!(app.find.is_some());
}

#[test]
fn jump_to_attention_says_when_no_agent_waits() {
    let (mut app, _) = app_with_real_tabs(1);
    app.run_command(Command::JumpToAttention);
    assert_eq!(toast_text(&app), "No agent is waiting for you");
}

#[test]
fn broadcast_toggles_typing_to_every_pane_of_the_tab() {
    let (mut app, _) = app_with_real_tabs(1);
    app.run_command(Command::SplitRight);
    app.refresh_layout();
    assert_eq!(app.input_sessions().len(), 1);
    app.run_command(Command::ToggleBroadcast);
    assert_eq!(app.confirm.as_ref().map(|c| c.focus), Some(0));
    assert_eq!(app.input_sessions().len(), 1);
    app.confirm_key(&WinitKey::Named(NamedKey::Escape));
    app.run_command(Command::ToggleBroadcast);
    assert_eq!(app.overlay, Overlay::Confirm);
    app.confirm_key(&WinitKey::Named(NamedKey::Tab));
    app.confirm_key(&WinitKey::Named(NamedKey::Enter));
    // The broadcast badge on every pane says so: no notice is raised.
    assert!(app.notices.latest().is_none());
    assert_eq!(app.input_sessions().len(), 2, "typing reaches both panes");
    let pane = app.focused.clone();
    assert!(app.broadcasting(&pane));
    app.run_command(Command::ToggleBroadcast);
    assert!(app.notices.latest().is_none());
    assert_eq!(app.input_sessions().len(), 1);
    assert!(!app.broadcasting(&pane));
}

#[test]
fn p08b_broadcast_question_is_cancel_first_and_accepts_the_reviewed_tab() {
    let rt = Runtime::new();
    let workspace = rt
        .call("workspace.create", json!({"name":"Broadcast"}))
        .unwrap();
    let first = rt
        .call(
            "tab.create",
            json!({
                "workspace":workspace["workspace"], "argv":["/bin/sh","-c","sleep 30"]
            }),
        )
        .unwrap();
    rt.call(
        "pane.split",
        json!({
            "pane":first["pane"], "dir":"right", "argv":["/bin/sh","-c","sleep 30"]
        }),
    )
    .unwrap();
    let mut app = App::with_runtime(None, rt);
    app.refresh_layout();
    app.run_command(Command::ToggleBroadcast);
    assert_eq!(app.confirm.as_ref().map(|c| c.focus), Some(0));
    app.confirm_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.input_sessions().len(), 1);
    app.run_command(Command::ToggleBroadcast);
    assert_eq!(app.confirm.as_ref().unwrap().params["tab"], first["tab"]);
    app.confirm_key(&WinitKey::Named(NamedKey::Tab));
    app.confirm_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.input_sessions().len(), 2);
    app.run_command(Command::ToggleBroadcast);
    app.run_command(Command::ToggleBroadcast);
    assert_eq!(app.input_sessions().len(), 2);
    assert!(app.confirm.is_none());
}

#[test]
fn scroll_commands_move_the_view_through_the_scrollback() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let session = app.views[0].session.clone();
    app.rt
        .call(
            "session.type_text",
            json!({"session":session,"text":"seq 1 400; echo bottom-$((6*7))\n"}),
        )
        .unwrap();
    render_until(&mut app, "bottom-42");
    let until = |app: &mut App, want: bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            app.force_dirty = true;
            app.sync();
            if screen_text_of(app).contains("bottom-42") == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!(
            "view never settled (marker shown: {want}):\n{}",
            screen_text_of(app)
        );
    };
    app.run_command(Command::ScrollTop);
    until(&mut app, false);
    app.run_command(Command::ScrollBottom);
    until(&mut app, true);
    app.run_command(Command::ScrollPages(-1));
    until(&mut app, false);
    app.run_command(Command::ScrollLines(1000));
    until(&mut app, true);
    app.run_command(Command::ScrollLines(-5));
    until(&mut app, false);
}

#[test]
fn prompt_jumps_without_marks_leave_the_window_running() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let before = (
        tab_ids(&app),
        app.focused.clone(),
        app.views[0].session.clone(),
    );
    app.run_command(Command::PreviousPrompt);
    app.run_command(Command::NextPrompt);
    assert_eq!(
        (
            tab_ids(&app),
            app.focused.clone(),
            app.views[0].session.clone()
        ),
        before
    );
}

#[test]
fn fullscreen_without_a_window_changes_nothing() {
    let (mut app, _) = app_with_real_tabs(1);
    let before = app.last_layout.clone();
    app.run_command(Command::ToggleFullscreen);
    assert!(app.window.is_none());
    assert_eq!(app.last_layout, before);
}

#[test]
fn closing_the_last_pane_closes_the_window_but_not_the_service() {
    let (mut app, _) = app_with_real_tabs(1);
    let pane = app.focused.clone();
    app.action("pane.close", json!({"pane":pane,"confirm":true}));
    assert!(app.close_window, "the last pane closes the window");
}

#[test]
fn closing_a_panes_tab_leaves_the_window_open_while_other_tabs_remain() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.action("tab.close", json!({"tab":tabs[0],"confirm":true}));
    assert!(!app.close_window);
    assert_eq!(tab_ids(&app), vec![tabs[1].clone()]);
}

#[test]
fn a_failed_action_is_toasted_and_a_successful_one_is_not() {
    let (mut app, _) = app_with_real_tabs(1);
    app.failed("Couldn\u{2019}t paste", "old");
    app.note_action_result("tab.close", &json!({"closed":true}));
    app.note_action_result("tab.close", &json!({"error":"plain failure"}));
    assert_eq!(toast_text(&app), "Plain failure.");
    assert!(app.force_dirty);
}

#[test]
fn a_created_workspace_starts_with_one_terminal() {
    let (mut app, _) = app_with_real_tabs(1);
    app.action("workspace.create", json!({"name":"Fresh"}));
    // The new workspace is created with a terminal tab by `after_action`.
    let tabs = active_workspace_tabs(&app.last_layout);
    assert_eq!(tabs.len(), 1);
}

#[test]
fn the_palette_offers_the_update_check_and_runs_it_in_term() {
    let (app, _) = app_with_real_tabs(1);
    let extras = app.palette_extras();
    let entry = extras
        .iter()
        .find(|e| e["name"] == "Check for Updates")
        .expect("the update check is in the palette");
    assert_eq!(entry["run"]["action"], update::ACTION);
}

#[test]
fn a_newer_release_stays_on_the_banner_and_an_up_to_date_check_clears_it() {
    let (mut app, _) = app_with_real_tabs(1);
    let newer = update::reply(
        Ok(update::Notice {
            latest: update::Version::parse("2026.12.20").unwrap(),
            running: update::Version::parse("2026.12.16"),
        }),
        false,
    );
    app.after_action(update::ACTION, &newer);
    let notice = app.update_notice.clone().expect("a banner notice");
    assert!(
        notice.contains("2026.12.20") && notice.contains("github.com/seyal-org/seyal/releases")
    );
    assert_eq!(toast_text(&app), notice);

    let current = update::reply(
        Ok(update::Notice {
            latest: update::Version::parse("2026.12.16").unwrap(),
            running: update::Version::parse("2026.12.16"),
        }),
        false,
    );
    app.after_action(update::ACTION, &current);
    assert_eq!(app.update_notice, None);
    assert_eq!(toast_text(&app), "Seyal 2026.12.16 is up to date");
}

#[test]
fn a_failed_check_is_a_toast_and_leaves_an_earlier_offer_alone() {
    let (mut app, _) = app_with_real_tabs(1);
    app.update_notice = Some("old".into());
    let failed = update::reply(Err(update::Error::Timeout), false);
    assert_eq!(failed["error"]["code"], "update_check_failed");
    app.after_action(update::ACTION, &failed);
    assert_eq!(
        toast_text(&app),
        "The release server did not answer in time."
    );
    assert_eq!(
        app.notices.recent().next().and_then(|n| n.title.as_deref()),
        Some("Couldn\u{2019}t check for updates")
    );
    assert_eq!(
        app.update_notice.as_deref(),
        Some("old"),
        "a failed check says nothing about an offer already shown"
    );
}

#[test]
fn an_automatic_check_shows_a_newer_release_and_is_silent_otherwise() {
    let (mut app, _) = app_with_real_tabs(1);
    let newer = |text: &str| {
        update::reply(
            Ok(update::Notice {
                latest: update::Version::parse(text).unwrap(),
                running: update::Version::parse("2026.12.16"),
            }),
            true,
        )
    };
    app.after_action(update::ACTION, &newer("2026.12.16"));
    assert_eq!(toast_text(&app), "", "up to date says nothing");
    app.after_action(
        update::ACTION,
        &update::reply(Err(update::Error::Network), true),
    );
    assert_eq!(toast_text(&app), "", "a failure says nothing");
    assert_eq!(app.update_notice, None);
    app.after_action(update::ACTION, &newer("2026.12.20"));
    assert!(
        app.update_notice
            .as_deref()
            .is_some_and(|n| n.contains("2026.12.20"))
    );
    assert_eq!(toast_text(&app), "", "the banner, not a toast");
}

#[test]
fn the_automatic_check_stays_off_until_the_setting_is_on() {
    let (mut app, _) = app_with_real_tabs(1);
    assert_eq!(
        app.call("settings.get", json!({"key":"update.auto_check"}))["value"],
        false
    );
    app.start_automatic_update_check();
    assert_eq!(
        app.call("settings.get", json!({"key":"update.last_check_status"}))["value"],
        "",
        "nothing ran, so no day was recorded"
    );
}

#[test]
fn redo_of_a_close_asks_when_an_agent_started_in_the_pane_after_the_undo() {
    let (mut app, _) = app_with_real_tabs(1);
    app.run_command(Command::SplitRight);
    app.refresh_layout();
    let panes = |app: &App| -> Vec<String> {
        app.last_layout["model"]["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["id"].as_str().map(str::to_owned))
            .collect()
    };
    let before = panes(&app);
    app.run_command(Command::ClosePane);
    app.run_command(Command::Undo);
    app.refresh_layout();
    assert_eq!(panes(&app).len(), before.len());
    let pane = app.focused.clone();
    app.call("pane.report", json!({"pane":pane,"state":"working"}));
    app.run_command(Command::Redo);
    let card = app
        .confirm
        .as_ref()
        .expect("redo asks before ending the agent");
    assert_eq!(card.action, "edit.redo");
    assert_eq!(
        (card.title.as_str(), card.label.as_str()),
        ("Redo Close Pane?", "Redo Close Pane")
    );
    assert!(card.detail.contains("agent"), "{}", card.detail);
    assert!(app.overlay == Overlay::Confirm);
    app.refresh_layout();
    assert_eq!(panes(&app).len(), before.len(), "nothing closed yet");
    // The button does what it says.
    app.confirm_key(&WinitKey::Named(NamedKey::Tab));
    app.confirm_key(&WinitKey::Named(NamedKey::Enter));
    app.refresh_layout();
    assert_eq!(panes(&app).len(), before.len() - 1);
}

#[test]
fn redo_of_a_settings_reset_asks_with_its_own_name_not_as_a_close() {
    let (mut app, _) = app_with_real_tabs(1);
    for (key, value) in [
        ("ui.text_size", json!(14)),
        ("mux.undo_close_secs", json!(25)),
    ] {
        let set = app.call("settings.set", json!({"key": key, "value": value}));
        assert!(set["error"].is_null(), "{set}");
    }
    let reset = app.call("settings.reset", json!({"all": true, "confirm": true}));
    assert!(reset["error"].is_null(), "{reset}");
    app.run_command(Command::Undo);
    app.run_command(Command::Redo);
    let card = app.confirm.as_ref().expect("resetting again asks");
    assert_eq!(
        (card.title.as_str(), card.label.as_str()),
        ("Redo Reset Settings?", "Redo Reset Settings")
    );
}
