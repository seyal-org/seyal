//! The wide review view, the All / Since sent choice, the send note and hunk undo, on a Changes
//! reading set up by hand. The journey against a real Core is in `review_full_journey_tests.rs`.

use super::super::kit;
use super::super::panels::review_view::{self as view, Row};
use super::super::panels::{
    ChangedFile, Changes, PanelFocus, ReviewMode, accessible_review, hunk_undoable, panel_layout,
};
use super::super::scene::contains;
use super::super::ui_tests::{app_with_real_tabs, render_until, serve_for_window_tests, window_on};
use super::support::{boxed, sent_as, sheet};
use super::*;
use crate::app::keyboard::KeyInput;
use winit::keyboard::{Key as WinitKey, NamedKey};

const REPO: &str = "/nonexistent/review-repo";
const DIFF: &str = "diff --git a/a.rs b/a.rs\n@@ -1,4 +1,4 @@\n one\n-two\n-old\n+TWO\n+NEW\n three\n\
@@ -20,2 +20,3 @@\n x\n+y\n z\ndiff --git a/b.rs b/b.rs\n@@ -1 +1 @@\n-b\n+B\n";

fn base() -> String {
    "cd".repeat(20)
}

fn answer() -> Value {
    json!({"comments":[
        {"id":7,"file":"a.rs","side":"new","line":2,"end_line":2,"text":"check overflow",
         "state":"current","revision":base()},
        {"id":8,"file":"a.rs","side":"old","line":2,"text":"was needed","state":"current",
         "revision":"ee".repeat(20)},
        {"id":9,"file":"gone.rs","side":"new","line":1,"text":"stays listed","state":"outdated",
         "revision":base()},
    ]})
}

/// An app whose checkout has two changed files, keyboard in the right panel.
fn review_app() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = Changes {
        repo: REPO.into(),
        files: vec![
            ChangedFile {
                path: "a.rs".into(),
                status: 'M',
            },
            ChangedFile {
                path: "b.rs".into(),
                status: 'M',
            },
        ],
        diff: DIFF.into(),
        ..Changes::default()
    };
    app.panels.review.reset(REPO);
    app.panels.review.tree = "ab".repeat(20);
    app.panels.review.base = base();
    app.panels.keyboard_focus = true;
    app
}

fn listed(app: &mut App, value: Value) {
    let ticket = app.panels.review.list_ticket;
    app.review_finished(Reply::List {
        ticket,
        repo: REPO.into(),
        value,
    });
}

fn view_app() -> App {
    let mut app = review_app();
    listed(&mut app, answer());
    app.review_open_view();
    assert!(app.review_front());
    app
}

fn input(key: WinitKey, text: Option<&str>) -> KeyInput {
    KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    }
}

fn press(app: &mut App, key: NamedKey) {
    app.handle_key(&input(WinitKey::Named(key), None));
}

fn letter(app: &mut App, c: &str) {
    app.handle_key(&input(WinitKey::Character(c.into()), Some(c)));
}

fn point_at(app: &mut App, rect: [f32; 4]) {
    let (x, y) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    app.pointer = (f64::from(x * app.scale), f64::from(y * app.scale));
}

fn click(app: &mut App, rect: [f32; 4]) {
    point_at(app, rect);
    assert!(app.cx_press(), "the view takes the press");
    app.left_release();
}

fn view_rows(app: &App) -> Vec<Row> {
    let layout = app.review_view_layout();
    view::rows(
        &app.panels,
        app.panels.review.view.split && layout.split_allowed,
        layout.diff[2],
    )
}

/// The screen rectangle of the row holding diff line `line`, in the half given.
fn row_rect(app: &App, line: usize, right: bool) -> [f32; 4] {
    let layout = app.review_view_layout();
    let rows = view_rows(app);
    let at = view::row_index(&rows, line).expect("the row");
    let strip = view::strip(&app.panels, &rows, &layout);
    let mut r = layout.place(&strip, app.panels.review.view.first, at);
    if app.panels.review.view.split && layout.split_allowed {
        r[2] *= 0.5;
        if right {
            r[0] += r[2];
        }
    }
    r
}

#[test]
fn split_needs_a_wide_window_and_pairs_removed_lines_with_added_ones() {
    let mut app = view_app();
    let wide = app.review_view_layout();
    assert!(wide.split_allowed, "{wide:?}");
    letter(&mut app, "u");
    let rows = view_rows(&app);
    // `two`/`old` sit beside `TWO`/`NEW`, the context lines on both sides.
    let pairs: Vec<_> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Line { left, right } => Some((*left, *right)),
            _ => None,
        })
        .take(4)
        .collect();
    assert_eq!(
        pairs,
        [
            (Some(1), Some(1)),
            (Some(2), Some(4)),
            (Some(3), Some(5)),
            (Some(6), Some(6))
        ]
    );
    app.viewport_size = (900, 600);
    let narrow = app.review_view_layout();
    assert!(!narrow.split_allowed, "{narrow:?}");
    assert!(narrow.files[2] <= 0.0 || narrow.files[2] >= 180.0);
    // Kept as chosen, drawn unified: each line is a row of its own.
    assert!(app.panels.review.view.split);
    assert!(
        view_rows(&app)
            .iter()
            .all(|r| !matches!(r, Row::Line { left, right } if left != right))
    );
    letter(&mut app, "u");
    letter(&mut app, "u");
    assert_eq!(
        app.panels.review.status.as_deref(),
        Some("Too narrow for side by side")
    );
}

#[test]
fn a_comment_of_two_thousand_characters_is_shown_and_spoken_whole() {
    let long: String = (0..2000)
        .map(|i| if i % 9 == 8 { ' ' } else { 'a' })
        .collect();
    let mut app = view_app();
    listed(
        &mut app,
        json!({"comments":[{"id":7,"file":"a.rs","side":"new","line":2,"text":long,
                "state":"current"}]}),
    );
    let shown: String = view_rows(&app)
        .iter()
        .filter_map(|r| match r {
            Row::Body(7, part) => Some(part.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, long);
    let panel = app.review_view_accessible();
    let spoken: String = panel
        .rows
        .iter()
        .filter_map(|(_, words, _)| {
            words
                .strip_prefix("Comment continued: ")
                .map(str::to_owned)
                .or_else(|| {
                    words
                        .split_once("Not sent. ")
                        .map(|(_, rest)| rest.to_owned())
                })
        })
        .collect();
    assert_eq!(spoken, long);
    assert!(panel.rows.iter().all(|(_, words, _)| words.len() <= 600));
    // It scrolls: every row is reachable.
    for _ in 0..40 {
        press(&mut app, NamedKey::PageDown);
    }
    // At the end: one more page moves nothing (the rows have different heights, so the count of
    // rows that fit is not the test).
    let end = app.panels.review.view.first;
    assert!(end > 0);
    press(&mut app, NamedKey::PageDown);
    assert_eq!(app.panels.review.view.first, end);
}

#[test]
fn an_old_side_comment_of_another_base_marks_no_row_and_stays_listed_and_sendable() {
    let mut app = view_app();
    let old = app.panels.review.comments[1].clone();
    assert!(old.elsewhere && old.sendable());
    assert_eq!(old.meta(), "Made on an earlier version");
    let rows = view_rows(&app);
    assert_eq!(rows[0], Row::Note("Not on a line of this diff"));
    assert_eq!(rows[1], Row::Head(8));
    // Made on this base, it marks its removed line again.
    app.panels.review.base = "ee".repeat(20);
    app.panels.review.place();
    assert!(!app.panels.review.comments[1].elsewhere);
    assert_eq!(view_rows(&app)[0], Row::Hunk(0));
    // A file with a comment and no changes is listed, and chosen shows the comment.
    let files = view::files(&app.panels);
    assert_eq!(files[2].path, "gone.rs");
    assert_eq!(files[2].status, None);
    letter(&mut app, "]");
    letter(&mut app, "]");
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("gone.rs"));
    assert!(view_rows(&app).contains(&Row::Head(9)));
}

#[test]
fn the_keys_move_comment_and_leave_and_a_form_returns_to_the_view() {
    let mut app = view_app();
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.panels.review.view.cursor, 2);
    press(&mut app, NamedKey::Enter);
    assert!(boxed(&app).focused, "written under the line, in the view");
    assert!(app.review_front());
    // Connections is not up and must not behave as if it were.
    assert!(!app.cx_is_under());
    assert_eq!(app.cx_sidebar_yields(700.0), None);
    press(&mut app, NamedKey::Escape);
    assert!(app.review_front(), "back to the view");
    app.modifiers = winit::keyboard::ModifiersState::SHIFT;
    press(&mut app, NamedKey::ArrowDown);
    app.modifiers = Default::default();
    assert_eq!(app.panels.review.view.anchor, Some(2));
    press(&mut app, NamedKey::Escape);
    assert!(app.review_front(), "Esc clears the selection first");
    assert_eq!(app.panels.review.view.anchor, None);
    press(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn a_comment_is_chosen_resolved_and_deleted_from_the_view() {
    let mut app = view_app();
    letter(&mut app, "l");
    assert_eq!(app.panels.review.view.comment, Some(7));
    press(&mut app, NamedKey::Backspace);
    assert_eq!(app.panels.review.view.armed, Some(7), "asked first");
    letter(&mut app, "l");
    assert_eq!(app.panels.review.view.armed, None, "another key disarms");
    letter(&mut app, "e");
    assert_eq!(boxed(&app).title(), "Edit comment");
}

#[test]
fn presses_find_the_controls_of_the_view() {
    let mut app = view_app();
    // Line press selects, gutter press opens the form.
    let line = row_rect(&app, 3, true);
    click(&mut app, line);
    assert_eq!(app.panels.review.view.cursor, 3);
    let mut gutter = row_rect(&app, 5, true);
    gutter[2] = 12.0;
    click(&mut app, gutter);
    assert!(boxed(&app).title().starts_with("Comment on line"));
    app.panels.review.composer = None;
    assert!(app.review_front());
    // The `@@` row's Undo asks before anything changes, Cancel focused.
    let undo =
        super::super::panels::review_card::buttons(row_rect(&app, 0, true), 0.0, false, false);
    assert!(undo[0].0[0] < undo[2].0[0]);
    let button = super::super::panels::hunk_undo_button(row_rect(&app, 0, true));
    click(&mut app, button);
    let card = app.confirm.as_ref().expect("the question");
    assert_eq!(card.title, "Undo this change?");
    assert_eq!(card.focus, 0);
    assert_eq!(card.subject, "a.rs, lines 1-4");
    assert_eq!(card.detail, "Only the working file changes.");
    assert_eq!(
        card.agents.as_deref(),
        Some("A checkpoint is saved first; you can undo this.")
    );
    assert_eq!(card.params["hunk"], "@@ -1,4 +1,4 @@");
    assert_eq!(card.params["base"], base());
    assert!(card.params.get("allow_active").is_none());
    assert!(app.cx_is_under(), "the tab stays under the question");
    app.close_confirm(false);
    assert!(app.review_front());
    // Head buttons of a comment. The tab has no close button of its own in the page: ⌘W and the
    // tab's button close it.
    let head = view::row_index(&view_rows(&app), 1);
    assert!(head.is_some());
    app.request_close_window_tab(&app.window_tabs.ids()[0].clone());
    assert!(!app.review_front());
}

#[test]
fn a_press_outside_the_view_closes_no_tab_and_goes_on() {
    let mut app = view_app();
    let sidebar = app.geometry().left_panel.expect("the sidebar");
    point_at(&mut app, sidebar);
    assert!(!app.cx_press());
    assert!(app.review_front(), "the sidebar's press is the sidebar's");
}

#[test]
fn a_narrow_view_steps_through_files_and_the_wheel_scrolls_each_column() {
    let mut app = view_app();
    app.viewport_size = (900, 600);
    let layout = app.review_view_layout();
    assert!(layout.files[2] <= 0.0);
    click(&mut app, layout.next);
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("b.rs"));
    click(&mut app, layout.prev);
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("a.rs"));
    point_at(&mut app, layout.diff);
    assert!(app.cx_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -2.0)));
}

#[test]
fn only_an_exactly_undoable_hunk_offers_undo() {
    let mut app = review_app();
    let lines = app.panels.review_rows().0;
    let hunks: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].1.starts_with("@@"))
        .collect();
    assert!(hunks.iter().all(|&i| hunk_undoable(&app.panels, &lines, i)));
    app.panels.changes.truncated = true;
    assert!(hunk_undoable(&app.panels, &lines, hunks[0]));
    assert!(!hunk_undoable(&app.panels, &lines, hunks[1]), "cut short");
    app.panels.changes.truncated = false;
    app.panels.changes.files[0].status = 'A';
    assert!(!hunk_undoable(&app.panels, &lines, hunks[0]));
    app.panels.changes.files[0].status = 'M';
    app.panels.review.tree.clear();
    assert!(!hunk_undoable(&app.panels, &lines, hunks[0]));
}

fn reverted(app: &mut App, params: Value, value: Value) {
    app.review_finished(Reply::Reverted {
        repo: REPO.into(),
        params,
        value,
    });
}

#[test]
fn an_undo_offers_put_back_and_a_working_agent_is_asked_about_by_name() {
    let mut app = view_app();
    let undo = json!({"action":"changes.revert_hunk",
        "params":{"path":REPO,"file":"a.rs","tree":"f","from":"c"}});
    reverted(
        &mut app,
        json!({"path":REPO,"file":"a.rs","hunk":"@@"}),
        json!({"verified":true,"safety_checkpoint":"c","undo":undo}),
    );
    assert_eq!(app.panels.review.undo, Some(undo["params"].clone()));
    assert!(
        app.panels
            .review
            .summary()
            .starts_with("Change undone \u{b7} ")
    );
    assert!(app.panels.review_footer());
    let put = undo["params"].clone();
    reverted(
        &mut app,
        put.clone(),
        json!({"error":{"code":"active_writer",
            "message":"[\"fixer\"] is working in this directory; wait for it or pass allow_active"}}),
    );
    let card = app.confirm.as_ref().expect("the second question");
    assert_eq!(card.title, "Undo while an agent works?");
    assert_eq!(card.detail, "fixer is working in this checkout.");
    assert_eq!(card.focus, 0);
    assert_eq!(card.params["allow_active"], true);
    assert_eq!(card.params["from"], "c");
    app.close_confirm(false);
    assert!(app.review_front());
    reverted(&mut app, put, json!({"verified":true,"undo":null}));
    assert_eq!(app.panels.review.undo, None);
    assert_eq!(app.panels.review.status.as_deref(), Some("Change put back"));
}

#[test]
fn since_is_offered_after_a_send_and_falls_back_to_all_when_it_goes() {
    let mut app = review_app();
    listed(&mut app, answer());
    assert!(!app.panels.since_shown());
    assert!(
        accessible_review(&app.panels)
            .iter()
            .all(|p| p.rows.iter().all(|r| !r.1.contains("since")))
    );
    let mut with = answer();
    with["since"] = json!({"begin":"sent-1","at_ms":5});
    listed(&mut app, with.clone());
    assert!(app.panels.since_shown());
    assert_eq!(app.changes_params(REPO), json!({"path":REPO}));
    let rect = app.geometry().right_panel.expect("the panel");
    let layout = panel_layout(rect, &app.panels);
    let [x, y, w, h] = layout.since;
    point_at(&mut app, [x + w * 0.5, y, w * 0.5, h]);
    let point = app.logical_pointer();
    assert!(app.review_click(&layout, point));
    assert!(app.panels.review.show_since);
    assert_eq!(
        app.changes_params(REPO),
        json!({"path":REPO,"begin":"sent-1"})
    );
    // An empty since view keeps the panel: Auto would otherwise hide it.
    app.panels.changes.files.clear();
    assert!(app.panels.right_shown());
    // A passing failure keeps it; a list without `since` goes back to All.
    listed(
        &mut app,
        json!({"error":{"code":"git_failed","message":"no"}}),
    );
    assert!(app.panels.review.show_since);
    listed(&mut app, answer());
    assert!(!app.panels.review.show_since);
    assert_eq!(app.panels.review.since, None);
    assert_eq!(app.changes_params(REPO), json!({"path":REPO}));
}

fn agents(app: &mut App) {
    let ticket = app.panels.review.agents_ticket;
    app.review_finished(Reply::Agents {
        ticket,
        repo: REPO.into(),
        value: json!([{"agent":"fixer","run_id":"r1","kind":"fake","state":"idle","cwd":REPO}]),
    });
}

#[test]
fn the_send_sheet_has_an_optional_note_and_stays_in_the_view() {
    let mut app = view_app();
    letter(&mut app, "s");
    // No agent runs here; answer as if one did.
    app.panels.review.sheet = None;
    agents(&mut app);
    assert!(app.review_front());
    // The only agent of this checkout is chosen, so typing is the message.
    assert_eq!(sheet(&app).to(), "fixer");
    app.composer_text("Please\nfix these");
    assert_eq!(sheet(&app).message.text(), "Please\nfix these");
    // A note that leaves no room for a comment is told on the sheet.
    sent_as(&mut app, 5);
    app.review_finished(Reply::Send {
        ticket: 5,
        value: json!({"error":{"code":"limit","message":"Too long with the comments"}}),
    });
    assert!(sheet(&app).error.is_some());
    assert_eq!(sheet(&app).message.text(), "Please\nfix these");
    press(&mut app, NamedKey::Escape);
    assert!(app.panels.review.sheet.is_none() && app.review_front());
}

#[test]
fn each_state_of_the_view_says_what_it_is() {
    let mut app = review_app();
    app.panels.changes = Changes::default();
    app.panels.loading = Some(REPO.into());
    assert_eq!(
        view::empty_words(&app.panels, true).map(|w| w.0),
        Some("Reading changes")
    );
    app.panels.loading = None;
    assert_eq!(
        view::empty_words(&app.panels, true).map(|w| w.0),
        Some("No repository")
    );
    app.panels.changes.repo = REPO.into();
    assert_eq!(
        view::empty_words(&app.panels, true).map(|w| w.0),
        Some("No changes")
    );
    app.panels.review.show_since = true;
    assert_eq!(
        view::empty_words(&app.panels, true).map(|w| w.0),
        Some("Nothing changed since you sent")
    );
    app.panels.changes.error = Some("git failed".into());
    assert_eq!(
        view::empty_words(&app.panels, true),
        Some(("Changes unavailable", "git failed".into()))
    );
}

#[test]
fn a_comment_reopened_after_its_send_is_unsent_until_sent_again() {
    let mut app = view_app();
    let one = |resolved: Value, sent_at: u64, reopened: Value| {
        json!({"comments":[{"id":7,"file":"a.rs","side":"new","line":2,"text":"t",
            "state":"current","resolved":resolved,"reopened_ms":reopened,
            "sent":{"agent":"fixer","at_ms":sent_at}}]})
    };
    listed(&mut app, one(Value::Null, 10, Value::Null));
    let c = app.panels.review.comments[0].clone();
    assert!(!c.unsent() && !c.sendable());
    assert_eq!(c.meta(), "Sent to fixer");
    listed(
        &mut app,
        one(json!({"by":"agent","at_ms":15}), 10, Value::Null),
    );
    assert!(!app.panels.review.comments[0].sendable());
    listed(&mut app, one(Value::Null, 10, json!(20)));
    let c = app.panels.review.comments[0].clone();
    assert!(c.unsent() && c.sendable());
    assert_eq!(c.meta(), "Sent to fixer, reopened since");
    // The view says so, and Send takes it.
    let spoken = app.review_view_accessible();
    assert!(
        spoken
            .rows
            .iter()
            .any(|r| r.1.contains("Sent to fixer, reopened since"))
    );
    letter(&mut app, "s");
    if app.panels.review.sheet.is_none() {
        agents(&mut app);
    }
    assert_eq!(sheet(&app).ids, [7]);
    app.panels.review.sheet = None;
    listed(&mut app, one(Value::Null, 30, json!(20)));
    assert!(!app.panels.review.comments[0].sendable(), "sent again");
}

#[test]
fn the_split_cursor_is_ringed_on_whichever_half_holds_its_line() {
    assert_eq!(view::cursor_half(Some(4), Some(5), 5, false), Some(true));
    assert_eq!(view::cursor_half(Some(4), Some(5), 4, true), Some(false));
    assert_eq!(view::cursor_half(Some(6), Some(6), 6, true), Some(true));
    assert_eq!(view::cursor_half(Some(6), Some(6), 6, false), Some(false));
    assert_eq!(view::cursor_half(None, Some(5), 4, false), None);
    let mut app = view_app();
    // Unified, on an added line, then Split.
    app.panels.review.view.cursor = 4;
    letter(&mut app, "u");
    assert!(app.panels.review.view.right_side);
    letter(&mut app, "u");
    app.panels.review.view.cursor = 2;
    letter(&mut app, "u");
    assert!(!app.panels.review.view.right_side);
}

#[test]
fn a_key_never_acts_on_a_line_that_is_not_on_screen() {
    let mut app = view_app();
    let long = "x".repeat(2000);
    listed(
        &mut app,
        json!({"comments":[{"id":7,"file":"a.rs","side":"new","line":1,"text":long,
            "state":"current"}]}),
    );
    app.viewport_size = (900, 300);
    for _ in 0..40 {
        press(&mut app, NamedKey::PageDown);
    }
    for key in ["enter", "r"] {
        app.panels.review.view.first = 1000;
        app.panels.review.view.cursor = 0;
        if key == "r" {
            letter(&mut app, "r");
        } else {
            press(&mut app, NamedKey::Enter);
        }
        assert!(
            app.panels.review.composer.is_none() && app.confirm.is_none(),
            "{key} acted unseen"
        );
        assert!(app.panels.review.view.first < view_rows(&app).len());
        let rows = view_rows(&app);
        let at = view::row_index(&rows, 0).unwrap();
        let first = app.panels.review.view.first;
        assert!(at >= first && at < first + app.review_view_layout().visible());
    }
    press(&mut app, NamedKey::Enter);
    assert!(boxed(&app).open, "seen now, so it acts");
}

#[test]
fn opening_the_view_closes_a_retained_run_or_an_agent_view_first() {
    for agent in [false, true] {
        let mut app = review_app();
        if agent {
            app.panels.agent_changes = Some(super::super::panels::AgentChanges {
                agent: "fixer".into(),
                requested: true,
                ..Default::default()
            });
        } else {
            app.panels.run_evidence = Some(Default::default());
        }
        let ticket = app.panels.changes_request_id;
        app.review_reread();
        assert_eq!(app.panels.changes_request_id, ticket, "left alone");
        assert_eq!(app.panels.changes.files.len(), 2);
        app.review_open_view();
        assert!(app.review_front());
        assert!(app.panels.agent_changes.is_none(), "{agent}");
        assert!(app.panels.run_evidence.is_none(), "{agent}");
        assert!(
            app.panels.changes_request_id != ticket,
            "old answers are dropped"
        );
    }
}

#[test]
fn an_empty_since_view_keeps_the_panel_only_in_its_own_repository() {
    let mut app = review_app();
    app.panels.pref = super::super::panels::RightPref::Auto;
    app.panels.changes.files.clear();
    app.panels.review.show_since = true;
    assert!(
        !app.panels.right_shown(),
        "the focused pane has no repository"
    );
    let mut rows = app.panels.rows.clone();
    for row in rows.iter_mut().filter(|r| r.focused) {
        row.repo = Some(REPO.into());
    }
    app.panels.replace_pane_rows(rows);
    assert!(app.panels.right_shown());
}

#[test]
fn the_rows_are_built_without_searching_them_for_every_comment() {
    let mut app = view_app();
    let mut diff = String::from("diff --git a/a.rs b/a.rs\n@@ -1,4000 +1,4000 @@\n");
    for n in 0..3999 {
        diff.push_str(&format!(" line {n}\n"));
    }
    app.panels.changes.diff = diff.into();
    let comments: Vec<Value> = (1..=20)
        .map(|i| {
            json!({"id":i,"file":"a.rs","side":"new","line":i * 100,"text":"t",
            "state":"current"})
        })
        .collect();
    listed(&mut app, json!({ "comments": comments }));
    view::HOLDS.with(|n| n.set(0));
    let rows = view_rows(&app);
    assert_eq!(view::HOLDS.with(std::cell::Cell::get), 0);
    // Each comment sits right under its line.
    let head = rows.iter().position(|r| *r == Row::Head(3)).unwrap();
    assert!(rows[head - 1].holds(300), "{:?}", rows[head - 1]);
    assert_eq!(
        rows.iter().filter(|r| matches!(r, Row::Head(_))).count(),
        20
    );
}

#[test]
fn z_puts_the_change_back_from_the_view_and_the_line_cursor() {
    for wide in [true, false] {
        let mut app = if wide { view_app() } else { review_app() };
        app.panels.review.undo = Some(json!({"path":REPO,"file":"a.rs","tree":"f","from":"c"}));
        if wide {
            letter(&mut app, "z");
        } else {
            // With the undone hunk gone, M opens the list instead of the cursor.
            app.panels.changes.files.clear();
            app.panels.changes.diff = Default::default();
            listed(&mut app, answer());
            letter(&mut app, "m");
            letter(&mut app, "z");
        }
        // The stand-in checkout refuses; the put-back was asked for.
        assert!(app.panels.review.status.is_some(), "{wide}");
        assert!(!app.panels.review.reverting, "answered");
    }
}

#[test]
fn one_undo_at_a_time_and_counts_stay_beside_it_until_the_next_send() {
    let mut app = view_app();
    app.panels.review.undo = Some(json!({"path":REPO,"file":"a.rs","tree":"f","from":"c"}));
    app.panels.review.reverting = true;
    app.review_undo_last();
    assert_eq!(
        app.panels.review.status, None,
        "ignored while one is on its way"
    );
    reverted(
        &mut app,
        json!({"path":REPO,"file":"a.rs","hunk":"@@"}),
        json!({"verified":true,"undo":{"action":"changes.revert_hunk","params":{"from":"c"}}}),
    );
    listed(&mut app, answer());
    assert_eq!(
        app.panels.review.summary(),
        "Change undone \u{b7} 3 comments"
    );
    sent_as(&mut app, 9);
    app.review_finished(Reply::Send {
        ticket: 9,
        value: json!({"sent":1,"agent":"fixer"}),
    });
    assert_eq!(app.panels.review.undo, None);
}

#[test]
fn an_undo_answered_after_the_checkout_changed_is_still_told() {
    let mut app = view_app();
    app.panels.review.reset("/nonexistent/other");
    reverted(
        &mut app,
        json!({"path":REPO,"file":"a.rs","hunk":"@@"}),
        json!({"verified":true}),
    );
    assert_eq!(
        app.notices.latest().map(|n| n.text.as_str()),
        Some("Change undone in a.rs (review-repo)")
    );
}

#[test]
fn a_shorter_file_list_is_not_left_scrolled_past_its_end() {
    let mut app = view_app();
    app.panels.review.view.file_first = 50;
    let layout = app.review_view_layout();
    let top = [layout.files[0], layout.files[1], layout.files[2], 30.0];
    click(&mut app, top);
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("a.rs"));
}

#[test]
fn with_nothing_changed_since_the_send_the_view_says_so_above_the_comments() {
    let mut app = view_app();
    app.panels.review.show_since = true;
    app.panels.changes.files.clear();
    app.panels.changes.diff = Default::default();
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("a.rs"));
    let rows = view_rows(&app);
    assert_eq!(rows[0], Row::Note("Nothing changed since you sent"));
    assert!(rows.contains(&Row::Head(7)));
}

#[test]
fn a_screen_reader_meets_the_header_files_sides_and_comments() {
    let mut app = view_app();
    letter(&mut app, "u");
    let panel = app.review_view_accessible();
    assert!(view::view_owns(panel.id) && super::super::cx::owns(panel.id));
    let words: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert!(
        !words.contains(&"Close the review view"),
        "the tab has the close button, the page none"
    );
    for want in [
        "Side by side",
        "File a.rs, M, 2 comments",
        "old side, Removed line 2: two",
        "new side, Added line 2: TWO, has comment: check overflow",
        "Comment on a.rs:2. Not sent. check overflow",
        "Edit comment on a.rs:2",
    ] {
        assert!(words.contains(&want), "{want} not in {words:#?}");
    }
    let file = panel
        .rows
        .iter()
        .find(|r| r.1.starts_with("File b.rs"))
        .unwrap();
    app.review_view_accessible_click(file.0);
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("b.rs"));
}

#[test]
fn the_palette_rows_show_only_for_a_pane_in_a_repository() {
    let app = review_app();
    assert!(app.review_palette_rows().is_empty());
    let extras = app.palette_extras();
    assert!(extras.iter().all(|r| r["group"] != "Review"));
}

#[test]
fn the_panel_hint_and_line_cursor_keys_open_the_view_and_ask_to_undo() {
    let mut app = review_app();
    letter(&mut app, "m");
    assert!(matches!(app.panels.review.mode, ReviewMode::Cursor { .. }));
    letter(&mut app, "r");
    assert_eq!(
        app.confirm.as_ref().map(|c| c.title.as_str()),
        Some("Undo this change?")
    );
    app.close_confirm(false);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    // Still in the line cursor the question was asked from.
    letter(&mut app, "w");
    assert!(app.review_front());
    assert_eq!(app.panels.review.mode, ReviewMode::Normal);
    let rect = app.geometry().right_panel.unwrap();
    let body = panel_layout(rect, &app.panels).body;
    assert!(contains(body, [body[0] + 1.0, body[1] + 1.0]));
    assert!(kit::button_width("Wide", None, true) > 0.0);
}

#[test]
fn opening_the_view_keeps_every_pane_size_and_nothing_typed_reaches_a_terminal() {
    let service = Runtime::new();
    let sock = serve_for_window_tests(service.clone());
    let mut app = window_on(&sock);
    app.animations = false;
    let pane = app.focused.clone();
    app.action("pane.split", json!({"pane":pane,"dir":"right"}));
    app.refresh_layout();
    let sizes = |app: &mut App| {
        app.force_dirty = true;
        app.sync();
        let terminals: Vec<(u16, usize)> = app
            .views
            .iter()
            .map(|v| {
                let screen = service.session(&v.session).unwrap().snapshot().screen;
                (screen.cols, screen.rows.len())
            })
            .collect();
        (app.pane_sizes.clone(), terminals)
    };
    render_until(&mut app, "");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let before = sizes(&mut app);
    assert_eq!(app.views.len(), 2);
    app.review_open_view();
    for _ in 0..3 {
        assert_eq!(sizes(&mut app), before, "open");
    }
    for c in "secretkeys".chars() {
        let s = c.to_string();
        if !app.review_front() {
            break;
        }
        // Letters that are view keys are taken too; none goes to a shell.
        letter(&mut app, &s);
        if app.overlay == Overlay::Palette {
            press(&mut app, NamedKey::Escape);
        }
    }
    app.ime_commit("imetext".into());
    app.cx_paste();
    app.cx_text("pastedtext\n");
    press(&mut app, NamedKey::Enter);
    press(&mut app, NamedKey::Tab);
    press(&mut app, NamedKey::Space);
    std::thread::sleep(std::time::Duration::from_millis(300));
    // Rows are joined: after a long prompt a word wraps, and a search by line would miss it, a
    // leaked one as well as the control below.
    let read = |app: &mut App| {
        app.views
            .clone()
            .iter()
            .map(|v| {
                app.call("session.read", json!({"session":v.session}))["text"]
                    .as_str()
                    .unwrap_or("")
                    .replace('\n', "")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let seen = read(&mut app);
    for leaked in ["secret", "keys", "imetext", "pastedtext"] {
        assert!(
            !seen.contains(leaked),
            "{leaked} reached a terminal: {seen}"
        );
    }
    app.cx_reset_for_test();
    assert_eq!(sizes(&mut app), before, "closed");
    // The control: with the view closed, the same calls do reach the pane.
    app.ime_commit("reaches".into());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !read(&mut app).contains("reaches") {
        assert!(std::time::Instant::now() < end, "typing never arrived");
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

fn attributed_changes(second: bool) -> Changes {
    let alpha = json!({"agent":"alpha","run_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"});
    let zeta = json!({"agent":"zeta","run_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"});
    let shared = if second {
        json!([alpha.clone(), zeta])
    } else {
        json!([alpha.clone()])
    };
    super::super::panels::parse_changes(
        REPO,
        &json!({
            "files":[{"path":"a.rs","status":"M"},{"path":"package.json","status":"M"},
                     {"path":"b.rs","status":"M"}],
            "diff":DIFF,
            "attribution":{
                "a.rs":{"agents":[alpha],"changed_since":false},
                "package.json":{"agents":shared,"changed_since":true}
            }
        }),
    )
}

#[test]
fn review_groups_a_shared_file_twice_and_keeps_unreported_files_separate() {
    let mut app = view_app();
    let layout = app.review_view_layout();
    app.panels.changes = attributed_changes(false);
    let rows = view::accessible_view(&app.panels, &layout).rows;
    assert!(
        !rows
            .iter()
            .any(|(_, label, _)| label == "alpha" || label == "You, or not known")
    );
    app.panels.changes = attributed_changes(true);
    app.panels.activity = super::super::panels::parse_activity(&json!({"activity":{"agents":[
        {"agent":"alpha","state":"idle"},
        {"agent":"zeta","state":"blocked"}
    ]}}));
    let rows = view::accessible_view(&app.panels, &layout).rows;
    let at = |needle: &str| {
        rows.iter()
            .position(|(_, label, _)| label == needle)
            .unwrap()
    };
    assert!(at("zeta") < at("alpha"));
    assert!(at("alpha") < at("You, or not known"));
    let shared: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, (_, label, _))| {
            label.starts_with("File package.json")
                && label.contains("Two agents")
                && label.contains("Changed since")
        })
        .collect();
    assert_eq!(shared.len(), 2);
    assert!(shared[0].0 < at("alpha") && shared[1].0 > at("alpha"));
    let unknown = rows
        .iter()
        .position(|(_, label, _)| label.starts_with("File b.rs"))
        .unwrap();
    assert!(unknown > at("You, or not known"));
    app.review_view_accessible_click((shared[1].1).0);
    assert_eq!(
        view::shown_path(&app.panels).as_deref(),
        Some("package.json")
    );
}

#[test]
fn with_two_agents_the_reporter_comes_first_and_nothing_is_preselected() {
    let mut app = view_app();
    app.panels.changes = attributed_changes(true);
    listed(
        &mut app,
        json!({"comments":[
            {"id":1,"file":"a.rs","side":"new","line":2,"text":"check","state":"current","revision":base()},
            {"id":2,"file":"package.json","side":"new","line":1,"text":"check","state":"current","revision":base()}
        ]}),
    );
    // Listed with the one that reported nothing first; a.rs was reported by alpha only.
    let candidates = json!([
        {"agent":"zeta","run_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","cwd":REPO,"state":"idle"},
        {"agent":"alpha","run_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","cwd":REPO,"state":"idle"}
    ]);
    app.open_send_sheet(&candidates);
    let held = sheet(&app);
    assert!(held.picked.is_none() && held.automatic_context.is_none());
    assert_eq!(held.choices[0].label, "alpha");
    assert!(
        held.choices[0]
            .detail
            .as_deref()
            .is_some_and(|d| d.starts_with("Reported this file"))
    );
    assert!(
        !held.choices[1]
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("Reported")
    );
    // Return before a choice sends nothing.
    app.sheet_submit();
    let held = sheet(&app);
    assert!(!held.busy && held.ticket.is_none());
    assert_eq!(held.error.as_deref(), Some("Choose an agent"));
}

#[test]
fn review_send_defaults_to_the_sole_checkout_agent_despite_old_evidence() {
    let mut app = view_app();
    app.panels.changes = attributed_changes(false);
    app.panels.changes.attribution_truncated = true;
    listed(
        &mut app,
        json!({"comments":[
            {"id":1,"file":"a.rs","side":"new","line":2,"text":"check","state":"current","revision":base()}
        ]}),
    );
    app.open_send_sheet(&json!([
        {"agent":"alpha","run_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","home":{"repo":REPO}},
        {"agent":"zeta","run_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","home":{"repo":"/away"}}
    ]));
    assert_eq!(sheet(&app).to(), "alpha");
    app.sheet_close();

    let mut candidates = vec![json!({"agent":"alpha","home":{"repo":REPO}})];
    candidates.extend((0..99).map(|i| json!({"agent":format!("away{i}"),"home":{"repo":"/away"}})));
    candidates.push(json!({"agent":"second","home":{"repo":REPO}}));
    app.open_send_sheet(&json!(candidates));
    assert!(sheet(&app).picked.is_none());
}

#[test]
fn an_attribution_aware_sheet_requires_a_choice_without_current_evidence() {
    let mut app = view_app();
    app.panels.changes = super::super::panels::parse_changes(
        REPO,
        &json!({
            "files":[{"path":"a.rs","status":"M"}],
            "diff":DIFF,
            "attribution_available":true
        }),
    );
    listed(
        &mut app,
        json!({"comments":[
            {"id":1,"file":"a.rs","side":"new","line":2,"text":"check","state":"current","revision":base()}
        ]}),
    );
    let alpha = json!({"agent":"alpha","run_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","cwd":REPO,"state":"idle"});
    let zeta = json!({"agent":"zeta","run_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","cwd":"/away","state":"idle"});
    app.open_send_sheet(&json!([alpha, zeta]));
    assert!(sheet(&app).picked.is_none());
    app.sheet_close();
    app.open_send_sheet(&json!([alpha]));
    assert_eq!(sheet(&app).to(), "alpha");
    assert_eq!(sheet(&app).automatic_context.as_deref(), Some(""));
    sent_as(&mut app, 5);
    app.review_finished(Reply::Send {
        ticket: 5,
        value: json!({"error":{"code":"review_recipient_changed","message":"Choose an agent."}}),
    });
    assert!(sheet(&app).picked.is_none());
    assert!(!sheet(&app).stale);
}

#[test]
fn review_attribution_stays_readable_in_both_palettes_and_keyboard_only() {
    let mut app = view_app();
    app.panels.changes = attributed_changes(true);
    let draw = |app: &App, dark| {
        let mut scene = super::super::gpu::UiScene::default();
        view::draw(
            &mut scene,
            app.review_region(),
            &app.review_view_layout(),
            &app.panels,
            [0.0, 0.0],
            app.appearance.colors(dark, false),
        );
        scene
            .texts()
            .into_iter()
            .map(|entry| entry.text.clone())
            .collect::<Vec<_>>()
    };
    for dark in [false, true] {
        let words = draw(&app, dark);
        for label in ["alpha", "zeta", "Two agents", "You, or not known"] {
            assert!(
                words.iter().any(|word| word == label),
                "{label} in {words:?}"
            );
        }
    }
    app.viewport_size = (700, 540);
    assert_eq!(app.review_view_layout().files[2], 0.0);
    for dark in [false, true] {
        let words = draw(&app, dark);
        assert!(
            words.iter().any(|word| word.contains("a.rs · alpha")),
            "{words:?}"
        );
    }
    letter(&mut app, "]");
    assert_eq!(
        view::shown_path(&app.panels).as_deref(),
        Some("package.json")
    );
    for dark in [false, true] {
        let words = draw(&app, dark);
        assert!(
            words
                .iter()
                .any(|word| word.contains("package.json · Two agents · Changed since"))
        );
    }
    letter(&mut app, "]");
    assert_eq!(view::shown_path(&app.panels).as_deref(), Some("b.rs"));
    assert!(
        draw(&app, true)
            .iter()
            .any(|word| word.contains("b.rs · You, or not known"))
    );
}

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
    let right = app.geometry().right_panel.expect("the side panel");
    // Behind the page: a press where the panel is, is the page's.
    point_at(&mut app, right);
    assert!(app.cx_press(), "the page takes the press over the panel");
    app.left_release();
    let core = app.core_tab_ids()[0].clone();
    app.activate_tab(&core);
    assert!(!app.review_front());
    // With the tab before it, the panel is there and is pressed as ever.
    assert_eq!(app.geometry().right_panel, Some(right));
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
fn zz_a_comment_being_written_is_asked_about_before_the_window_closes() {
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
fn zz_the_last_tab_ending_does_not_drop_a_comment_being_written() {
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
fn zz_command_w_closes_the_review_while_a_comment_has_the_keys() {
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

fn zz_repo(name: &str, files: &[&str]) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("seyal-zz-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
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
fn zz_two_projects_keep_their_own_file_place_comment_and_text() {
    let (da, a) = zz_repo("a", &["a1.rs", "a2.rs", "a3.rs"]);
    let (db, b) = zz_repo("b", &["b1.rs", "b2.rs"]);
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
    let _ = (std::fs::remove_dir_all(&da), std::fs::remove_dir_all(&db));
    assert_eq!(back, (file, cursor, vec!["hi".to_owned()]));
}

#[test]
fn zz_the_palette_sends_the_review_in_front() {
    let (da, a) = zz_repo("send", &["a1.rs"]);
    let (mut app, _) = app_with_real_tabs(1);
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.show_window_tab(WindowTabKind::Review(a.clone()));
    let before = app.window_tabs.ids();
    app.launch_action("ui.review.send".into(), json!({}));
    let _ = std::fs::remove_dir_all(&da);
    assert_eq!(
        (
            app.window_tabs.ids(),
            app.review_front_repo().map(str::to_owned)
        ),
        (before, Some(a))
    );
}
