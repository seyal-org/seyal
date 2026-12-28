//! Nothing connects, tests or goes anywhere from a host while an edit of it is unsaved: the
//! edit is saved first, and a refused one stops it.

use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::*;

/// What runs something on a host, in the order asked, among the edits.
fn order(app: &App) -> Vec<String> {
    const RUNS: [&str; 5] = [
        "host.edit",
        "remote.open_session",
        "host.check",
        "forward.open",
        "host.connect",
    ];
    sent(app)
        .iter()
        .map(|(name, _)| name.clone())
        .filter(|name| RUNS.contains(&name.as_str()))
        .collect()
}

fn key_with(app: &mut App, mods: ModifiersState) {
    press_key(app, mods, WinitKey::Named(NamedKey::Enter), None);
}

#[test]
fn every_way_to_connect_saves_what_is_typed_first() {
    let typed = [
        (Field::Port, "2200"),
        (Field::User, "root"),
        (Field::Address, "new.example"),
    ];
    for (field, text) in typed {
        for how in ["primary", "alt", "click", "test"] {
            let mut app = on(stub(), "h1");
            retype(&mut app, field, text);
            match how {
                "primary" => key_with(&mut app, primary_mod()),
                "alt" => key_with(&mut app, ModifiersState::ALT),
                "click" => press(&mut app, Stop::Primary),
                _ => press(&mut app, Stop::Test),
            }
            let ran = order(&app);
            assert_eq!(
                ran.first().map(String::as_str),
                Some("host.edit"),
                "{field:?} {how}: {ran:?}"
            );
            assert_eq!(
                ran.iter().filter(|n| *n == "host.edit").count(),
                1,
                "{ran:?}"
            );
        }
    }
}

#[test]
fn a_refused_or_invalid_edit_stops_it_and_keeps_the_field() {
    let refusing = || {
        let mut stub = stub();
        stub.replies.insert(
            "host.edit".into(),
            Err(ErrorBody::new("invalid_params", "invalid host")),
        );
        stub
    };
    for (field, text) in [(Field::Port, "70000"), (Field::Address, "a.example")] {
        for how in ["primary", "alt", "click", "test", "list"] {
            let mut app = on(
                if field == Field::Port {
                    self::stub()
                } else {
                    refusing()
                },
                "h1",
            );
            retype(&mut app, field, text);
            match how {
                "primary" => key_with(&mut app, primary_mod()),
                "alt" => key_with(&mut app, ModifiersState::ALT),
                "click" => press(&mut app, Stop::Primary),
                "test" => press(&mut app, Stop::Test),
                // The list's own row, the draft left behind.
                _ => {
                    select_host(&mut app, "h2");
                    select_host(&mut app, "h1");
                    key_with(&mut app, primary_mod());
                }
            }
            let ran = order(&app);
            assert!(
                ran.iter().all(|n| n == "host.edit"),
                "{field:?} {how}: {ran:?}"
            );
            assert_eq!(app.overlay, Overlay::ConnectionsView, "{how}");
            assert_eq!(app.cx.panel.stop, Stop::Field(field), "{how}");
            assert!(app.cx.panel.drafts.of_host("h1"), "{how}");
        }
    }
}

/// From outside the panel: the draft is still refused, so the panel comes up at it.
#[test]
fn a_refused_edit_stops_a_connect_from_quick_connect_too() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::Port, "70000");
    named(&mut app, NamedKey::Tab);
    app.cx_close();
    crate::app::cx::quick::open_host_in_tab(&mut app, "h1");
    assert!(
        order(&app).iter().all(|n| n == "host.edit"),
        "{:?}",
        order(&app)
    );
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    assert_eq!(app.cx.panel.stop, Stop::Field(Field::Port));
}
