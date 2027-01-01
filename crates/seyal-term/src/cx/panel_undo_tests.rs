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

#[test]
fn the_last_saved_edit_is_undone_with_the_undo_chord() {
    let mut app = on(stub(), "h1");
    assert!(says(&app, SAVES), "by itself, and nothing to undo yet");
    assert!(!offers_undo(&app));
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app)[0]["port"], json!(2222));
    assert!(offers_undo(&app));
    assert!(spoken_rows(&app).iter().any(|t| t.ends_with(UNDOES)));
    undo_chord(&mut app);
    let sent = edits(&app);
    assert_eq!(sent.len(), 2, "{sent:?}");
    // The port was not saved before: it is put back as not saved, which ssh reads as 22.
    assert_eq!(sent[1]["port"], json!(null));
    assert_eq!(sent[1]["host_id"], json!("h1"));
    assert!(says(&app, SAVES), "it can be undone once");
    assert!(!offers_undo(&app));
    undo_chord(&mut app);
    assert_eq!(edits(&app).len(), 2, "nothing more to undo");
}

#[test]
fn undo_puts_back_a_cleared_user() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::User, "");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app)[0]["user"], json!(null));
    undo_chord(&mut app);
    assert_eq!(edits(&app)[1]["user"], json!("ops"));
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
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    select_host(&mut app, "h2");
    super::super::switch_tab(&mut app, super::super::SETTINGS);
    undo_chord(&mut app);
    assert_eq!(edits(&app).len(), 1, "h2 has nothing to undo");
}

#[test]
fn undo_restores_the_key_chosen_in_settings() {
    let mut app = on(stub(), "h1");
    super::super::set(
        &mut app,
        "h1",
        Field::Key,
        json!({"identity_file": "/fixture/other"}),
    );
    assert!(offers_undo(&app));
    undo_chord(&mut app);
    let sent = edits(&app);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_ne!(sent[1]["identity_file"], json!("/fixture/other"));
}

#[test]
fn undo_restores_a_group_choice_through_the_group_action() {
    let mut app = on(stub(), "h3");
    let original = super::super::view::hosts(&app)
        .into_iter()
        .find(|h| h.id == "h3")
        .unwrap()
        .group;
    super::super::view::set_group(&mut app, "h3", Some("New Group"));
    assert!(offers_undo(&app));
    undo_chord(&mut app);
    let sent = edits(&app);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0]["group"], json!("New Group"));
    assert_eq!(sent[1]["group"], json!(original));
    assert!(!offers_undo(&app));
}

#[test]
fn undo_never_overwrites_a_change_another_window_made() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::Port, "2222");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app).len(), 1);
    // Another window saves its own port for the host meanwhile.
    let mut hosts = fleet();
    hosts[0]["port"] = json!(3333);
    app.cx
        .view
        .stub
        .as_mut()
        .unwrap()
        .replies
        .insert("host.list".to_owned(), Ok(json!(hosts)));
    undo_chord(&mut app);
    assert_eq!(
        edits(&app).len(),
        1,
        "undo sent nothing over the other change"
    );
    assert!(!offers_undo(&app));
}
