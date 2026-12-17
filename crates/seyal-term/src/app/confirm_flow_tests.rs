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
    // The word matches: the button is the default, and Cancel is still one Tab (or Esc) away.
    assert_eq!(app.confirm.as_ref().expect("card").focus, 1);
    key(&mut app, WinitKey::Named(NamedKey::Tab));
    assert_eq!(app.confirm.as_ref().expect("card").focus, 0);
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

#[test]
fn a_word_that_stops_matching_hands_the_default_back_to_cancel() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    type_word(&mut app, "delete");
    assert_eq!(app.confirm.as_ref().expect("card").focus, 1);
    key(&mut app, WinitKey::Named(NamedKey::Backspace));
    assert_eq!(app.confirm.as_ref().expect("card").focus, 0);
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(app.confirm.is_none(), "Enter on Cancel cancels");
}

#[test]
fn a_command_chord_never_types_its_letter_into_the_word_field() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    app.modifiers = winit::keyboard::ModifiersState::SUPER;
    type_word(&mut app, "a");
    app.modifiers = winit::keyboard::ModifiersState::CONTROL;
    type_word(&mut app, "a");
    let typed = &app
        .confirm
        .as_ref()
        .expect("card")
        .rich
        .as_ref()
        .expect("rich")
        .typed;
    assert_eq!(typed.as_ref().expect("typed").input, "");
}

#[test]
fn pasted_text_is_one_bounded_line_without_control_or_bidi_characters() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    let card = app.confirm.as_mut().expect("card");
    card.type_text(&format!("de\u{202e}le\u{200b}te\u{7}{}", "x".repeat(200)));
    let typed = card
        .rich
        .as_ref()
        .expect("rich")
        .typed
        .as_ref()
        .expect("typed");
    assert!(typed.input.starts_with("delete"));
    assert_eq!(typed.input.chars().count(), 64, "bounded");
    assert!(!typed.input.contains(['\u{202e}', '\u{200b}', '\u{7}']));
}

#[test]
fn deleting_every_kind_of_data_lists_every_kind() {
    let mut app = app();
    let all = [
        "history",
        "layout",
        "settings",
        "keys",
        "inbox",
        "work_records",
        "browser",
        "clipboard",
        "audit",
        "tokens",
        "artifacts",
        "attachments",
    ];
    app.open_confirm("privacy.delete", json!({"what": all}));
    let rich = app
        .confirm
        .as_ref()
        .expect("card")
        .rich
        .clone()
        .expect("rich");
    assert_eq!(rich.rows.len(), 12, "all twelve, never 'and N more'");
    assert!(rich.rows.iter().any(|(l, _)| l == "Artifacts"));
    assert!(rich.rows.iter().any(|(l, _)| l == "Attachments"));
    assert!(rich.list_only());
    let layout = confirm::Layout::of(app.confirm.as_ref().expect("card"), 1300.0, 820.0);
    assert!(layout.panel[3] <= 820.0 - 32.0 + 0.5, "fits the window");
    assert_eq!(rich.row_lines(), 6, "two columns");
}

#[test]
fn an_action_that_wants_the_previewed_digest_asks_for_it_instead_of_showing_a_card() {
    let mut app = app();
    app.open_confirm("ship.commit", json!({}));
    assert!(
        app.confirm.is_none(),
        "no card for a value only the person has"
    );
    assert!(app.overlay == Overlay::Palette);
    let order: Vec<&str> = app.param_fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        order,
        ["plan", "message", "confirm"],
        "the value is asked last"
    );
}

#[test]
fn history_clear_and_discard_are_answered_with_the_word_core_checks() {
    let app = app();
    for (name, word) in [("history.clear", "clear"), ("core.stop", "discard")] {
        let schema = app
            .rt
            .call("api.schema", json!({"action": name}))
            .expect(name);
        assert_eq!(
            confirm_generic::kind(Some(&schema["methods"][0])),
            confirm_generic::Kind::Word(word.to_owned()),
            "{name}"
        );
    }
}

#[test]
fn a_hostile_folder_name_cannot_reorder_or_hide_text_on_a_card_or_in_the_strip() {
    let evil = "proj\u{202e}fdp.exe\u{200b}\u{2066}";
    let card = confirm_generic::generic(
        "plugin.cleanup",
        &json!({"name": evil, "path": format!("/a/{evil}")}),
        None,
    );
    let rich = card.rich.expect("rich");
    for (label, value) in &rich.rows {
        for text in [label, value] {
            assert!(
                !text.contains(['\u{202e}', '\u{200b}', '\u{2066}']),
                "{text}"
            );
        }
    }
    assert_eq!(pane_close::pane_name(Some("/x/a\u{202e}b"), None), "ab");
}

#[test]
fn the_accessible_card_has_rows_a_warning_a_typed_field_and_a_disabled_button() {
    use accesskit::{Role, Toggled};
    let _ = Toggled::False;
    let card = confirm_generic::generic(
        "privacy.delete",
        &json!({"what":["history","layout"]}),
        None,
    );
    let tree = accessibility_tree(
        &mut AccessibilityIds::default(),
        &[],
        "",
        1.0,
        AccessibleOverlay::Confirm(&card),
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let roles: Vec<Role> = tree.nodes.iter().map(|(_, n)| n.role()).collect();
    assert!(roles.contains(&Role::AlertDialog));
    assert_eq!(roles.iter().filter(|r| **r == Role::ListItem).count(), 2);
    assert!(roles.contains(&Role::TextInput));
    let field = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::TextInput)
        .expect("field");
    assert!(field.1.label().is_some_and(|l| l.contains("delete")));
    assert_eq!(field.1.value(), Some(""));
    let accept = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Delete 2 Kinds of Data"))
        .expect("accept");
    assert!(accept.1.is_disabled());
    let dialog = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::AlertDialog)
        .expect("dialog");
    assert!(
        !dialog.1.description().unwrap_or("").starts_with(". "),
        "no stray separator when there is no subject"
    );
}

#[test]
fn trusting_git_says_which_way_and_always_sends_the_word() {
    let app = app();
    let schema = app
        .rt
        .call("api.schema", json!({"action": "git.trust"}))
        .expect("schema");
    let entry = schema["methods"][0].clone();
    let off = confirm_generic::generic(
        "git.trust",
        &json!({"path":"/r","trusted":false}),
        Some(&entry),
    );
    assert_eq!(off.title, "Stop trusting this repository?");
    assert_eq!(off.accepted_params()["confirm"], json!("trust"));
    let on = confirm_generic::generic(
        "git.trust",
        &json!({"path":"/r","trusted":true}),
        Some(&entry),
    );
    assert_eq!(on.title, "Trust this repository?");
}

#[test]
fn the_lead_is_a_sentence_for_people_not_a_programmer_note() {
    let e = json!({"name":"x.y","description":"Commit all changes; confirm must equal the previewed digest",
        "inputs":[{"name":"confirm","type":"any","required":true}]});
    let card = confirm_generic::generic("x.y", &json!({}), Some(&e));
    let lead = card.rich.expect("rich").lead;
    assert_eq!(lead, "Commit all changes.");
    assert!(!lead.contains("confirm"));
}

#[test]
fn removing_a_worktree_with_changes_through_real_git_asks_then_removes() {
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let base = crate::test_support::root().join(format!("wt-flow-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&base);
    std::fs::create_dir_all(&base).expect("dir");
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a").expect("file");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let mut app = app();
    let repo_s = repo.to_string_lossy().into_owned();
    let created = app.rt.call(
        "worktree.create",
        json!({"repo": repo_s, "name": "api-fix"}),
    );
    let Ok(created) = created else {
        let _ = crate::test_support::remove_own(&base);
        panic!("worktree.create failed: {created:?}");
    };
    let path = created["path"].as_str().expect("path").to_owned();
    std::fs::write(std::path::Path::new(&path).join("new.txt"), "x").expect("dirty");
    // The first, plain removal is refused by Core; the card asks for the name.
    app.launch_action(
        "worktree.remove".into(),
        json!({"repo": repo_s, "name": "api-fix"}),
    );
    assert!(
        app.overlay == Overlay::Confirm,
        "Core's refusal opens the question"
    );
    type_word(&mut app, "api-fix");
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(app.confirm.is_none());
    assert!(
        !std::path::Path::new(&path).exists(),
        "removed after the name was typed"
    );
    let _ = crate::test_support::remove_own(&base);
}

#[test]
fn quit_and_end_all_with_nothing_running_ends_the_shells_without_asking() {
    let mut app = app();
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":ws,"name":"p","argv":["/bin/sh","-i"]}),
    );
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({}))["idle_shells"] == 0 {
        assert!(Instant::now() < end, "the shell never showed as idle");
        std::thread::sleep(Duration::from_millis(25));
    }
    app.open_confirm("app.quit_all", json!({}));
    assert!(
        app.overlay != Overlay::Quit && app.confirm.is_none(),
        "nothing to lose: no dialog"
    );
}
