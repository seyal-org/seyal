use super::*;
use crate::app::panels::parse_activity;

const MIN: Duration = Duration::from_secs(60);

fn activity(agents: serde_json::Value, background: serde_json::Value) -> panels::Activity {
    parse_activity(&json!({"activity": {"agents": agents, "background": background}}))
}

fn happened() -> panels::Activity {
    activity(
        json!([
            {"agent": "docs", "state": "blocked", "wait": {"kind": "input"}, "message": "two refund pages, keep both?",
             "state_secs": 2280, "pane": "p1", "tab": "t1", "workspace": "w1"},
            {"agent": "deploy", "state": "failed", "state_secs": 600, "pane": "p2", "tab": "t2", "workspace": "w1"},
            {"agent": "api", "state": "done", "unseen": true, "state_secs": 300, "pane": "p3", "tab": "t3", "workspace": "w1"},
            {"agent": "old", "state": "failed", "state_secs": 99999, "pane": "p4", "tab": "t4", "workspace": "w1"}
        ]),
        json!([{"label": "npm run dev", "secs": 7000, "pane": "p5", "tab": "t5", "workspace": "w1"}]),
    )
}

#[test]
fn the_gap_is_measured_on_a_clock_nobody_sleeps_on() {
    let mut state = State::default();
    let t0 = SystemTime::now();
    let after = |m: u64| t0 + Duration::from_secs(m * 60);
    assert_eq!(
        state.touch(t0, Input::Pointer, 30 * MIN),
        None,
        "the first input has no gap"
    );
    assert_eq!(state.touch(after(29), Input::Pointer, 30 * MIN), None);
    assert_eq!(
        state.touch(after(60), Input::Pointer, 30 * MIN),
        Some(31 * MIN)
    );
    assert_eq!(
        state.touch(after(200), Input::Key, 30 * MIN),
        None,
        "typing never opens it"
    );
    assert_eq!(
        state.touch(after(201), Input::Pointer, 30 * MIN),
        None,
        "the key was activity"
    );
    assert_eq!(
        state.touch(after(300), Input::Pointer, Duration::ZERO),
        None,
        "off"
    );
}

#[test]
fn the_rows_list_what_needs_you_failed_finished_and_still_runs_since_then() {
    let a = happened();
    let rows = rows(134 * MIN, &a.agents, &a.background, 0);
    let kinds: Vec<Kind> = rows.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [Kind::Needs, Kind::Failed, Kind::Done, Kind::Working]
    );
    assert!(
        rows[0].title.contains("two refund pages") && rows[0].sub == "Waiting for 38 min",
        "{:?}",
        rows[0]
    );
    assert_eq!(
        rows[1].title, "deploy stopped with an error",
        "an old failure is not news"
    );
    assert_eq!(rows[2].title, "api finished");
    assert_eq!(rows[3].title, "1 thing still running");
    assert!(
        rows.iter().all(|r| r.place.is_some()),
        "every row goes to its place"
    );
}

#[test]
fn nothing_happened_nothing_shows() {
    let quiet = activity(
        json!([{"agent": "a", "state": "idle", "state_secs": 9000}]),
        json!([]),
    );
    assert!(rows(60 * MIN, &quiet.agents, &quiet.background, 0).is_empty());
}

#[test]
fn the_card_keeps_off_the_line_being_typed() {
    let area = [0.0, 0.0, 1000.0, 700.0];
    let top = lay_out(area, 4, None).unwrap();
    assert!(top.card[1] < 100.0);
    let below = lay_out(area, 4, Some((40.0, 60.0))).unwrap();
    assert!(
        below.card[1] > 300.0,
        "the cursor is at the top, so the card sits low"
    );
    assert!(
        lay_out(area, 4, Some((340.0, 360.0))).is_none(),
        "neither half is clear of a cursor at the middle"
    );
    assert!(lay_out([0.0, 0.0, 200.0, 700.0], 4, None).is_none());
}

fn window(dir: &str) -> App {
    let state = crate::test_support::unique_dir(dir).join("terminal-runtime.json");
    let mut app = App::with_runtime(None, Runtime::with_state(Some(state)));
    app.viewport_size = (1220, 1200);
    app.scale = 2.0;
    app
}

#[test]
fn returning_after_the_time_opens_one_card_and_esc_or_typing_closes_it() {
    let mut app = window("away-open");
    app.panels.activity = happened();
    let t0 = SystemTime::now();
    assert!(!app.away_event_at(&WindowEvent::Focused(true), t0));
    assert!(app.away.card.is_none());
    assert!(!app.away_event_at(&WindowEvent::Focused(true), t0 + 31 * MIN));
    let card = app.away.card.as_ref().expect("the card");
    assert_eq!(card.rows.len(), 4);
    // A second return while it is open changes nothing.
    app.away_event_at(&WindowEvent::Focused(true), t0 + 90 * MIN);
    assert_eq!(app.away.card.as_ref().unwrap().rows.len(), 4);
    let colors = app.chrome_colors();
    let mut scene = gpu::UiScene::default();
    app.draw_away(&mut scene, colors, None);
    let texts: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    for want in [
        "While you were away",
        "Needs you",
        "Failed",
        "Done",
        "Working",
        "Answer",
        "Show",
        "Review",
        "Close",
    ] {
        assert!(
            texts.iter().any(|t| t == want),
            "{want} missing from {texts:?}"
        );
    }
    let mut near = gpu::UiScene::default();
    let top = app.away_laid(None).unwrap().0.card;
    app.draw_away(&mut near, colors, Some(top[1] + top[3] / 2.0));
    assert!(
        near.texts().iter().any(|t| t.text == "While you were away"),
        "it moved rather than lay over the line"
    );
    app.close_away();
    assert!(app.away.card.is_none());
}

#[test]
fn off_and_quiet_windows_show_nothing() {
    let mut app = window("away-off");
    app.panels.activity = happened();
    app.call(
        "settings.set",
        json!({"key": "ui.away_minutes", "value": 0}),
    );
    let t0 = SystemTime::now();
    app.away_event_at(&WindowEvent::Focused(true), t0);
    app.away_event_at(&WindowEvent::Focused(true), t0 + 600 * MIN);
    assert!(app.away.card.is_none(), "off");
    let mut quiet = window("away-quiet");
    quiet.panels.activity = activity(json!([]), json!([]));
    quiet.away_event_at(&WindowEvent::Focused(true), t0);
    quiet.away_event_at(&WindowEvent::Focused(true), t0 + 600 * MIN);
    assert!(quiet.away.card.is_none(), "nothing happened");
}

#[test]
fn a_row_button_goes_to_its_place_and_closes_the_card() {
    let mut app = window("away-click");
    app.panels.activity = happened();
    let t0 = SystemTime::now();
    app.away_event_at(&WindowEvent::Focused(true), t0);
    app.away_event_at(&WindowEvent::Focused(true), t0 + 40 * MIN);
    let laid = app.away_laid(None).unwrap().0;
    let inside = [laid.card[0] + 30.0, laid.card[1] + 20.0];
    app.move_pointer((f64::from(inside[0]) * 2.0, f64::from(inside[1]) * 2.0));
    assert!(app.away_click(), "a click on the card is used up");
    assert!(app.away.card.is_some());
    let c = laid.close;
    app.move_pointer((f64::from(c[0] + 4.0) * 2.0, f64::from(c[1] + 4.0) * 2.0));
    assert!(app.away_click());
    assert!(app.away.card.is_none());
    assert!(!app.away_click(), "no card, no click taken");
}

#[test]
fn esc_is_used_up_only_by_a_card_that_was_drawn() {
    let mut app = window("away-esc");
    app.panels.activity = happened();
    let t0 = SystemTime::now();
    app.away_event_at(&WindowEvent::Focused(true), t0);
    app.away_event_at(&WindowEvent::Focused(true), t0 + 40 * MIN);
    assert!(app.away.card.is_some());
    assert!(
        !app.away_key_closes(true, t0 + 41 * MIN),
        "no frame drew it yet"
    );
    assert!(app.away.card.is_none());
    app.away_event_at(&WindowEvent::Focused(true), t0 + 90 * MIN);
    let mut scene = gpu::UiScene::default();
    app.draw_away(&mut scene, app.chrome_colors(), None);
    assert!(app.away_key_closes(true, t0 + 91 * MIN), "it was on screen");
    assert!(app.away.card.is_none());
}

#[test]
fn a_clock_that_went_back_is_no_time_away_and_running_things_alone_open_nothing() {
    let mut state = State::default();
    let t0 = SystemTime::now();
    state.touch(t0 + 100 * MIN, Input::Pointer, 30 * MIN);
    assert_eq!(state.touch(t0, Input::Pointer, 30 * MIN), None);
    let mut app = window("away-working");
    app.panels.activity = activity(
        json!([]),
        json!([{"label": "npm run dev", "secs": 7000, "pane": "p5", "tab": "t5", "workspace": "w1"}]),
    );
    app.away_event_at(&WindowEvent::Focused(true), t0);
    app.away_event_at(&WindowEvent::Focused(true), t0 + 40 * MIN);
    assert!(app.away.card.is_none(), "still running is not news");
}

#[test]
fn a_screen_reader_reads_the_card_and_presses_its_rows() {
    let mut app = window("away-access");
    app.panels.activity = happened();
    let t0 = SystemTime::now();
    app.away_event_at(&WindowEvent::Focused(true), t0);
    app.away_event_at(&WindowEvent::Focused(true), t0 + 40 * MIN);
    assert!(app.accessible_away().is_none(), "not drawn yet");
    let mut scene = gpu::UiScene::default();
    app.draw_away(&mut scene, app.chrome_colors(), None);
    let panel = app.accessible_away().expect("the card");
    assert_eq!(panel.rows.len(), 5, "four rows and Close");
    assert!(
        panel.rows[0].1.starts_with("Needs you:") && panel.rows[0].1.contains("Press to answer")
    );
    assert!(app.away_access_click(panel.rows[4].0));
    assert!(app.away.card.is_none());
}

#[test]
fn a_wall_clock_start_counts_the_sleep_that_the_seconds_do_not() {
    // Core's own seconds stopped while the Mac slept; the wall-clock start did not.
    let now_ms: u64 = 200_000_000;
    let a = activity(
        json!([
            {"agent": "docs", "state": "blocked", "wait": {"kind": "input"}, "state_secs": 60,
             "state_since_ms": now_ms - 3_600_000, "pane": "p1", "tab": "t1", "workspace": "w1"},
            {"agent": "old", "state": "failed", "state_secs": 60,
             "state_since_ms": now_ms - 30 * 3_600_000, "pane": "p2", "tab": "t2", "workspace": "w1"}
        ]),
        json!([]),
    );
    let listed = rows(120 * MIN, &a.agents, &a.background, now_ms);
    assert_eq!(
        listed.len(),
        1,
        "a failure from a day ago is not news: {listed:?}"
    );
    assert_eq!(listed[0].sub, "Waiting for 60 min");
    // A 1.0.0 service sends no start time: the seconds are used.
    let old = activity(
        json!([{"agent": "docs", "state": "blocked", "wait": {"kind": "input"}, "state_secs": 120, "pane": "p1", "tab": "t1", "workspace": "w1"}]),
        json!([]),
    );
    assert_eq!(
        rows(120 * MIN, &old.agents, &old.background, now_ms)[0].sub,
        "Waiting for 2 min"
    );
}
