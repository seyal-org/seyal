//! Test Connection says what it found in one sentence: good, the wrong key, no answer.

use super::*;

fn said(app: &App) -> Vec<String> {
    spoken_rows(app)
}

#[test]
fn a_good_test_says_so() {
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(None, "fine"));
    assert!(
        said(&app).contains(&"Good. Seyal signed in and the host is ready.".to_owned()),
        "{:?}",
        said(&app)
    );
    assert!(page(&app).contains("Good. Seyal signed in and the host is ready."));
}

#[test]
fn a_wrong_key_names_the_key() {
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(Some(2), "Permission denied"));
    assert!(
        said(&app).contains(&"Wrong key: the host did not accept id_ed25519.".to_owned()),
        "{:?}",
        said(&app)
    );
    assert!(page(&app).contains("Wrong key: the host did not accept id_ed25519."));
}

#[test]
fn a_host_that_does_not_answer_says_so() {
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(Some(0), "timed out"));
    assert!(
        said(&app).contains(&"No answer from 10.0.4.33.".to_owned()),
        "{:?}",
        said(&app)
    );
}

#[test]
fn nothing_is_said_while_it_runs_or_when_core_failed() {
    let app = testing();
    assert!(
        !said(&app)
            .iter()
            .any(|r| r.starts_with("Good.") || r.starts_with("No answer"))
    );
    let mut app = testing();
    app.cx_answered(
        "host.check",
        &json!({"host_id": "h1", "error": {"code": "io", "message": "no"}}),
    );
    assert!(
        !said(&app)
            .iter()
            .any(|r| r.starts_with("Good.") || r.starts_with("Wrong key"))
    );
}
