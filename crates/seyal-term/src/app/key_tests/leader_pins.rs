//! Characterisation of the window chords that are not in the command table: the leader and
//! palette-leader chords, window mode, copy mode and the Sessions list. They pin what the window
//! does with a chord (and with near misses), so the chords can move to the key table unchanged.
//! The chords that depend on Command are macOS-only here; the table tests in `keys` cover the
//! other platform's modifiers as data.

use super::*;

/// The palette leader: Command+Shift on macOS, Ctrl+Shift elsewhere.
fn pl() -> ModifiersState {
    palette_leader()
}

/// The leader: Command on macOS, Ctrl+Shift elsewhere.
#[cfg(target_os = "macos")]
fn leader() -> ModifiersState {
    ModifiersState::SUPER
}

#[cfg(target_os = "macos")]
fn two_panes() -> App {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    press_chord(&mut app, keys::Command::SplitRight);
    app.refresh_layout();
    app
}

fn close_overlay(app: &mut App) {
    app.overlay = Overlay::None;
    app.popover_transition = None;
}

#[test]
fn the_palette_leader_ignores_an_extra_alt_and_an_extra_ctrl() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    for extra in [
        ModifiersState::ALT,
        ModifiersState::CONTROL,
        ModifiersState::ALT | ModifiersState::CONTROL,
    ] {
        for (letter, overlay) in [
            ("p", Overlay::Palette),
            ("s", Overlay::Sessions),
            ("a", Overlay::Attention),
            ("h", Overlay::Hints),
            ("P", Overlay::Palette),
        ] {
            press_char(&mut app, pl() | extra, letter);
            assert!(app.overlay == overlay, "{letter} with {extra:?}");
            close_overlay(&mut app);
        }
    }
}

#[test]
fn the_palette_leader_chords_need_the_whole_leader() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let partial = if cfg!(target_os = "macos") {
        ModifiersState::SHIFT
    } else {
        ModifiersState::CONTROL
    };
    for letter in ["p", "s", "a", "h"] {
        press_char(&mut app, partial, letter);
        assert!(app.overlay == Overlay::None, "{letter} with {partial:?}");
        press_char(&mut app, ModifiersState::empty(), letter);
        assert!(app.overlay == Overlay::None, "plain {letter}");
        close_overlay(&mut app);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn command_alone_is_not_the_palette_leader() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    for letter in ["p", "s", "a", "h"] {
        press_char(&mut app, ModifiersState::SUPER, letter);
        assert!(app.overlay != Overlay::Palette || letter != "p", "{letter}");
        assert!(
            !matches!(app.overlay, Overlay::Hints | Overlay::Attention),
            "{letter}"
        );
        close_overlay(&mut app);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn command_z_zooms_and_extra_alt_still_zooms_but_shift_does_not() {
    let mut app = two_panes();
    let focused = app.focused.clone();
    assert!(!app.zoomed(&focused));
    press_char(&mut app, leader(), "z");
    app.refresh_layout();
    assert!(app.zoomed(&focused), "Command+Z");
    press_char(&mut app, leader() | ModifiersState::ALT, "z");
    app.refresh_layout();
    assert!(!app.zoomed(&focused), "Command+Option+Z toggles back");
    press_char(&mut app, leader() | ModifiersState::SHIFT, "z");
    app.refresh_layout();
    assert!(!app.zoomed(&focused), "Command+Shift+Z is not the leader");
    press_char(&mut app, ModifiersState::empty(), "z");
    assert!(!app.zoomed(&focused));
}

#[cfg(target_os = "macos")]
#[test]
fn command_s_splits_down_and_command_shift_s_opens_sessions_instead() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let before = session_count(&app);
    press_char(&mut app, leader(), "s");
    assert_eq!(session_count(&app), before + 1);
    press_char(&mut app, leader() | ModifiersState::SHIFT, "s");
    assert_eq!(session_count(&app), before + 1);
    assert!(app.overlay == Overlay::Sessions);
}

#[cfg(target_os = "macos")]
#[test]
fn command_n_makes_a_workspace_and_command_d_plus_h_l_move_focus() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    let count = |app: &App| {
        app.last_layout["model"]["workspaces"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let before = count(&app);
    press_char(&mut app, leader(), "n");
    app.refresh_layout();
    assert_eq!(count(&app), before + 1);

    let mut app = two_panes();
    let right = app.focused.clone();
    press_char(&mut app, leader(), "h");
    app.refresh_layout();
    let left = app.focused.clone();
    assert_ne!(left, right, "Command+H focuses the pane to the left");
    press_char(&mut app, leader(), "l");
    app.refresh_layout();
    assert_eq!(
        app.focused, right,
        "Command+L focuses the pane to the right"
    );
    press_char(&mut app, leader() | ModifiersState::ALT, "h");
    app.refresh_layout();
    assert_eq!(app.focused, left, "an extra Option changes nothing");
    press_char(&mut app, leader() | ModifiersState::SHIFT, "l");
    app.refresh_layout();
    assert_eq!(app.focused, left, "an extra Shift is no longer the leader");
}

#[cfg(target_os = "macos")]
#[test]
fn the_arrows_move_focus_but_command_left_and_right_belong_to_the_program() {
    let mut app = two_panes();
    let right = app.focused.clone();
    press(
        &mut app,
        leader() | ModifiersState::ALT,
        WinitKey::Named(NamedKey::ArrowLeft),
    );
    app.refresh_layout();
    assert_ne!(app.focused, right, "Command+Option+Left moves focus");
    let left = app.focused.clone();
    press(&mut app, leader(), WinitKey::Named(NamedKey::ArrowRight));
    app.refresh_layout();
    assert_eq!(app.focused, left, "Command+Right does not move focus");
    press(
        &mut app,
        leader() | ModifiersState::ALT,
        WinitKey::Named(NamedKey::ArrowRight),
    );
    app.refresh_layout();
    assert_eq!(app.focused, right);
}

#[cfg(target_os = "macos")]
#[test]
fn command_page_keys_change_tab_and_command_home_end_change_workspace() {
    let (mut app, tabs) = app_with_real_tabs(3);
    app.refresh_layout();
    let first = app.tab.clone();
    press(&mut app, leader(), WinitKey::Named(NamedKey::PageDown));
    app.refresh_layout();
    let second = app.tab.clone();
    assert_ne!(first, second, "Command+PageDown is the next tab");
    assert!(tabs.contains(&second));
    press(&mut app, leader(), WinitKey::Named(NamedKey::PageUp));
    app.refresh_layout();
    assert_eq!(app.tab, first, "Command+PageUp is the previous tab");
    let workspace = app.workspace.clone();
    press(&mut app, leader(), WinitKey::Named(NamedKey::End));
    press(&mut app, leader(), WinitKey::Named(NamedKey::Home));
    app.refresh_layout();
    assert_eq!(app.workspace, workspace, "one workspace: End then Home");
}

#[cfg(target_os = "macos")]
#[test]
fn command_slash_and_question_mark_open_search_and_the_keymap() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    press_char(&mut app, leader(), "/");
    assert!(app.overlay == Overlay::Search);
    close_overlay(&mut app);
    press_char(&mut app, leader(), "?");
    assert!(app.overlay == Overlay::Keymap);
}

#[cfg(target_os = "macos")]
#[test]
fn the_leader_letters_that_open_a_palette_form_open_it() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    // What each letter does today. Command+C and Command+V are the clipboard's, ahead of the
    // leader; "+" and "q" start an action whose form is not shown in this window.
    for (letter, palette) in [
        ("m", true),
        ("c", false),
        ("x", true),
        ("v", false),
        ("+", false),
        ("q", false),
        ("i", true),
        ("a", true),
    ] {
        close_overlay(&mut app);
        press_char(&mut app, leader(), letter);
        assert_eq!(app.overlay == Overlay::Palette, palette, "{letter}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn command_y_starts_copy_mode_and_its_keys_stay_in_it_until_y_or_escape() {
    let mut app = two_panes();
    assert!(!app.copy_mode);
    press_char(&mut app, leader(), "y");
    assert!(app.copy_mode, "Command+Y enters copy mode");
    assert!(!app.copy_sessions.is_empty());
    press_char(&mut app, ModifiersState::empty(), "v");
    assert!(app.copy_mode, "v starts a selection and stays");
    press_char(&mut app, ModifiersState::empty(), "J");
    assert!(app.copy_mode, "a motion stays, any case");
    press_char(&mut app, ModifiersState::empty(), "q");
    assert!(app.copy_mode, "an unbound key is consumed");
    press_named(&mut app, NamedKey::Escape);
    assert!(!app.copy_mode, "Escape leaves");
    assert!(app.copy_sessions.is_empty());
    press_char(&mut app, leader(), "y");
    assert!(app.copy_mode);
    press_named(&mut app, NamedKey::PageUp);
    assert!(app.copy_mode, "a named motion stays");
}

#[cfg(target_os = "macos")]
#[test]
fn command_tab_enters_window_mode_and_its_keys_act_then_escape_or_tab_leave() {
    let mut app = two_panes();
    press(&mut app, leader(), WinitKey::Named(NamedKey::Tab));
    assert!(app.window_mode);
    let before = session_count(&app);
    press_char(&mut app, ModifiersState::empty(), "d");
    assert_eq!(session_count(&app), before + 1, "d splits right");
    assert!(app.window_mode, "the mode stays");
    press_char(&mut app, ModifiersState::empty(), "S");
    assert_eq!(session_count(&app), before + 2, "S splits down, any case");
    let focused = app.focused.clone();
    press_char(&mut app, ModifiersState::empty(), "z");
    app.refresh_layout();
    assert!(app.zoomed(&focused), "z zooms");
    press_char(&mut app, ModifiersState::empty(), "q");
    assert!(app.window_mode, "an unbound key is consumed");
    assert_eq!(session_count(&app), before + 2);
    press_named(&mut app, NamedKey::Escape);
    assert!(!app.window_mode);
    press(&mut app, leader(), WinitKey::Named(NamedKey::Tab));
    assert!(app.window_mode);
    press_named(&mut app, NamedKey::Tab);
    assert!(!app.window_mode, "Tab leaves too");
}

#[cfg(target_os = "macos")]
#[test]
fn in_sessions_command_t_makes_a_tab_and_a_plain_letter_is_typed() {
    let (mut app, _) = app_with_real_tabs(2);
    app.refresh_layout();
    app.set_overlay(Overlay::Sessions);
    let before = tab_count(&app);
    press_char(&mut app, leader(), "t");
    app.refresh_layout();
    assert_eq!(tab_count(&app), before + 1, "Command+T");
    app.set_overlay(Overlay::Sessions);
    app.query.clear();
    press_char(&mut app, ModifiersState::empty(), "t");
    app.refresh_layout();
    assert_eq!(tab_count(&app), before + 1, "a plain t filters");
    app.set_overlay(Overlay::Sessions);
    press_char(&mut app, leader(), "n");
    app.refresh_layout();
    assert_eq!(
        tab_count(&app),
        before + 2,
        "Command+N makes a tab here too"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn command_g_and_o_are_swallowed_and_open_nothing() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    for letter in ["g", "o", "f2"] {
        press_char(&mut app, leader(), letter);
        assert!(app.overlay == Overlay::None || letter == "f2");
    }
}
