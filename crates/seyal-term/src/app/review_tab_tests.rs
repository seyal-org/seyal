//! Review as a tab of the window.

use super::*;

// ---------------------------------------------------------------- Review as a tab of the window

use super::app_commands::LAUNCHED;
use super::window_tabs::WindowTabKind;

/// Every text being written in a comment box, open or kept for its place.
fn written(app: &App) -> Vec<String> {
    app.panels
        .review
        .composer
        .iter()
        .chain(app.composer_drafts.iter())
        .map(|c| c.editor.text().to_owned())
        .filter(|text| !text.is_empty())
        .collect()
}

fn review_tab_id(app: &App) -> String {
    app.window_tabs
        .ids()
        .into_iter()
        .find(|id| id.starts_with("window:review:"))
        .expect("a review tab")
}

#[test]
fn a_review_is_a_tab_named_review_one_for_each_project() {
    let mut app = view_app();
    let tab = review_tab_id(&app);
    let core = app.core_tab_ids()[0].clone();
    app.activate_tab(&core);
    assert!(!app.review_front());
    // Asking again, from Expand, search or While you were away, goes to the tab there is.
    app.review_open_view();
    assert!(app.review_front());
    assert_eq!(app.window_tabs.ids(), std::slice::from_ref(&tab));
    // A second project has a tab of its own, and the two are told apart.
    app.show_window_tab(WindowTabKind::Review("/work/shop".into()));
    app.show_window_tab(WindowTabKind::Review("/work/api".into()));
    assert_eq!(app.window_tabs.ids().len(), 3);
    app.show_window_tab(WindowTabKind::Review("/work/shop".into()));
    assert_eq!(app.window_tabs.ids().len(), 3, "one for each project");
    let names: Vec<String> = app
        .shown_tabs()
        .iter()
        .filter(|tab| tab["window"] == true)
        .filter_map(|tab| tab["name"].as_str().map(str::to_owned))
        .collect();
    assert!(
        names.contains(&"Review \u{b7} shop".to_owned()),
        "{names:?}"
    );
    assert!(names.contains(&"Review \u{b7} api".to_owned()), "{names:?}");
    assert!(!app.last_layout.to_string().contains("window:"));
}

#[test]
fn the_list_says_the_project_and_the_number_of_files_under_the_name() {
    let mut app = view_app();
    app.review_tab_detail("", 6);
    let detail = app.panels.navigator.iter().find_map(|row| match row {
        super::super::panels::NavigatorRow::Tab(tab) if tab.window => Some(tab.detail.clone()),
        _ => None,
    });
    assert_eq!(detail, Some(Some("Project, 6 files".to_owned())));
    app.show_window_tab(WindowTabKind::Review("/work/shop".into()));
    app.review_tab_detail("/work/shop", 1);
    assert!(app.panels.navigator.iter().any(
        |row| matches!(row, super::super::panels::NavigatorRow::Tab(t)
                if t.detail.as_deref() == Some("shop, 1 file"))
    ));
    let card = hover_card::Card::of(&app, &review_tab_id(&app)).expect("a card");
    assert_eq!(card.title, "Review");
}

#[test]
fn a_comment_being_written_survives_a_tab_switch_and_a_close() {
    let mut app = view_app();
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    assert!(boxed(&app).focused);
    for c in ["h", "a", "l", "f"] {
        letter(&mut app, c);
    }
    assert_eq!(written(&app), ["half"]);
    let (file, cursor) = (view::shown_path(&app.panels), app.panels.review.view.cursor);
    // To an ordinary tab and back: the text, the file and the place are as they were.
    let tab = review_tab_id(&app);
    let core = app.core_tab_ids()[0].clone();
    app.activate_tab(&core);
    assert!(!app.review_front());
    assert_eq!(written(&app), ["half"], "kept for its place");
    assert!(!app.composer_focused(), "its keys went with the person");
    app.activate_tab(&tab);
    assert!(app.review_front());
    assert_eq!(written(&app), ["half"]);
    assert_eq!(view::shown_path(&app.panels), file);
    assert_eq!(app.panels.review.view.cursor, cursor);
    // Closing the tab asks nothing and loses nothing: the text waits for its place.
    app.request_close_window_tab(&tab);
    assert!(!app.review_front() && app.window_tabs.is_empty());
    assert_eq!(written(&app), ["half"]);
    app.review_open_view();
    assert_eq!(written(&app), ["half"], "open again");
}

#[test]
fn esc_and_a_press_on_the_sidebar_never_close_the_review_and_it_has_no_close_button() {
    let mut app = view_app();
    press(&mut app, NamedKey::Escape);
    press(&mut app, NamedKey::Escape);
    assert!(
        app.review_front(),
        "Esc closes lists and cards, never a tab"
    );
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1400.0, 900.0);
    assert!(
        scene
            .texts()
            .iter()
            .all(|t| !t.text.contains("Esc close") && t.text != "Done")
    );
    assert!(scene.texts().iter().any(|t| t.text == "Review"));
}

#[test]
fn the_side_panel_is_behind_the_review_and_is_there_with_the_tab_before() {
    let mut app = view_app();
    // In the page tab the side panel is hidden and the page reaches the window's edge.
    assert_eq!(app.geometry().right_panel, None);
    let width = app.geometry().viewport[2];
    let region = app.review_region();
    assert!((region[0] + region[2] - width).abs() < 0.5);
    let core = app.core_tab_ids()[0].clone();
    app.activate_tab(&core);
    assert!(!app.review_front());
    // With the tab before it, the panel is back and is pressed as ever.
    let right = app.geometry().right_panel.expect("the side panel is back");
    point_at(&mut app, right);
    assert!(!app.cx_press(), "the page does not take a press any more");
}

#[test]
fn a_change_is_undone_after_accepting_the_question_and_kept_after_rejecting_it_in_the_review_tab() {
    let mut app = view_app();
    let button = super::super::panels::hunk_undo_button(row_rect(&app, 0, true));
    // Reject: Cancel leaves the file and the tab as they are, nothing is asked of Core.
    click(&mut app, button);
    assert_eq!(
        app.confirm.as_ref().expect("the question").title,
        "Undo this change?"
    );
    app.close_confirm(false);
    assert!(app.review_front() && !app.panels.review.reverting);
    assert!(app.confirm.is_none());
    assert!(!LAUNCHED.with(|log| log.borrow().iter().any(|n| n == "changes.revert_hunk")));
    // Accept: the undo is asked of Core and the tab stays in front.
    click(&mut app, button);
    app.close_confirm(true);
    assert!(app.review_front());
    assert!(
        LAUNCHED.with(|log| log.borrow().iter().any(|n| n == "changes.revert_hunk")),
        "the undo is on its way"
    );
}

#[test]
fn a_comment_being_written_is_asked_about_before_the_window_closes() {
    let mut app = view_app();
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    for c in ["h", "a", "l", "f"] {
        letter(&mut app, c);
    }
    assert_eq!(written(&app), ["half"]);
    assert!(
        app.ask_before_leaving("close"),
        "the comment is lost without a word"
    );
}

#[test]
fn the_last_tab_ending_does_not_drop_a_comment_being_written() {
    let mut app = view_app();
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    for c in ["h", "a", "l", "f"] {
        letter(&mut app, c);
    }
    assert_eq!(written(&app), ["half"]);
    app.snapshot_mode = false;
    let pane = app.focused.clone();
    app.call("pane.close", json!({"pane":pane,"confirm":true}));
    app.reap_empty_tabs();
    assert!(!app.close_window, "the window closes over the comment");
}

#[test]
fn command_w_closes_the_review_while_a_comment_has_the_keys() {
    let mut app = view_app();
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    letter(&mut app, "h");
    app.modifiers = if cfg!(target_os = "macos") {
        winit::keyboard::ModifiersState::SUPER
    } else {
        winit::keyboard::ModifiersState::CONTROL | winit::keyboard::ModifiersState::SHIFT
    };
    letter(&mut app, "w");
    assert!(app.window_tabs.is_empty(), "the key does nothing");
}

fn repo_with_changes(name: &str, files: &[&str]) -> (std::path::PathBuf, String) {
    let dir = crate::test_support::root().join(format!("review-{}-{name}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@e.x",
                    "-c",
                    "commit.gpgsign=false"
                ])
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    };
    git(&["init", "-q"]);
    for f in files {
        std::fs::write(
            dir.join(f),
            (0..40).map(|i| format!("{i}\n")).collect::<String>(),
        )
        .unwrap();
    }
    git(&["add", "."]);
    git(&["commit", "-qm", "a"]);
    for f in files {
        std::fs::write(
            dir.join(f),
            (0..40).map(|i| format!("new {i}\n")).collect::<String>(),
        )
        .unwrap();
    }
    let real = dir.canonicalize().unwrap().to_string_lossy().into_owned();
    (dir, real)
}

#[test]
fn two_projects_keep_their_own_file_place_comment_and_text() {
    let (da, a) = repo_with_changes("a", &["a1.rs", "a2.rs", "a3.rs"]);
    let (db, b) = repo_with_changes("b", &["b1.rs", "b2.rs"]);
    let (mut app, _) = app_with_real_tabs(1);
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.show_window_tab(WindowTabKind::Review(a.clone()));
    assert_eq!(app.panels.changes.files.len(), 3);
    letter(&mut app, "]");
    for _ in 0..6 {
        press(&mut app, NamedKey::ArrowDown);
    }
    press(&mut app, NamedKey::Enter);
    for c in ["h", "i"] {
        letter(&mut app, c);
    }
    assert_eq!(written(&app), ["hi"]);
    let (file, cursor) = (view::shown_path(&app.panels), app.panels.review.view.cursor);
    app.show_window_tab(WindowTabKind::Review(b.clone()));
    assert_eq!(app.panels.review.repo, b);
    assert!(
        app.panels
            .changes
            .files
            .iter()
            .all(|f| f.path.starts_with('b'))
    );
    assert!(
        app.panels
            .review
            .composer
            .as_ref()
            .is_none_or(|c| c.repo == b),
        "another project's text"
    );
    // The folder of the first project changes while away.
    std::fs::write(da.join("a0.rs"), "x\n").unwrap();
    app.show_window_tab(WindowTabKind::Review(a.clone()));
    let back = (
        view::shown_path(&app.panels),
        app.panels.review.view.cursor,
        written(&app),
    );
    let _ = (
        crate::test_support::remove_own(&da),
        crate::test_support::remove_own(&db),
    );
    assert_eq!(back, (file, cursor, vec!["hi".to_owned()]));
}

#[test]
fn the_palette_sends_the_review_in_front() {
    let (da, a) = repo_with_changes("send", &["a1.rs"]);
    let (mut app, _) = app_with_real_tabs(1);
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.show_window_tab(WindowTabKind::Review(a.clone()));
    let before = app.window_tabs.ids();
    app.launch_action("ui.review.send".into(), json!({}));
    let _ = crate::test_support::remove_own(&da);
    assert_eq!(
        (
            app.window_tabs.ids(),
            app.review_front_repo().map(str::to_owned)
        ),
        (before, Some(a))
    );
}

#[test]
fn an_untouched_edit_asks_nothing_on_closing_the_window() {
    let mut app = view_app();
    app.review_edit(0);
    assert!(app.panels.review.composer.is_some());
    assert!(!app.ask_before_leaving("close"), "nothing was typed");
}

#[test]
fn a_sent_or_cancelled_note_counts_as_typed() {
    let mut app = view_app();
    app.send_messages
        .push((REPO.into(), "a note kept after Cancel".into()));
    assert!(
        app.ask_before_leaving("close"),
        "the kept note is lost without a word"
    );
}

// ---- writing in a comment box or the send sheet is use of the page

#[test]
fn writing_a_comment_counts_as_use_of_the_page() {
    let mut app = view_app();
    // A launch waits for its answer while the person writes a comment.
    app.remember_open("kube.port_forward");
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    assert!(boxed(&app).focused);
    for c in ["h", "a", "l", "f"] {
        letter(&mut app, c);
    }
    assert_eq!(written(&app), ["half"]);
    app.note_action_result("kube.port_forward", &json!({"pane":"p1"}));
    assert!(
        app.review_front(),
        "pulled out while the comment is being written"
    );
}

#[test]
fn writing_the_note_of_the_send_sheet_counts_as_use_of_the_page() {
    let mut app = view_app();
    app.remember_open("kube.port_forward");
    letter(&mut app, "s");
    assert!(app.panels.review.sheet.is_some(), "the send sheet is up");
    for c in ["o", "k"] {
        letter(&mut app, c);
    }
    app.note_action_result("kube.port_forward", &json!({"pane":"p1"}));
    assert!(
        app.review_front(),
        "pulled out while the note is being written"
    );
}
