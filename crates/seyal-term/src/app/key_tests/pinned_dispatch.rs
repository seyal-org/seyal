//! Second set of pins: what reaches the program, the order against a person's own bindings and
//! key repeat, and the named action behind each chord (not only the mode it leaves on). The
//! clipboard is the test stand-in, so nothing here touches the person's clipboard.

use super::*;

/// Waits for the explicit interactive shell used in the window-state tests.
fn ready(app: &mut App) {
    type_text(app, "echo RDY-$((1+1))");
    app.handle_key(&input(WinitKey::Named(NamedKey::Enter), Some("\r")));
    render_until(app, "RDY-2\n");
}

#[cfg(target_os = "macos")]
fn two() -> App {
    let mut app = shell_window();
    app.action(
        "pane.split",
        json!({"pane":app.focused,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.refresh_layout();
    ready(&mut app);
    app
}

/// Captures the exact bytes reaching a raw PTY, including the final marker.
#[cfg(target_os = "macos")]
fn bytes_after(act: impl FnOnce(&mut App)) -> Vec<u8> {
    let dir = crate::test_support::unique_dir("key-bytes");
    let output = dir.join("input");
    let mut app = program_window(json!([
        "/bin/sh",
        "-c",
        "stty raw -echo || exit; printf 'RAW-READY\\r\\n'; exec cat > \"$1\"",
        "key-bytes",
        output
    ]));
    render_until(&mut app, "RAW-READY");
    act(&mut app);
    type_text(&mut app, "END9");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let bytes = std::fs::read(&output).unwrap_or_default();
        if bytes.ends_with(b"END9") {
            return bytes;
        }
        assert!(Instant::now() < deadline, "fixture received {bytes:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn program_window(argv: Value) -> App {
    let rt = Runtime::new();
    let workspace = rt.call("workspace.create", json!({"name":"Keys"})).unwrap();
    rt.call(
        "tab.create",
        json!({"workspace":workspace["workspace"],"argv":argv}),
    )
    .unwrap();
    let sock = serve_for_window_tests(rt);
    window_on(&sock)
}

fn shell_window() -> App {
    program_window(json!(["/bin/sh", "-i"]))
}

fn fresh() -> App {
    let mut app = shell_window();
    ready(&mut app);
    app
}

#[cfg(target_os = "macos")]
const CMD: ModifiersState = ModifiersState::SUPER;

#[cfg(target_os = "macos")]
#[test]
fn command_right_reaches_the_program_as_end_of_line() {
    let bytes = bytes_after(|a| {
        press(a, CMD, WinitKey::Named(NamedKey::ArrowRight));
    });
    assert_eq!(bytes, b"\x05END9");
}

#[cfg(target_os = "macos")]
#[test]
fn the_popup_chord_with_no_popup_reaches_the_program_unchanged() {
    let bytes = bytes_after(|a| {
        assert!(a.popup_layout().is_empty());
        type_text(a, "xyz");
        press(
            a,
            CMD | ModifiersState::SHIFT,
            WinitKey::Named(NamedKey::Backspace),
        );
        assert!(a.popup_layout().is_empty());
    });
    assert_eq!(bytes, b"xyz\x7fEND9");
}

#[cfg(target_os = "macos")]
#[test]
fn without_the_chord_the_same_typed_text_stays_on_the_line() {
    // The control for the test above: the text is there when the chord is not pressed.
    assert_eq!(bytes_after(|a| type_text(a, "xyz")), b"xyzEND9");
}

#[cfg(target_os = "macos")]
fn bound_workspace(app: &mut App, chord: &str) {
    app.user_bindings = vec![json!({
        "default":false,"chord":chord,"action":"workspace.create",
        "params":{"name":"Bound","focus":true}
    })];
}

#[cfg(target_os = "macos")]
fn press_with(app: &mut App, mods: ModifiersState, c: &str, repeat: bool) {
    app.modifiers = mods;
    let mut event = input(WinitKey::Character(c.into()), None);
    event.repeat = repeat;
    app.handle_key(&event);
    app.modifiers = ModifiersState::empty();
}

#[cfg(target_os = "macos")]
#[test]
fn the_palette_leader_is_ahead_of_a_persons_own_binding() {
    let mut app = fresh();
    bound_workspace(&mut app, "cmd+shift+p");
    press_with(&mut app, CMD | ModifiersState::SHIFT, "p", false);
    app.refresh_layout();
    assert!(app.overlay == Overlay::Palette);
    assert_ne!(app.active_workspace_name(), "Bound");
}

#[cfg(target_os = "macos")]
#[test]
fn a_persons_binding_is_ahead_of_the_leader_pane_focus_and_a_held_key_skips_it() {
    let mut app = two();
    bound_workspace(&mut app, "cmd+h");
    let right = app.focused.clone();
    press_with(&mut app, CMD, "h", false);
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Bound", "the binding ran");
    // A held key never runs a binding, and reaches the leader's pane focus instead.
    let mut app = two();
    bound_workspace(&mut app, "cmd+h");
    let right = if app.focused.is_empty() {
        right
    } else {
        app.focused.clone()
    };
    press_with(&mut app, CMD, "h", true);
    app.refresh_layout();
    assert_ne!(
        app.active_workspace_name(),
        "Bound",
        "a held key ran the binding"
    );
    assert_ne!(app.focused, right, "a held key moved the focus left");
}

#[cfg(target_os = "macos")]
fn copy_state(app: &App, session: &str) -> Value {
    app.call("copymode.state", json!({"session":session}))
}

#[cfg(target_os = "macos")]
#[test]
fn copy_mode_keys_run_the_actions_they_name() {
    let mut app = program_window(json!([
        "/bin/sh",
        "-c",
        "printf '\\033[2;1Hdown\\033[HCOPY-READY'; exec cat"
    ]));
    render_until(&mut app, "COPY-READY");
    let session = app.active_session().unwrap().to_owned();
    press_char(&mut app, CMD, "y");
    assert!(app.copy_mode);
    assert_eq!(copy_state(&app, &session)["selection"], "none");
    press_named(&mut app, NamedKey::Home);
    let top = copy_state(&app, &session)["row"].as_u64().unwrap();
    press_char(&mut app, ModifiersState::empty(), "j");
    assert_eq!(copy_state(&app, &session)["row"], top + 1, "j moves down");
    press_char(&mut app, ModifiersState::empty(), "K");
    assert_eq!(
        copy_state(&app, &session)["row"],
        top,
        "k moves up, any case"
    );
    press_char(&mut app, ModifiersState::empty(), "v");
    assert_eq!(copy_state(&app, &session)["selection"], "char");
    press_char(&mut app, ModifiersState::empty(), "j");
    let state = copy_state(&app, &session);
    assert_eq!(state["row"], top + 1);
    assert_eq!(state["text"], "COPY-READY\nd");
    press_char(&mut app, ModifiersState::empty(), "V");
    assert_eq!(copy_state(&app, &session)["selection"], "char", "V is v");
    press_char(&mut app, ModifiersState::CONTROL, "v");
    assert_eq!(copy_state(&app, &session)["selection"], "rect", "Ctrl+V");
    press_char(&mut app, ModifiersState::SHIFT, "v");
    assert_eq!(copy_state(&app, &session)["selection"], "line", "Shift+V");
    press_char(
        &mut app,
        ModifiersState::CONTROL | ModifiersState::SHIFT,
        "v",
    );
    assert_eq!(
        copy_state(&app, &session)["selection"],
        "rect",
        "Ctrl beats Shift"
    );
    // Yank copies the selection and leaves copy mode.
    press_char(&mut app, ModifiersState::empty(), "j");
    let selected = copy_state(&app, &session)["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(selected, "d\n");
    crate::clipboard::RealClipboard::reset();
    press_char(&mut app, ModifiersState::empty(), "y");
    assert!(!app.copy_mode);
    assert!(
        copy_state(&app, &session)["error"].is_string(),
        "left copy mode"
    );
    assert_eq!(
        crate::clipboard::RealClipboard::peek(),
        Some(selected),
        "y copied the selection"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn command_plus_enlarges_the_font_and_command_q_asks_to_quit() {
    let mut app = fresh();
    app.reread.bindings_loaded = false;
    app.read_fault = Some(("keys.list", "busy"));
    let before = app.font_size;
    press_char(&mut app, CMD, "+");
    assert!(app.font_size > before, "Command+plus is the larger font");
    assert!(app.overlay == Overlay::None);
    // Only idle shells are open, so quitting closes the window without asking.
    press_char(&mut app, CMD | ModifiersState::SHIFT, "q");
    assert!(!app.close_window, "Command+Shift+Q is not the quit chord");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let running = app.read_running();
        if running
            .as_ref()
            .is_some_and(|r| r["idle_shells"] == 1 && quit::running_count(r) == 0)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the shell never registered as idle: {running:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    press_char(&mut app, CMD, "q");
    assert!(app.close_window, "Command+Q quits");
}

#[cfg(target_os = "macos")]
#[test]
fn command_c_copies_the_selection_and_command_v_pastes_through_the_clipboard() {
    use crate::clipboard::{Clipboard, RealClipboard};
    let mut app = fresh();
    app.reread.bindings_loaded = false;
    app.read_fault = Some(("keys.list", "busy"));
    let session = app.active_session().unwrap().to_owned();
    type_text(&mut app, "echo SELME");
    render_until(&mut app, "SELME");
    let row = (0..30)
        .find(|y| {
            app.call(
                "session.select",
                json!({"session":session,"select":{"Start":{"x":0,"y":y,"unit":"Line"}}}),
            );
            let text = app.call("session.selection", json!({"session":session}));
            text["text"]
                .as_str()
                .is_some_and(|t| t.contains("echo SELME"))
        })
        .expect("the typed line is on a terminal row");
    app.call(
        "session.select",
        json!({"session":session,"select":{"Start":{"x":0,"y":row,"unit":"Line"}}}),
    );
    RealClipboard::reset();
    press_char(&mut app, CMD | ModifiersState::SHIFT, "c");
    let copied = RealClipboard::peek().expect("Command+Shift+C copied: Shift is ignored");
    assert!(copied.contains("SELME"), "{copied:?}");
    RealClipboard::reset();
    press_char(&mut app, CMD, "c");
    assert!(RealClipboard::peek().is_some_and(|t| t.contains("SELME")));
    // Paste: the clipboard's text is typed into the program.
    RealClipboard.set_text("PASTED-1").unwrap();
    press_char(&mut app, CMD, "v");
    render_until(&mut app, "PASTED-1");
    // Command+Option+C is not the copy chord on macOS? It is: only Command is read.
    RealClipboard::reset();
    press_char(&mut app, CMD | ModifiersState::ALT, "c");
    assert!(RealClipboard::peek().is_some(), "Option does not matter");
    RealClipboard::reset();
    press_char(&mut app, ModifiersState::SHIFT, "c");
    assert!(
        RealClipboard::peek().is_none(),
        "Shift alone is not the chord"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_chords_that_act_and_go_on_send_nothing_to_the_program_on_macos() {
    for (key, overlay) in [("/", Overlay::Search), ("?", Overlay::Keymap)] {
        let bytes = bytes_after(|a| {
            press_char(a, CMD, key);
            assert!(a.overlay == overlay, "{key}");
            a.overlay = Overlay::None;
            a.popover_transition = None;
        });
        assert_eq!(bytes, b"END9", "Command+{key} is dropped after it acts");
    }
}

#[test]
fn in_settings_command_or_ctrl_without_alt_make_a_character_a_shortcut() {
    let mut seen = Vec::new();
    for (label, mods) in [
        ("plain", ModifiersState::empty()),
        ("super", ModifiersState::SUPER),
        ("ctrl", ModifiersState::CONTROL),
        ("ctrl+alt", ModifiersState::CONTROL | ModifiersState::ALT),
        ("alt", ModifiersState::ALT),
    ] {
        let mut app = fresh();
        app.open_settings(None);
        assert!(app.settings_open());
        press_char(&mut app, mods, "w");
        seen.push((label, app.settings_open()));
    }
    assert_eq!(
        seen,
        [
            ("plain", true),
            ("super", false),
            ("ctrl", false),
            ("ctrl+alt", true),
            ("alt", true)
        ],
        "W closes Settings with Command, or Ctrl without Alt, and is typed otherwise"
    );
}
