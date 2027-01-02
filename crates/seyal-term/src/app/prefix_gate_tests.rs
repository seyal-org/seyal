//! The prefix in the window (I10.5, I10.6, I10.8): a real shell in a throwaway service.

use super::*;
use crate::app::ui_tests::{render_until, screen_text_of, serve_for_window_tests, window_on};
use keyboard::KeyInput;

pub(super) fn press(app: &mut App, mods: ModifiersState, key: WinitKey) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn press_ctrl(app: &mut App, c: &str) {
    press(app, ModifiersState::CONTROL, WinitKey::Character(c.into()));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let key = WinitKey::Character(c.to_string().into());
        app.modifiers = ModifiersState::empty();
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: Some(c.to_string()),
            repeat: false,
        });
    }
}

fn prefix_app() -> App {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.user_bindings = vec![
        json!({"default":false,"chord":"ctrl+b c","action":"workspace.create","params":{"name":"Made","focus":true}}),
        json!({"default":false,"chord":"ctrl+b %","action":"workspace.create","params":{"name":"Percent","focus":true}}),
    ];
    crate::app::keys::prefix::remember(&json!({"prefixes": ["ctrl+b"], "sequence_timeout_ms": 0}));
    app
}

#[test]
fn a_key_nothing_is_bound_to_is_not_typed_into_the_shell() {
    let mut app = prefix_app();
    press_ctrl(&mut app, "b");
    assert!(app.pending_key_sequence.is_some(), "the window waits");
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Character("q".into()),
    );
    assert!(app.pending_key_sequence.is_none());
    assert!(
        app.result
            .as_ref()
            .is_some_and(|(t, _)| t.contains("not bound"))
    );
    type_text(&mut app, "echo MARK");
    render_until(&mut app, "echo MARK");
    let screen = screen_text_of(&app);
    assert!(
        !screen.contains("qecho MARK"),
        "the unbound key leaked:\n{screen}"
    );
}

#[test]
fn the_window_waits_for_the_next_key_however_long_it_takes() {
    let mut app = prefix_app();
    press_ctrl(&mut app, "b");
    let (_, at) = app.pending_key_sequence.clone().unwrap();
    app.pending_key_sequence = Some(("ctrl+b".into(), at - Duration::from_secs(3600)));
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Character("c".into()),
    );
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Made");
}

#[test]
fn the_keys_that_can_follow_show_after_half_a_second_and_escape_cancels() {
    let mut app = prefix_app();
    press_ctrl(&mut app, "b");
    app.prefix_hint(Instant::now());
    assert!(
        app.result
            .as_ref()
            .is_some_and(|(t, _)| !t.starts_with("Next: ")),
        "only the short waiting line shows at once"
    );
    let (p, at) = app.pending_key_sequence.clone().unwrap();
    app.pending_key_sequence = Some((p, at - Duration::from_millis(600)));
    app.prefix_hint(Instant::now());
    let text = app.result.clone().unwrap().0;
    assert!(
        text.starts_with("Next: ") && text.contains("c workspace create"),
        "{text}"
    );
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Named(NamedKey::Escape),
    );
    app.prefix_hint(Instant::now());
    assert!(app.pending_key_sequence.is_none() && app.result.is_none());
}

#[test]
fn a_symbol_typed_with_shift_finds_its_binding() {
    let mut app = prefix_app();
    press_ctrl(&mut app, "b");
    // The window reports `%` with Shift held; the binding is written `ctrl+b %`.
    press(
        &mut app,
        ModifiersState::SHIFT,
        WinitKey::Character("%".into()),
    );
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Percent");
}

fn enter(app: &mut App) {
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(NamedKey::Enter),
        bare: WinitKey::Named(NamedKey::Enter),
        text: Some("\r".into()),
        repeat: false,
    });
}

#[test]
fn the_prefix_pressed_twice_reaches_the_program() {
    let mut app = prefix_app();
    type_text(&mut app, "cat");
    enter(&mut app);
    render_until(&mut app, "cat");
    std::thread::sleep(Duration::from_millis(500));
    press_ctrl(&mut app, "b");
    press_ctrl(&mut app, "b");
    assert!(app.pending_key_sequence.is_none());
    render_until(&mut app, "^B");
    assert_eq!(screen_text_of(&app).matches("^B").count(), 1);
}

#[test]
fn a_pane_running_a_listed_program_keeps_the_prefix() {
    let mut app = prefix_app();
    app.call(
        "settings.set",
        json!({"key": "keys.prefix_programs", "value": "cat"}),
    );
    type_text(&mut app, "cat");
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(NamedKey::Enter),
        bare: WinitKey::Named(NamedKey::Enter),
        text: Some("\r".into()),
        repeat: false,
    });
    render_until(&mut app, "cat");
    // Wait until cat is in front of the shell.
    let end = Instant::now() + Duration::from_secs(10);
    let mut kept = false;
    while Instant::now() < end && !kept {
        press_ctrl(&mut app, "b");
        kept = app.pending_key_sequence.is_none();
        if !kept {
            press(
                &mut app,
                ModifiersState::empty(),
                WinitKey::Named(NamedKey::Escape),
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    assert!(kept, "the prefix went to the program");
    render_until(&mut app, "^B");
}

use super::Interrupt;

fn waiting() -> App {
    let mut app = prefix_app();
    press_ctrl(&mut app, "b");
    assert!(app.pending_key_sequence.is_some(), "the window waits");
    app
}

fn the_wait_is_over_and_a_later_letter_does_nothing(mut app: App) {
    assert!(app.pending_key_sequence.is_none(), "the wait ended");
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Character("c".into()),
    );
    app.refresh_layout();
    assert_ne!(
        app.active_workspace_name(),
        "Made",
        "the letter after a long pause ran nothing"
    );
}

#[test]
fn a_click_ends_the_wait() {
    let mut app = waiting();
    app.prefix_interrupt(Interrupt::Click);
    the_wait_is_over_and_a_later_letter_does_nothing(app);
}

#[test]
fn losing_focus_ends_the_wait() {
    let mut app = waiting();
    app.prefix_interrupt(Interrupt::FocusLost);
    the_wait_is_over_and_a_later_letter_does_nothing(app);
}

#[test]
fn a_paste_ends_the_wait() {
    let mut app = waiting();
    let pasted = app.prefix_interrupt(Interrupt::Key {
        repeat: false,
        chord: Some("cmd+v".into()),
        clipboard: true,
    });
    assert!(!pasted, "the paste itself goes on");
    the_wait_is_over_and_a_later_letter_does_nothing(app);
}

#[test]
fn one_composed_character_is_the_next_key_and_longer_text_is_typed_not_swallowed() {
    let mut app = waiting();
    assert!(
        app.prefix_interrupt(Interrupt::Text("c".into())),
        "a single composed character is the key after the prefix"
    );
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Made");
    let mut app = waiting();
    assert!(
        !app.prefix_interrupt(Interrupt::Text("hello".into())),
        "longer text is typed as usual"
    );
    the_wait_is_over_and_a_later_letter_does_nothing(app);
    let mut idle = prefix_app();
    assert!(!idle.prefix_interrupt(Interrupt::Text("x".into())));
}

#[test]
fn a_paste_from_the_menu_or_a_dropped_file_ends_the_wait() {
    let mut app = waiting();
    app.handle_paste();
    the_wait_is_over_and_a_later_letter_does_nothing(app);
    let mut app = waiting();
    app.dropped_file(std::path::Path::new("/nonexistent/file.txt"));
    the_wait_is_over_and_a_later_letter_does_nothing(app);
}

#[test]
fn an_overlay_or_a_card_ends_the_wait() {
    let mut app = waiting();
    app.set_overlay(Overlay::Palette);
    app.prefix_hint(Instant::now());
    app.set_overlay(Overlay::None);
    the_wait_is_over_and_a_later_letter_does_nothing(app);
}

#[test]
fn a_change_of_pane_or_tab_ends_the_wait() {
    let mut app = waiting();
    app.focused = "another-pane".into();
    app.prefix_hint(Instant::now());
    the_wait_is_over_and_a_later_letter_does_nothing(app);
}

#[test]
fn the_repeats_of_a_swallowed_key_are_swallowed_too() {
    let mut app = waiting();
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Character("q".into()),
    );
    let repeat = |app: &mut App, c: &str| {
        app.prefix_interrupt(Interrupt::Key {
            repeat: true,
            chord: Some(c.into()),
            clipboard: false,
        })
    };
    assert!(repeat(&mut app, "q"), "holding q does not type qqq");
    assert!(!repeat(&mut app, "w"), "another held key is not affected");
    assert!(!app.prefix_interrupt(Interrupt::Key {
        repeat: false,
        chord: Some("a".into()),
        clipboard: false
    }));
    assert!(
        !repeat(&mut app, "q"),
        "a new key press ends the swallowing"
    );
}

#[test]
fn a_setting_changed_in_an_open_window_counts_at_the_next_prefix() {
    let mut app = prefix_app();
    app.call(
        "settings.set",
        json!({"key": "keys.sequence_timeout_ms", "value": 200}),
    );
    press_ctrl(&mut app, "b");
    let (_, at) = app.pending_key_sequence.clone().unwrap();
    assert!(crate::app::keys::prefix::expired(
        at,
        at + Duration::from_millis(300)
    ));
    assert!(!crate::app::keys::prefix::expired(
        at,
        at + Duration::from_millis(100)
    ));
    app.call(
        "settings.set",
        json!({"key": "keys.sequence_timeout_ms", "value": 0}),
    );
}

#[test]
fn a_digit_typed_with_shift_on_a_layout_that_needs_it_finds_its_binding() {
    let mut app = prefix_app();
    app.user_bindings.push(json!({"default":false,"chord":"ctrl+b 1","action":"workspace.create","params":{"name":"One","focus":true}}));
    press_ctrl(&mut app, "b");
    press(
        &mut app,
        ModifiersState::SHIFT,
        WinitKey::Character("1".into()),
    );
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "One");
}

#[test]
fn a_pane_started_directly_as_the_listed_program_keeps_the_prefix() {
    let mut app = prefix_app();
    app.call(
        "settings.set",
        json!({"key": "keys.prefix_programs", "value": "cat"}),
    );
    app.refresh_layout();
    let ws = app.workspace.clone();
    let made = app.call(
        "tab.create",
        json!({"workspace": ws, "name": "direct", "argv": ["/bin/cat"]}),
    );
    let tab = made["tab"].as_str().expect("a tab").to_owned();
    app.call("tab.activate", json!({"tab": tab}));
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    let mut kept = false;
    while Instant::now() < end && !kept {
        press_ctrl(&mut app, "b");
        kept = app.pending_key_sequence.is_none();
        if !kept {
            press(
                &mut app,
                ModifiersState::empty(),
                WinitKey::Named(NamedKey::Escape),
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    assert!(kept, "the prefix went to a pane that started as cat");
}
