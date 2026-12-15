//! Keyboard policy through [`App::handle_key`]: real key presses in, observable window and
//! service state out. Chords come from the default key table, so the tests hold on every platform.

use super::keyboard::KeyInput;
use super::ui_tests::{app_with_real_tabs, render_until, serve_for_window_tests, window_on};
use super::*;

const BASE_KEYS: &str = "abcdefghijklmnopqrstuvwxyz0123456789[]\\=-";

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
