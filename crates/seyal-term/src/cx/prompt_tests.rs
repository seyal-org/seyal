//! While an `ssh` asks a question in a saved host's pane, the window shows nothing of its own:
//! Core's row has no `ended`, and the pane keeps its keys.

use super::*;

#[test]
fn a_pane_that_asks_has_no_card_and_keeps_its_keys() {
    let (mut app, host) = window();
    for words in [
        "deploy@box password: ",
        "Enter passphrase for key '/k': ",
        "(yes/no/[fingerprint])? ",
        "Verification code: ",
    ] {
        let session = app.views[0].session.clone();
        app.rt
            .call(
                "session.type_text",
                json!({"session": session, "text": words}),
            )
            .expect("on the screen");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let read = app.call("session.read", json!({"session": session}));
            if read.to_string().contains(words.trim_end()) {
                break;
            }
            assert!(
                std::time::Instant::now() < end,
                "{words} never shown: {read}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.sync();
        set_row(
            &mut app,
            json!({"host": "me@gpu-box.example",
                "saved_host": {"id": host, "label": "gpu-box"}}),
        );
        app.recovery_refresh();
        assert_eq!(card(&app), None, "{words}");
        assert!(
            app.recovery_accessible()
                .is_none_or(|p| p.rows.iter().all(|r| !r.1.contains(", button"))),
            "{words}"
        );
        assert!(
            !app.recovery_key(&WinitKey::Named(NamedKey::Enter)),
            "{words}"
        );
        assert!(app.notices.latest().is_none(), "{words}");
    }
    assert!(asked(&app).is_empty(), "{:?}", asked(&app));
}
