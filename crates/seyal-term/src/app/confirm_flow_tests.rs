//! The questions for actions without a card of their own, through the window: the card says what
//! the registry says, `privacy.delete` is answered with its word, typing gates the button, and a
//! dirty worktree asks for its name.

use super::keyboard::KeyInput;
use super::*;

fn app() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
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
    // Keys go to the field until the word matches: Enter does nothing, Esc cancels.
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(
        app.confirm.is_some(),
        "Enter is swallowed while the word is incomplete"
    );
    key(&mut app, WinitKey::Named(NamedKey::Escape));
    assert!(app.confirm.is_none(), "Esc cancels");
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
fn pasted_text_is_taken_as_it_is_or_not_at_all_and_bounded() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    let card = app.confirm.as_mut().expect("card");
    // Nothing that would have to be changed is taken at all.
    let _ = card.type_text("de\u{202e}le\u{200b}te\u{7}");
    let _ = card.type_text("delete\nmore");
    let _ = card.type_text("delete");
    // What does not fit is not cut to fit.
    let _ = card.type_text(&"x".repeat(200));
    let typed = card
        .rich
        .as_ref()
        .expect("rich")
        .typed
        .as_ref()
        .expect("typed");
    assert_eq!(typed.input, "delete");
}

#[test]
fn deleting_every_kind_of_data_lists_every_kind_core_declares() {
    let mut app = app();
    // The kinds come from Core's own schema, never from a list in this client.
    let entry = app.action_entry("privacy.delete");
    let kinds = confirm_generic::declared_kinds(entry.as_ref(), "what");
    assert_eq!(kinds.len(), 12, "Core declares twelve kinds: {kinds:?}");
    // Run deletion requires its own preview and digest. It is never a generic checkbox.
    assert!(!kinds.iter().any(|kind| kind == "runs"));
    app.open_confirm("privacy.delete", json!({"what": kinds}));
    let rich = app
        .confirm
        .as_ref()
        .expect("card")
        .rich
        .clone()
        .expect("rich");
    assert_eq!(
        rich.rows.len(),
        kinds.len(),
        "every declared kind, never 'and N more'"
    );
    for kind in &kinds {
        assert!(
            rich.rows
                .iter()
                .any(|(l, _)| l.eq_ignore_ascii_case(&kind.replace('_', " "))),
            "{kind} is listed"
        );
    }
    assert!(rich.list_only());
    let layout = confirm::Layout::of(app.confirm.as_ref().expect("card"), 1300.0, 820.0);
    assert!(layout.panel[3] <= 820.0 - 32.0 + 0.5, "fits the window");
    // Every one of them is accepted by Core itself (the card sends exactly these).
    for kind in &kinds {
        let reply = app
            .rt
            .call("privacy.delete", json!({"what":[kind],"confirm":"delete"}));
        if let Err(e) = reply {
            assert!(
                !e.message.contains("cannot delete"),
                "{kind}: {}",
                e.message
            );
        }
    }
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
fn a_direct_core_stop_confirmation_preserves_its_action_and_options() {
    let mut app = app();
    let params = json!({
        "if_idle": true,
        "discard": true,
        "restore": false,
        "restart": true
    });
    app.open_generic_confirm("core.stop", params.clone());
    let card = app.confirm.as_ref().expect("stop card");
    assert_eq!(card.action, "core.stop");
    let accepted = card.accepted_params();
    assert_eq!(accepted["if_idle"], params["if_idle"]);
    assert_eq!(accepted["discard"], params["discard"]);
    assert_eq!(accepted["restore"], params["restore"]);
    assert_eq!(accepted["restart"], params["restart"]);
    assert_eq!(accepted["confirm"], "discard");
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

#[test]
fn quit_and_end_all_confirms_when_running_state_cannot_be_read() {
    let mut app = app();
    app.fail_running_read = true;
    app.request_end_all();
    assert!(
        app.overlay == Overlay::Confirm,
        "unreadable state gets a card"
    );
    assert_eq!(
        app.confirm.as_ref().map(|card| card.action.as_str()),
        Some("app.quit_all"),
        "the Core stop card accepts through the window quit action"
    );
    key(&mut app, WinitKey::Named(NamedKey::Escape));
    assert!(app.confirm.is_none(), "cancel closes the fallback card");
}

const HOSTILE: &str = "a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{2028}f\u{180e}g\u{e0001}h\u{206a}i\u{7}j\
     k\u{e0048}\u{e0049}\u{e0044}\u{e0044}\u{e0045}\u{e004e}\u{e007f}";

fn risky_anywhere(text: &str) -> bool {
    super::text_safe::needs_clean(text)
}

#[test]
fn a_payload_hidden_in_tag_characters_is_removed_on_every_surface() {
    let smuggled = "build\u{e0048}\u{e0049}\u{e0044}\u{e0044}\u{e0045}\u{e004e}\u{e007f}";
    assert_eq!(super::text_safe::clean(smuggled), "build");
    assert_eq!(panels::plain(smuggled, 255), "build");
    assert_eq!(
        crate::app::tabstrip::tab_title(&json!({"name": smuggled}), 0),
        "build"
    );
    // The screen reader hears the code points, never nothing.
    let spoken = super::accessibility::safe_text(smuggled, 255);
    assert!(
        spoken.starts_with("build<U+E0048>") && !risky_anywhere(&spoken),
        "{spoken:?}"
    );
    // A real flag is kept and spoken as itself.
    let england = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}";
    assert_eq!(super::accessibility::safe_text(england, 255), england);
}

#[test]
fn hostile_names_reach_no_card_strip_toast_pane_name_or_accessible_node() {
    // The strip and the toast, from names of the pane, tab, workspace and program.
    let facts = pane_close::Facts {
        pane: "p1".into(),
        name: HOSTILE.into(),
        program: Some(HOSTILE.into()),
        waiting_agent: Some(HOSTILE.into()),
        other_panes: vec![HOSTILE.into()],
        other_count: 1,
        tab_name: HOSTILE.into(),
        workspace_name: HOSTILE.into(),
        other_workspaces: vec![HOSTILE.into()],
        cwd: Some(format!("/x/{HOSTILE}")),
        undo_secs: 10,
        reopen_key: "Cmd+Shift+T".into(),
        ..Default::default()
    };
    for only_pane in [false, true] {
        let mut f = facts.clone();
        f.only_pane_in_tab = only_pane;
        f.closes_workspace = only_pane;
        match pane_close::plan(&f, true) {
            pane_close::Plan::Ask(s) => {
                let mut texts = vec![s.title.clone(), s.lead.clone()];
                texts.extend(s.rows.iter().flat_map(|(l, v)| [l.clone(), v.clone()]));
                texts.extend(s.request.clone());
                if let Some(t) = &s.toast {
                    texts.extend([t.title.clone(), t.body.clone()]);
                }
                for t in texts {
                    assert!(!risky_anywhere(&t), "strip text {t:?}");
                }
            }
            pane_close::Plan::Now { toast, .. } => {
                if let Some(toast) = toast {
                    assert!(!risky_anywhere(&toast.title) && !risky_anywhere(&toast.body));
                }
            }
        }
    }
    let mut idle = facts.clone();
    idle.program = None;
    idle.waiting_agent = None;
    if let pane_close::Plan::Now { toast, .. } = pane_close::plan(&idle, true) {
        assert!(toast.is_none(), "an idle shell closes without a notice");
    }
    // Pane names.
    assert!(!risky_anywhere(&pane_close::pane_name(
        Some(&format!("/a/{HOSTILE}")),
        None
    )));
    assert!(!risky_anywhere(&pane_close::pane_name(
        None,
        Some(&json!({"title": HOSTILE}))
    )));
    // The cards: parameters, the lead, the worktree's changed files and its name.
    let card = confirm_generic::generic(
        "plugin.cleanup",
        &json!({HOSTILE: HOSTILE, "path": HOSTILE}),
        Some(&json!({"description": format!("Delete {HOSTILE} things. Needs confirm:true")})),
    );
    let rich = card.rich.expect("rich");
    for t in std::iter::once(rich.lead.clone())
        .chain(rich.rows.iter().flat_map(|(l, v)| [l.clone(), v.clone()]))
    {
        assert!(!risky_anywhere(&t), "card text {t:?}");
    }
    let wt = confirm_generic::remove_worktree(
        &json!({"repo":"/r","name":HOSTILE}),
        &format!(" M {HOSTILE}.rs\n?? {HOSTILE}"),
    );
    let rich = wt.rich.expect("rich");
    for t in [
        wt.title.clone(),
        rich.note.clone().expect("note"),
        rich.typed.expect("typed").prompt,
    ] {
        // The note is several lines by design; each line is checked.
        for line in t.lines() {
            assert!(!risky_anywhere(line), "worktree text {line:?}");
        }
    }
    // The old centred card's subject and detail.
    let layout = json!({"model":{"panes":[{"id":"p1","title":HOSTILE,"session":"s1"}],
        "workspaces":[{"id":"w1","name":HOSTILE,"tabs":[{"id":"t1","name":HOSTILE,
        "root":{"pane":"p1"}}]}]}});
    let old = confirm::describe(
        "tab.close",
        &json!({"tab":"t1"}),
        &layout,
        &|_: &str| Some(HOSTILE.to_owned()),
        &|_: &Value| None,
    );
    for t in [old.subject, old.detail] {
        assert!(!risky_anywhere(&t), "card {t:?}");
    }
    // The accessibility tree uses the same rule.
    let tree = accessibility_tree(
        &mut AccessibilityIds::default(),
        &[],
        "",
        1.0,
        AccessibleOverlay::Confirm(&confirm_generic::generic(
            "plugin.cleanup",
            &json!({"path": HOSTILE}),
            None,
        )),
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    for (_, n) in &tree.nodes {
        for t in [n.label(), n.value(), n.description()]
            .into_iter()
            .flatten()
        {
            assert!(!risky_anywhere(t), "node text {t:?}");
        }
    }
}

#[test]
fn committed_composed_text_goes_into_the_word_field_as_it_is_and_bounded() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    app.ime_commit("del\u{202e}ete".into());
    app.ime_commit("delete".into());
    app.ime_commit("x".repeat(100));
    let typed = app
        .confirm
        .as_ref()
        .expect("card")
        .rich
        .as_ref()
        .expect("rich")
        .typed
        .clone()
        .expect("typed");
    assert_eq!(typed.input, "delete");
}

#[test]
fn hovering_never_moves_the_focus_onto_a_disabled_button() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    let layout = app.confirm_layout().expect("layout");
    let [x, y, w, h] = layout.accept;
    app.move_pointer((
        f64::from(x + w / 2.0) * f64::from(app.scale),
        f64::from(y + h / 2.0) * f64::from(app.scale),
    ));
    app.confirm_hover();
    assert_eq!(app.confirm.as_ref().expect("card").focus, 0, "still Cancel");
    type_word(&mut app, "delete");
    app.confirm.as_mut().expect("card").focus = 0;
    app.confirm_hover();
    assert_eq!(
        app.confirm.as_ref().expect("card").focus,
        1,
        "enabled: hover may focus it"
    );
}

#[test]
fn on_a_typed_card_the_accessibility_focus_follows_the_keys_into_the_field() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    let card = app.confirm.clone().expect("card");
    let tree = |card: &confirm::Confirm| {
        accessibility_tree(
            &mut AccessibilityIds::default(),
            &[],
            "",
            1.0,
            AccessibleOverlay::Confirm(card),
            "",
            AccessibleLists {
                panels: &[],
                tabs: &[],
            },
        )
    };
    let update = tree(&card);
    let field = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::TextInput)
        .map(|(id, _)| *id)
        .expect("field");
    assert_eq!(update.focus, field);
}

#[test]
fn hostile_names_are_clean_in_the_tab_strip_sidebar_quit_dialog_and_settings_entry() {
    use tabstrip::tab_title;
    let tab = json!({"name": HOSTILE, "name_is_custom": true});
    assert!(!risky_anywhere(&tab_title(&tab, 0)), "tab strip");
    assert!(
        !risky_anywhere(&panels::plain(HOSTILE, 255)),
        "sidebar and header labels"
    );
    let running = json!({"items":[
        {"kind":"agent","agent":HOSTILE,"name":HOSTILE,"state":"blocked","pane":"p1"},
        {"kind":"program","name":HOSTILE,"pane":"p2"}],"idle_shells":0,"pending_requests":1});
    let layout = json!({"model":{"panes":[{"id":"p1"},{"id":"p2"}],"workspaces":[{"id":"w","name":HOSTILE,
        "tabs":[{"id":"t","name":HOSTILE,"root":{"a":{"pane":"p1"},"b":{"pane":"p2"}}}]}]}});
    let requests = json!([{"agent":HOSTILE,"title":HOSTILE,"id":"r1","kind":"approve"}]);
    let dialog = quit::describe(quit::Verb::Close, &running, &layout, &requests);
    for row in &dialog.rows {
        for t in [
            Some(&row.label),
            row.kind.as_ref(),
            Some(&row.place),
            Some(&row.folder),
            row.note.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            assert!(!risky_anywhere(t), "quit row {t:?}");
        }
        assert!(!risky_anywhere(&row.spoken()));
    }
    assert!(!dialog.rows.is_empty());
}

#[test]
fn typed_confirmation_takes_a_named_space_as_text() {
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what":["history"]}));
    type_word(&mut app, "de");
    key(&mut app, WinitKey::Named(NamedKey::Space));
    type_word(&mut app, "lete");
    let card = app.confirm.as_ref().unwrap();
    assert_eq!(
        card.rich.as_ref().unwrap().typed.as_ref().unwrap().input,
        "de lete"
    );
    assert!(!card.accept_enabled());
}
