//! Rewind: the scrub model, input gating, the bar in the scene, the action and its keys.

use super::appearance::Status;
use super::keys::{self, Command, Key as BaseKey, Mods};
use super::rewind::*;
use super::rewind_ui::{HistoryOutcome, history_note, turn_on_history};
use super::ui_tests::app_with_real_tabs;
use super::*;
use seyal_protocol::screen::Rgb;
use seyal_protocol::screen_sync::{Meta, b64_encode, encode_row};

const NOW: u64 = 10_000_000;

fn timeline_json(snapshots: bool) -> Value {
    json!({
        "recording": {"states": true, "snapshots": snapshots, "scope": "agents", "memory_only": true},
        "now_ms": NOW,
        "segments": [
            {"start_ms": NOW - 300_000, "end_ms": NOW - 120_000, "state": "working", "source": "agent_report"},
            {"start_ms": NOW - 120_000, "end_ms": NOW - 30_000, "state": "needs_you", "source": "agent_report"},
            {"start_ms": NOW - 30_000, "end_ms": null, "state": "idle", "source": "agent_report"},
        ],
        "snapshots": if snapshots {
            json!([
                {"id": "snap-1", "at_ms": NOW - 200_000, "cause": "interval", "state": "working"},
                {"id": "snap-2", "at_ms": NOW - 120_000, "cause": "state", "state": "needs_you"},
            ])
        } else { json!([]) },
        "truncated": false,
    })
}

fn scrub(snapshots: bool) -> Scrub {
    Scrub::new(Timeline::parse(&timeline_json(snapshots)).unwrap())
}

fn frame_json(text: &str) -> Value {
    let cell = |c: char| seyal_protocol::screen::Cell {
        text: c.to_string(),
        fg: Rgb(200, 200, 200),
        bg: Rgb(0, 0, 0),
        flags: 0,
    };
    let screen = Screen {
        cols: 4,
        rows: vec![text.chars().map(cell).collect()],
        wrapped: vec![false],
        cursor: Some(seyal_protocol::screen::Cursor { x: 1, y: 0 }),
        ..Default::default()
    };
    let mut data = Vec::new();
    encode_row(&mut data, &screen.rows[0], false);
    json!({"id":"snap-1","frame":{
        "session":"s","generation":1,"base":0,"cols":4,"nrows":1,"exited":false,
        "meta": serde_json::to_value(Meta::of(&screen)).unwrap(),
        "rows":[0],"data":b64_encode(&data)}})
}

#[test]
fn the_timeline_parses_and_orders_what_core_lists() {
    let timeline = Timeline::parse(&timeline_json(true)).unwrap();
    assert_eq!(timeline.segments.len(), 3);
    assert_eq!(timeline.snapshots.len(), 2);
    assert!(timeline.states_on && timeline.snapshots_on);
    assert_eq!(timeline.start_ms(), NOW - 300_000);
    assert_eq!(timeline.span_ms(), 300_000);
    assert!(Timeline::parse(&json!({"segments": 3})).is_none());
}

#[test]
fn a_short_record_still_gets_a_usable_span() {
    let mut value = timeline_json(false);
    value["segments"] = json!([{"start_ms": NOW - 1_000, "end_ms": null, "state": "working"}]);
    let timeline = Timeline::parse(&value).unwrap();
    assert_eq!(timeline.span_ms(), 10_000);
}

#[test]
fn segment_lookup_finds_the_state_at_a_time() {
    let s = scrub(true);
    assert_eq!(s.segment_at(NOW - 250_000).unwrap().state, State::Working);
    assert_eq!(s.segment_at(NOW - 120_000).unwrap().state, State::NeedsYou);
    assert_eq!(s.segment_at(NOW).unwrap().state, State::Idle);
    assert!(s.segment_at(NOW - 400_000).is_none());
    assert_eq!(State::parse("nonsense"), State::Unknown);
    assert_eq!(State::Unknown.status(), None);
    assert_eq!(State::NeedsYou.status(), Some(Status::AwaitingInput));
}

#[test]
fn stepping_walks_the_stops_and_clamps_at_both_ends() {
    let mut s = scrub(true);
    assert_eq!(s.pos, Pos::Live);
    s.step(-1, false);
    assert_eq!(s.pos, Pos::At(NOW - 30_000));
    s.step(-1, false);
    assert_eq!(s.pos, Pos::At(NOW - 120_000));
    s.step(-1, false);
    assert_eq!(s.pos, Pos::At(NOW - 200_000));
    s.step(-1, false);
    assert_eq!(s.pos, Pos::At(NOW - 300_000));
    s.step(-1, false);
    assert_eq!(s.pos, Pos::At(NOW - 300_000), "the oldest stays the oldest");
    s.step(1, false);
    assert_eq!(s.pos, Pos::At(NOW - 200_000));
    for _ in 0..5 {
        s.step(1, false);
    }
    assert_eq!(s.pos, Pos::Live, "past the newest stop is Live");
    s.step(1, false);
    assert_eq!(s.pos, Pos::Live);
}

#[test]
fn big_steps_move_a_tenth_of_the_span_and_home_end_jump() {
    let mut s = scrub(true);
    s.step(-1, true);
    assert_eq!(s.pos, Pos::At(NOW - 30_000));
    s.step(-1, true);
    assert_eq!(s.pos, Pos::At(NOW - 60_000));
    s.step(1, true);
    s.step(1, true);
    assert_eq!(s.pos, Pos::Live, "a big step reaching the end is Live");
    s.oldest();
    assert_eq!(s.pos, Pos::At(NOW - 300_000));
    s.step(-1, true);
    assert_eq!(s.pos, Pos::At(NOW - 300_000));
    s.live();
    assert_eq!(s.pos, Pos::Live);
}

#[test]
fn the_pointer_maps_to_a_time_with_a_live_end() {
    let mut s = scrub(true);
    s.set_fraction(0.0);
    assert_eq!(s.pos, Pos::At(NOW - 300_000));
    s.set_fraction(0.5);
    assert_eq!(s.pos, Pos::At(NOW - 150_000));
    s.set_fraction(0.995);
    assert_eq!(s.pos, Pos::Live);
    s.set_fraction(7.0);
    assert_eq!(s.pos, Pos::Live);
    s.set_fraction(-3.0);
    assert_eq!(s.pos, Pos::At(NOW - 300_000));
    s.set_fraction(f32::NAN);
    assert_eq!(s.pos, Pos::Live);
    assert!((scrub(true).fraction() - 1.0).abs() < 1e-6);
}

#[test]
fn the_body_follows_the_newest_screen_at_or_before_the_handle() {
    let mut s = scrub(true);
    assert_eq!(s.need(), Need::Live);
    s.pos = Pos::At(NOW - 150_000);
    assert_eq!(s.need(), Need::Snapshot("snap-1".into()));
    s.pos = Pos::At(NOW - 120_000);
    assert_eq!(s.need(), Need::Snapshot("snap-2".into()));
    s.pos = Pos::At(NOW - 250_000);
    assert_eq!(s.need(), Need::Missing(Why::NothingYet));
}

#[test]
fn an_evicted_screen_keeps_the_bar_and_says_so() {
    let mut s = scrub(true);
    s.pos = Pos::At(NOW - 150_000);
    s.mark_gone("snap-1");
    s.mark_gone("snap-1");
    assert_eq!(s.need(), Need::Missing(Why::Gone));
    assert_eq!(why_text(Why::Gone), "Screen no longer available");
    // Other positions still resolve.
    s.pos = Pos::At(NOW - 100_000);
    assert_eq!(s.need(), Need::Snapshot("snap-2".into()));
}

#[test]
fn with_screens_off_the_bar_is_honest_about_it() {
    let mut s = scrub(false);
    s.pos = Pos::At(NOW - 100_000);
    assert_eq!(s.need(), Need::Missing(Why::SnapshotsOff));
    let text = why_text(Why::SnapshotsOff);
    assert!(text.contains("Screen history is off") && text.contains("timeline.snapshots"));
    // The setting turned off after the list was read: Core says so.
    let mut s = scrub(true);
    s.pos = Pos::At(NOW - 100_000);
    s.snapshots_off();
    assert_eq!(s.need(), Need::Missing(Why::SnapshotsOff));
}

#[test]
fn an_empty_or_unrecorded_pane_says_why_there_is_nothing_to_scrub() {
    let mut value = timeline_json(false);
    value["segments"] = json!([]);
    let empty = Timeline::parse(&value).unwrap();
    assert!(empty.nothing_to_scrub().unwrap().contains("yet"));
    value["recording"]["states"] = json!(false);
    let off = Timeline::parse(&value).unwrap();
    assert!(off.nothing_to_scrub().unwrap().contains("timeline.states"));
    assert!(
        Timeline::parse(&timeline_json(false))
            .unwrap()
            .nothing_to_scrub()
            .is_none()
    );
}

#[test]
fn labels_read_as_relative_clock_and_spoken_time() {
    assert_eq!(relative_label(NOW, NOW), "now");
    assert_eq!(relative_label(NOW, NOW - 40_000), "-40s");
    assert_eq!(relative_label(NOW, NOW - 120_000), "-2m");
    assert_eq!(relative_label(NOW, NOW - 3_900_000), "-1h05m");
    assert_eq!(relative_label(NOW, NOW + 5), "now");
    assert_eq!(spoken_ago(NOW, NOW - 120_000), "2 minutes ago");
    assert_eq!(spoken_ago(NOW, NOW - 60_000), "1 minute ago");
    assert_eq!(spoken_ago(NOW, NOW - 3_900_000), "1 hour 5 minutes ago");
    assert_eq!(clock_label(0), "00:00:00 UTC");
    assert_eq!(clock_label(86_400_000 + 3_723_000), "01:02:03 UTC");
    let mut s = scrub(true);
    assert_eq!(value_text(&s), "Live, Idle");
    s.pos = Pos::At(NOW - 150_000);
    assert_eq!(value_text(&s), "2 minutes ago, Working");
}

#[test]
fn a_past_frame_decodes_read_only_and_dimmed() {
    let screen = decode_frame(&frame_json("abcd")).unwrap();
    assert_eq!(screen.rows[0][0].text, "a");
    assert!(screen.cursor.is_none(), "the past has no cursor");
    assert!(screen.rows[0][0].fg.0 < 200, "dimmed toward the background");
    assert!(decode_frame(&json!({"frame": {"generation": 1}})).is_none());
}

fn rewound_app(snapshots: bool) -> (App, String) {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    app.refresh_layout();
    app.sync();
    let pane = app.views[0].pane.clone();
    app.focused = pane.clone();
    // The real recorder has nothing for a fresh pane: the answer is what a recorded one gives.
    let session = app.views[0].session.clone();
    app.rewind.begin(&pane, &session);
    app.rewind_timeline_ready(&pane, Ok(timeline_json(snapshots)));
    (app, pane)
}

fn chrome_texts(app: &App) -> Vec<String> {
    app.chrome.texts().iter().map(|t| t.text.clone()).collect()
}

#[test]
fn entering_with_nothing_recorded_says_so_and_does_not_open() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    app.refresh_layout();
    app.sync();
    app.focused = app.views[0].pane.clone();
    app.rewind_request(&json!({}));
    assert!(app.rewind.panes.is_empty());
    let toast = app
        .result
        .as_ref()
        .map(|(m, _)| m.clone())
        .unwrap_or_default();
    assert!(
        toast.contains("not recorded") || toast.contains("yet"),
        "{toast}"
    );
}

#[test]
fn an_older_service_without_the_actions_disables_rewind_with_a_message() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    app.refresh_layout();
    app.sync();
    let pane = app.views[0].pane.clone();
    app.focused = pane.clone();
    let session = app.views[0].session.clone();
    app.rewind.begin(&pane, &session);
    app.rewind_timeline_ready(
        &pane,
        Err(seyal_protocol::ErrorBody::new(
            "unknown_method",
            "no such method",
        )),
    );
    assert!(app.rewind.panes.is_empty());
    let toast = app
        .result
        .as_ref()
        .map(|(m, _)| m.clone())
        .unwrap_or_default();
    assert!(toast.contains("newer service"), "{toast}");
}

#[test]
fn the_bar_shows_state_segments_a_handle_and_live() {
    let (app, pane) = rewound_app(false);
    let rewind = app.rewind.panes.get(&pane).expect("rewound");
    assert!(rewind.scrub.is_some());
    let texts = chrome_texts(&app);
    assert!(texts.iter().any(|t| t == "Live"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Idle"), "{texts:?}");
    // Three state segments are drawn in the shared status colours, plus the track and handle.
    let colors = app.chrome_colors();
    let fills: Vec<_> = app.chrome.shapes().iter().map(|s| s.fill).collect();
    for status in [Status::Working, Status::AwaitingInput, Status::Idle] {
        assert!(fills.contains(&colors.status_color(status)), "{status:?}");
    }
}

#[test]
fn scrubbing_back_without_screens_says_screen_history_is_off_and_shows_no_screen() {
    let (mut app, pane) = rewound_app(false);
    let session = app.views[0].session.clone();
    assert!(app.rewind.screen_for(&session).is_none(), "live at first");
    app.rewind_wheel(&pane, -1);
    let texts = chrome_texts(&app);
    assert!(
        texts
            .iter()
            .any(|t| t.contains("Screen history is off") && t.contains("timeline.snapshots")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t.starts_with("Rewound")), "{texts:?}");
    let (shown, _) = app.rewind.screen_for(&session).expect("a past body");
    assert!(shown.rows.is_empty(), "no screen is made up");
}

#[test]
fn a_recorded_screen_replaces_the_live_one_and_leaving_restores_it() {
    let (mut app, pane) = rewound_app(true);
    let session = app.views[0].session.clone();
    // The real recorder holds no screens, so no fetch is made: the answers are fed in below.
    app.rewind.busy_for_test(&pane);
    app.rewind_wheel(&pane, -2);
    // The handle is at the "needs you" start, where screen snap-2 was kept.
    let scrub = app.rewind.panes[&pane].scrub.as_ref().unwrap();
    assert_eq!(scrub.need(), Need::Snapshot("snap-2".into()));
    app.rewind_frame_ready(&pane, "snap-2", Ok(frame_json("wxyz")));
    let (shown, _) = app.rewind.screen_for(&session).unwrap();
    assert_eq!(shown.rows[0][0].text, "w");
    assert!(chrome_texts(&app).iter().all(|t| !t.contains("no longer")));
    app.rewind_frame_ready(
        &pane,
        "snap-2",
        Err(seyal_protocol::ErrorBody::new("not_found", "gone")),
    );
    assert!(
        chrome_texts(&app)
            .iter()
            .any(|t| t == "Screen no longer available"),
        "{:?}",
        chrome_texts(&app)
    );
    let live = app.rt.screen(&session).unwrap().1;
    app.rewind_exit(&pane);
    assert!(app.rewind.screen_for(&session).is_none());
    assert_eq!(
        app.rt.screen(&session).unwrap().1,
        live,
        "the live screen is untouched"
    );
}

#[test]
fn rewind_keys_step_leave_and_defer_to_a_persons_own_binding() {
    let (mut app, pane) = rewound_app(true);
    assert!(app.rewind_key(&WinitKey::Named(NamedKey::ArrowLeft)));
    assert_eq!(
        app.rewind.panes[&pane].scrub.as_ref().unwrap().pos,
        Pos::At(NOW - 30_000)
    );
    assert!(app.rewind_key(&WinitKey::Named(NamedKey::Home)));
    assert_eq!(
        app.rewind.panes[&pane].scrub.as_ref().unwrap().pos,
        Pos::At(NOW - 300_000)
    );
    assert!(app.rewind_key(&WinitKey::Named(NamedKey::End)));
    assert_eq!(
        app.rewind.panes[&pane].scrub.as_ref().unwrap().pos,
        Pos::Live
    );
    assert!(!app.rewind_key(&WinitKey::Character("a".into())));
    app.user_bindings = vec![json!({"default":false,"chord":"Left","action":"x.y","params":{}})];
    let claimed = app.user_binding_claims(&WinitKey::Named(NamedKey::ArrowLeft));
    assert_eq!(
        app.rewind_key(&WinitKey::Named(NamedKey::ArrowLeft)),
        !claimed
    );
    app.user_bindings.clear();
    assert!(app.rewind_key(&WinitKey::Named(NamedKey::Escape)));
    assert!(app.rewind.panes.is_empty());
    assert!(
        !app.rewind_key(&WinitKey::Named(NamedKey::ArrowLeft)),
        "not rewinding: not ours"
    );
}

#[test]
fn typing_paste_and_mouse_reports_do_not_reach_a_rewound_terminal() {
    let (mut app, pane) = rewound_app(false);
    let session = app.views[0].session.clone();
    assert!(app.rewind.holds(&session));
    for (method, params) in [
        (
            "session.type_text",
            json!({"session":session,"text":"echo hi\n"}),
        ),
        ("session.send_key", json!({"session":session,"key":"a"})),
        (
            "session.mouse",
            json!({"session":session,"event":{"action":"Press","button":"Left","x":0,"y":0}}),
        ),
        (
            "session.wheel",
            json!({"session":session,"lines":1,"x":0,"y":0}),
        ),
    ] {
        app.terminal_input(method, params);
    }
    assert!(
        app.rewind.take_notice(),
        "the first held input is announced"
    );
    app.terminal_input("session.type_text", json!({"session":session,"text":"x"}));
    assert!(!app.rewind.take_notice(), "once per rewind");
    // Other sessions and pane focus are not held.
    assert!(!app.rewind.holds("other"));
    app.rewind_exit(&pane);
    assert!(!app.rewind.holds(&session));
    app.terminal_input(
        "session.type_text",
        json!({"session":session,"text":"echo ok\n"}),
    );
    assert!(!app.rewind.take_notice());
}

#[test]
fn the_gated_toast_is_shown_once_through_the_window() {
    let (mut app, _) = rewound_app(false);
    let session = app.views[0].session.clone();
    app.terminal_input("session.type_text", json!({"session":session,"text":"x"}));
    app.sync();
    assert_eq!(
        app.result.as_ref().map(|(m, _)| m.as_str()),
        Some("Exit rewind to type")
    );
}

#[test]
fn the_slider_exposes_its_value_text_and_steps() {
    let (mut app, pane) = rewound_app(true);
    app.rewind_wheel(&pane, -1);
    let header = app.geometry().pane(app.views[0].rect).header;
    let bar = app.rewind_accessible(&pane, header).unwrap();
    assert_eq!(bar.value_text, "30 seconds ago, Idle");
    assert!(bar.min < bar.value && bar.value < bar.max);
    app.rewind_accessible_step(&pane, -1);
    let bar = app.rewind_accessible(&pane, header).unwrap();
    assert_eq!(bar.value_text, "2 minutes ago, Needs you");
    let mut ids = AccessibilityIds::default();
    let base = ids.pane_base(&pane);
    assert_eq!(
        ids.rewind_of(NodeId(base + accessibility::PANE_REWIND_ID_OFFSET)),
        Some(pane.as_str())
    );
    assert_eq!(ids.rewind_of(NodeId(base + 5)), None);
}

#[test]
fn the_bar_layout_keeps_the_track_inside_narrow_panes() {
    for width in [120.0, 260.0, 380.0, 700.0] {
        let layout = rewind_ui::bar_layout([10.0, 40.0, width, 29.0], true);
        let [bx, _, bw, _] = layout.bar;
        let [tx, _, tw, _] = layout.track;
        assert!(
            tx >= bx && tx + tw <= bx + bw + 1.0,
            "{width}: {:?}",
            layout.track
        );
        assert!(layout.message.is_some());
        assert_eq!(layout.bar[1], 69.0, "the bar sits under the header");
    }
}

#[test]
fn rewind_is_a_listed_window_action_with_default_keys_per_platform() {
    let cmd_shift = Mods {
        ctrl: false,
        alt: false,
        shift: true,
        logo: true,
    };
    assert_eq!(
        keys::command(true, cmd_shift, BaseKey::Char('r')),
        Some(Command::Rewind)
    );
    let ctrl_alt = Mods {
        ctrl: true,
        alt: true,
        shift: false,
        logo: false,
    };
    assert_eq!(
        keys::command(false, ctrl_alt, BaseKey::Char('r')),
        Some(Command::Rewind)
    );
    // The shell's word-left key and the split rotation are untouched.
    let option = Mods {
        ctrl: false,
        alt: true,
        shift: false,
        logo: false,
    };
    assert_eq!(keys::command(true, option, BaseKey::Up), None);
    let ctrl_shift = Mods {
        ctrl: true,
        alt: false,
        shift: true,
        logo: false,
    };
    assert_eq!(keys::command(false, ctrl_shift, BaseKey::Char('r')), None);

    let rt = Runtime::new();
    rewind_ui::register_rewind(&rt, |_| Ok(())).unwrap();
    let listed = rt.call("actions.list", json!({})).unwrap();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "ui.rewind"),
        "the palette lists it"
    );
    // Binding it with `keys.bind` needs Core's key registry to accept registered window actions;
    // today it only knows its own list (reported in the PR), so no test claims otherwise.
}

#[test]
fn a_person_can_toggle_rewind_through_the_action_and_the_command() {
    let (mut app, pane) = rewound_app(false);
    app.run_command(Command::Rewind);
    assert!(
        !app.rewind.panes.contains_key(&pane),
        "the key toggles it off"
    );
    app.rewind_request(&json!({"on": false}));
    assert!(app.rewind.panes.is_empty());
}

#[test]
fn an_idle_rewound_pane_asks_for_no_frames() {
    let (mut app, pane) = rewound_app(false);
    app.rewind_wheel(&pane, -1);
    app.force_dirty = false;
    let before = app.generation.clone();
    // Live output does not move a rewound pane's generation, so nothing redraws.
    app.sync();
    assert_eq!(app.generation, before);
    assert!(!app.force_dirty);
}

#[test]
fn the_off_state_offers_a_turn_on_control_that_sets_the_setting_through_settings_set() {
    let (mut app, pane) = rewound_app(false);
    app.rewind.busy_for_test(&pane);
    app.rewind_wheel(&pane, -1);
    assert_eq!(app.rewind.offer(&pane), Some(true));
    let texts = chrome_texts(&app);
    assert!(texts.iter().any(|t| t == "Turn on"), "{texts:?}");
    let header = app.geometry().pane(app.views[0].rect).header;
    let button = app
        .rewind
        .layout_for(&pane, header)
        .turn_on
        .expect("a control");
    // Nothing is on by default.
    let before = app.call("settings.get", json!({"key":"timeline.snapshots"}));
    assert_eq!(before["value"], json!(false));
    // A click on the control.
    let point = [button[0] + 3.0, button[1] + 3.0];
    app.pointer = (
        f64::from(point[0] * app.scale),
        f64::from(point[1] * app.scale),
    );
    assert!(app.rewind_press());
    let after = app.call("settings.get", json!({"key":"timeline.snapshots"}));
    assert_eq!(after["value"], json!(true), "{after}");
    let toast = app
        .result
        .as_ref()
        .map(|(m, _)| m.clone())
        .unwrap_or_default();
    assert!(
        toast.contains("memory only") && toast.contains("masked") && toast.contains("min"),
        "{toast}"
    );
    assert!(toast.contains("timeline.snapshots"), "{toast}");
}

#[test]
fn turning_history_on_calls_settings_set_and_reports_each_failure_plainly() {
    let mut calls = Vec::new();
    let outcome = turn_on_history(|method, params| {
        calls.push((method.to_owned(), params));
        Ok(json!({"value": 15}))
    });
    assert_eq!(outcome, HistoryOutcome::On { max_age_mins: 15 });
    assert_eq!(
        calls[0],
        (
            "settings.set".to_owned(),
            json!({"key":"timeline.snapshots","value":true})
        )
    );
    assert!(history_note(15).contains("15 min"));
    // Without the Core action: disabled, with a clear message.
    let none = turn_on_history(|_, _| Err(seyal_protocol::ErrorBody::new("unknown_method", "no")));
    assert_eq!(none, HistoryOutcome::Unavailable);
    let refused =
        turn_on_history(|_, _| Err(seyal_protocol::ErrorBody::new("denied", "needs approval")));
    assert_eq!(refused, HistoryOutcome::Refused("needs approval".into()));
}

#[test]
fn a_service_without_settings_greys_the_control_and_says_why() {
    let (mut app, pane) = rewound_app(false);
    app.rewind.busy_for_test(&pane);
    app.rewind_wheel(&pane, -1);
    app.rewind.mark_history_unavailable_for_test();
    app.rewind_changed_for_test();
    assert_eq!(app.rewind.offer(&pane), Some(false));
    let texts = chrome_texts(&app);
    assert!(
        texts
            .iter()
            .any(|t| t.contains("cannot turn it on from here")),
        "{texts:?}"
    );
    // A press on the greyed control changes nothing.
    let header = app.geometry().pane(app.views[0].rect).header;
    let button = app
        .rewind
        .layout_for(&pane, header)
        .turn_on
        .expect("shown, greyed");
    app.pointer = (
        f64::from((button[0] + 3.0) * app.scale),
        f64::from((button[1] + 3.0) * app.scale),
    );
    assert!(app.rewind_press());
    let value = app.call("settings.get", json!({"key":"timeline.snapshots"}));
    assert_eq!(value["value"], json!(false));
}

#[test]
fn the_palette_lists_the_turn_on_action() {
    let rt = Runtime::new();
    rewind_ui::register_rewind(&rt, |_| Ok(())).unwrap();
    let listed = rt.call("actions.list", json!({})).unwrap();
    let names: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["name"].as_str())
        .collect();
    assert!(
        names.contains(&"ui.rewind") && names.contains(&"ui.rewind_history"),
        "{names:?}"
    );
}

/// A service with the rewind actions, and a log of what reached the window.
fn service_with_rewind() -> (std::path::PathBuf, Arc<Mutex<Vec<Value>>>) {
    let rt = Runtime::new();
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = Arc::clone(&seen);
    rewind_ui::register_rewind(&rt, move |params| {
        log.lock().unwrap().push(params);
        Ok(())
    })
    .unwrap();
    // A person opts the agent profile in, as it does with `mcp.grant`.
    rt.call("settings.set", json!({"key":"mcp.grant","value":true}))
        .unwrap();
    (super::ui_tests::serve_for_window_tests(rt), seen)
}

fn agent(sock: &std::path::Path) -> seyal_client::Client {
    let mut client = seyal_client::Client::connect(sock).unwrap();
    client
        .call_checked("core.restrict", json!({"profile":"mcp"}))
        .unwrap()
        .unwrap();
    client
}

#[test]
fn an_agent_profile_cannot_turn_screen_history_on_but_a_person_can() {
    let (sock, seen) = service_with_rewind();
    let denied = agent(&sock)
        .call_checked("ui.rewind_history", json!({}))
        .unwrap()
        .unwrap_err();
    assert_eq!(denied.code, "denied", "{}", denied.message);
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing reached the window"
    );
    // A person's own connection (no profile narrowing) may.
    seyal_client::Client::connect(&sock)
        .unwrap()
        .call_checked("ui.rewind_history", json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(seen.lock().unwrap()[0], json!({"history": true}));
}

#[test]
fn ui_rewind_is_control_scoped_and_cannot_carry_the_history_switch() {
    let (sock, seen) = service_with_rewind();
    let described = |sock: &std::path::Path, name: &str| {
        seyal_client::Client::connect(sock)
            .unwrap()
            .call_checked("actions.describe", json!({"action": name}))
            .unwrap()
            .unwrap()
    };
    assert_eq!(described(&sock, "ui.rewind")["scope"], "control");
    assert_eq!(described(&sock, "ui.rewind_history")["scope"], "approve");
    // An agent with `control` may open rewind, but an extra `history` parameter is dropped.
    agent(&sock)
        .call_checked("ui.rewind", json!({"pane":"p1","on":true,"history":true}))
        .unwrap()
        .unwrap();
    assert_eq!(seen.lock().unwrap()[0], json!({"pane":"p1","on":true}));
}
