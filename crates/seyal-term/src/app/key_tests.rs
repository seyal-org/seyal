//! Keyboard policy through [`App::handle_key`]: real key presses in, observable window and
//! service state out. Chords come from the default key table, so the tests hold on every platform.

use super::keyboard::KeyInput;
use super::ui_tests::{
    app_with_real_tabs, render_until, screen_text_of, serve_for_window_tests, window_on,
};
use super::*;

#[path = "key_tests/leader_pins.rs"]
mod leader_pins;
#[path = "key_tests/literal_chords.rs"]
mod literal_chords;
#[path = "key_tests/pinned_dispatch.rs"]
mod pinned_dispatch;

const BASE_KEYS: &str = "abcdefghijklmnopqrstuvwxyz0123456789[]\\=-,";

fn state_of(mods: keys::Mods) -> ModifiersState {
    let mut state = ModifiersState::empty();
    state.set(ModifiersState::CONTROL, mods.ctrl);
    state.set(ModifiersState::ALT, mods.alt);
    state.set(ModifiersState::SHIFT, mods.shift);
    state.set(ModifiersState::SUPER, mods.logo);
    state
}

/// A chord that runs `command` in the platform's default table.
fn chord_for(command: keys::Command) -> (ModifiersState, char) {
    for c in BASE_KEYS.chars() {
        for bits in 0..16u8 {
            let mods = keys::Mods {
                ctrl: bits & 1 != 0,
                alt: bits & 2 != 0,
                shift: bits & 4 != 0,
                logo: bits & 8 != 0,
            };
            if keys::command(cfg!(target_os = "macos"), mods, keys::Key::Char(c)) == Some(command) {
                return (state_of(mods), c);
            }
        }
    }
    panic!("no default chord for {command:?}");
}

fn input(key: WinitKey, text: Option<&str>) -> KeyInput {
    KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    }
}

fn press_chord(app: &mut App, command: keys::Command) {
    let (mods, c) = chord_for(command);
    app.modifiers = mods;
    app.handle_key(&input(WinitKey::Character(c.to_string().into()), None));
    app.modifiers = ModifiersState::empty();
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        app.handle_key(&input(WinitKey::Character(s.as_str().into()), Some(&s)));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn p08_configured_keys_keep_their_commands_and_parameters() {
    let (mut app, _) = app_with_real_tabs(1);
    let dir = crate::test_support::unique_dir("p08-config");
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        "[keys]\nsplit_right = \"cmd+z\"\nsplit_down = \"alt+cmd+i\"\n",
    )
    .unwrap();
    app.rt.call("files.roots", json!({"set":[dir]})).unwrap();
    let conf = app.rt.call("config.reload", json!({"path":path})).unwrap();
    assert_eq!(conf["keys_applied"], true, "{conf}");
    app.reload_user_bindings();

    let before = session_count(&app);
    press_char(&mut app, ModifiersState::SUPER, "z");
    assert_eq!(session_count(&app), before + 1);
    let upper_right = app.focused.clone();
    app.modifiers = ModifiersState::SUPER | ModifiersState::ALT;
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("ˆ".into()),
        bare: WinitKey::Character("i".into()),
        text: None,
        repeat: false,
    });
    assert_eq!(session_count(&app), before + 2);
    assert!(!app.broadcasting(&app.focused));
    press(
        &mut app,
        ModifiersState::SUPER | ModifiersState::ALT,
        WinitKey::Named(NamedKey::ArrowUp),
    );
    app.refresh_layout();
    assert_eq!(app.focused, upper_right, "the binding split down");
}

#[cfg(target_os = "macos")]
#[test]
fn p08c_legacy_zoom_config_toggles_the_focused_pane() {
    let (mut app, _) = app_with_real_tabs(1);
    press_chord(&mut app, keys::Command::SplitRight);
    let pane = app.focused.clone();
    let dir = crate::test_support::unique_dir("legacy-zoom");
    let path = dir.join("config.toml");
    std::fs::write(&path, "version = 1\n[keys]\nzoom_pane = \"cmd+z\"\n").unwrap();
    app.rt.call("files.roots", json!({"set":[dir]})).unwrap();
    let reply = app.rt.call("config.reload", json!({"path":path})).unwrap();
    assert_eq!(reply["keys_applied"], true, "{reply}");
    app.reload_user_bindings();
    assert!(!app.zoomed(&pane));
    for expected in [true, false] {
        press_char(&mut app, ModifiersState::SUPER, "z");
        app.refresh_layout();
        assert_eq!(app.zoomed(&pane), expected);
    }
}

#[test]
fn p08c_changed_keys_are_dropped_until_the_keymap_loads() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.reread.bindings_loaded = false;
    app.read_fault = Some(("keys.list", "busy"));
    app.reload_user_bindings();
    press_chord(&mut app, keys::Command::Undo);
    assert!(app.notices.latest().is_none());
    assert!(app.pending_action.is_none());

    let (mods, key) = chord_for(keys::Command::Undo);
    let chord = keyboard::key_chord(&WinitKey::Character(key.to_string().into()), mods).unwrap();
    app.rt
        .call(
            "keys.bind",
            json!({"chord": chord, "action": "workspace.create", "replace": true}),
        )
        .unwrap();
    app.read_fault = None;
    app.reload_user_bindings();
    assert!(app.reread.bindings_loaded);
    app.read_fault = Some(("keys.list", "busy"));
    app.reload_user_bindings();
    press_chord(&mut app, keys::Command::Undo);
    assert_eq!(
        app.call("layout.get", json!({}))["model"]["workspaces"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn an_unchanged_tab_shortcut_works_until_the_map_loads_its_removal() {
    let (mut app, _) = app_with_real_tabs(1);
    let (mods, key) = chord_for(keys::Command::NewTab);
    let chord = keyboard::key_chord(&WinitKey::Character(key.to_string().into()), mods).unwrap();
    app.rt
        .call("keys.unbind", json!({"disable_default": chord}))
        .unwrap();

    app.reread.bindings_loaded = false;
    app.user_bindings.clear();
    app.read_fault = Some(("keys.list", "busy"));
    app.reload_user_bindings();
    press_chord(&mut app, keys::Command::NewTab);
    app.refresh_layout();
    assert_eq!(
        tab_count(&app),
        2,
        "the usual shortcut works during startup"
    );

    app.read_fault = None;
    app.reload_user_bindings();
    press_chord(&mut app, keys::Command::NewTab);
    app.refresh_layout();
    assert_eq!(tab_count(&app), 2, "the loaded map disables it");
}

#[test]
fn window_shortcuts_dispatch_with_an_unread_keymap() {
    use keys::Command::*;
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.viewport_size = (1300, 820);
    app.cell = (8.0, 16.0);
    app.sync();
    app.reread.bindings_loaded = false;
    app.read_fault = Some(("keys.list", "busy"));
    app.user_bindings.clear();

    let mut larger = app.font_size;
    for command in [
        ClosePane,
        FontLarger,
        FontSmaller,
        FontLarger,
        FontReset,
        NewTab,
        Find,
        OpenSettings,
    ] {
        let tabs = tab_count(&app);
        let font = app.font_size;
        press_chord(&mut app, command);
        app.refresh_layout();
        match command {
            FontLarger => {
                assert!(app.font_size > font);
                larger = app.font_size;
            }
            FontSmaller => assert!(app.font_size < font),
            FontReset => assert!(app.font_size < larger),
            NewTab => assert_eq!(tab_count(&app), tabs + 1),
            ClosePane => {
                assert!(
                    app.strip.is_some(),
                    "Close Pane asks about the running program"
                );
                press_named(&mut app, NamedKey::Escape);
                assert_eq!(tab_count(&app), tabs);
            }
            Find => {
                assert!(app.overlay == Overlay::Find);
                app.close_find();
            }
            OpenSettings => assert!(app.settings_open()),
            _ => unreachable!(),
        }
        assert!(!app.reread.bindings_loaded);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn command_n_and_q_work_with_an_unread_keymap() {
    let (mut app, _) = super::quit_tests::app_with(0, 1, None);
    app.snapshot_mode = true;
    app.reread.bindings_loaded = false;
    app.read_fault = Some(("keys.list", "busy"));
    app.user_bindings.clear();

    let workspace = app.workspace.clone();
    press_char(&mut app, ModifiersState::SUPER, "n");
    assert_ne!(app.workspace, workspace);
    assert!(!app.reread.bindings_loaded);

    app.rt
        .call(
            "settings.set",
            json!({"key":"quit.behavior","value":"keep"}),
        )
        .unwrap();
    press_char(&mut app, ModifiersState::SUPER, "q");
    assert!(app.close_window);
}

#[test]
fn p08_page_keys_can_be_claimed_by_a_custom_binding() {
    for (key, suffix) in [
        (NamedKey::PageUp, "pageup"),
        (NamedKey::PageDown, "pagedown"),
    ] {
        let mut app = App::with_runtime(None, Runtime::new());
        app.modifiers = ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT;
        app.user_bindings = vec![json!({
            "default": false,
            "chord": format!("ctrl+alt+shift+{suffix}"),
            "action": "workspace.create"
        })];
        assert!(app.user_binding_claims(&WinitKey::Named(key)));
    }
}

fn tab_count(app: &App) -> usize {
    active_workspace_tabs(&app.last_layout).len()
}

fn session_count(app: &App) -> usize {
    app.call("session.list", json!({}))
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn the_new_tab_chord_adds_a_tab() {
    let (mut app, _) = app_with_real_tabs(1);
    assert_eq!(tab_count(&app), 1);
    press_chord(&mut app, keys::Command::NewTab);
    app.refresh_layout();
    assert_eq!(tab_count(&app), 2);
}

#[test]
fn the_split_chords_add_one_shell_each() {
    let (mut app, _) = app_with_real_tabs(1);
    let before = session_count(&app);
    press_chord(&mut app, keys::Command::SplitRight);
    assert_eq!(session_count(&app), before + 1);
    press_chord(&mut app, keys::Command::SplitDown);
    assert_eq!(session_count(&app), before + 2);
}

#[test]
fn the_find_chord_opens_find_and_escape_closes_it_again() {
    // Find searches the focused pane, which only a window with a laid-out viewport has.
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    press_chord(&mut app, keys::Command::Find);
    assert!(app.overlay == Overlay::Find);
    app.handle_key(&input(WinitKey::Named(NamedKey::Escape), None));
    // The search is gone at once. With motion allowed the overlay animates out for 150 ms (the
    // event loop ends that); a key pressed meanwhile completes the close.
    assert!(app.find.is_none());
    if app.overlay != Overlay::None {
        assert!(
            app.popover_transition.is_some_and(|(_, opening)| !opening),
            "an overlay still shown after Escape must be closing"
        );
        app.handle_key(&input(WinitKey::Named(NamedKey::Shift), None));
    }
    assert!(app.overlay == Overlay::None);
}

#[test]
fn typed_keys_reach_the_shell_and_come_back_on_the_screen() {
    let service = Runtime::new();
    let sock = serve_for_window_tests(service);
    let mut app = window_on(&sock);
    type_text(&mut app, "echo typed-$((6*7))");
    app.handle_key(&input(WinitKey::Named(NamedKey::Enter), Some("\r")));
    render_until(&mut app, "typed-42");
}

/// The modifiers of the palette leader: Command+Shift on macOS, Ctrl+Shift elsewhere.
fn palette_leader() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER | ModifiersState::SHIFT
    } else {
        ModifiersState::CONTROL | ModifiersState::SHIFT
    }
}

fn press(app: &mut App, mods: ModifiersState, key: WinitKey) {
    app.modifiers = mods;
    app.handle_key(&input(key.clone(), None));
    app.modifiers = ModifiersState::empty();
}

fn press_named(app: &mut App, key: NamedKey) {
    press(app, ModifiersState::empty(), WinitKey::Named(key));
}

fn press_char(app: &mut App, mods: ModifiersState, c: &str) {
    press(app, mods, WinitKey::Character(c.into()));
}

/// An overlay that was dismissed is gone, or animating out (the event loop ends that).
fn assert_dismissed(app: &App) {
    assert!(
        app.overlay == Overlay::None || app.popover_transition.is_some_and(|(_, opening)| !opening),
        "the overlay was not dismissed"
    );
}

#[test]
fn the_palette_leader_opens_the_overlays_and_escape_dismisses_each() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    for (letter, overlay) in [
        ("p", Overlay::Palette),
        ("s", Overlay::Sessions),
        ("a", Overlay::Attention),
        ("h", Overlay::Hints),
    ] {
        press_char(&mut app, palette_leader(), letter);
        assert!(app.overlay == overlay, "{letter} did not open its overlay");
        press_named(&mut app, NamedKey::Escape);
        assert_dismissed(&app);
        // Finish the animated close the way the next key does, before the next overlay.
        app.overlay = Overlay::None;
        app.popover_transition = None;
    }
}

#[test]
fn command_comma_opens_the_settings_sheet_and_keeps_the_tab() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let tab = app.tab.clone();
    let workspace = app.workspace.clone();
    let (mods, key) = chord_for(keys::Command::OpenSettings);
    assert_eq!(key, ',');
    press_char(&mut app, mods, ",");
    assert!(
        app.overlay == Overlay::Settings,
        "the settings sheet opened"
    );
    assert!(app.settings_sheet.is_some());
    assert_eq!((app.tab.clone(), app.workspace.clone()), (tab, workspace));
}

#[test]
fn the_search_overlay_collects_a_query_and_backspace_edits_it() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.set_overlay(Overlay::Search);
    app.query.clear();
    press_char(&mut app, ModifiersState::empty(), "a");
    press_char(&mut app, ModifiersState::empty(), "b");
    assert_eq!(app.query, "ab");
    press_named(&mut app, NamedKey::Backspace);
    assert_eq!(app.query, "a");
    press_named(&mut app, NamedKey::Escape);
    assert_dismissed(&app);
}

#[test]
fn a_pending_paste_is_sent_only_after_y_and_dropped_by_any_other_key() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let session = app.active_session().expect("a focused pane").to_owned();
    // Declined: nothing reaches the shell and the question is gone.
    app.pending_paste = Some((session.clone(), "echo denied-$((3+4))".into()));
    press_char(&mut app, ModifiersState::empty(), "n");
    assert!(app.pending_paste.is_none());
    // Accepted: the text is pasted, then Enter runs it.
    app.pending_paste = Some((session, "echo pasted-$((1+1))".into()));
    press_char(&mut app, ModifiersState::empty(), "y");
    assert!(app.pending_paste.is_none());
    app.handle_key(&input(WinitKey::Named(NamedKey::Enter), Some("\r")));
    render_until(&mut app, "pasted-2");
    let screen = screen_text_of(&app);
    assert!(
        !screen.contains("denied-7"),
        "the declined paste must never run:\n{screen}"
    );
}

#[test]
fn a_risky_paste_is_a_persistent_prompt_that_cancels_by_default_and_by_click() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let session = app.active_session().expect("a focused pane").to_owned();
    let risky = json!({"sent":false,"needs_confirm":true,"reasons":["more than one line"]});
    assert!(!app.finish_paste(
        session.clone(),
        Some("echo a\necho b\n".into()),
        Ok(risky.clone())
    ));
    assert_eq!(app.overlay, Overlay::Paste);
    assert!(app.pending_paste.is_some());
    assert_eq!(
        app.paste_focus,
        super::request_layout::Target::NotNow,
        "Cancel is the default"
    );
    assert!(app.last_announcement.contains("Paste needs a check"));
    // Persistent: no notice and no timer stands in for the prompt.
    assert_eq!(app.notices.recent().count(), 0);
    assert!(app.popup_layout().is_empty());
    // Enter on the default cancels; nothing is pasted.
    press_named(&mut app, NamedKey::Enter);
    assert!(app.pending_paste.is_none() && app.paste_summary.is_none());
    assert_dismissed(&app);
    // A click on Cancel does the same.
    assert!(!app.finish_paste(session, Some("echo a\necho b\n".into()), Ok(risky)));
    let [_, _, w, h] = app.geometry().viewport;
    let laid =
        super::paste_card::lay_out(app.paste_summary.as_ref().unwrap(), app.paste_focus, (w, h));
    let cancel = laid
        .hits
        .iter()
        .find(|x| x.target == super::request_layout::Target::NotNow)
        .unwrap()
        .rect;
    app.move_pointer((f64::from(cancel[0] + 4.0), f64::from(cancel[1] + 4.0)));
    app.paste_click();
    assert!(app.pending_paste.is_none());
}

fn palette_chord() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER | ModifiersState::SHIFT
    } else {
        ModifiersState::CONTROL | ModifiersState::SHIFT
    }
}

#[test]
fn a_shortcut_that_replaces_the_paste_prompt_cancels_the_paste_and_a_later_y_pastes_nothing() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let session = app.active_session().expect("a focused pane").to_owned();
    let risky = json!({"sent":false,"needs_confirm":true,"reasons":["more than one line"]});
    app.finish_paste(
        session,
        Some("echo ran-by-mistake\necho b\n".into()),
        Ok(risky),
    );
    assert_eq!(app.overlay, Overlay::Paste);
    // The shortcut that opens pending requests, pressed while the prompt is up.
    press_char(&mut app, palette_chord(), "a");
    assert!(app.pending_paste.is_none() && app.paste_summary.is_none());
    press_char(&mut app, ModifiersState::empty(), "y");
    let screen = screen_text_of(&app);
    assert!(!screen.contains("ran-by-mistake"), "{screen}");
}

#[test]
fn the_newest_popup_is_dismissed_from_the_keyboard_and_the_chord_passes_on_when_none_is_up() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.fail("pane.focus", "not_found", "first problem");
    app.fail("pane.focus", "not_found", "second problem");
    assert_eq!(app.popup_layout().len(), 2);
    press(
        &mut app,
        palette_chord(),
        WinitKey::Named(NamedKey::Backspace),
    );
    let left = app.popup_layout();
    assert_eq!(left.len(), 1, "the newest went (listed first)");
    assert!(
        left[0].rows.join(" ").contains("irst"),
        "{:?}",
        left[0].rows
    );
    press(
        &mut app,
        palette_chord(),
        WinitKey::Named(NamedKey::Backspace),
    );
    assert!(app.popup_layout().is_empty());
    // The record stays in the notification centre.
    assert_eq!(app.notices.recent().count(), 2);
}

#[test]
fn the_workspace_chords_do_not_dismiss_a_popup_on_either_platform() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.fail("pane.focus", "not_found", "a problem");
    // The leader is Command on macOS and Ctrl+Shift elsewhere; leader+"." is next workspace.
    let leader = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL | ModifiersState::SHIFT
    };
    press_char(&mut app, leader, ".");
    // On macOS ⌘, opens Settings; leader+"," is previous workspace only elsewhere.
    if !cfg!(target_os = "macos") {
        press_char(&mut app, leader, ",");
    }
    assert_eq!(app.popup_layout().len(), 1, "a workspace chord left it up");
    // Backspace alone, or with only part of the chord, leaves it too.
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Named(NamedKey::Backspace),
    );
    press(
        &mut app,
        ModifiersState::SHIFT,
        WinitKey::Named(NamedKey::Backspace),
    );
    assert_eq!(app.popup_layout().len(), 1);
    press(
        &mut app,
        palette_chord(),
        WinitKey::Named(NamedKey::Backspace),
    );
    assert!(app.popup_layout().is_empty());
}

#[test]
fn a_user_key_sequence_runs_its_action_and_escape_cancels_a_started_one() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.user_bindings = vec![
        json!({"default":false,"chord":"ctrl+alt+k","action":"workspace.create","params":{"name":"Bound","focus":true}}),
        json!({"default":false,"chord":"ctrl+alt+j ctrl+alt+l","action":"workspace.create","params":{"name":"Chained","focus":true}}),
    ];
    let chord = ModifiersState::CONTROL | ModifiersState::ALT;
    // A single-chord binding runs its action.
    press_char(&mut app, chord, "k");
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Bound");
    // The first half of a two-chord binding waits; Escape drops it without running anything.
    press_char(&mut app, chord, "j");
    assert!(app.pending_key_sequence.is_some());
    press_named(&mut app, NamedKey::Escape);
    assert!(app.pending_key_sequence.is_none());
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Bound");
    // Both halves together run the action.
    press_char(&mut app, chord, "j");
    press_char(&mut app, chord, "l");
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Chained");
}

#[test]
fn a_custom_binding_with_null_params_runs_through_the_window_flow() {
    // A binding whose params are null must still run (and be consumed, not leaked to the shell).
    // tab.create needs a workspace, which the window flow fills from the current scope.
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let before = active_workspace_tabs(&app.last_layout).len();
    app.user_bindings =
        vec![json!({"default":false,"chord":"ctrl+alt+k","action":"tab.create","params":null})];
    press_char(&mut app, ModifiersState::CONTROL | ModifiersState::ALT, "k");
    app.refresh_layout();
    assert_eq!(
        active_workspace_tabs(&app.last_layout).len(),
        before + 1,
        "the null-params binding created a tab instead of leaking the key"
    );
}

#[test]
fn a_custom_binding_has_the_scope_it_declares_filled_in() {
    // pane.focus_directional requires a pane; a binding that gives only the direction must have
    // the focused pane filled from the window's scope, or it would fail with invalid_params.
    let (mut app, _) = app_with_real_tabs(1);
    let right = app.focused.clone();
    app.action("pane.split", json!({"pane":right,"dir":"right"}));
    app.refresh_layout();
    let newly = app.focused.clone();
    assert_ne!(newly, right, "the split focused the new pane");
    app.user_bindings = vec![json!({
        "default":false,"chord":"ctrl+alt+h",
        "action":"pane.focus_directional","params":{"direction":"left"}
    })];
    app.warm_param_cache();
    press_char(&mut app, ModifiersState::CONTROL | ModifiersState::ALT, "h");
    app.refresh_layout();
    assert_eq!(
        app.focused, right,
        "focus moved left, so the binding ran with the pane filled in"
    );
}

#[test]
fn a_busy_read_keeps_settings_keybindings_hosts_and_the_inbox() {
    // A slow action holding the window connection makes UI-thread reads come back busy (#420).
    // A refresh must then keep what it has, never read "busy" as "everything at its default".
    let (mut app, _) = app_with_real_tabs(1);
    app.user_bindings = vec![json!({
        "default":false,"chord":"ctrl+alt+k","action":"workspace.create","params":{"name":"x"}
    })];
    app.conn.hosts = connections::parse_hosts(&json!([{"host_id":"h1","host":"box"}]));
    app.pending_requests = vec![json!({"id":"r1","status":"pending"})];
    app.pending_total = 1;
    app.font_size = 20.0;
    let theme = app.current_theme.clone();
    app.fail_reads = true;
    app.reload_user_bindings();
    app.refresh_hosts();
    app.refresh_pending();
    app.settings();
    assert_eq!(app.user_bindings.len(), 1, "keybindings are kept");
    assert_eq!(app.conn.hosts.len(), 1, "saved hosts are kept");
    assert_eq!(app.pending_requests.len(), 1, "the approval inbox is kept");
    assert_eq!(app.pending_total, 1);
    assert_eq!(app.font_size, 20.0, "the font is not reset to its default");
    assert_eq!(
        app.current_theme, theme,
        "the theme is not reset to its default"
    );
}

fn font_setting_of(app: &App) -> f32 {
    app.font_size
}

#[test]
fn a_shifted_symbol_runs_the_command_of_its_unshifted_key() {
    // Shift turns `=` into `+`: the key's logical value differs from its bare value, and the
    // default table is keyed by the bare one.
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let before = font_setting_of(&app);
    app.modifiers = if cfg!(target_os = "macos") {
        ModifiersState::SUPER | ModifiersState::SHIFT
    } else {
        ModifiersState::CONTROL | ModifiersState::SHIFT
    };
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("+".into()),
        bare: WinitKey::Character("=".into()),
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
    assert!(
        font_setting_of(&app) > before,
        "Shift+= did not enlarge the font"
    );
}

#[test]
fn a_held_down_user_chord_runs_its_action_once_not_on_every_repeat() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.user_bindings = vec![
        json!({"default":false,"chord":"ctrl+alt+k","action":"workspace.create","params":{"name":"Once","focus":true}}),
    ];
    let key = WinitKey::Character("k".into());
    app.modifiers = ModifiersState::CONTROL | ModifiersState::ALT;
    // An auto-repeat event is ignored by the key-sequence layer.
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key.clone(),
        text: None,
        repeat: true,
    });
    app.refresh_layout();
    assert_ne!(app.active_workspace_name(), "Once");
    // The first, non-repeat press runs it.
    app.handle_key(&input(key, None));
    app.modifiers = ModifiersState::empty();
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Once");
}

#[test]
fn typing_in_the_workspace_dropdown_filters_and_offers_create() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.last_layout = json!({"model":{"active_workspace":1,"workspaces":[
        {"id":"w1","name":"alpha","tabs":[{"id":"t1"}]},
        {"id":"w2","name":"beta","tabs":[{"id":"t2"}]},
        {"id":"w3","name":"gamma","tabs":[]}
    ]}});
    app.toggle_workspaces();
    assert_eq!(app.workspace_row_count(), 3);
    // The press the window delivers for a plain letter: a key event carrying its text.
    type_text(&mut app, "m");
    assert_eq!(app.query, "m");
    // "gamma" and "m" create row.
    assert_eq!(app.workspace_row_count(), 2);
    type_text(&mut app, "x");
    assert_eq!(app.workspace_row_count(), 1, "only the Create row is left");
    app.handle_key(&input(WinitKey::Named(NamedKey::Backspace), None));
    assert_eq!(app.query, "m");
}

#[test]
fn the_activity_chord_opens_the_activity_segment_of_the_right_panel() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.settings();
    press_chord(&mut app, keys::Command::Activity);
    assert!(app.overlay == Overlay::None);
    assert_eq!(app.panels.mode, super::panels::RightMode::Activity);
    assert!(app.panels.right_shown());
}

#[test]
fn a_mode_context_binding_is_not_matched_without_an_active_mode() {
    use super::keyboard::{KeySequenceStep, key_sequence_step};
    // The Modal shortcut style puts plain nav keys in the focus/tab/pane contexts, entered by a
    // global chord. With no mode active, those plain keys must not match, or they are swallowed in
    // every terminal (h/j/k/l/Escape unusable). Global bindings (e.g. the Prefix style) still fire.
    let bindings = vec![
        json!({"default":false,"chord":"h","action":"pane.focus_directional","params":{"dir":"left"},"context":"focus"}),
        json!({"default":false,"chord":"ctrl+b c","action":"tab.create","params":null,"context":"global"}),
        json!({"default":false,"chord":"ctrl+alt+k","action":"workspace.create","params":{"name":"x"},"context":"global"}),
    ];
    assert!(matches!(
        key_sequence_step(&bindings, "h"),
        KeySequenceStep::None
    ));
    assert!(matches!(
        key_sequence_step(&bindings, "ctrl+b"),
        KeySequenceStep::Prefix(_)
    ));
    assert!(matches!(
        key_sequence_step(&bindings, "ctrl+alt+k"),
        KeySequenceStep::Exact(_)
    ));
}
