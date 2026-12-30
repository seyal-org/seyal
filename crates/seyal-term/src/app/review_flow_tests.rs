//! The window's side of review comments, on a Changes reading set up by hand: keys, presses,
//! forms, answers. The journey against a real Core is in `review_journey_tests.rs`.

use super::super::panels::{
    ChangedFile, Changes, PanelFocus, ReviewMode, RunEvidence, RunView, accessible_review,
    panel_layout,
};
use super::super::scene::contains;
use super::super::ui_tests::app_with_real_tabs;
use super::support::{box_params, boxed, sheet};
use super::*;
use winit::keyboard::{Key as WinitKey, NamedKey};

const REPO: &str = "/nonexistent/review-repo";
const DIFF: &str = "diff --git a/a.rs b/a.rs\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n";

fn answer() -> Value {
    json!({"comments":[
        {"id":7,"file":"a.rs","side":"new","line":2,"end_line":2,"text":"check overflow",
         "state":"current"},
        {"id":8,"file":"a.rs","side":"new","line":3,"text":"later","state":"outdated"},
    ]})
}

/// An app whose right panel shows one changed file of a checkout, keyboard in the panel.
fn review_app() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = Changes {
        repo: REPO.into(),
        files: vec![ChangedFile {
            path: "a.rs".into(),
            status: 'M',
        }],
        diff: DIFF.into(),
        ..Changes::default()
    };
    app.panels.review.reset(REPO);
    app.panels.review.tree = "ab".repeat(20);
    app.panels.review.base = "cd".repeat(20);
    assert!(app.geometry().right_panel.is_some());
    app.panels.keyboard_focus = true;
    app
}

fn with_comments(app: &mut App) {
    list(app, answer());
}

fn list(app: &mut App, value: Value) {
    let ticket = app.panels.review.list_ticket;
    app.review_finished(Reply::List {
        ticket,
        repo: REPO.into(),
        value,
    });
}

fn letter(app: &mut App, c: &str) -> bool {
    app.panel_key(&WinitKey::Character(c.into()))
}

fn named(app: &mut App, key: NamedKey) -> bool {
    app.panel_key(&WinitKey::Named(key))
}

fn cursor(app: &App) -> Option<(usize, Option<usize>)> {
    match app.panels.review.mode {
        ReviewMode::Cursor { at, anchor } => Some((at, anchor)),
        _ => None,
    }
}

fn selected(app: &App) -> Option<(usize, Option<u64>)> {
    match app.panels.review.mode {
        ReviewMode::List { sel, armed, .. } => Some((sel, armed)),
        _ => None,
    }
}

#[test]
fn m_moves_a_line_cursor_and_enter_opens_the_comment_form_for_the_range() {
    let mut app = review_app();
    assert!(letter(&mut app, "m"));
    assert_eq!(cursor(&app), Some((0, None)));
    assert!(named(&mut app, NamedKey::ArrowDown));
    assert!(named(&mut app, NamedKey::ArrowDown));
    app.modifiers = winit::keyboard::ModifiersState::SHIFT;
    assert!(named(&mut app, NamedKey::ArrowDown));
    app.modifiers = Default::default();
    assert_eq!(cursor(&app), Some((3, Some(2))));
    assert!(named(&mut app, NamedKey::Enter));
    assert_eq!(boxed(&app).title(), "Comment on line 2");
    assert!(boxed(&app).focused);
    assert_eq!(app.overlay, Overlay::None, "written under the lines");
    let p = box_params(&app);
    assert_eq!(
        (p["path"].as_str(), p["side"].as_str()),
        (Some(REPO), Some("new"))
    );
    assert_eq!(
        (p["line"].as_u64(), p["end_line"].as_u64()),
        (Some(2), Some(2))
    );
    assert_eq!(p["tree"].as_str().unwrap().len(), 40);
    assert!(p.get("hunk").is_none());
}

#[test]
fn enter_on_the_hunk_header_comments_on_the_hunk_and_on_a_commented_line_opens_the_list() {
    let mut app = review_app();
    with_comments(&mut app);
    assert!(letter(&mut app, "m"));
    assert!(named(&mut app, NamedKey::Enter));
    let p = box_params(&app);
    assert_eq!(
        (p["line"].as_u64(), p["end_line"].as_u64()),
        (Some(1), Some(3))
    );
    assert_eq!(p["hunk"].as_str(), Some("@@ -1,3 +1,3 @@"));
    app.panels.review.composer = None;
    for _ in 0..3 {
        assert!(named(&mut app, NamedKey::ArrowDown));
    }
    assert!(named(&mut app, NamedKey::Enter));
    assert!(app.panels.review.composer.is_none());
    assert_eq!(selected(&app), Some((0, None)));
}

#[test]
fn m_opens_the_list_when_the_changes_were_reverted_and_nothing_without_comments() {
    let mut app = review_app();
    app.panels.changes.files.clear();
    app.panels.changes.diff.clear();
    assert!(!letter(&mut app, "m"), "no diff and no comment: not taken");
    with_comments(&mut app);
    assert!(letter(&mut app, "m"));
    assert_eq!(selected(&app), Some((0, None)));
    assert!(named(&mut app, NamedKey::Escape));
    assert_eq!(selected(&app), None);
}

#[test]
fn list_keys_edit_arm_delete_and_leave() {
    let mut app = review_app();
    with_comments(&mut app);
    assert!(letter(&mut app, "m"));
    assert!(letter(&mut app, "l"));
    assert_eq!(selected(&app), Some((0, None)));
    assert!(named(&mut app, NamedKey::ArrowDown));
    assert!(named(&mut app, NamedKey::Delete));
    assert_eq!(
        selected(&app),
        Some((1, Some(8))),
        "the first press only asks"
    );
    assert!(named(&mut app, NamedKey::ArrowUp));
    assert_eq!(selected(&app), Some((0, None)), "moving disarms");
    assert!(
        named(&mut app, NamedKey::Backspace),
        "a Mac's delete key asks too and never reaches the terminal"
    );
    assert_eq!(selected(&app), Some((0, Some(7))));
    assert!(letter(&mut app, "e"));
    assert_eq!(boxed(&app).title(), "Edit comment");
    assert_eq!(boxed(&app).editor.text(), "check overflow");
    assert_eq!(box_params(&app)["id"], 7);
    // Editing goes to where the comment is: the list is left.
    assert_eq!(app.panels.review.mode, ReviewMode::Normal);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
}

#[test]
fn choosing_another_file_drops_the_selected_lines() {
    let mut app = review_app();
    app.panels.changes.files.push(ChangedFile {
        path: "b.rs".into(),
        status: 'M',
    });
    app.panels
        .changes
        .diff
        .push_str(&DIFF.replace("a.rs", "b.rs"));
    app.panels.review.select = Some((1, 3));
    assert!(named(&mut app, NamedKey::ArrowDown));
    assert_eq!(app.panels.selected, 1);
    assert_eq!(app.panels.review.select, None, "by key");
    app.panels.review.select = Some((1, 3));
    let rect = app.geometry().right_panel.unwrap();
    let list = panel_layout(rect, &app.panels).list;
    app.pointer = (
        f64::from((list[0] + 60.0) * app.scale),
        f64::from((list[1] + 15.0) * app.scale),
    );
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.panels.selected, 0);
    assert_eq!(app.panels.review.select, None, "by click");
}

#[test]
fn space_and_delete_in_a_mode_never_reach_the_run_behind_the_diff() {
    let mut app = review_app();
    app.panels.run_evidence = Some(RunEvidence {
        view: RunView::Changes,
        git_loaded: true,
        pinned_known: true,
        run_id: "r1".into(),
        ..RunEvidence::default()
    });
    with_comments(&mut app);
    let ticket = app.panels.run_io_next_ticket;
    assert!(letter(&mut app, "m"));
    for key in [NamedKey::Space, NamedKey::Delete] {
        assert!(named(&mut app, key));
    }
    assert!(letter(&mut app, "l"));
    for key in [NamedKey::Delete, NamedKey::Space] {
        assert!(named(&mut app, key));
    }
    assert_eq!(app.panels.run_io_next_ticket, ticket, "no pin, no prune");
    // Outside the modes the same key is the run's.
    app.panels.review.mode = ReviewMode::Normal;
    assert!(named(&mut app, NamedKey::Space));
    assert_ne!(app.panels.run_io_next_ticket, ticket);
}

#[test]
fn a_clicked_panel_leaves_m_and_other_letters_to_the_terminal() {
    let mut app = review_app();
    app.panels.focus = None;
    app.panels.keyboard_focus = false;
    app.sync();
    let rect = app.geometry().right_panel.unwrap();
    let layout = panel_layout(rect, &app.panels);
    let point = [
        layout.body[0] + 80.0,
        layout.body[1] + layout.head + 18.0 * 2.5,
    ];
    assert!(contains(layout.body, point));
    app.pointer = (
        f64::from(point[0] * app.scale),
        f64::from(point[1] * app.scale),
    );
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    assert_eq!(
        app.panels.review.select,
        Some((2, 2)),
        "the press selected the row"
    );
    assert_eq!(app.panels.review.mode, ReviewMode::Normal);
    for c in ["m", "l", "s"] {
        assert!(!letter(&mut app, c), "{c} goes to the terminal");
    }
    let session = app.active_session().unwrap().to_owned();
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("m".into()),
        bare: WinitKey::Character("m".into()),
        text: Some("m".into()),
        repeat: false,
    });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let typed = app.rt.screen(&session).is_some_and(|(screen, _)| {
            screen
                .rows
                .iter()
                .any(|row| row.iter().any(|cell| cell.text == "m"))
        });
        if typed {
            break;
        }
        assert!(std::time::Instant::now() < until, "the pane never echoed m");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(app.panels.review.mode, ReviewMode::Normal);
}

#[test]
fn the_pointer_comments_from_the_gutter_and_extends_with_shift() {
    let mut app = review_app();
    let press = |app: &mut App, x: f32, row: f32| {
        let rect = app.geometry().right_panel.unwrap();
        let layout = panel_layout(rect, &app.panels);
        let body = layout.body;
        let y = body[1] + layout.head + 18.0 * (row + 0.5);
        app.pointer = (
            f64::from((body[0] + x) * app.scale),
            f64::from(y * app.scale),
        );
        assert!(app.panel_click_at_pointer());
        app.left_release();
    };
    press(&mut app, 80.0, 1.0);
    app.modifiers = winit::keyboard::ModifiersState::SHIFT;
    press(&mut app, 80.0, 3.0);
    app.modifiers = Default::default();
    assert_eq!(app.panels.review.select, Some((1, 3)));
    press(&mut app, 4.0, 2.0);
    let p = box_params(&app);
    assert_eq!(
        (p["line"].as_u64(), p["end_line"].as_u64()),
        (Some(1), Some(2))
    );
    app.form = None;
    app.set_overlay(Overlay::None);
    press(&mut app, 80.0, 0.0);
    assert_eq!(
        app.panels.review.select,
        Some((1, 4)),
        "the header selects its hunk"
    );
    press(&mut app, 4.0, 2.0);
    assert_eq!(box_params(&app)["side"], "new");
}

#[test]
fn a_reply_for_an_earlier_request_or_another_checkout_changes_nothing() {
    let mut app = review_app();
    app.panels.review.list_ticket = 5;
    for (ticket, repo) in [(4, REPO), (5, "/elsewhere")] {
        app.review_finished(Reply::List {
            ticket,
            repo: repo.into(),
            value: answer(),
        });
        assert!(app.panels.review.comments.is_empty());
    }
    list(&mut app, answer());
    assert_eq!(app.panels.review.comments.len(), 2);
    app.force_dirty = false;
    list(&mut app, answer());
    assert!(!app.force_dirty, "an unchanged list draws no frame");
    list(
        &mut app,
        json!({"error":{"code":"internal","message":"later"}}),
    );
    assert_eq!(
        app.panels.review.comments.len(),
        2,
        "a passing failure keeps them"
    );

    app.panels.review.agents_ticket = 9;
    app.review_finished(Reply::Agents {
        ticket: 8,
        repo: REPO.into(),
        value: json!([]),
    });
    assert!(app.panels.review.sheet.is_none());

    assert!(letter(&mut app, "m"));
    assert!(letter(&mut app, "s"));
    // `s` asked for the agents; that answer opened the sheet.
    app.panels
        .review
        .sheet
        .as_mut()
        .expect("the send sheet")
        .busy = true;
    app.panels.review.form_ticket = 30;
    app.review_finished(Reply::Send {
        ticket: 29,
        repo: REPO.into(),
        value: json!({"sent":1,"agent":"x"}),
    });
    assert!(sheet(&app).busy, "not this sheet's answer");
}

#[test]
fn send_lists_agents_keeps_the_run_and_reports_what_happened() {
    let repo = REPO;
    let agents = json!([
        {"agent":"far","kind":"custom","state":"idle","run_id":"r2","cwd":"/elsewhere"},
        {"agent":"fixer","kind":"claude","state":"idle","run_id":"r1","cwd":format!("{repo}/sub")},
        {"agent":"gone","kind":"custom","state":"done","run_id":"r3","process":{"exited":true}},
        {"agent":"asking","state":"blocked","run_id":"r4","approval_pending":true},
    ]);
    let choices = agent_choices(&agents, repo);
    let labels: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        labels,
        ["fixer", "far", "gone", "asking"],
        "this checkout first"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&choices[0].value).unwrap(),
        json!({"agent":"fixer","run_id":"r1"})
    );
    assert!(choices[2].disabled && choices[3].disabled && !choices[0].disabled);
    assert!(choices[2].detail.as_deref().unwrap().starts_with("Exited"));

    let mut app = review_app();
    with_comments(&mut app);
    app.panels.review.agents_ticket = 1;
    app.review_finished(Reply::Agents {
        ticket: 1,
        repo: REPO.into(),
        value: agents,
    });
    assert_eq!(
        sheet(&app).to(),
        "fixer",
        "the only agent that can take it here"
    );
    assert_eq!(sheet(&app).ids, [7], "outdated is left out");
    assert_eq!(
        send_summary(&json!({"sent":3,"agent":"fixer","skipped_outdated":[1],
            "skipped_resolved":[],"not_sent":[2,3],"recorded":false})),
        "Sent 3 to fixer · 1 outdated not sent · 2 didn\u{2019}t fit; send again · not recorded"
    );

    app.panels.review.form_ticket = 3;
    app.panels.review.sheet.as_mut().unwrap().busy = true;
    app.review_finished(Reply::Send {
        ticket: 3,
        repo: REPO.into(),
        value: json!({"error":{"code":"blocked","message":"fixer is blocked"}}),
    });
    assert!(!sheet(&app).busy, "the refusal stays on the sheet");
    assert_eq!(sheet(&app).error.as_deref(), Some("fixer is blocked"));
    app.panels.review.sheet.as_mut().unwrap().busy = true;
    app.review_finished(Reply::Send {
        ticket: 3,
        repo: REPO.into(),
        value: json!({"sent":1,"agent":"fixer","recorded":true}),
    });
    assert!(app.panels.review.sheet.is_none() && app.overlay == Overlay::None);
    assert_eq!(app.panels.review.status.as_deref(), Some("Sent 1 to fixer"));
}

#[test]
fn the_agent_is_chosen_only_when_it_cannot_be_mistaken() {
    let two = json!([
        {"agent":"one","run_id":"r1","cwd":REPO},
        {"agent":"two","run_id":"r2","cwd":REPO},
    ]);
    let open = |comments: Value, agents: &Value| {
        let mut app = review_app();
        list(&mut app, comments);
        app.open_send_sheet(agents);
        sheet(&app).to()
    };
    assert_eq!(open(answer(), &two), "Choose an agent");
    // The run it was last sent to, while it is still that run.
    let sent = |run: &str| {
        json!({"comments":[
            {"id":7,"file":"a.rs","line":2,"text":"t","state":"current",
             "sent":{"agent":"two","run_id":run,"at_ms":5},"edited_ms":9},
        ]})
    };
    assert_eq!(open(sent("r2"), &two), "two");
    assert_eq!(open(sent("gone"), &two), "Choose an agent");
}

#[test]
fn a_refused_comment_stays_in_the_box_with_why() {
    let mut app = review_app();
    assert!(letter(&mut app, "m"));
    assert!(named(&mut app, NamedKey::ArrowDown));
    assert!(named(&mut app, NamedKey::Enter));
    app.composer_text("Why here?");
    // The checkout does not exist, so Core refuses whatever it is asked.
    app.composer_submit();
    assert!(!boxed(&app).busy);
    assert_eq!(boxed(&app).editor.text(), "Why here?");
    assert!(boxed(&app).error.is_some());
}

#[test]
fn features_off_no_agents_and_nothing_new_are_said_out_loud() {
    let mut app = review_app();
    list(
        &mut app,
        json!({"error":{"code":"disabled","message":"agent features are disabled (agents.mode {enabled:true})"}}),
    );
    assert!(
        app.panels.review.off && !app.panels.review_footer(),
        "no strip until tried"
    );
    assert!(letter(&mut app, "m"));
    assert_eq!(app.panels.review.mode, ReviewMode::Normal);
    assert!(app.panels.review_footer());
    assert_eq!(app.panels.review.summary(), super::OFF_NOTE);
    assert_eq!(app.announcement_now(), super::OFF_NOTE);

    let mut app = review_app();
    with_comments(&mut app);
    app.panels.review.agents_ticket = 1;
    app.review_finished(Reply::Agents {
        ticket: 1,
        repo: REPO.into(),
        value: json!([]),
    });
    assert_eq!(sheet(&app).error.as_deref(), Some("No agents are running"));
    app.panels.review.sheet = None;
    app.panels.review.comments.retain(|c| c.id == 8);
    assert!(letter(&mut app, "m"));
    assert!(letter(&mut app, "s"));
    assert_eq!(
        app.panels.review.status.as_deref(),
        Some("Nothing new to send")
    );
    assert!(app.panels.review.sheet.is_none());

    // No snapshot from the service: nothing can be commented, and `m` stays the terminal's.
    let mut app = review_app();
    app.panels.review.tree.clear();
    assert!(!letter(&mut app, "m"));
    assert!(accessible_review(&app.panels).is_empty());
}

#[test]
fn a_new_snapshot_drops_the_selection_and_another_checkout_drops_the_comments() {
    let mut app = review_app();
    with_comments(&mut app);
    app.panels.review.select = Some((1, 2));
    let tree = app.panels.review.tree.clone();
    app.review_reading(REPO, &json!({"tree":tree,"base":"ab"}));
    assert_eq!(app.panels.review.select, Some((1, 2)), "same snapshot");
    app.review_reading(REPO, &json!({"tree":"ef".repeat(20),"base":"ab"}));
    assert_eq!(app.panels.review.select, None);
    app.review_reading(REPO, &json!({"tree":"../x","base":"ab"}));
    assert_eq!(app.panels.review.tree, "", "only an object id is kept");
    app.review_reading("/other", &json!({"tree":tree}));
    assert!(app.panels.review.comments.is_empty());
}
