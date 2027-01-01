//! B4.5: nothing moves by itself except the Working mark; an idle window draws no frames; Reduce
//! Motion stops all of it. Frames are counted the way the event loop asks for them.

use super::ui_tests::app_with_real_tabs;
use super::*;

fn framed(app: &mut App) {
    app.force_dirty = true;
    app.sync();
}

/// Whether the event loop would schedule another frame now.
fn owed(app: &mut App) -> bool {
    app.active_transition() || app.scene_motion_frame(Instant::now()) || app.signal_frames_due()
}

/// Lets what starts with the window (a shell starting, a header fade) come to rest.
fn settle(app: &mut App) {
    for pass in 0..20 {
        std::thread::sleep(Duration::from_millis(300));
        app.anchor_animations(Duration::from_secs(5));
        framed(app);
        if pass >= 2 && !owed(app) {
            break;
        }
    }
    app.scene_motion_frame(Instant::now());
}

/// How many of `ticks` frame ticks ask for another frame, with nobody touching the window.
fn frames_asked(app: &mut App, ticks: usize) -> usize {
    (0..ticks)
        .filter(|_| {
            let asked = owed(app);
            std::thread::sleep(Duration::from_millis(16));
            asked
        })
        .count()
}

fn agent(app: &mut App, name: &str, state: &str) {
    app.call(
        "agent.start",
        json!({"name":name,"kind":"custom","argv":["/bin/sh","-c","sleep 60"]}),
    );
    app.call(
        "agent.report",
        json!({"agent":name,"state":state,"message":"x","seq":1}),
    );
    app.refresh_layout();
}

fn watched(app: &mut App, motion_on: bool) {
    app.window_focused = true;
    app.window_occluded = false;
    (app.animations, app.reduced_motion) = (true, !motion_on);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    app.viewport_size = (1280, 760);
}

#[test]
fn an_idle_window_asks_for_no_frames() {
    for motion_on in [true, false] {
        let (mut app, _) = app_with_real_tabs(2);
        watched(&mut app, motion_on);
        settle(&mut app);
        assert_eq!(frames_asked(&mut app, 60), 0, "motion_on={motion_on}");
    }
}

#[test]
fn finished_waiting_and_failed_agents_do_not_move() {
    let (mut app, _) = app_with_real_tabs(1);
    watched(&mut app, true);
    for (name, state) in [
        ("a-done", "done"),
        ("a-blocked", "blocked"),
        ("a-failed", "failed"),
    ] {
        agent(&mut app, name, state);
    }
    settle(&mut app);
    assert_eq!(frames_asked(&mut app, 60), 0, "only Working may move");
}

#[test]
fn reduce_motion_stops_the_working_mark_too() {
    let (mut app, _) = app_with_real_tabs(1);
    watched(&mut app, false);
    agent(&mut app, "a-working", "working");
    settle(&mut app);
    assert_eq!(
        frames_asked(&mut app, 60),
        0,
        "Reduce Motion: no frames at all"
    );
    assert!(!app.motion_allowed());
}
