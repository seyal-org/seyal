//! Frame composition: animation maths, the terminal-resize negotiation, and what `sync` puts on
//! the screen and in the chrome for a real window.

use super::compose::{NEEDS_PULSE, animation_progress, rect_transform};
use super::ui_tests::{
    app_with_real_tabs, pane_of_tab, render_until, serve_for_window_tests, window_on,
};
use super::*;

fn chrome_text(app: &App) -> String {
    app.chrome
        .texts()
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn framed(app: &mut App) {
    app.force_dirty = true;
    app.sync();
}

#[test]
fn animation_progress_eases_between_zero_and_one() {
    let start = Instant::now();
    let d = Duration::from_millis(100);
    assert_eq!(animation_progress(start, start, d), 0.0);
    assert_eq!(animation_progress(start, start + d, d), 1.0);
    assert_eq!(animation_progress(start, start + d * 5, d), 1.0);
    let half = animation_progress(start, start + d / 2, d);
    assert!((half - 0.5).abs() < 1e-4, "{half}");
    let quarter = animation_progress(start, start + d / 4, d);
    assert!(quarter < 0.25, "ease-in at the start: {quarter}");
    // A clock reading before the start does not run backwards.
    assert_eq!(animation_progress(start + d, start, d), 0.0);
    // No duration means done.
    assert_eq!(animation_progress(start, start, Duration::ZERO), 1.0);
}

#[test]
fn rect_transform_maps_the_animated_rect_onto_the_target() {
    let same = rect_transform([0.2, 0.3, 0.5, 0.4], [0.2, 0.3, 0.5, 0.4], 1000.0, 800.0);
    assert_eq!(same, [0.0, 0.0, 1.0, 1.0, 1.0]);
    // Half the size, shifted: scale is the size ratio and the offset puts the corner in place.
    let moved = rect_transform([0.0, 0.0, 1.0, 1.0], [0.25, 0.5, 0.5, 0.5], 1000.0, 800.0);
    assert_eq!(moved, [250.0, 400.0, 0.5, 0.5, 1.0]);
    // Extreme ratios are clamped, and a collapsed target does not divide by zero.
    let wild = rect_transform([0.0, 0.0, 0.001, 0.001], [0.0, 0.0, 1.0, 1.0], 1.0, 1.0);
    assert_eq!((wild[2], wild[3]), (10.0, 10.0));
    let tiny = rect_transform([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.001, 0.001], 1.0, 1.0);
    assert_eq!((tiny[2], tiny[3]), (0.1, 0.1));
    let flat = rect_transform([0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.5, 0.5], 1.0, 1.0);
    assert!(flat.iter().all(|v| v.is_finite()));
}

#[test]
fn transitions_are_active_for_150ms_and_report_their_progress() {
    let (mut app, _) = app_with_real_tabs(1);
    assert!(!app.active_transition());
    assert_eq!(app.pane_progress(Instant::now()), 1.0);
    assert_eq!(app.popover_progress(Instant::now()), (1.0, true));

    // A start in the future is "just begun" however slow the machine: no wall-clock bound.
    let started = Instant::now() + Duration::from_secs(60);
    app.transition = Some((started, HashMap::new()));
    assert!(app.active_transition());
    assert_eq!(app.pane_progress(started), 0.0);
    app.transition = Some((Instant::now() - Duration::from_millis(400), HashMap::new()));
    assert!(!app.active_transition());
    assert_eq!(app.pane_progress(Instant::now()), 1.0);

    app.popover_transition = Some((started, false));
    assert!(app.active_transition());
    let (progress, opening) = app.popover_progress(started);
    assert!(progress < 1.0 && !opening);
    app.popover_transition = Some((Instant::now() - Duration::from_millis(400), true));
    assert!(!app.active_transition());
    assert_eq!(app.popover_progress(Instant::now()), (1.0, true));
}

#[test]
fn a_pane_without_a_transition_is_drawn_where_it_is() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    app.refresh_layout();
    let view = app.views[0].clone();
    let geometry = app.geometry();
    let pane = geometry.pane(view.rect);
    assert_eq!(app.pane_transform(&view, &pane), [0.0, 0.0, 1.0, 1.0, 1.0]);
    // With a transition from a smaller rectangle the pane is drawn scaled down, then settles.
    let from = [
        view.rect[0],
        view.rect[1],
        view.rect[2] / 2.0,
        view.rect[3] / 2.0,
    ];
    app.transition = Some((Instant::now(), HashMap::from([(view.pane.clone(), from)])));
    let moving = app.pane_transform(&view, &pane);
    assert!(moving[2] < 1.0 && moving[3] < 1.0, "{moving:?}");
    // A pane the transition does not know about stays put.
    app.transition = Some((Instant::now(), HashMap::from([("other".into(), from)])));
    assert_eq!(app.pane_transform(&view, &pane), [0.0, 0.0, 1.0, 1.0, 1.0]);
}

#[test]
fn a_window_that_is_resized_to_nothing_keeps_its_size() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (640, 400);
    app.resize(winit::dpi::PhysicalSize::new(0, 300), 2.0);
    assert_eq!(app.viewport_size, (640, 400));
    assert_eq!(app.scale, 1.0);
    app.pane_sizes.insert("stale".into(), (1, 1));
    app.resize(winit::dpi::PhysicalSize::new(900, 500), 2.0);
    assert_eq!(app.viewport_size, (900, 500));
    assert_eq!(app.scale, 2.0);
    assert!(
        !app.pane_sizes.contains_key("stale"),
        "panes are measured again at the new size"
    );
}

#[test]
fn the_window_asks_the_service_to_size_the_terminal_and_a_foreign_owner_is_respected() {
    use super::compose::resize_terminal as resize;
    let calls = std::cell::RefCell::new(Vec::<String>::new());
    // Accepted.
    assert!(resize(
        |m, _| {
            calls.borrow_mut().push(m.to_owned());
            Ok(json!({}))
        },
        json!({"session":"s","cols":80,"rows":24}),
    ));
    assert_eq!(*calls.borrow(), ["session.resize"]);
    // Another window owns it: counted as handled, and the owner is not taken over.
    calls.borrow_mut().clear();
    let denied = |m: &str, _: Value| {
        calls.borrow_mut().push(m.to_owned());
        Err(seyal_protocol::ErrorBody {
            code: "resize_denied".into(),
            message: "owned".into(),
        })
    };
    assert!(resize(denied, json!({"session":"s"})));
    assert_eq!(*calls.borrow(), ["session.resize"]);
    // Any other failure is reported as not sized.
    assert!(!resize(
        |_, _| Err(seyal_protocol::ErrorBody {
            code: "gone".into(),
            message: "no session".into(),
        }),
        json!({"session":"s"}),
    ));
}

#[test]
fn a_guarded_terminal_owned_by_a_non_window_client_is_taken_over_once() {
    use super::compose::resize_terminal as resize;
    let calls = std::cell::RefCell::new(Vec::<String>::new());
    let resized = std::cell::Cell::new(0);
    let ok = resize(
        |method, _| {
            calls.borrow_mut().push(method.to_owned());
            match method {
                "session.resize" if resized.replace(resized.get() + 1) == 0 => {
                    Err(seyal_protocol::ErrorBody {
                        code: "resize_denied".into(),
                        message: "owned".into(),
                    })
                }
                "session.list" => Ok(json!([{
                    "session":"s","guarded_resize_owner":true,"resize_owner":"agent-tool"
                }])),
                _ => Ok(json!({})),
            }
        },
        json!({"session":"s","client":"window-1"}),
    );
    assert!(ok);
    assert_eq!(
        *calls.borrow(),
        [
            "session.resize",
            "session.list",
            "session.resize_owner",
            "session.resize"
        ]
    );
}

#[test]
fn sync_draws_the_tab_strip_and_the_pane_header_for_a_real_window() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1000, 600);
    app.cell = (8.0, 16.0);
    app.refresh_layout();
    framed(&mut app);
    let text = chrome_text(&app);
    assert!(
        text.contains("t0") && text.contains("t1"),
        "tabs are drawn: {text}"
    );
    let screen = app.screen.as_ref().expect("a frame was composed");
    assert_eq!(screen.cols, 125);
    assert_eq!(screen.rows.len(), 37);
}

#[test]
fn an_idle_frame_is_skipped_until_something_marks_it_dirty() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    app.refresh_layout();
    framed(&mut app);
    let first = chrome_text(&app);
    // Resize and theme updates reach the terminals asynchronously and each publishes a new
    // generation, which does redraw. Wait until three syncs in a row find nothing to redraw.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut quiet = 0;
    while quiet < 3 {
        assert!(
            Instant::now() < deadline,
            "the window never went idle: still redrawing"
        );
        app.chrome = Default::default();
        app.force_dirty = false;
        app.sync();
        if chrome_text(&app).is_empty() {
            quiet += 1;
        } else {
            quiet = 0;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(chrome_text(&app).is_empty(), "no redraw without a change");
    app.force_dirty = true;
    app.sync();
    assert_eq!(chrome_text(&app), first);
}

#[test]
fn the_palette_overlay_shows_its_query_and_hides_the_cursor() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    render_until(&mut app, "");
    app.set_overlay(Overlay::Palette);
    app.query = "split".into();
    app.reset_palette_items();
    framed(&mut app);
    let text = chrome_text(&app);
    assert!(text.contains("split"), "the query is drawn: {text}");
    assert!(
        app.screen.as_ref().is_some_and(|s| s.cursor.is_none()),
        "the terminal cursor is hidden while a popover has the keyboard"
    );
}

#[test]
fn the_find_bar_shows_a_search_and_its_status() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let session = app.views[0].session.clone();
    app.rt
        .call(
            "session.type_text",
            json!({"session":session,"text":"echo needle-$((6*7))\n"}),
        )
        .unwrap();
    render_until(&mut app, "needle-42");
    app.open_find();
    assert!(app.overlay == Overlay::Find);
    framed(&mut app);
    let before = chrome_text(&app);
    app.find_text("needle");
    framed(&mut app);
    let after = chrome_text(&app);
    assert!(
        after.contains("needle"),
        "the search text is shown: {after}"
    );
    assert_ne!(before, after);
    // The status line reports the match the search found.
    let status = app.find_status();
    assert!(
        !status.is_empty() && status != "No matches",
        "the search found nothing: {status:?}"
    );
    assert!(after.contains(&status), "the status is shown: {after}");
}

#[test]
fn the_activity_panel_and_the_bell_compose_without_losing_the_terminal() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let session = app.views[0].session.clone();
    app.rt
        .call(
            "session.type_text",
            json!({"session":session,"text":"echo still-$((6*7))\n"}),
        )
        .unwrap();
    render_until(&mut app, "still-42");
    app.set_panel("activity", true, false);
    framed(&mut app);
    assert!(app.overlay == Overlay::None);
    let work = chrome_text(&app);
    assert!(!work.is_empty(), "the activity panel drew no text");
    app.open_bell();
    framed(&mut app);
    assert!(app.overlay == Overlay::Bell);
    let bell = chrome_text(&app);
    assert_ne!(
        work, bell,
        "the bell drew the same text as the activity panel"
    );
    app.overlay = Overlay::None;
    app.popover_transition = None;
    render_until(&mut app, "still-42");
}

fn split_window() -> (App, String, String) {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let first = app.views[0].pane.clone();
    app.call("pane.split", json!({"pane":first,"dir":"right"}));
    app.refresh_layout();
    let mut views = app.views.clone();
    views.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    (app, views[0].pane.clone(), views[1].pane.clone())
}

fn focus(app: &mut App, pane: &str) {
    app.call("pane.focus", json!({"pane":pane}));
    app.refresh_layout();
    assert_eq!(app.focused, pane);
}

fn card_of(app: &App, pane: &str) -> [f32; 4] {
    let view = app.views.iter().find(|v| v.pane == pane).expect("pane");
    app.geometry().pane(view.rect).card
}

#[test]
fn the_focus_ring_glides_between_cards_then_stops_drawing() {
    let (mut app, left, right) = split_window();
    (app.animations, app.reduced_motion) = (true, false);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    focus(&mut app, &left);
    framed(&mut app);
    let (_, ring) = app.focus_ring.clone().expect("a ring with two panes");
    assert_eq!(ring.target(), card_of(&app, &left));
    assert!(!app.focus_ring_moving(Instant::now()));

    focus(&mut app, &right);
    framed(&mut app);
    let (_, ring) = app.focus_ring.clone().expect("ring");
    assert_eq!(ring.target(), card_of(&app, &right));
    // It starts where it was and asks for frames until it lands.
    assert!(app.focus_ring_moving(Instant::now()));
    assert!(app.active_transition());
    let later = Instant::now() + motion::MID * 2;
    assert!(!app.focus_ring_moving(later));
    assert_eq!(ring.at(later), card_of(&app, &right));
}

#[test]
fn without_motion_the_focus_ring_snaps_and_one_pane_has_none() {
    let (mut app, left, right) = split_window();
    app.reduced_motion = true;
    // The split above was made with motion on, so its born grow may still be running.
    (app.transition, app.born) = (None, None);
    focus(&mut app, &left);
    framed(&mut app);
    focus(&mut app, &right);
    framed(&mut app);
    let (_, ring) = app.focus_ring.clone().expect("ring");
    assert_eq!(ring.at(Instant::now()), card_of(&app, &right));
    assert!(!app.focus_ring_moving(Instant::now()));
    assert!(!app.active_transition());

    app.call("pane.close", json!({"pane":right,"confirm":true}));
    app.refresh_layout();
    framed(&mut app);
    assert!(app.focus_ring.is_none());
}

#[test]
fn a_tab_switch_rises_into_place_then_stops_drawing_and_is_instant_without_motion() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    (app.animations, app.reduced_motion) = (true, false);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    app.call("tab.activate", json!({"tab": tabs[0]}));
    app.refresh_layout();
    app.transition = None;
    app.tab_swap = None;
    assert!(!app.active_transition(), "idle draws nothing");

    app.call("tab.activate", json!({"tab": tabs[1]}));
    app.refresh_layout();
    assert!(app.active_transition(), "a switch asks for frames");
    let view = app.views[0].clone();
    let pane = app.geometry().pane(view.rect);
    let rising = app.pane_transform(&view, &pane);
    // Offset down by the rise (in physical pixels), unscaled, and at rest at progress 1.
    assert!(
        rising[1] > 0.0 && rising[2] == 1.0 && rising[3] == 1.0,
        "{rising:?}"
    );
    assert_eq!(app.pane_progress(Instant::now() + motion::SWAP), 1.0);
    assert!(app.entering_tab(), "the cards fade in with the swap");
    assert_eq!(app.pane_duration(), motion::SWAP);
    // Settled: the transition ends and the cards are where they are.
    app.transition = Some((Instant::now() - motion::FAST * 3, HashMap::new()));
    assert!(!app.active_transition());

    // Reduced motion: switching tabs is instant.
    app.reduced_motion = true;
    app.call("tab.activate", json!({"tab": tabs[0]}));
    app.refresh_layout();
    assert!(app.transition.is_none() && app.tab_swap.is_none());
    assert!(!app.active_transition());
    let view = app.views[0].clone();
    let pane = app.geometry().pane(view.rect);
    assert_eq!(app.pane_transform(&view, &pane), [0.0, 0.0, 1.0, 1.0, 1.0]);
}

#[test]
fn a_side_panel_eases_its_width_then_rests_and_is_instant_without_motion() {
    let t0 = Instant::now();
    let mut tween = None;
    let shown = [0.0, 40.0, 256.0, 600.0];
    // First sight: drawn at once.
    assert_eq!(
        App::glide_panel(&mut tween, Some(shown), t0, true),
        Some(shown)
    );
    // Narrowing to the rail eases between the two widths and ends exactly on the target.
    let rail = [0.0, 40.0, 80.0, 600.0];
    let first = App::glide_panel(&mut tween, Some(rail), t0, true).unwrap();
    assert_eq!(first[2], 256.0);
    let mid = App::glide_panel(&mut tween, Some(rail), t0 + motion::MID / 2, true).unwrap();
    assert!(mid[2] < 256.0 && mid[2] > 80.0, "{mid:?}");
    let end = t0 + motion::MID;
    assert_eq!(
        App::glide_panel(&mut tween, Some(rail), end, true),
        Some(rail)
    );
    assert!(
        tween.unwrap().deadline(end).is_none(),
        "no frames once it rests"
    );
    // Hiding shrinks to nothing and then stops being drawn.
    let mut tween = Some(motion::RectTween::rest(rail, t0));
    let gone = App::glide_panel(&mut tween, None, t0, true);
    assert_eq!(gone.map(|r| r[2]), Some(80.0));
    assert_eq!(
        App::glide_panel(&mut tween, None, t0 + motion::MID, true),
        None
    );
    assert!(tween.is_none());
    // Without motion a change jumps to the end; a height-only change never eases.
    let mut tween = Some(motion::RectTween::rest(shown, t0));
    assert_eq!(
        App::glide_panel(&mut tween, Some(rail), t0, false),
        Some(rail)
    );
    let taller = [0.0, 40.0, 80.0, 700.0];
    assert_eq!(
        App::glide_panel(&mut tween, Some(taller), t0, true),
        Some(taller)
    );
}

fn motion_app() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    (app.animations, app.reduced_motion) = (true, false);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    app
}

fn undo_toast(started: Instant) -> pane_close::UndoToast {
    pane_close::UndoToast::new(
        pane_close::Toast {
            title: "Closed".into(),
            body: "body".into(),
            can_undo: true,
            pane: "p".into(),
            secs: 60,
        },
        started,
    )
}

#[test]
fn a_toast_slides_in_and_out_and_then_asks_for_no_frames() {
    let mut app = motion_app();
    let now = Instant::now();
    app.undo_toast = Some(undo_toast(now));
    assert!(app.active_transition(), "sliding in asks for frames");
    let toast = app.undo_toast.as_ref().unwrap();
    let (alpha, dy) = toast.slide(now, true);
    assert!(
        alpha < 0.05 && dy > 13.0,
        "starts faint and 14 pt low: {alpha} {dy}"
    );
    assert_eq!(toast.slide(now + pane_close::ENTER, true), (1.0, 0.0));
    assert_eq!(toast.slide(now, false), (1.0, 0.0), "no motion, no slide");
    // Settled: no frames until the closing fade.
    app.undo_toast = Some(undo_toast(now - pane_close::ENTER * 2));
    assert!(!app.active_transition());
    // Dismissed: slides out for 200 ms, then expires.
    let mut toast = undo_toast(now - pane_close::ENTER * 2);
    toast.dismissed = Some(Instant::now());
    app.undo_toast = Some(toast);
    assert!(app.active_transition());
    let toast = app.undo_toast.as_ref().unwrap();
    let at = toast.dismissed.unwrap();
    let (alpha, dy) = toast.slide(at + pane_close::EXIT / 2, true);
    assert!(alpha < 1.0 && alpha > 0.0 && dy > 0.0 && dy < 8.0);
    assert!(!toast.expired(at + pane_close::EXIT / 2));
    assert!(toast.expired(at + pane_close::EXIT));
    app.undo_toast = None;
    assert!(!app.active_transition());
}

#[test]
fn a_popover_open_asks_for_frames_while_it_moves_and_then_none() {
    let mut app = motion_app();
    assert!(!app.active_transition());
    app.set_overlay(Overlay::Palette);
    assert!(app.active_transition(), "opening asks for frames");
    app.popover_transition = Some((Instant::now() - Duration::from_millis(400), true));
    assert!(!app.active_transition(), "settled draws nothing");
    // Without motion nothing is ever scheduled.
    app.reduced_motion = true;
    app.set_overlay(Overlay::None);
    app.set_overlay(Overlay::Palette);
    assert!(app.popover_transition.is_none() && !app.active_transition());
}

#[test]
fn a_sidebar_mode_change_asks_for_frames_until_its_fade_and_widths_rest() {
    let mut app = motion_app();
    let t0 = Instant::now();
    assert!(!app.sidebar_lens_moving(t0));
    app.sidebar_mode_at = Some(t0);
    assert!(app.sidebar_lens_moving(t0));
    assert!(!app.sidebar_lens_moving(t0 + motion::FAST));
    app.sidebar_mode_at = None;
    // The width easing ends at its duration.
    let mut tween = None;
    let (full, rail) = ([0.0, 0.0, 256.0, 500.0], [0.0, 0.0, 80.0, 500.0]);
    App::glide_panel(&mut tween, Some(full), t0, true);
    App::glide_panel(&mut tween, Some(rail), t0, true);
    app.left_panel_tween = tween;
    assert!(app.sidebar_lens_moving(t0));
    assert!(!app.sidebar_lens_moving(t0 + motion::MID));
}

#[test]
fn a_needs_you_ring_pulses_three_times_then_holds_still() {
    let app = motion_app();
    let t0 = Instant::now();
    let needs = Some(appearance::Status::AwaitingInput);
    assert!(app.needs_pulsing("p", needs, t0));
    assert!(app.needs_pulsing("p", needs, t0 + NEEDS_PULSE / 2));
    assert!(!app.needs_pulsing("p", needs, t0 + NEEDS_PULSE));
    // Leaving the state and coming back starts a new run of three.
    assert!(!app.needs_pulsing("p", None, t0 + NEEDS_PULSE));
    assert!(app.needs_pulsing("p", needs, t0 + NEEDS_PULSE * 2));
}

#[test]
fn born_and_lens_glides_end_on_their_targets_and_the_snapshot_clock_moves_them() {
    let t0 = Instant::now();
    assert_eq!(motion::born_progress(t0, t0), 0.0);
    assert_eq!(motion::born_progress(t0, t0 + motion::BORN), 1.0);
    let mut app = motion_app();
    app.transition = Some((t0, HashMap::new()));
    app.anchor_animations(Duration::from_millis(50));
    let started = app.transition.as_ref().unwrap().0;
    assert!(
        started.elapsed() >= Duration::from_millis(50),
        "{started:?}"
    );
}

#[test]
fn header_controls_fade_over_160_ms_and_a_settled_pane_asks_for_no_frames() {
    let mut app = motion_app();
    let t0 = Instant::now();
    // First sight of a pane: settled, shown or hidden as wanted.
    assert_eq!(app.controls_reveal("p", true), 1.0);
    assert_eq!(app.controls_reveal("q", false), 0.0);
    assert!(!app.active_transition(), "settled draws nothing");
    // Changing its mind starts a fade, and the app asks for frames until it ends.
    let now = app.controls_reveal("q", true);
    assert!(now < 1.0 && app.active_transition());
    assert!(t0.elapsed() < motion::CONTROLS);
    // Without motion it jumps to the end.
    app.reduced_motion = true;
    assert_eq!(app.controls_reveal("q", false), 0.0);
    assert!(!app.active_transition());
}

#[test]
fn a_workspace_slide_asks_for_frames_and_one_rebuild_after_it_ends_then_none() {
    let (mut app, _) = app_with_real_tabs(1);
    (app.animations, app.reduced_motion) = (true, false);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    app.ws_slide = None;
    assert!(!app.active_transition() && !app.ws_slide_pending(), "idle");

    let started = Instant::now();
    app.ws_slide = Some((started, 1.0));
    assert!(app.ws_sliding(started + motion::SWAP / 2));
    assert!(app.active_transition() && app.ws_slide_pending());
    // Past its span the slide is no longer running, but the scene still shows it part way
    // until one more rebuild draws it at rest: that rebuild must be asked for.
    assert!(!app.ws_sliding(started + motion::SWAP));
    app.ws_slide = Some((Instant::now() - motion::SWAP * 2, 1.0));
    assert!(!app.active_transition());
    assert!(app.ws_slide_pending(), "the closing rebuild is still owed");

    // Reduced motion snaps: no slide is ever started.
    app.reduced_motion = true;
    app.ws_slide = None;
    app.call("workspace.create", json!({"name":"Other"}));
    app.refresh_layout();
    assert!(!app.ws_slide_pending());
}

/// Clears every clock-driven animation source.
fn quiet_scene_motion(app: &mut App) {
    app.header_reveal.borrow_mut().clear();
    app.handle_reveal.borrow_mut().clear();
    app.tab_strip = tabstrip::StripScroll::default();
    app.tray_at = None;
    app.inbox_leaving = None;
    app.strip = None;
    app.popover_transition = None;
    app.hints.tip.set(None, Instant::now());
}

#[test]
fn each_clock_driven_animation_forces_rebuilds_while_active_once_after_then_none() {
    let (mut app, _) = app_with_real_tabs(1);
    (app.animations, app.reduced_motion) = (true, false);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    quiet_scene_motion(&mut app);
    assert!(
        !app.scene_motion_frame(Instant::now()),
        "idle draws nothing"
    );

    let entry = || panels::InboxEntry {
        group: panels::Group::NeedsYou,
        source: 0,
        title: String::new(),
        detail: String::new(),
        age: String::new(),
        state: "blocked",
        program: String::new(),
        tile: panels::Tile::Program,
        evidence: String::new(),
        acts: Vec::new(),
        primary: panels::Act::Show,
    };
    let strip = |pane: &str| match pane_close::plan(
        &pane_close::Facts {
            pane: pane.to_owned(),
            name: "api".into(),
            program: Some("node".into()),
            undo_secs: 10,
            reopen_key: "Cmd+Shift+T".into(),
            ..Default::default()
        },
        true,
    ) {
        pane_close::Plan::Ask(s) => *s,
        pane_close::Plan::Now { .. } => panic!("a running program asks"),
    };
    // (name, start it at `at`)
    type Start =
        fn(&mut App, Instant, &dyn Fn(&str) -> pane_close::Strip, &dyn Fn() -> panels::InboxEntry);
    let sources: [(&str, Start); 6] = [
        ("the header controls fading", |app, at, _, _| {
            app.header_reveal
                .borrow_mut()
                .insert("p".to_owned(), (true, at));
        }),
        ("the tab tray dropping in", |app, at, _, _| {
            app.tray_at = Some(at);
        }),
        ("a tooltip arriving", |app, at, _, _| {
            app.hints
                .tip
                .set(Some(hints::Tip::Control(chrome::Tool::NewTab)), at);
            app.hints.tip.tick(Duration::ZERO, at);
        }),
        ("an inbox row sliding out", |app, at, _, entry| {
            app.inbox_leaving = Some((entry(), [0.0; 4], at));
        }),
        ("a dialog dropping in", |app, at, strip, _| {
            let mut strip = strip("p");
            strip.opened = at;
            app.strip = Some(strip);
        }),
        ("a popover turning its chevron", |app, at, _, _| {
            app.popover_transition = Some((at, true));
        }),
    ];
    for (name, start) in sources {
        quiet_scene_motion(&mut app);
        let now = Instant::now();
        start(&mut app, now, &strip, &entry);
        assert!(app.scene_motion_frame(now), "{name}: a frame is owed");
        assert!(
            app.scene_motion_frame(now),
            "{name}: and every frame it runs"
        );
        // Past its span nothing is moving, but the scene still shows it part way until one
        // more rebuild draws it at rest.
        quiet_scene_motion(&mut app);
        start(&mut app, now - Duration::from_secs(5), &strip, &entry);
        assert!(
            app.scene_motion_frame(Instant::now()),
            "{name}: the closing rebuild"
        );
        assert!(!app.scene_motion_frame(Instant::now()), "{name}: then none");
        assert!(
            !app.scene_motion_frame(Instant::now()),
            "{name}: idle again"
        );

        // Reduced motion snaps: none of them runs a frame.
        app.reduced_motion = true;
        quiet_scene_motion(&mut app);
        start(&mut app, Instant::now(), &strip, &entry);
        assert!(
            !app.scene_motion_frame(Instant::now()),
            "{name}: reduced motion"
        );
        app.reduced_motion = false;
    }
}

#[test]
fn a_workspace_without_tabs_shows_an_empty_state_whose_button_makes_a_tab() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1220, 1200);
    app.scale = 2.0;
    assert!(
        app.empty_workspace_rect().is_none(),
        "a workspace with tabs"
    );
    let created = app.call("workspace.create", json!({"name":"Bare"}));
    let id = created["workspace"].as_str().unwrap().to_owned();
    app.call("workspace.activate", json!({"workspace":id}));
    app.refresh_layout();
    let rect = app.empty_workspace_rect().expect("empty state shows");
    let button = app.empty_workspace_button().expect("button");
    assert!(contains(rect, [button[0], button[1]]));
    assert!(contains(
        rect,
        [button[0] + button[2], button[1] + button[3]]
    ));

    // A click elsewhere in the area does nothing; on the button it runs tab.create.
    app.move_pointer((
        f64::from(rect[0] + 4.0) * 2.0,
        f64::from(rect[1] + 4.0) * 2.0,
    ));
    assert!(!app.activate_toolbar_at_pointer());
    app.move_pointer((
        f64::from(button[0] + button[2] * 0.5) * 2.0,
        f64::from(button[1] + button[3] * 0.5) * 2.0,
    ));
    assert!(app.activate_toolbar_at_pointer());
    app.refresh_layout();
    assert!(app.empty_workspace_rect().is_none());
    assert_eq!(active_workspace_tabs(&app.last_layout).len(), 1);
}

#[test]
fn the_header_handle_fade_and_the_strip_glide_draw_frames_only_while_they_run() {
    let (mut app, _) = app_with_real_tabs(1);
    (app.animations, app.reduced_motion) = (true, false);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    quiet_scene_motion(&mut app);
    assert!(!app.scene_motion_frame(Instant::now()), "idle: no frames");
    // The handle cross-fades over 120 ms.
    assert_eq!(app.handle_reveal("p1", false), 0.0);
    let mid = app.handle_reveal("p1", true);
    assert!(mid < 1.0, "starts from the logo: {mid}");
    assert!(app.scene_motion_frame(Instant::now()));
    quiet_scene_motion(&mut app);
    app.scene_motion_frame(Instant::now());
    // The strip glides only with motion.
    app.tab_strip.go_to(120.0, Instant::now(), true);
    assert!(app.scene_motion_frame(Instant::now()));
    quiet_scene_motion(&mut app);
    app.scene_motion_frame(Instant::now());
    // Reduced motion: both are at their end at once and ask for nothing.
    app.reduced_motion = true;
    assert_eq!(app.handle_reveal("p2", true), 1.0);
    app.tab_strip
        .go_to(240.0, Instant::now(), app.motion_allowed());
    assert_eq!(app.tab_strip.offset(Instant::now()), 240.0);
    assert!(!app.scene_motion_frame(Instant::now()));
}

#[test]
fn every_pane_header_density_draws_its_detail_on_the_one_header_row() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (2360, 1480);
    app.cell = (16.0, 32.0);
    let mut origin = None;
    for density in ["minimal", "compact", "detailed"] {
        app.call(
            "settings.set",
            json!({"key":"ui.pane_header","value":density}),
        );
        app.settings();
        app.refresh_layout();
        framed(&mut app);
        let pane = app.geometry().pane(app.views[0].rect);
        let place = (pane.header, pane.slot, pane.size);
        assert_eq!(
            *origin.get_or_insert(place),
            place,
            "{density}: the header height and terminal origin never change"
        );
        let below_header = pane.header[1] + pane.header[3];
        for text in app.chrome.texts() {
            let [x, y, _, h] = text.rect;
            let in_card = x >= pane.card[0]
                && x < pane.card[0] + pane.card[2]
                && y >= pane.card[1]
                && y < pane.content[1];
            assert!(
                !in_card || y + h <= below_header + 0.5,
                "{density}: {:?} at {:?} is below the header row {:?}",
                text.text,
                text.rect,
                pane.header
            );
        }
    }
}

/// Runs `act` through the real actions and frames, then checks it draws frames only while it
/// moves (one closing rebuild, then none) and, under reduced motion, none at all. A `quiet`
/// change (nothing changes size or place) need not move even with motion on.
fn frames_only_while_moving(
    app: &mut App,
    name: &str,
    motion_on: bool,
    quiet: bool,
    act: &dyn Fn(&mut App),
) {
    (app.animations, app.reduced_motion) = (true, !motion_on);
    (app.os_reduced_motion, app.os_high_contrast) = (false, false);
    let owed = |app: &mut App| app.active_transition() || app.scene_motion_frame(Instant::now());
    // Let everything that is moving (a header fade a frame starts, say) come to rest, on the
    // real clock and the snapshot clock both. A late update from Core (a new shell starting) can
    // start one more redraw on a loaded machine, so this settles until nothing is owed; something
    // that keeps moving for ever still fails, after about six seconds.
    let settle = |app: &mut App| {
        for pass in 0..20 {
            std::thread::sleep(Duration::from_millis(300));
            app.anchor_animations(Duration::from_secs(5));
            framed(app);
            if pass >= 2 && !owed(app) {
                break;
            }
        }
    };
    settle(app);
    app.scene_motion_frame(Instant::now());
    assert!(!owed(app), "{name}: idle draws nothing");
    act(app);
    framed(app);
    if motion_on {
        assert!(quiet || owed(app), "{name}: frames while it moves");
        settle(app);
        app.scene_motion_frame(Instant::now());
    }
    assert!(!app.active_transition(), "{name}: no frames at rest");
    assert!(
        !app.scene_motion_frame(Instant::now()),
        "{name}: no rebuilds"
    );
    assert!(
        !app.scene_motion_frame(Instant::now()),
        "{name}: still idle"
    );
}

#[test]
fn each_interaction_animation_draws_only_while_active_and_never_with_reduced_motion() {
    for motion_on in [true, false] {
        let sock = serve_for_window_tests(Runtime::new());
        let mut app = window_on(&sock);
        app.viewport_size = (1180, 740);
        app.call("settings.set", json!({"key":"ui.tabs","value":"titlebar"}));
        app.read_panel_settings();
        let ws = app.workspace.clone();
        let first = app.tab.clone();
        app.call("tab.create", json!({"workspace":ws}));
        app.refresh_layout();
        let second = app.tab.clone();
        assert_ne!(first, second);

        frames_only_while_moving(&mut app, "title-bar tab glide", motion_on, false, &|app| {
            let other = if app.tab == first { &second } else { &first };
            app.call("tab.activate", json!({"tab":other}));
            app.refresh_layout();
        });

        let pane = app.views[0].pane.clone();
        app.call("pane.split", json!({"pane":pane,"dir":"right"}));
        app.refresh_layout();
        frames_only_while_moving(&mut app, "pop out", motion_on, false, &|app| {
            let pane = app.views.last().unwrap().pane.clone();
            app.call("pane.float", json!({"pane":pane}));
            app.refresh_layout();
        });
        frames_only_while_moving(&mut app, "pop in", motion_on, false, &|app| {
            let pane = app.views.last().unwrap().pane.clone();
            app.call("pane.dock", json!({"pane":pane}));
            app.refresh_layout();
        });

        for (sets, name) in [
            (
                [("ui.tabs", "sidebar"), ("ui.sidebar", "expanded")],
                "tabs move to the sidebar",
            ),
            (
                [("ui.tabs", "sidebar"), ("ui.sidebar", "collapsed")],
                "the sidebar eases to the rail",
            ),
            (
                [("ui.tabs", "titlebar"), ("ui.sidebar", "expanded")],
                "tabs move back to the title bar",
            ),
        ] {
            let quiet = !name.contains("rail");
            frames_only_while_moving(&mut app, name, motion_on, quiet, &|app| {
                for (key, value) in sets {
                    app.call("settings.set", json!({"key":key,"value":value}));
                }
                app.read_panel_settings();
                app.refresh_layout();
            });
        }

        let other = app.call("workspace.create", json!({"name":"Other"}))["workspace"]
            .as_str()
            .unwrap()
            .to_owned();
        app.call("tab.create", json!({"workspace":other}));
        let back = app.workspace.clone();
        app.call("workspace.activate", json!({"workspace":back}));
        app.refresh_layout();
        frames_only_while_moving(&mut app, "workspace slide", motion_on, false, &|app| {
            app.call("workspace.activate", json!({"workspace":other}));
            app.refresh_layout();
        });
        frames_only_while_moving(&mut app, "settings sheet", motion_on, false, &|app| {
            app.open_settings(None);
        });
        frames_only_while_moving(
            &mut app,
            "settings sheet closing",
            motion_on,
            false,
            &|app| {
                app.set_overlay(Overlay::None);
            },
        );
    }
}

#[test]
fn the_cursor_blinks_only_with_motion_in_a_focused_visible_window() {
    let mut app = motion_app();
    app.screen = Some(seyal_protocol::screen::Screen {
        cursor: Some(seyal_protocol::screen::Cursor { x: 0, y: 0 }),
        cursor_blink: true,
        ..Default::default()
    });
    assert!(app.cursor_should_blink());
    app.reduced_motion = true;
    assert!(!app.cursor_should_blink(), "reduced motion holds it lit");
    app.reduced_motion = false;
    app.os_reduced_motion = true;
    assert!(!app.cursor_should_blink(), "and so does the system setting");
    app.os_reduced_motion = false;
    app.window_focused = false;
    assert!(!app.cursor_should_blink(), "an unfocused window stays idle");
    app.window_focused = true;
    app.window_occluded = true;
    assert!(!app.cursor_should_blink(), "a hidden window stays idle");
    app.window_occluded = false;
    app.screen.as_mut().unwrap().cursor_blink = false;
    assert!(!app.cursor_should_blink(), "a steady cursor never blinks");
    app.screen.as_mut().unwrap().cursor_blink = true;
    app.screen.as_mut().unwrap().cursor = None;
    assert!(
        !app.cursor_should_blink(),
        "no cursor shown, nothing scheduled"
    );
}

#[test]
fn the_halo_is_redrawn_only_on_the_painted_surfaces_it_reaches() {
    let app = window_on(&serve_for_window_tests(Runtime::new()));
    let colors = app.chrome_colors();
    // A card 5 pt inside a grid that starts under a title bar and beside a sidebar.
    let card = [205.0, 59.0, 400.0, 300.0];
    let title = [0.0, 0.0, 1000.0, 54.0];
    let sidebar = [0.0, 54.0, 200.0, 400.0];
    let far = [900.0, 54.0, 100.0, 400.0];
    let empty = [0.0, 54.0, 0.0, 400.0];
    let mut scene = gpu::UiScene::default();
    compose_motion::draw_focus_halo_over(&mut scene, card, colors, [title, sidebar, far, empty]);
    let shapes = scene.shapes();
    let clips: Vec<_> = shapes.iter().filter_map(|s| s.clip).collect();
    assert_eq!(clips.len(), shapes.len(), "nothing is drawn unclipped");
    assert_eq!(clips, [[title; 3], [sidebar; 3]].concat());
    // The same bands as under the cards: the outermost ends a full reach past the card.
    let reach = compose_motion::FOCUS_HALO_REACH;
    assert_eq!(
        shapes[0].rect,
        [
            card[0] - reach,
            card[1] - reach,
            card[2] + 2.0 * reach,
            card[3] + 2.0 * reach
        ]
    );
}

#[test]
fn p10c_the_focused_pane_keeps_its_outline_in_a_single_agent_tab() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (760, 520);
    app.reduced_motion = true;
    let start = app.call(
        "agent.start",
        json!({
            "name":"single","kind":"shell","placement":"tab",
            "argv":["/bin/sh","-c","printf ready; sleep 30"]
        }),
    );
    let pane = start["pane"].as_str().unwrap();
    app.refresh_layout();
    app.refresh_agent_status();
    framed(&mut app);
    assert_eq!(app.views.len(), 1);
    assert_eq!(app.focused, pane);
    assert_eq!(
        app.focus_ring
            .as_ref()
            .expect("the agent has an outline")
            .1
            .target(),
        card_of(&app, pane)
    );
}

#[test]
fn a_tab_with_no_running_pane_says_so_and_offers_a_terminal_and_closing_it() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1220, 1200);
    app.scale = 2.0;
    app.views.clear();
    let rect = app
        .empty_workspace_rect()
        .expect("nothing is running in the shown tab");
    assert!(app.empty_is_tab_without_pane(), "the workspace has a tab");
    assert_eq!(app.empty_words().0, "This tab has no running pane");
    let first = app.empty_workspace_button().unwrap();
    let close = app.empty_close_tab_button().expect("Close Tab is offered");
    assert!(close[1] >= first[1] + first[3] && contains(rect, [close[0], close[1] + close[3]]));
    // Close Tab asks before it closes anything.
    let centre = [close[0] + close[2] * 0.5, close[1] + close[3] * 0.5];
    assert!(app.press_empty_workspace(centre));
    assert!(app.confirm.is_some(), "closing a tab is confirmed");
    // A workspace without tabs still says "No tabs".
    let mut bare = app_with_real_tabs(1).0;
    let id = bare.call("workspace.create", json!({"name":"Bare"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    bare.call("workspace.activate", json!({"workspace":id}));
    bare.refresh_layout();
    assert_eq!(bare.empty_words().0, "No tabs in this workspace");
    assert!(bare.empty_close_tab_button().is_none());
}

fn centre_of(rect: Rect) -> [f32; 2] {
    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5]
}

#[test]
fn an_empty_tab_offers_a_new_tab_and_a_pane_that_still_runs_is_never_ended() {
    // A tab whose only pane is still named by the layout: its program runs, the button must
    // not replace it.
    let (mut app, tabs) = app_with_real_tabs(1);
    app.viewport_size = (1220, 1200);
    app.scale = 2.0;
    app.views.clear();
    let pane = pane_of_tab(&app, &tabs[0]).expect("a pane");
    let session_of = |app: &App| {
        app.last_layout["model"]["panes"]
            .as_array()
            .and_then(|panes| panes.iter().find(|p| p["id"] == pane.as_str()))
            .map(|p| p["session"].clone())
    };
    let before = session_of(&app);
    let button = app.empty_workspace_button().unwrap();
    assert!(app.press_empty_workspace(centre_of(button)));
    assert_eq!(session_of(&app), before, "a running session is not ended");
    // A tab whose last pane was closed has no root: there is nowhere to start a terminal in it.
    app.call("pane.close", json!({"pane":pane,"confirm":true}));
    app.refresh_layout();
    app.views.clear();
    let tab_exists = active_workspace_tabs(&app.last_layout)
        .iter()
        .any(|tab| tab["id"] == app.tab.as_str());
    assert!(tab_exists, "the emptied tab stays, with no root");
    {
        assert_eq!(
            app.empty_words().2,
            "New Tab",
            "the button says what it does"
        );
        assert_eq!(app.empty_words().1, "Open a new tab, or close this one.");
        let tabs_before = active_workspace_tabs(&app.last_layout).len();
        let button = app.empty_workspace_button().unwrap();
        assert!(app.press_empty_workspace(centre_of(button)));
        assert_eq!(
            active_workspace_tabs(&app.last_layout).len(),
            tabs_before + 1
        );
    }
}
