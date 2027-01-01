//! The window's side of closing a pane: idle closes at once and says nothing, a running program asks
//! in one strip that swallows keys, Keep leaves the pane, Close closes it and Undo brings it back.

use super::keyboard::KeyInput;
use super::*;
use winit::keyboard::ModifiersState;

/// A workspace with a tab running `sleep` (a program), a tab with an idle shell, and a split
/// idle shell beside the program, so closing never empties the tab or the workspace.
fn app_with_panes() -> (App, String, String) {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    let busy = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"busy","argv":["/bin/sh","-c","sleep 30"]}),
    );
    let busy_tab = busy["tab"].as_str().expect("tab").to_owned();
    let busy_pane = busy["pane"].as_str().expect("pane").to_owned();
    let idle_tab = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"idle","argv":["/bin/sh","-i"]}),
    );
    let idle_pane = idle_tab["pane"].as_str().expect("pane").to_owned();
    app.call(
        "pane.split",
        json!({"pane":idle_pane,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.call(
        "pane.split",
        json!({"pane":busy_pane,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.activate_tab(&busy_tab);
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    // The shells settle at their prompts and the program starts: wait for both.
    loop {
        let seen = app.call("session.running", json!({}));
        let items = seen["items"].as_array().cloned().unwrap_or_default();
        if items.len() == 1 && items[0]["pane"] == busy_pane && seen["idle_shells"] == 3 {
            break;
        }
        assert!(Instant::now() < end, "the panes never settled");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        app.views.iter().any(|v| v.pane == busy_pane),
        "the running pane is on screen"
    );
    (app, busy_pane, idle_pane)
}

/// "Don't ask again" is a box in the strip: it never opens another window, Cancel saves nothing,
/// and Close turns `confirm.pane` off.
#[test]
fn dont_ask_again_is_a_box_that_is_saved_only_when_the_pane_closes() {
    let (mut app, busy, _) = app_with_panes();
    let asks =
        |app: &mut App| app.call("settings.get", json!({"key":"confirm.pane"}))["value"] != false;
    let tick = |app: &mut App| {
        app.request_pane_close(&busy);
        for key in [NamedKey::Tab, NamedKey::Tab, NamedKey::Enter] {
            app.strip_key(&WinitKey::Named(key));
        }
        assert!(app.strip.as_ref().is_some_and(|s| s.dont_ask), "ticked");
        assert!(app.overlay == Overlay::None, "nothing else opens");
    };

    tick(&mut app);
    app.strip_key(&WinitKey::Named(NamedKey::Escape));
    assert!(
        app.strip.is_none() && asks(&mut app),
        "Cancel saves nothing"
    );

    tick(&mut app);
    app.strip_key(&WinitKey::Named(NamedKey::Tab));
    app.strip_key(&WinitKey::Named(NamedKey::Tab));
    app.strip_key(&WinitKey::Named(NamedKey::Enter));
    assert!(app.strip.is_none() && !asks(&mut app), "Close saves it");
}

fn named(app: &mut App, key: NamedKey) {
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    });
}

fn pane_count(app: &mut App) -> usize {
    app.refresh_layout();
    app.call("layout.get", json!({}))["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn ignored_background_work_still_asks_before_closing_its_pane() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let opened = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"p","argv":["/bin/sh","-i"]}),
    );
    let pane = opened["pane"].as_str().expect("pane").to_owned();
    let session = opened["session"].as_str().expect("session").to_owned();
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({"pane":pane}))["idle_shells"] == 0 {
        assert!(Instant::now() < end, "the shell never became idle");
        std::thread::sleep(Duration::from_millis(25));
    }
    app.call(
        "settings.set",
        json!({"key":"activity.ignore","value":"sleep"}),
    );
    app.call(
        "session.type_text",
        json!({"session":session,"text":"sleep 30 &\n"}),
    );
    let end = Instant::now() + Duration::from_secs(10);
    while app.call(
        "session.running",
        json!({"pane":pane,"include_ignored":true}),
    )["items"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < end, "the ignored process never started");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        app.call("session.running", json!({"pane":pane}))["items"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "the public running view keeps its filter"
    );
    let activity = app.call("activity.state", json!({}));
    assert!(
        activity["background"]
            .as_array()
            .is_some_and(|items| items.iter().all(|item| item["name"] != "sleep")),
        "the activity panel keeps its filter: {activity}"
    );

    app.request_pane_close(&pane);
    let strip = app
        .strip
        .as_ref()
        .expect("ignored work asks before closing");
    assert_eq!(strip.pane, pane);
    assert_eq!(strip.focus, pane_close::Focus::Keep);
    assert!(app.overlay == Overlay::None, "the in-pane strip is used");
}

#[test]
fn an_idle_pane_closes_at_once_in_silence_and_reopen_brings_it_back() {
    let (mut app, _busy, idle) = app_with_panes();
    let before = pane_count(&mut app);
    app.request_pane_close(&idle);
    assert!(app.strip.is_none(), "an idle pane never asks");
    assert_eq!(pane_count(&mut app), before - 1);
    assert!(
        app.undo_toast.is_none(),
        "nothing to say about an idle shell"
    );
    app.action("pane.reopen", json!({}));
    assert_eq!(pane_count(&mut app), before);
}

/// Closing a pane that runs a program without asking (`confirm.pane` off) raises one toast that
/// names what keeps running, with Undo.
fn close_busy_without_asking(app: &mut App, busy: &str) {
    app.call("settings.set", json!({"key":"confirm.pane","value":false}));
    app.request_pane_close(busy);
}

#[test]
fn closing_a_running_pane_without_asking_raises_one_undo_toast_naming_the_program() {
    let (mut app, busy, _idle) = app_with_panes();
    close_busy_without_asking(&mut app, &busy);
    let toast = app.undo_toast.as_ref().expect("an undo toast");
    assert!(toast.toast.can_undo);
    assert!(
        toast
            .toast
            .body
            .contains("keeps running for 10 s, then ends"),
        "{}",
        toast.toast.body
    );
}

#[test]
fn the_undo_toast_and_close_strip_use_the_rebound_leader_sequence() {
    let (mut app, busy, _) = app_with_panes();
    let chord = "ctrl+g p";
    let bound = app.call(
        "keys.bind",
        json!({"chord":chord, "action":"pane.reopen", "params":{}}),
    );
    assert!(bound.get("error").is_none(), "{bound}");
    app.apply_events(json!([{"kind":"keys.changed"}]));
    let expected = kit::format_chord(chord, kit::MAC);

    app.request_pane_close(&busy);
    let strip = app.strip.as_ref().unwrap();
    assert_eq!(strip.hint.as_ref().unwrap().chord, expected);
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        app.toast_layout().unwrap().undo_chord.as_deref(),
        Some(expected.as_str())
    );

    let closed = pane_count(&mut app);
    for (key, modifiers) in [
        ("g", ModifiersState::CONTROL),
        ("p", ModifiersState::empty()),
    ] {
        app.modifiers = modifiers;
        app.handle_key(&KeyInput {
            logical: WinitKey::Character(key.into()),
            bare: WinitKey::Character(key.into()),
            text: Some(key.into()),
            repeat: false,
        });
    }
    assert_eq!(pane_count(&mut app), closed + 1);
}

#[test]
fn the_undo_button_omits_the_shortcut_when_the_default_is_claimed() {
    let (mut app, busy, _) = app_with_panes();
    let (mods, key) = keys::default_chord(kit::MAC, "closed.reopen_last", None).unwrap();
    let chord = palette_rows::chord_string(mods, key);
    let bound = app.call(
        "keys.bind",
        json!({"chord":chord, "action":"pane.zoom_toggle", "replace":true, "params":{}}),
    );
    assert!(bound.get("error").is_none(), "{bound}");
    app.apply_events(json!([{"kind":"keys.changed"}]));
    close_busy_without_asking(&mut app, &busy);
    let layout = app.toast_layout().unwrap();
    assert!(layout.undo.is_some());
    assert!(layout.undo_chord.is_none());
}

#[test]
fn the_close_toast_recognizes_both_reopen_actions() {
    let mut app = App::with_runtime(None, Runtime::new());
    let (mods, key) = keys::default_chord(kit::MAC, "closed.reopen_last", None).unwrap();
    let default = palette_rows::chord_string(mods, key);
    assert_eq!(
        app.reopen_chord(),
        Some(kit::format_chord(&default, kit::MAC))
    );
    for (action, params) in [
        ("closed.reopen_last", Value::Null),
        ("pane.reopen", json!({})),
    ] {
        app.user_bindings =
            vec![json!({"chord":"ctrl+g p","action":action,"params":params,"default":false})];
        assert_eq!(
            app.reopen_chord(),
            Some(kit::format_chord("ctrl+g p", kit::MAC))
        );
    }
}

#[test]
fn a_running_program_asks_once_and_keep_leaves_the_pane_alone() {
    let (mut app, busy, _idle) = app_with_panes();
    let before = pane_count(&mut app);
    app.request_pane_close(&busy);
    let strip = app.strip.as_ref().expect("a running pane asks");
    assert_eq!(strip.focus, pane_close::Focus::Keep);
    assert_eq!(pane_count(&mut app), before, "nothing closed yet");
    assert!(
        app.overlay == Overlay::None,
        "the strip is not a centred dialog"
    );
    named(&mut app, NamedKey::Escape);
    assert!(app.strip.is_none());
    assert_eq!(pane_count(&mut app), before);
    assert!(app.undo_toast.is_none());
}

#[test]
fn keys_are_swallowed_while_the_strip_is_open_and_close_closes_with_a_toast() {
    let (mut app, busy, _idle) = app_with_panes();
    let before = pane_count(&mut app);
    app.request_pane_close(&busy);
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("x".into()),
        bare: WinitKey::Character("x".into()),
        text: Some("x".into()),
        repeat: false,
    });
    assert!(
        app.strip.is_some(),
        "a letter neither answers nor reaches the shell"
    );
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Enter);
    assert!(app.strip.is_none());
    assert_eq!(pane_count(&mut app), before - 1);
    assert!(app.undo_toast.is_some());
}

#[test]
fn closing_an_idle_pane_while_a_strip_is_open_just_closes_it_and_the_strip_stays() {
    let (mut app, busy, idle) = app_with_panes();
    app.request_pane_close(&busy);
    assert!(app.strip.as_ref().is_some_and(|s| s.pane == busy));
    let before = pane_count(&mut app);
    app.request_pane_close(&idle);
    assert_eq!(pane_count(&mut app), before - 1, "the idle pane closed");
    assert!(
        app.strip.as_ref().is_some_and(|s| s.pane == busy),
        "the open question stays"
    );
}

#[test]
fn undo_says_so_when_a_different_pane_came_back_and_when_the_window_has_passed() {
    let (mut app, busy, idle) = app_with_panes();
    app.call("settings.set", json!({"key":"confirm.pane","value":false}));
    let other = app
        .views
        .iter()
        .map(|v| v.pane.clone())
        .find(|p| *p != busy && *p != idle)
        .or_else(|| {
            app.call("layout.get", json!({}))["model"]["panes"]
                .as_array()
                .and_then(|ps| {
                    ps.iter()
                        .map(|p| p["id"].as_str().unwrap_or("").to_owned())
                        .find(|p| *p != busy && *p != idle)
                })
        })
        .expect("another pane");
    app.request_pane_close(&busy);
    let first = app.undo_toast.clone().expect("toast for the first close");
    app.request_pane_close(&other);
    // The first toast is still on screen (say, from a slow frame) but Core's newest is `other`.
    app.undo_toast = Some(first.clone());
    app.undo_reopen();
    assert_eq!(
        app.result.as_ref().map(|(t, _)| t.as_str()),
        Some("Reopened the most recently closed pane, which is a different one")
    );
    // One closed pane is still waiting in Core; take it, then nothing is left to reopen.
    app.undo_toast = Some(first.clone());
    app.undo_reopen();
    app.result = None;
    app.undo_toast = Some(first);
    app.undo_reopen();
    assert_eq!(
        app.result.as_ref().map(|(t, _)| t.as_str()),
        Some("Too late: the pane can no longer be reopened")
    );
}

#[test]
fn undo_off_means_no_undo_toast() {
    // `mux.undo_close_secs` 0 turns undo off, so there is nothing to offer.
    let (mut app, busy, _idle) = app_with_panes();
    app.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    );
    close_busy_without_asking(&mut app, &busy);
    assert!(app.undo_toast.is_none());
}

#[test]
fn with_toasts_off_closing_a_running_pane_shows_no_undo_toast_and_leader_p_still_reopens() {
    let (mut app, busy, _idle) = app_with_panes();
    app.toast_mode = notices::Mode::Off;
    let before = app.call("layout.get", json!({}))["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len);
    close_busy_without_asking(&mut app, &busy);
    assert!(app.undo_toast.is_none(), "no undo toast with ui.toasts off");
    let closed = app.call("layout.get", json!({}))["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len);
    assert_eq!(closed + 1, before, "the pane closed");
    app.action("pane.reopen", json!({}));
    let after = app.call("layout.get", json!({}))["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len);
    assert_eq!(after, before, "leader+P brought it back");
}

fn session_of(app: &mut App, pane: &str) -> String {
    app.call("layout.get", json!({}))["model"]["panes"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["id"] == pane))
        .and_then(|p| p["session"].as_str())
        .expect("session")
        .to_owned()
}

/// A pane running `cat` echoes what reaches it, so the screen says what the program received.
pub(super) fn app_with_cat() -> (App, String, String) {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    let tab = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"cat","argv":["/bin/cat"]}),
    );
    let pane = tab["pane"].as_str().expect("pane").to_owned();
    app.call(
        "pane.split",
        json!({"pane":pane,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.activate_tab(tab["tab"].as_str().expect("tab"));
    app.refresh_layout();
    app.focused = pane.clone();
    let session = session_of(&mut app, &pane);
    (app, pane, session)
}

pub(super) fn screen_has(app: &mut App, session: &str, needle: &str) -> bool {
    app.call("session.read", json!({"session":session}))
        .to_string()
        .contains(needle)
}

#[test]
fn typed_and_composed_text_never_reach_the_program_while_its_strip_asks() {
    let (mut app, pane, session) = app_with_cat();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({"pane":pane}))["items"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < end, "cat never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    app.request_pane_close(&pane);
    assert!(app.strip.is_some());
    // A key with text, then composed text (a dead key or an input method commit).
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("q".into()),
        bare: WinitKey::Character("q".into()),
        text: Some("q".into()),
        repeat: false,
    });
    app.ime_commit("zz\u{e9}".into());
    std::thread::sleep(Duration::from_millis(400));
    assert!(app.strip.is_some(), "a letter does not answer the strip");
    assert!(
        !screen_has(&mut app, &session, "zz") && !screen_has(&mut app, &session, "q"),
        "the program received nothing while the strip was open"
    );
    // After Keep the same input reaches it (the control).
    named(&mut app, NamedKey::Escape);
    app.ime_commit("zz".into());
    eprintln!(
        "READ {}",
        app.call("session.read", json!({"session":session}))
    );
    let end = Instant::now() + Duration::from_secs(5);
    while !screen_has(&mut app, &session, "zz") {
        assert!(
            Instant::now() < end,
            "text never reached the program after Keep"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn a_click_on_the_scrim_keeps_and_is_used_up_and_keys_for_another_pane_go_there() {
    let (mut app, busy, idle) = app_with_panes();
    app.request_pane_close(&busy);
    assert!(app.strip.is_some());
    // The focus is on another pane: its keys are not the strip's.
    app.focused = idle.clone();
    assert!(!app.strip_has_keys());
    app.focused = busy.clone();
    assert!(app.strip_has_keys());
    // A click on the scrim counts as Cancel and is used up: the dialog is modal.
    app.pointer = (5.0, 5.0);
    let used = app.strip_click();
    assert!(used, "the scrim takes the click");
    assert!(app.strip.is_none());
}

#[test]
fn an_unresolvable_pane_asks_with_the_card_instead_of_doing_nothing() {
    let (mut app, _busy, _idle) = app_with_panes();
    app.request_pane_close("p-missing");
    assert!(app.overlay == Overlay::Confirm, "never a silent no-op");
}

#[test]
fn a_pane_that_is_not_on_screen_asks_with_the_card() {
    let (mut app, busy, _idle) = app_with_panes();
    // Another tab is shown; the busy pane is in the model but not on screen.
    app.refresh_layout();
    let ws = app.last_layout["model"]["workspaces"][0]["id"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let other = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"other","argv":["/bin/sh","-i"]}),
    );
    app.activate_tab(other["tab"].as_str().expect("tab"));
    app.refresh_layout();
    assert!(!app.views.iter().any(|v| v.pane == busy));
    app.request_pane_close(&busy);
    assert!(app.strip.is_none());
    assert!(app.overlay == Overlay::Confirm);
}

#[test]
fn the_strip_names_an_agent_pane_by_its_agent_not_its_folder() {
    let (mut app, _, _) = app_with_panes();
    let agent = app.call(
        "agent.start",
        json!({"name":"bob","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"tab"}),
    );
    let pane = agent["pane"].as_str().expect("pane").to_owned();
    app.refresh_layout();
    app.refresh_agent_status();
    let facts = app.close_facts(&pane).expect("facts");
    assert_eq!(facts.name, "bob", "not the folder the pane is in");
    // A title the person gave it comes first.
    app.call("pane.title", json!({"pane": pane, "title": "review"}));
    app.refresh_layout();
    assert_eq!(app.close_facts(&pane).expect("facts").name, "review");
}
