//! The prefix in the window (I10.5, I10.6, I10.8): a real shell in a throwaway service.

use super::*;
use crate::app::ui_tests::{render_until, screen_text_of, serve_for_window_tests, window_on};
use keyboard::KeyInput;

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
