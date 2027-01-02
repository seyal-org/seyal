//! The ended card takes no key meant for the program (`app::rules`).

use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::rules;

fn handled(app: &mut App, key: WinitKey, repeat: bool) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat,
    });
}

fn reopens(app: &App) -> usize {
    let all = asked(app);
    all.iter().filter(|(n, _)| n != "host.list").count()
}

/// The person is in the middle of a command when the connection drops.
#[test]
fn keys_typed_ahead_run_nothing_on_the_card() {
    for reason in ["dropped", "no_answer", "unknown", "refused"] {
        let (mut app, host) = window();
        key(&mut app, WinitKey::Character("l".into()), Some("l"));
        ended(&mut app, &host, reason);
        // Before a frame has shown the card, and then just after one has.
        for drawn in [false, true] {
            if drawn {
                let pane = app.focused.clone();
                app.recovery_draw(&mut UiScene::default(), &pane, [0.0, 0.0, 1280.0, 720.0]);
            }
            for press in [NamedKey::Space, NamedKey::Enter, NamedKey::Tab] {
                key(&mut app, WinitKey::Named(press), Some(" "));
            }
        }
        assert_eq!(reopens(&app), 0, "{reason}: {:?}", asked(&app));
        assert!(app.overlay == Overlay::None, "{reason}");
    }
}

#[test]
fn a_card_seen_for_a_moment_with_nothing_typed_takes_return() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    on_screen(&mut app);
    // Something typed just now holds it back again.
    app.last_typed_at = Some(std::time::Instant::now());
    key(&mut app, WinitKey::Named(NamedKey::Enter), None);
    assert_eq!(reopens(&app), 0);
    on_screen(&mut app);
    key(&mut app, WinitKey::Named(NamedKey::Enter), None);
    assert_eq!(reopens(&app), 1);
}

#[test]
fn a_held_return_retries_nothing() {
    let (mut app, host) = window();
    ended(&mut app, &host, "refused");
    on_screen(&mut app);
    for _ in 0..3 {
        handled(&mut app, WinitKey::Named(NamedKey::Enter), true);
    }
    assert_eq!(reopens(&app), 0);
    // Let go and pressed again, after a moment with nothing typed.
    on_screen(&mut app);
    handled(&mut app, WinitKey::Named(NamedKey::Enter), false);
    assert_eq!(reopens(&app), 1);
}

/// Every surface that takes the window's keys is listed: a new one does not compile until it
/// is, and a held key is then kept from pressing anything on it.
#[test]
fn every_surface_is_one_a_held_key_cannot_press_on() {
    fn takes_keys(overlay: &Overlay) -> bool {
        match overlay {
            Overlay::None => false,
            Overlay::Attention => true,
            Overlay::Palette
            | Overlay::Sessions
            | Overlay::Confirm
            | Overlay::Find
            | Overlay::Paste
            | Overlay::Quit
            | Overlay::QuickConnect
            | Overlay::ChooseLayout
            | Overlay::ReviewView
            | Overlay::Keymap
            | Overlay::Search
            | Overlay::Hints
            | Overlay::Bell
            | Overlay::WorkspaceMenu
            | Overlay::Settings
            | Overlay::Workspaces => true,
        }
    }
    let (mut app, _) = window();
    for overlay in [
        Overlay::Palette,
        Overlay::ChooseLayout,
        Overlay::Keymap,
        Overlay::Search,
        Overlay::Hints,
        Overlay::Sessions,
        Overlay::Find,
        Overlay::Confirm,
        Overlay::Quit,
        Overlay::Bell,
        Overlay::Paste,
        Overlay::WorkspaceMenu,
        Overlay::Settings,
        Overlay::Workspaces,
        Overlay::QuickConnect,
        Overlay::ReviewView,
    ] {
        assert!(takes_keys(&overlay));
        app.overlay = overlay;
        assert!(app.surface_has_keys(), "{:?}", app.overlay as u8);
        for press in [NamedKey::Enter, NamedKey::Space] {
            assert!(!rules::repeats(&WinitKey::Named(press), app.modifiers));
        }
        // And nothing at all happens: the surface is as it was.
        let before = app.overlay as u8;
        handled(&mut app, WinitKey::Named(NamedKey::Enter), true);
        assert_eq!(app.overlay as u8, before);
    }
    // The Connections tab is a tab of the window: it takes the keys the same way.
    app.overlay = Overlay::None;
    app.show_connections_for_test();
    assert!(app.surface_has_keys());
    handled(&mut app, WinitKey::Named(NamedKey::Enter), true);
    assert!(app.connections_front());
}
