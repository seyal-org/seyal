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
    let (app, _) = app_with_real_tabs(1);
    let reply = app.rt.call("actions.list", json!({})).unwrap();
    let actions = reply.get("actions").unwrap_or(&reply).as_array().unwrap();
    assert!(!actions.is_empty());
    let mut wrong = Vec::new();
    for action in actions {
        let method = action["id"].as_str().unwrap();
        app.remember_params(method, &json!({"results": [action]}));
        let args = action["args"].as_array().unwrap();
        for stored in [json!({}), Value::Null, json!({"all": true})] {
            let sent = app.fill_binding_scope(method, &stored);
            let sent_fields = sent.as_object().unwrap();
            for (key, value) in stored.as_object().into_iter().flatten() {
                assert_eq!(&sent_fields[key], value, "{method}: stored params changed");
            }
            for key in sent_fields.keys() {
                if stored.get(key).is_some() {
                    continue;
                }
                let fits = args.iter().any(|a| {
                    a["name"] == key.as_str()
                        && a["required"] == true
                        && matches!(a["type"].as_str(), Some("string" | "any"))
                });
                if !fits || stored["all"] == true {
                    wrong.push(format!("{method} {stored} gained {key}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
    assert!(!app.focused.is_empty());
    assert_eq!(
        app.fill_binding_scope("pane.move", &json!({"tab":"saved-tab"})),
        json!({"pane":app.focused,"tab":"saved-tab"}),
    );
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

#[test]
fn a_named_key_fires_in_any_context() {
    for context in ["global", "terminal", "window", "pane"] {
        let (mut app, _) = app_with_real_tabs(1);
        bind(&mut app, "f3", "pane.zoom_toggle", json!({}), context);
        assert!(
            app.user_binding_claims(&WinitKey::Named(NamedKey::F3)),
            "{context}"
        );
    }
}
