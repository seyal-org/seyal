//! Closing and quitting: when the dialog appears, what each answer does, and the one-time notice.

use super::keyboard::KeyInput;
use super::quit_flow::{Decision, decide};
use super::*;
use seyal_core::runtime::ActionSpec;
use std::sync::atomic::{AtomicUsize, Ordering};

/// An app on a private runtime with `programs` panes running a program and `idle` idle shells.
/// `app.quit_all` is a stand-in that counts how often it was called with `confirm: true`.
pub(super) fn app_with(
    programs: usize,
    idle: usize,
    state: Option<std::path::PathBuf>,
) -> (App, Arc<AtomicUsize>) {
    let rt = Runtime::with_state(state);
    let stops = Arc::new(AtomicUsize::new(0));
    let count = stops.clone();
    // The service's real handler stops the runtime; its shutdown does nothing here.
    rt.set_shutdown_hook(|| {});
    let stopper = rt.clone();
    rt.register_untargeted_action(
        ActionSpec {
            name: "app.quit_all",
            description: "stand-in for the service's quit",
            scope: "admin",
            params: "{confirm: bool}",
        },
        move |p| {
            if p["confirm"] == true {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = stopper.call("core.stop", json!({}));
            }
            Ok(Value::Null)
        },
    )
    .expect("registered");
    let mut app = App::with_runtime(None, rt);
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    for i in 0..programs {
        app.call(
            "tab.create",
            json!({"workspace":ws,"name":format!("p{i}"),"argv":["/bin/sh","-c","sleep 30"]}),
        );
    }
    for i in 0..idle {
        app.call(
            "tab.create",
            json!({"workspace":ws,"name":format!("i{i}"),"argv":["/bin/sh","-i"]}),
        );
    }
    app.refresh_layout();
    app.viewport_size = (1300, 820);
    // The shells start their programs asynchronously: wait until the runtime sees them all.
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let seen = app.call("session.running", json!({}));
        let items = seen["items"].as_array().map_or(0, Vec::len);
        if items == programs && seen["idle_shells"] == idle {
            break;
        }
        assert!(
            Instant::now() < end,
            "the programs never showed as running: {seen}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    (app, stops)
}

fn press(app: &mut App, mods: ModifiersState, key: WinitKey) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn named(app: &mut App, key: NamedKey) {
    press(app, ModifiersState::empty(), WinitKey::Named(key));
}

#[test]
fn closing_and_quitting_with_only_idle_shells_keep_them_running_quietly() {
    let (mut app, stops) = app_with(0, 2, None);
    app.request_quit(quit::Verb::Close);
    assert!(app.overlay != Overlay::Quit, "nothing would be lost");
    assert!(app.close_window);
    assert_eq!(stops.load(Ordering::SeqCst), 0, "closing keeps the shells");

    let (mut app, stops) = app_with(0, 2, None);
    app.request_quit(quit::Verb::Quit);
    assert!(app.overlay != Overlay::Quit);
    assert!(app.close_window);
    assert_eq!(stops.load(Ordering::SeqCst), 0, "quitting keeps the shells");
}

#[test]
fn ignored_background_work_still_opens_the_quit_dialog() {
    let (mut app, stops) = app_with(0, 1, None);
    let session = app.call("layout.get", json!({}))["model"]["panes"][0]["session"]
        .as_str()
        .expect("session")
        .to_owned();
    app.call(
        "settings.set",
        json!({"key":"activity.ignore","value":"sleep"}),
    );
    app.call(
        "session.type_text",
        json!({"session":session,"text":"sleep 30 &\n"}),
    );
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({"include_ignored":true}))["items"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < end, "the ignored process never started");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        app.call("session.running", json!({}))["items"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "the public running view keeps its filter"
    );

    app.request_quit(quit::Verb::Quit);
    assert!(
        app.overlay == Overlay::Quit,
        "quit must ask before stopping work"
    );
    assert!(app.quit.is_some());
    assert_eq!(
        stops.load(Ordering::SeqCst),
        0,
        "nothing stopped before a choice"
    );
}

#[test]
fn quit_with_unreadable_running_state_falls_back_to_explicit_stop_confirmation() {
    let (mut app, stops) = app_with(0, 1, None);
    app.fail_running_read = true;
    app.request_quit(quit::Verb::Quit);
    assert!(app.overlay == Overlay::Confirm);
    assert!(app.confirm.is_some());
    assert_eq!(
        app.confirm.as_ref().map(|card| card.action.as_str()),
        Some("app.quit_all"),
        "the Core stop card must use the window's exit-completion action"
    );
    assert_eq!(
        stops.load(Ordering::SeqCst),
        0,
        "nothing stops without a choice"
    );
}

#[test]
fn unreadable_running_state_accepts_through_quit_all_and_cancel_keeps_work() {
    let (mut app, stops) = app_with(0, 1, None);
    app.fail_running_read = true;
    app.request_quit(quit::Verb::Quit);
    for c in "discard".chars() {
        press(
            &mut app,
            ModifiersState::empty(),
            WinitKey::Character(c.to_string().into()),
        );
    }
    assert!(
        app.confirm
            .as_ref()
            .is_some_and(|card| card.accept_enabled()),
        "the fallback keeps Core's typed confirmation"
    );
    assert_eq!(
        app.confirm
            .as_ref()
            .expect("fallback card")
            .accepted_params()["confirm"],
        json!(true)
    );
    app.close_confirm(true);
    assert!(app.confirm.is_none(), "accept closes the fallback card");
    assert_eq!(
        stops.load(Ordering::SeqCst),
        1,
        "accepting the Core stop card runs app.quit_all"
    );

    let (mut app, stops) = app_with(0, 1, None);
    app.fail_running_read = true;
    app.request_quit(quit::Verb::Quit);
    named(&mut app, NamedKey::Escape);
    assert_eq!(
        stops.load(Ordering::SeqCst),
        0,
        "cancelling the fallback preserves the running shell"
    );
    assert!(!app.close_window, "cancel does not close the window");
}

/// The real key path: Super+Q with no dialog open reaches the dialog (macOS), and a key whose
/// text differs from its base key (a dead-key or non-Latin layout) still counts.
#[cfg(target_os = "macos")]
#[test]
fn super_q_through_handle_key_opens_the_dialog_when_programs_run() {
    let (mut app, stops) = app_with(1, 0, None);
    assert!(app.overlay != Overlay::Quit);
    app.modifiers = ModifiersState::SUPER;
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("\u{439}".into()),
        bare: WinitKey::Character("q".into()),
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
    assert!(app.overlay == Overlay::Quit, "Cmd+Q must ask first");
    assert_eq!(stops.load(Ordering::SeqCst), 0);
    assert!(!app.close_window);
}

#[test]
fn a_running_program_asks_once_and_enter_keeps_everything_running() {
    let (mut app, stops) = app_with(2, 1, None);
    app.request_quit(quit::Verb::Close);
    assert!(app.overlay == Overlay::Quit);
    let d = app.quit.as_ref().expect("dialog");
    assert_eq!((d.programs, d.agents, d.idle_shells), (2, 0, 1));
    assert_eq!(d.focus, quit::Focus::Keep);
    // A second request (a second Cmd+Q, a second close) while open does nothing.
    app.request_quit(quit::Verb::Quit);
    assert_eq!(app.quit.as_ref().map(|d| d.verb), Some(quit::Verb::Close));
    press(
        &mut app,
        ModifiersState::SUPER,
        WinitKey::Character("q".into()),
    );
    assert!(
        app.overlay == Overlay::Quit,
        "a second quit key never means yes"
    );
    named(&mut app, NamedKey::Enter);
    assert!(
        app.close_window,
        "Enter keeps running and closes the window"
    );
    assert_eq!(stops.load(Ordering::SeqCst), 0);
    assert!(app.quit.is_none());
}

#[test]
fn escape_cancels_and_tab_enter_stops_everything_with_confirm() {
    let (mut app, stops) = app_with(1, 0, None);
    app.request_quit(quit::Verb::Close);
    named(&mut app, NamedKey::Escape);
    assert!(app.quit.is_none() && !app.close_window);
    assert_eq!(stops.load(Ordering::SeqCst), 0);

    app.request_quit(quit::Verb::Quit);
    assert_eq!(app.quit.as_ref().map(|d| d.verb), Some(quit::Verb::Quit));
    named(&mut app, NamedKey::Tab);
    assert_eq!(app.quit.as_ref().map(|d| d.focus), Some(quit::Focus::Stop));
    named(&mut app, NamedKey::Enter);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(
        !app.close_window,
        "stop quits through app.quit_all, not a window close"
    );
}

#[test]
fn a_click_on_a_button_and_hover_move_the_focus() {
    let (mut app, stops) = app_with(1, 0, None);
    app.request_quit(quit::Verb::Close);
    let layout = app.quit_layout().expect("layout");
    let [x, y, w, h] = layout.stop;
    app.move_pointer((
        f64::from(x + w / 2.0) * f64::from(app.scale),
        f64::from(y + h / 2.0) * f64::from(app.scale),
    ));
    app.quit_hover();
    assert_eq!(app.quit.as_ref().map(|d| d.focus), Some(quit::Focus::Stop));
    app.quit_click();
    assert_eq!(stops.load(Ordering::SeqCst), 1);
}

#[test]
fn the_setting_decides_before_any_dialog() {
    let busy =
        json!({"items":[{"kind":"program","name":"x"}],"idle_shells":0,"pending_requests":0});
    let working = json!({"items":[{"kind":"agent","state":"working"}],"pending_requests":0});
    let none = json!({"items":[],"idle_shells":3,"pending_requests":0});
    assert_eq!(decide("ask", &busy), Decision::Ask);
    assert_eq!(decide("ask", &none), Decision::Keep);
    assert_eq!(decide("keep", &busy), Decision::Keep);
    assert_eq!(decide("stop", &busy), Decision::Stop);
    assert_eq!(
        decide("stop", &working),
        Decision::Ask,
        "stop still asks for a working agent"
    );
    let (mut app, stops) = app_with(1, 0, None);
    app.call(
        "settings.set",
        json!({"key":"quit.behavior","value":"keep"}),
    );
    app.request_quit(quit::Verb::Quit);
    assert!(app.close_window && app.quit.is_none());
    assert_eq!(stops.load(Ordering::SeqCst), 0);
    let (mut app, stops) = app_with(1, 0, None);
    app.call(
        "settings.set",
        json!({"key":"quit.behavior","value":"stop"}),
    );
    app.request_quit(quit::Verb::Close);
    assert!(app.quit.is_none());
    assert_eq!(stops.load(Ordering::SeqCst), 1);
}

#[test]
fn the_settings_link_opens_the_settings_window_at_the_quit_setting() {
    let (mut app, _) = app_with(1, 0, None);
    app.request_quit(quit::Verb::Quit);
    app.quit.as_mut().expect("dialog").focus = quit::Focus::Settings;
    app.quit_key(&WinitKey::Named(NamedKey::Enter));
    assert!(app.quit.is_none() && app.overlay == Overlay::Settings);
    let sheet = app.settings_sheet.as_ref().expect("the sheet is open");
    assert_eq!(sheet.query, "quit.behavior");
}

#[test]
fn the_dialog_names_itself_to_a_screen_reader() {
    let (mut app, _) = app_with(1, 0, None);
    app.request_quit(quit::Verb::Quit);
    let dialog = app.quit.as_ref().expect("dialog");
    assert_eq!(
        dialog.title(),
        format!("Quit {}?", seyal_client::channel::APP_NAME)
    );
    assert!(dialog.summary().contains("1 thing is running right now"));
}

#[test]
fn each_listed_row_is_spoken_by_name() {
    let row = quit::Row {
        label: "build".into(),
        kind: None,
        agent: false,
        state: None,
        place: "Work > api".into(),
        folder: String::new(),
        note: None,
    };
    assert_eq!(row.spoken(), "build, Work > api");
    let agent = quit::Row {
        label: "Planner".into(),
        kind: Some("claude".into()),
        agent: true,
        state: Some(("Needs you".into(), quit::Tone::Needs)),
        place: "Work > api".into(),
        folder: String::new(),
        note: Some("Asked: Run the tests?".into()),
    };
    assert_eq!(
        agent.spoken(),
        "Planner, claude, Needs you, Work > api, Asked: Run the tests?"
    );
}

#[test]
fn stop_everything_withdraws_a_waiting_agent_request() {
    let (mut app, stops) = app_with(1, 0, None);
    let id = app.call(
        "request.create",
        json!({"kind":"approve","title":"Run the tests?","agent":"alpha"}),
    )["id"]
        .as_str()
        .expect("request id")
        .to_owned();
    assert_eq!(
        app.call("session.running", json!({}))["pending_requests"],
        1
    );
    app.request_quit(quit::Verb::Quit);
    assert!(app.overlay == Overlay::Quit);
    named(&mut app, NamedKey::Tab); // Stop everything
    named(&mut app, NamedKey::Enter);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert_eq!(
        app.call("session.running", json!({}))["pending_requests"],
        0
    );
    let answer = app.call("request.wait", json!({"id":id,"timeout_ms":1000}));
    assert_eq!(answer["status"], "cancelled", "{answer}");
}

#[test]
fn stop_as_the_setting_still_asks_while_a_request_waits_or_an_agent_needs_you() {
    let blocked = json!({"items":[{"kind":"agent","state":"blocked"}],"pending_requests":0});
    let waiting = json!({"items":[{"kind":"program","name":"x"}],"pending_requests":1});
    assert_eq!(decide("stop", &blocked), Decision::Ask);
    assert_eq!(decide("stop", &waiting), Decision::Ask);
    // End to end with a real waiting request: the dialog opens and nothing is stopped.
    let (mut app, stops) = app_with(1, 0, None);
    app.call(
        "settings.set",
        json!({"key":"quit.behavior","value":"stop"}),
    );
    app.call(
        "request.create",
        json!({"kind":"approve","title":"Run the tests?","agent":"alpha"}),
    );
    app.request_quit(quit::Verb::Close);
    assert!(
        app.overlay == Overlay::Quit,
        "stop still asks with a request waiting"
    );
    assert_eq!(stops.load(Ordering::SeqCst), 0);
}

#[test]
fn decision_table_rows_for_done_failed_and_unknown_agents() {
    let agent =
        |state: &str| json!({"items":[{"kind":"agent","state":state}],"pending_requests":0});
    assert_eq!(decide("stop", &agent("done")), Decision::Stop);
    assert_eq!(decide("stop", &agent("failed")), Decision::Stop);
    assert_eq!(decide("stop", &agent("unknown")), Decision::Ask);
    assert_eq!(decide("ask", &agent("done")), Decision::Ask);
}

#[test]
fn an_unreadable_agent_state_is_never_labelled_idle() {
    let running = json!({"items":[{"kind":"agent","agent":"a","state":"unknown"}],"pending_requests":0,"idle_shells":0});
    let dialog = quit::describe(quit::Verb::Close, &running, &json!({}), &json!([]));
    let label = &dialog.rows[0].state.as_ref().expect("state").0;
    assert_eq!(label, "State unknown");
}

#[test]
fn stop_re_reads_so_a_request_that_arrived_after_the_dialog_opened_is_shown_first() {
    let (mut app, stops) = app_with(1, 0, None);
    app.request_quit(quit::Verb::Close);
    assert!(app.quit.is_some());
    app.call(
        "request.create",
        json!({"kind":"approve","title":"Run the tests?","agent":"alpha"}),
    );
    app.finish_quit(quit::Outcome::Stop);
    assert_eq!(stops.load(Ordering::SeqCst), 0, "nothing was stopped");
    let dialog = app.quit.as_ref().expect("the dialog is shown again");
    assert!(dialog.pending >= 1);
    assert_eq!(dialog.focus, quit::Focus::Cancel);
}

/// A program, an idle shell, and an agent reported as working.
fn app_with_working_agent() -> (App, Arc<AtomicUsize>) {
    let (app, stops) = app_with(1, 0, None);
    app.call(
        "agent.start",
        json!({"name":"builder","kind":"custom","argv":["/bin/sh","-c","exec sleep 600"]}),
    );
    app.call(
        "agent.report",
        json!({"agent":"builder","state":"working","message":"x","seq":1}),
    );
    (app, stops)
}

#[test]
fn an_agent_with_no_state_needs_attention_and_is_unknown_not_idle() {
    let none = json!({"items":[{"kind":"agent","agent":"x"}],"pending_requests":0});
    assert!(quit::needs_attention(&none));
    let dialog = quit::describe(quit::Verb::Close, &none, &json!({}), &json!([]));
    assert_eq!(
        dialog.rows[0].state.as_ref().expect("state").0,
        "State unknown"
    );
}

#[test]
fn stop_reopens_the_dialog_only_for_what_was_not_shown_and_never_when_an_agent_just_finished() {
    let (mut app, stops) = app_with_working_agent();
    app.request_quit(quit::Verb::Close);
    assert!(app.quit.is_some());
    // The agent finishes while the dialog is open: nothing new needs you, so Stop goes ahead.
    app.call(
        "agent.report",
        json!({"agent":"builder","state":"done","seq":2}),
    );
    app.finish_quit(quit::Outcome::Stop);
    assert_eq!(
        stops.load(Ordering::SeqCst),
        1,
        "a finished agent does not hold Stop back"
    );
}

#[test]
fn an_agent_that_needs_you_and_was_not_shown_reopens_the_dialog_by_itself() {
    let (mut app, stops) = app_with(1, 0, None);
    app.request_quit(quit::Verb::Close);
    let shown = app.quit.clone().expect("dialog");
    assert!(shown.attention_ids.is_empty() && shown.pending == 0);
    app.call(
        "agent.start",
        json!({"name":"late","kind":"custom","argv":["/bin/sh","-c","exec sleep 600"]}),
    );
    app.call(
        "agent.report",
        json!({"agent":"late","state":"working","message":"x","seq":1}),
    );
    app.finish_quit(quit::Outcome::Stop);
    assert_eq!(stops.load(Ordering::SeqCst), 0, "nothing was stopped");
    let again = app.quit.as_ref().expect("shown again");
    assert_eq!(again.attention_ids, vec!["late".to_owned()]);
    assert_eq!(again.pending, 0, "the count alone did not change");
}

#[test]
fn one_request_answered_and_another_arriving_still_reopens_the_dialog() {
    let (mut app, stops) = app_with(1, 0, None);
    let first = app.call(
        "request.create",
        json!({"kind":"approve","title":"First?","agent":"alpha"}),
    );
    app.request_quit(quit::Verb::Close);
    let shown = app.quit.clone().expect("dialog");
    assert_eq!(shown.request_ids.len(), 1);
    app.call(
        "request.answer",
        json!({"id": first["id"], "approve": true}),
    );
    app.call(
        "request.create",
        json!({"kind":"approve","title":"Second?","agent":"beta"}),
    );
    app.finish_quit(quit::Outcome::Stop);
    assert_eq!(
        stops.load(Ordering::SeqCst),
        0,
        "the new request is shown first"
    );
    let again = app.quit.as_ref().expect("shown again");
    assert_eq!(
        again.pending, shown.pending,
        "same count, different request"
    );
    assert_ne!(again.request_ids, shown.request_ids);
}

#[test]
fn stop_with_an_unreadable_state_keeps_the_dialog_and_stops_nothing() {
    let (mut app, stops) = app_with_working_agent();
    app.request_quit(quit::Verb::Close);
    app.fail_running_read = true;
    app.finish_quit(quit::Outcome::Stop);
    assert!(app.quit.is_some(), "the dialog stays open");
    assert_eq!(stops.load(Ordering::SeqCst), 0);
    assert!(
        app.result
            .as_ref()
            .is_some_and(|(t, _)| t.contains("nothing was stopped")),
        "and says so"
    );
}

/// The amber and green literals the dialogs once carried. The kit's status colours replace
/// them, so no drawn shape or text may be exactly one of them.
#[test]
fn rendered_dialogs_carry_no_retired_hardcoded_colours() {
    let retired: [[u8; 3]; 6] = [
        [150, 88, 8],
        [255, 241, 214],
        [236, 178, 84],
        [56, 43, 24],
        [27, 122, 70],
        [96, 200, 140],
    ];
    let is_retired = |c: [u8; 4]| c[3] > 0 && retired.contains(&[c[0], c[1], c[2]]);
    let (mut app, _) = app_with(2, 1, None);
    app.request_quit(quit::Verb::Close);
    assert!(app.overlay == Overlay::Quit);
    let mut overlays = vec![Overlay::Quit];
    overlays.extend([
        Overlay::Palette,
        Overlay::Keymap,
        Overlay::Search,
        Overlay::Hints,
    ]);
    for dark in [false, true] {
        for overlay in &overlays {
            if *overlay != Overlay::Quit {
                app.overlay = *overlay;
            }
            app.os_dark = dark;
            let mut scene = UiScene::default();
            super::popover::draw_overlay(&app, &mut scene, 1180.0, 740.0);
            assert!(scene.shapes().len() > 1, "{overlay:?} drew nothing");
            for shape in scene.shapes() {
                for color in [shape.fill, shape.border, shape.fill_end.unwrap_or_default()] {
                    assert!(!is_retired(color), "{overlay:?} dark={dark}: {color:?}");
                }
            }
            for text in scene.texts() {
                assert!(
                    !is_retired(text.color),
                    "{overlay:?} dark={dark}: text {:?}",
                    text.text
                );
            }
        }
    }
}
