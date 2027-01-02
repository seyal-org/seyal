//! What the window raises for the person and what it keeps to itself: internal races go to
//! diagnostics, lost typing says so once, a config problem is a status line, and an idle shell
//! closes without a word.

use super::*;
use seyal_core::runtime::Runtime;

fn fresh() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1300, 820);
    app
}

fn kinds() -> Vec<String> {
    diagnostics::recent_notes()
        .iter()
        .filter_map(|n| n["kind"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn an_internal_race_is_kept_for_diagnostics_and_never_shown() {
    let mut app = fresh();
    app.internal("test_race_queue_full", "terminal command queue is full");
    assert!(kinds().contains(&"test_race_queue_full".to_owned()));
    assert!(app.notices.latest().is_none(), "nothing reaches the screen");
    assert_eq!(app.notices.recent().count(), 0);
}

#[test]
fn lost_typing_says_so_once_however_often_it_happens_and_never_counts_on_the_badge() {
    let mut app = fresh();
    for _ in 0..4 {
        app.input_lost("test_input_lost", "session ended");
    }
    let hints = app.notices.popups(notices::Mode::Important, Instant::now());
    assert_eq!(hints.len(), 1);
    assert_eq!(
        hints[0].text,
        "Some keystrokes were not delivered: session ended"
    );
    assert_eq!(hints[0].count, 4);
    assert_eq!(
        app.notices.recent().count(),
        0,
        "a hint is not in the bell's list"
    );
    assert!(kinds().contains(&"test_input_lost".to_owned()));
}

#[test]
fn a_failed_action_is_titled_by_the_action_and_repeats_make_one_toast() {
    let mut app = fresh();
    app.action_titles.load(&app.rt);
    for _ in 0..5 {
        app.fail("pane.close", "not_found", "No such pane");
    }
    let shown = app.notices.popups(notices::Mode::Important, Instant::now());
    assert_eq!(shown.len(), 1);
    let laid = notices::layout_popups([0.0, 0.0, 1300.0, 820.0], 0.0, &shown);
    assert_eq!(laid[0].title, "Couldn\u{2019}t run Close Pane");
    assert!(laid[0].body.ends_with("\u{d7}5"), "{}", laid[0].body);
}

#[test]
fn a_fixed_config_clears_the_status_line_and_reading_it_again_raises_no_toast() {
    let mut app = fresh();
    app.config_notice = Some("Config issue, line 3: x: bad".into());
    app.config_note();
    assert_eq!(app.config_notice, None);
    assert!(app.notices.latest().is_none());
}

#[test]
fn a_theme_problem_is_a_status_line_that_clears_when_the_theme_resolves_and_never_a_toast() {
    let mut app = fresh();
    app.theme_notice = Some("Theme: missing colour".into());
    app.settings();
    app.settings();
    assert_eq!(app.theme_notice, None);
    assert!(app.notices.latest().is_none());
}

#[test]
fn a_config_problem_names_its_field_once_and_fits_the_status_line() {
    let issue = serde_json::json!({"line": 3, "field": "term.cursor_style",
        "message": "term.cursor_style must be one of [\"block\", \"bar\", \"underline\"]"});
    let (line, spoken) = settings::config_issue_text(&issue, 2);
    assert_eq!(
        line,
        "Config issue, line 3: term.cursor_style is not an allowed value (+1 more)"
    );
    assert_eq!(line.matches("term.cursor_style").count(), 1);
    assert!(line.chars().count() <= 75, "{line}");
    assert!(
        spoken.contains("\"underline\"") && spoken.contains("all 2"),
        "{spoken}"
    );
    // A message that does not start with its field gets the field in front.
    let plain = serde_json::json!({"line": 9, "field": "mux.undo_close_secs", "message": "must be a whole number"});
    assert_eq!(
        settings::config_issue_text(&plain, 1).0,
        "Config issue, line 9: mux.undo_close_secs: must be a whole number"
    );
}

#[test]
fn registry_failures_are_titled_by_the_catalogue_not_by_a_guess_at_the_verb() {
    let mut app = fresh();
    assert_eq!(
        app.failure_title("power.keep_awake"),
        "That did not work",
        "an empty cache answers in plain words, without waiting for the service"
    );
    app.action_titles.load(&app.rt);
    for action in [
        "power.keep_awake",
        "pane.focus_direction",
        "session.prompt_jump",
    ] {
        let title = app.failure_title(action);
        assert!(
            title.starts_with("Couldn\u{2019}t run ") || title == "That did not work",
            "{title}"
        );
        assert!(!title.contains(action), "no raw id as a name: {title}");
        for garbled in ["awake power", "directional pane", "jump session prompt"] {
            assert!(!title.contains(garbled), "{title}");
        }
    }
    assert_eq!(app.failure_title("no.such_action"), "That did not work");
    app.fail("power.keep_awake", "failed", "No power assertion.");
    let shown = app.notices.popups(notices::Mode::Important, Instant::now());
    assert!(
        shown[0]
            .title
            .as_deref()
            .is_some_and(|t| t.starts_with("Couldn\u{2019}t run "))
    );
}

#[test]
fn a_dropped_action_says_seyal_is_busy_in_one_merged_toast() {
    let mut app = fresh();
    for _ in 0..3 {
        app.busy("Couldn\u{2019}t change focus", "test_busy");
    }
    let shown = app.notices.popups(notices::Mode::Important, Instant::now());
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].count, 3);
    assert!(
        shown[0].text.starts_with("Seyal is busy"),
        "{}",
        shown[0].text
    );
}

#[test]
fn denied_agent_access_opens_settings_only_on_request_and_survives_hidden_toasts() {
    let mut app = fresh();
    app.toast_mode = notices::Mode::Off;
    app.apply_events(json!([
        {"seq": 1, "kind": "agent.access_denied", "replayed": true,
         "data": {"reason": "shared_mcp_off"}},
        {"seq": 2, "kind": "agent.access_denied", "data": {"reason": "unknown"}}
    ]));
    assert!(app.notices.latest().is_none());

    app.apply_events(json!([
        {"seq": 3, "kind": "agent.access_denied", "data": {"reason": "shared_mcp_off"}}
    ]));
    assert!(!app.settings_open());
    assert!(app.popup_layout().is_empty());
    app.open_bell();
    let entries = app.inbox_entries();
    assert_eq!(entries[0].primary, panels::Act::AgentSettings);
    let before = app.call("settings.get", json!({"key": "mcp.grant"}));
    app.inbox_act(0, panels::Act::AgentSettings);
    assert!(app.settings_open());
    assert_eq!(
        app.call("settings.get", json!({"key": "mcp.grant"})),
        before
    );
}

#[test]
fn an_agent_settings_popup_exposes_a_working_accessible_action() {
    let mut app = fresh();
    app.agent_access_denied("shared_mcp_off");
    assert!(app.popup_layout()[0].agent_settings.is_some());
    let action = accesskit::NodeId(accessibility::A11Y_POPUPS + 9);
    assert!(app.accessible_popup_click(action));
    assert!(app.settings_open());
    assert!(app.popup_layout().is_empty());
}

#[test]
fn an_expired_pane_or_limited_grant_gets_guidance_without_an_enable_button() {
    let mut app = fresh();
    app.agent_access_denied("pane_credential");
    assert!(app.notices.latest().unwrap().text.contains("Reconnect"));
    app.agent_access_denied("connection_credential");
    assert!(app.notices.latest().unwrap().text.contains("current grant"));
    app.agent_access_denied("outside_grant");
    assert!(
        app.notices
            .latest()
            .unwrap()
            .text
            .contains("tool reply for the target")
    );
    assert!(
        app.popup_layout()
            .iter()
            .all(|p| p.agent_settings.is_none())
    );
}

#[test]
fn going_where_there_is_nothing_is_not_an_error_card() {
    let mut app = fresh();
    for (action, message) in [
        ("pane.focus_directional", "no pane in that direction"),
        ("pane.cycle", "pane focus reached the edge"),
        ("pane.focus_previous", "no earlier focus in this tab"),
        ("tab.history", "no further tab in the history"),
    ] {
        app.fail(action, "invalid_params", message);
        app.note_action_result(
            action,
            &json!({"error":{"code":"invalid_params","message":message}}),
        );
    }
    assert!(app.notices.latest().is_none(), "nothing reaches the screen");
    assert_eq!(app.notices.recent().count(), 0);
    // Any other failure of the same actions keeps its card.
    app.fail("pane.focus_directional", "not_found", "no pane p9");
    app.fail(
        "pane.focus_directional",
        "invalid_params",
        "direction must be up, down, left or right",
    );
    app.fail("pane.close", "invalid_params", "no pane in that direction");
    assert_eq!(app.notices.recent().count(), 3);
}

#[test]
fn the_real_refusals_of_core_are_the_ones_the_window_keeps_quiet() {
    let app = fresh();
    let ws = app
        .rt
        .call("workspace.create", json!({"name": "quiet"}))
        .unwrap()["workspace"]
        .clone();
    let made = app.rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let (pane, tab) = (made["pane"].clone(), made["tab"].clone());
    let refused = |action: &str, params: serde_json::Value| {
        let e = app.rt.call(action, params).expect_err(action);
        (action.to_owned(), e.code, e.message)
    };
    let refusals = [
        refused(
            "pane.focus_directional",
            json!({"pane": pane, "direction": "left"}),
        ),
        refused(
            "pane.cycle",
            json!({"pane": pane, "direction": "next", "wrap": false}),
        ),
        refused("pane.focus_previous", json!({"tab": tab})),
        refused("tab.history", json!({"direction": "forward"})),
    ];
    for (action, code, message) in &refusals {
        assert!(
            notices::is_no_neighbour(action, code, message),
            "{action}: {code}: {message}"
        );
    }
}

#[test]
fn settings_stays_reachable_when_the_chosen_shell_program_ends_at_once() {
    let mut app = fresh();
    app.rt
        .call(
            "settings.set",
            json!({"key": "shell.program", "value": "/usr/bin/true"}),
        )
        .unwrap();
    let ws = app
        .rt
        .call("workspace.create", json!({"name": "gone"}))
        .unwrap()["workspace"]
        .clone();
    let _ = app.rt.call("tab.create", json!({"workspace": ws}));
    std::thread::sleep(std::time::Duration::from_millis(300));
    app.open_settings(Some("shell"));
    assert!(app.settings_sheet.is_some(), "Settings did not open");
    let fixed = app.call("settings.set", json!({"key": "shell.program", "value": ""}));
    assert!(fixed.get("error").is_none(), "{fixed}");
}

/// A wrong shell.program is said as soon as it is set, and the words go when it is right again.
#[test]
fn a_wrong_shell_program_is_said_at_once_and_forgotten_when_it_is_fixed() {
    let mut app = App::with_runtime(None, Runtime::new());
    for (value, said) in [("/no/such/shell", true), ("", false)] {
        app.call(
            "settings.set",
            json!({"key": "shell.program", "value": value}),
        );
        app.apply_events(json!([{"kind": "settings.changed", "data": {"key": "shell.program"}}]));
        let shown = app
            .config_notice
            .as_deref()
            .is_some_and(|words| words.contains("shell.program"));
        assert_eq!(shown, said, "{value:?}: {:?}", app.config_notice);
    }
}
