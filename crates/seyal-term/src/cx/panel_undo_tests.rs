//! A typed edit saves by itself and the last one can be undone.

use serde_json::json;
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::*;
use crate::app::cx::panel::SAVES;
use crate::app::cx::panel::fields::PORT_RULE;

const UNDOES: &str = " undoes it";

fn undo_chord(app: &mut App) {
    super::super::view::set_focus(app, super::super::Column::Panel);
    press_key(app, primary_mod(), WinitKey::Character("z".into()), None);
}

fn offers_undo(app: &App) -> bool {
    drawn(app).iter().any(|t| t.ends_with(UNDOES))
}

/// Core's reply to the next `host.edit` carries the revision that undoes that save.
fn next_save_undoes_at(app: &mut App, revision: u64) {
    let stub = app.cx.view.stub.as_mut().unwrap();
    stub.replies.insert(
        "host.edit".to_owned(),
        Ok(json!({"host_id": "h1", "undo_revision": revision})),
    );
}

fn undos(app: &App) -> Vec<Value> {
    sent_named(app, "edit.undo").into_iter().cloned().collect()
}

#[test]
fn the_undo_chord_runs_cores_shared_undo_at_the_revision_it_saw() {
    let mut app = on(stub(), "h1");
    assert!(says(&app, SAVES), "by itself, and nothing to undo yet");
    assert!(!offers_undo(&app));
    next_save_undoes_at(&mut app, 7);
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app)[0]["port"], json!(2222));
    assert!(offers_undo(&app));
    assert!(spoken_rows(&app).iter().any(|t| t.ends_with(UNDOES)));
    undo_chord(&mut app);
    assert_eq!(undos(&app), [json!({"expected_revision": 7})]);
    assert_eq!(
        edits(&app).len(),
        1,
        "the window sends no inverse of its own"
    );
    assert!(!offers_undo(&app));
    undo_chord(&mut app);
    assert_eq!(undos(&app).len(), 1, "nothing more to undo here");
}

#[test]
fn undo_works_for_a_choice_made_in_settings_too() {
    let mut app = on(stub(), "h1");
    next_save_undoes_at(&mut app, 2);
    super::super::set(
        &mut app,
        "h1",
        Field::Key,
        json!({"identity_file": "/fixture/other"}),
    );
    assert!(offers_undo(&app));
    undo_chord(&mut app);
    assert_eq!(undos(&app).len(), 1);
}

#[test]
fn a_save_that_gave_no_revision_offers_no_undo() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app).len(), 1);
    assert!(!offers_undo(&app), "Core said it changed nothing");
    undo_chord(&mut app);
    assert!(undos(&app).is_empty(), "left to the usual undo");
}

#[test]
fn a_wrong_port_keeps_the_old_one_and_says_why() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::Port, "70000");
    named(&mut app, NamedKey::Enter);
    assert!(edits(&app).is_empty());
    assert!(says(&app, "Port must be 1 to 65535."));
    // Nothing was saved, so there is nothing to undo; the host has the port it had.
    assert!(!offers_undo(&app));
    assert_eq!(super::super::shown(&app).unwrap().1.saved(Field::Port), "");
    assert!(spoken_rows(&app).contains(&format!("Port, invalid. {PORT_RULE}")));
}

#[test]
fn undo_is_for_the_host_it_was_made_on() {
    let mut app = on(stub(), "h1");
    next_save_undoes_at(&mut app, 3);
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    select_host(&mut app, "h2");
    super::super::switch_tab(&mut app, super::super::SETTINGS);
    undo_chord(&mut app);
    assert!(undos(&app).is_empty(), "h2 has nothing to undo");
}

#[test]
fn undo_never_overwrites_a_change_another_window_made() {
    let mut app = on(stub(), "h1");
    next_save_undoes_at(&mut app, 4);
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    // Core refuses by revision: another window saved something newer.
    app.cx.view.stub.as_mut().unwrap().replies.insert(
        "edit.undo".to_owned(),
        Err(seyal_protocol::ErrorBody::new(
            "conflict",
            "The next undo has changed. Use the Edit menu to review it.",
        )),
    );
    undo_chord(&mut app);
    assert_eq!(undos(&app), [json!({"expected_revision": 4})]);
    assert_eq!(
        edits(&app).len(),
        1,
        "nothing was sent over the other change"
    );
    assert!(!offers_undo(&app));
}
