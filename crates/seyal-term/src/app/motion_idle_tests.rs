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

#[test]
fn twenty_working_agents_draw_no_frames_in_ten_seconds() {
    let (mut app, _) = app_with_real_tabs(1);
    watched(&mut app, true);
    agent(&mut app, "w0", "working");
    settle(&mut app);
    let one = frames_asked(&mut app, 60);
    for i in 1..20 {
        agent(&mut app, &format!("w{i}"), "working");
    }
    settle(&mut app);
    // About ten seconds of ticks at the pace the loop asks, with no output in any pane.
    let twenty = frames_asked(&mut app, 600);
    assert_eq!(app.panels.activity.agents.len(), 20);
    assert_eq!(
        (one, twenty),
        (0, 0),
        "frames asked in ten seconds with no output: one agent, twenty agents"
    );
}

#[test]
fn the_agents_list_draws_no_spinning_mark_for_a_working_agent() {
    use crate::app::panels::agents;
    let (mut app, _) = app_with_real_tabs(1);
    watched(&mut app, true);
    for i in 0..20 {
        agent(&mut app, &format!("w{i}"), "working");
    }
    settle(&mut app);
    // The list's marks are fixed shapes: two scenes a moment apart are the same.
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let draw = |app: &App| {
        let mut scene = crate::app::gpu::UiScene::default();
        let colors = crate::app::appearance::Appearance::default().colors(true, false);
        let layout = app.panels.sidebar_view(sidebar).agents;
        agents::draw_agents(
            &mut scene,
            &layout,
            &app.panels,
            [0.0, 0.0],
            colors,
            &crate::app::appearance::Appearance::default(),
        );
        let shapes: Vec<_> = scene.shapes().into_iter().cloned().collect();
        let texts: Vec<String> = scene
            .texts()
            .iter()
            .map(|t| format!("{} {:?}", t.text, t.rect))
            .collect();
        (shapes, texts)
    };
    let first = draw(&app);
    std::thread::sleep(Duration::from_millis(250));
    let later = draw(&app);
    assert!(
        first.0 == later.0 && first.1 == later.1,
        "the list's marks stand still"
    );
    // The same comparison does see a change: one agent asks something.
    app.call("agent.report", json!({"agent":"w3","state":"blocked"}));
    app.refresh_layout();
    app.refresh_panels();
    let changed = draw(&app);
    assert!(
        first.0 != changed.0 || first.1 != changed.1,
        "the comparison can tell scenes apart"
    );
}
