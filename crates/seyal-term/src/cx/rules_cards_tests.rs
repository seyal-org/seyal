//! The two cards: saved first, and a button that moved by itself waits (`app::rules`).

use super::*;

/// The panel of orders-db with a port typed that cannot be saved.
fn half_typed() -> App {
    let mut app = app_at(1488, stub(), manage());
    crate::app::cx::view::tests::select_host(&mut app, "h1");
    app.cx.panel.drafts.set(
        "h1",
        crate::app::cx::panel::fields::Field::Port,
        "70000".into(),
    );
    app
}

#[test]
fn install_key_does_not_open_or_run_over_a_field_that_cannot_be_saved() {
    let mut app = half_typed();
    app.cx_card(Card::InstallKey {
        host_id: "h1".into(),
        key: Some("/k/id".into()),
    });
    assert!(app.cx.sheets.install.is_none());
    assert!(acted(&app).is_empty(), "{:?}", acted(&app));
}

#[test]
fn the_button_an_answer_moves_the_keyboard_to_waits() {
    for key in [NamedKey::Enter, NamedKey::Space] {
        let mut app = app_at(1488, stub(), manage());
        crate::app::cx::view::tests::select_host(&mut app, "h1");
        app.cx_card(Card::Test {
            host_id: "h1".into(),
        });
        app.cx_answered("host.check", &check_reply(None, "fine"));
        named(&mut app, key);
        assert!(
            sent_named(&app, "remote.open_session").is_empty(),
            "{key:?}"
        );
        assert_eq!(app.overlay, Overlay::ConnectionsView);
    }
}
