//! The questions for actions without a card of their own, through the window: the card says what
//! the registry says, `privacy.delete` is answered with its word, typing gates the button, and a
//! dirty worktree asks for its name.

use super::keyboard::KeyInput;
use super::*;

fn app() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    app.actions = app.call("actions.list", json!({}))["actions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    app
}

fn key(app: &mut App, key: WinitKey) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
}

fn type_word(app: &mut App, word: &str) {
    for c in word.chars() {
        key(app, WinitKey::Character(c.to_string().into()));
    }
}

#[test]
fn the_registry_declares_the_word_privacy_delete_needs() {
    let app = app();
    let describe = |name: &str| {
        let schema = app
            .rt
            .call("api.schema", json!({"action": name}))
            .expect(name);
        schema["methods"][0].clone()
    };
    assert_eq!(
        confirm_generic::confirm_value(Some(&describe("privacy.delete"))),
        json!("delete")
    );
    assert_eq!(
        confirm_generic::confirm_value(Some(&describe("pane.timeline_clear"))),
        json!("clear")
    );
    assert_eq!(
        confirm_generic::confirm_value(Some(&describe("plugin.cleanup"))),
        json!(true)
    );
}

#[test]
fn deleting_stored_data_needs_the_typed_word_and_then_really_deletes() {
    let mut app = app();
    app.call("settings.set", json!({"key":"term.font_size","value":15}));
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    assert!(app.overlay == Overlay::Confirm);
    let card = app.confirm.as_ref().expect("card");
    assert_eq!(card.title, "Delete stored data?");
    assert_eq!(card.focus, 0, "Cancel is focused first");
    assert!(!card.accept_enabled());
    // Enter on the default button cancels; Tab cannot reach the disabled button.
    key(&mut app, WinitKey::Named(NamedKey::Tab));
    assert_eq!(app.confirm.as_ref().expect("card").focus, 0);
    type_word(&mut app, "delet");
    assert!(!app.confirm.as_ref().expect("card").accept_enabled());
    type_word(&mut app, "e");
    assert!(app.confirm.as_ref().expect("card").accept_enabled());
    key(&mut app, WinitKey::Named(NamedKey::Backspace));
    assert!(!app.confirm.as_ref().expect("card").accept_enabled());
    type_word(&mut app, "e");
    key(&mut app, WinitKey::Named(NamedKey::Tab));
    assert_eq!(app.confirm.as_ref().expect("card").focus, 1);
    let params = app.confirm.as_ref().expect("card").accepted_params();
    assert_eq!(params["confirm"], json!("delete"));
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(app.confirm.is_none(), "accepted");
    // The same call, as Core would see it, succeeds (a boolean here was the old failure).
    let reply = app.rt.call("privacy.delete", params).expect("deleted");
    assert_eq!(reply["complete"], json!(true));
    let wrong = app
        .rt
        .call("privacy.delete", json!({"what":["history"],"confirm":true}));
    assert!(
        wrong.is_err(),
        "a boolean is refused: the card must not send one"
    );
}

#[test]
fn a_generic_question_lists_every_parameter_and_cancel_runs_nothing() {
    let mut app = app();
    app.open_confirm("plugin.cleanup", json!({"name":"notes"}));
    let card = app
        .confirm
        .as_ref()
        .expect("a centred card for an app-level action");
    assert_eq!(card.title, "Cleanup plugin?");
    let rich = card.rich.as_ref().expect("rich");
    assert!(rich.rows.contains(&("Name".to_owned(), "notes".to_owned())));
    assert!(rich.typed.is_none(), "no typing for this one");
    key(&mut app, WinitKey::Named(NamedKey::Escape));
    assert!(app.confirm.is_none());
}

#[test]
fn a_question_about_a_pane_is_asked_in_that_pane() {
    let mut app = app();
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":ws,"name":"t","argv":["/bin/sh","-i"]}),
    );
    app.refresh_layout();
    let pane = app.views.first().expect("pane").pane.clone();
    app.open_confirm("pane.timeline_clear", json!({"pane":pane}));
    assert!(app.overlay == Overlay::None && app.confirm.is_none());
    let strip = app.strip.as_ref().expect("an inline strip");
    assert_eq!(strip.action, "pane.timeline_clear");
    assert_eq!(strip.params["confirm"], json!("clear"));
    assert_eq!(strip.focus, pane_close::Focus::Keep);
    assert!(
        !strip.rows.iter().any(|(_, v)| *v == pane),
        "the pane is named, never shown by its id"
    );
}

#[test]
fn a_worktree_with_changes_asks_for_its_name_and_retries_with_force() {
    let mut app = app();
    app.worktree_retry = Some(json!({"repo":"/r","name":"api-fix"}));
    app.worktree_removed(&json!({"error":{"code":"git","message":
        "worktree has uncommitted or untracked changes (pass force to remove the checkout):\n M a.rs\n?? b.md"}}));
    assert!(app.overlay == Overlay::Confirm);
    let card = app.confirm.as_ref().expect("card");
    assert!(
        card.rich
            .as_ref()
            .expect("rich")
            .note
            .as_ref()
            .expect("note")
            .starts_with("2 files")
    );
    type_word(&mut app, "api-fix");
    assert!(app.confirm.as_ref().expect("card").accept_enabled());
    let params = app.confirm.as_ref().expect("card").accepted_params();
    assert_eq!(params["force"], json!(true));
    assert_eq!(params["name"], json!("api-fix"));
    // A refusal for any other reason asks nothing.
    app.worktree_retry = Some(json!({"repo":"/r","name":"x"}));
    app.set_overlay(Overlay::None);
    app.confirm = None;
    app.worktree_removed(&json!({"error":{"message":"no worktree x"}}));
    assert!(app.confirm.is_none());
}

#[test]
fn quit_and_end_all_from_the_palette_uses_the_quit_dialog_only_when_something_runs() {
    let mut app = app();
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":ws,"name":"p","argv":["/bin/sh","-c","sleep 30"]}),
    );
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({}))["items"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < end, "sleep never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    app.open_confirm("app.quit_all", json!({}));
    assert!(
        app.overlay == Overlay::Quit,
        "the one quit dialog, not a generic card"
    );
    assert!(app.confirm.is_none());
    assert_eq!(app.quit.as_ref().expect("dialog").focus, quit::Focus::Stop);
}
