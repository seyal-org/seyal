//! What a person's own key binding does: the parameters it sends, when it fires, and where the
//! keys typed after it go.

use super::keyboard::KeyInput;
use super::ui_tests::app_with_real_tabs;
use super::*;

fn press(app: &mut App, mods: ModifiersState, key: &str) {
    app.modifiers = mods;
    let key = WinitKey::Character(key.into());
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn chord(app: &mut App, key: &str) {
    press(app, ModifiersState::CONTROL | ModifiersState::ALT, key);
}

fn bind(app: &mut App, chord: &str, action: &str, params: Value, context: &str) {
    app.rt
        .call(
            "keys.bind",
            json!({"chord":chord,"action":action,"params":params,"context":context,"replace":true}),
        )
        .unwrap();
    app.reload_user_bindings();
}

fn count(app: &mut App, what: &str) -> usize {
    app.refresh_layout();
    match what {
        "tabs" => active_workspace_tabs(&app.last_layout).len(),
        _ => app.views.len(),
    }
}

#[test]
fn a_binding_gains_only_the_ids_its_action_requires() {
    use seyal_core::{runtime::ACTIONS, schema};
    let (app, _) = app_with_real_tabs(1);
    let mut wrong = Vec::new();
    for spec in ACTIONS.iter() {
        app.remember_params(
            spec.name,
            &json!({"results": [schema::describe(spec, "core")]}),
        );
        let args = schema::parse(spec.params);
        for stored in [json!({}), Value::Null, json!({"all": true})] {
            let sent = app.fill_binding_scope(spec.name, &stored);
            let sent_fields = sent.as_object().unwrap();
            for (key, value) in stored.as_object().into_iter().flatten() {
                assert_eq!(
                    &sent_fields[key], value,
                    "{}: stored params changed",
                    spec.name
                );
            }
            for key in sent_fields.keys() {
                if stored.get(key).is_some() {
                    continue;
                }
                let fits = args
                    .iter()
                    .any(|a| &a.name == key && a.required && a.ty == schema::Ty::Str);
                if !fits || stored["all"] == true {
                    wrong.push(format!("{} {stored} gained {key}", spec.name));
                }
            }
            let valid_before = schema::validate_call(spec.name, &stored).is_ok();
            if valid_before && schema::validate_call(spec.name, &sent).is_err() {
                wrong.push(format!("{} {stored} became invalid: {sent}", spec.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

#[test]
fn a_binding_that_starts_a_program_in_a_new_pane_still_does() {
    let (mut app, _) = app_with_real_tabs(1);
    bind(
        &mut app,
        "ctrl+alt+k",
        "pane.new",
        json!({"argv":["/bin/sleep","30"]}),
        "global",
    );
    let before = app
        .call("session.list", json!({}))
        .as_array()
        .unwrap()
        .len();
    chord(&mut app, "k");
    let after = app
        .call("session.list", json!({}))
        .as_array()
        .unwrap()
        .len();
    assert_eq!(after, before + 1, "{:?}", app.result.as_ref().map(|r| &r.0));
}

#[test]
fn a_chord_with_a_modifier_fires_whatever_context_it_is_bound_in() {
    for context in ["global", "terminal", "window", "copymode", "focus", "pane"] {
        let (mut app, _) = app_with_real_tabs(1);
        app.action(
            "pane.split",
            json!({"pane":app.focused.clone(),"dir":"right"}),
        );
        bind(
            &mut app,
            "ctrl+alt+y",
            "pane.zoom_toggle",
            json!({}),
            context,
        );
        chord(&mut app, "y");
        app.refresh_layout();
        assert!(app.zoomed(&app.focused.clone()), "{context}");
    }
}

#[test]
fn a_plain_key_bound_for_a_mode_is_still_typed() {
    // The modal preset binds plain keys in its mode contexts; no mode is ever on.
    let (mut app, _) = app_with_real_tabs(1);
    app.rt.call("keys.preset", json!({"name":"modal"})).unwrap();
    app.reload_user_bindings();
    for key in ["h", "j", "d", "x"] {
        assert!(
            !app.user_binding_claims(&WinitKey::Character(key.into())),
            "{key}"
        );
    }
    assert!(!app.user_binding_claims(&WinitKey::Named(NamedKey::Escape)));
}

#[test]
fn a_copy_mode_binding_fires_while_copy_mode_is_on() {
    let (mut app, _) = app_with_real_tabs(1);
    bind(&mut app, "f2", "pane.zoom_toggle", json!({}), "copymode");
    assert!(!app.user_binding_claims(&WinitKey::Named(NamedKey::F2)));
    app.copy_mode = true;
    assert!(app.user_binding_claims(&WinitKey::Named(NamedKey::F2)));
}

#[test]
fn a_stored_confirmation_is_not_asked_again() {
    let (mut app, _) = app_with_real_tabs(2);
    let tab = app.tab.clone();
    bind(
        &mut app,
        "ctrl+alt+x",
        "tab.close",
        json!({"tab":tab,"confirm":true}),
        "global",
    );
    chord(&mut app, "x");
    assert!(app.confirm.is_none() && app.overlay == Overlay::None);
    assert_eq!(count(&mut app, "tabs"), 1);
}

#[test]
fn without_a_stored_confirmation_the_window_asks() {
    let (mut app, _) = app_with_real_tabs(2);
    bind(&mut app, "ctrl+alt+x", "tab.close", json!({}), "global");
    chord(&mut app, "x");
    assert!(app.confirm.is_some());
    assert_eq!(count(&mut app, "tabs"), 2);
}

fn held_window(tabs: usize) -> (App, Vec<String>) {
    let (mut app, ids) = app_with_real_tabs(tabs);
    // The worker a window with an event loop has; replies are polled by hand here.
    app.tab_dispatch = Dispatch::start(app.rt.clone(), "test-bound");
    (app, ids)
}

fn settle(app: &mut App) {
    let end = Instant::now() + Duration::from_secs(10);
    while app.input_transition.holds_input() {
        app.poll_bound();
        assert!(Instant::now() < end, "the action never answered");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn shows(app: &App, session: &str, text: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        let found = app.call("session.read", json!({"session":session}));
        if found.to_string().contains(text) {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn keys_typed_after_a_bound_focus_change_reach_the_new_pane() {
    let (mut app, _) = held_window(2);
    bind(
        &mut app,
        "ctrl+alt+k",
        "tab.navigate",
        json!({"direction":"previous"}),
        "global",
    );
    let old = app.active_session().unwrap().to_owned();
    chord(&mut app, "k");
    assert!(app.input_transition.holds_input());
    app.input_transition
        .push(DeferredInput::Text("MARKER".into()));
    settle(&mut app);
    let new = app.active_session().unwrap().to_owned();
    assert_ne!(new, old);
    assert!(shows(&app, &new, "MARKER"));
    assert!(
        !app.call("session.read", json!({"session":old}))
            .to_string()
            .contains("MARKER")
    );
}

#[test]
fn a_second_chord_acts_after_the_first_has_taken_effect() {
    let (mut app, _) = held_window(1);
    bind(
        &mut app,
        "ctrl+alt+k",
        "pane.split",
        json!({"dir":"right"}),
        "global",
    );
    chord(&mut app, "k");
    let first = app.focused.clone();
    chord(&mut app, "k");
    settle(&mut app);
    assert_eq!(count(&mut app, "panes"), 3);
    assert_ne!(app.focused, first);
    assert!(
        app.notices.latest().is_none(),
        "nothing was refused as busy"
    );
}

#[test]
fn keys_held_for_a_slow_action_are_dropped_not_sent_elsewhere() {
    let (mut app, _) = held_window(2);
    bind(
        &mut app,
        "ctrl+alt+k",
        "tab.navigate",
        json!({"direction":"previous"}),
        "global",
    );
    let old = app.active_session().unwrap().to_owned();
    chord(&mut app, "k");
    app.input_transition
        .push(DeferredInput::Text("MARKER".into()));
    app.bound_tick(Instant::now() + bound::HOLD * 2);
    assert!(!app.input_transition.holds_input());
    // The late reply moves the window without replaying anything.
    let end = Instant::now() + Duration::from_secs(10);
    while app.active_session() == Some(old.as_str()) {
        app.poll_bound();
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    let new = app.active_session().unwrap().to_owned();
    for session in [old, new] {
        assert!(
            !app.call("session.read", json!({"session":session}))
                .to_string()
                .contains("MARKER")
        );
    }
}

#[test]
fn a_window_seen_again_asks_for_the_appearance_at_once() {
    let (mut app, _) = app_with_real_tabs(1);
    app.last_os_probe = Some(Instant::now());
    app.occlusion_changed(true);
    assert!(app.last_os_probe.is_some());
    app.occlusion_changed(false);
    assert!(app.last_os_probe.is_none() && !app.window_occluded);
}

#[test]
fn a_reopened_connection_is_told_where_the_window_looks() {
    let sock = super::ui_tests::serve_for_window_tests(Runtime::new());
    let mut app = super::ui_tests::window_on(&sock);
    app.window_focused = true;
    app.report_attention_focus();
    let told = app.focus_reports;
    app.report_attention_focus();
    assert_eq!(app.focus_reports, told, "not once per frame");
    app.rt.break_window_link();
    // Any request reopens the connection.
    app.call("settings.get", json!({"key":"ui.font"}));
    app.call("settings.get", json!({"key":"ui.font"}));
    app.report_attention_focus();
    assert_eq!(app.focus_reports, told + 1);
    app.report_attention_focus();
    assert_eq!(app.focus_reports, told + 1);
}

#[test]
fn the_global_binding_wins_over_the_same_chord_in_another_context() {
    use super::keyboard::{KeySequenceStep, key_sequence_step};
    let binding = |context: &str, action: &str| json!({"default":false,"chord":"ctrl+alt+y","context":context,"action":action});
    let all = [
        binding("focus", "f"),
        binding("global", "g"),
        binding("copymode", "c"),
    ];
    for (copy_mode, wanted) in [(false, "g"), (true, "c")] {
        match key_sequence_step(&all, "ctrl+alt+y", copy_mode) {
            KeySequenceStep::Exact(found) => assert_eq!(found["action"], wanted),
            _ => panic!("no binding"),
        }
    }
}

/// Timing of the parameter warm-up over a service; run by hand with `--ignored --nocapture`.
#[test]
#[ignore = "measurement, not an assertion"]
fn measure_the_warm_up_of_a_preset() {
    let sock = super::ui_tests::serve_for_window_tests(Runtime::new());
    let mut app = super::ui_tests::window_on(&sock);
    app.call("keys.preset", json!({"name":"prefix"}));
    for round in 0..3 {
        app.param_cache.lock().unwrap().clear();
        let started = Instant::now();
        app.reload_user_bindings();
        println!("warm-up {round}: {:?}", started.elapsed());
    }
}
