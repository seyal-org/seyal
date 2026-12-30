//! Regressions: what a person is writing stays theirs until they leave it, whatever the
//! background does, and the send sheet and drafts around it. Keys go through `handle_key`,
//! and "nothing reached the terminal" is read from the pane's screen.

use super::super::panels::{ChangedFile, Changes, ReviewHit, panel_layout, review_hit};
use super::super::ui_tests::app_with_real_tabs;
use super::support::{box_params, boxed, click_rect, input, sheet, type_words};
use super::*;
use std::time::Duration;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

const REPO: &str = "/nonexistent/ownership";
const DIFF: &str = "diff --git a/a.rs b/a.rs\n@@ -1,3 +1,4 @@\n one\n+two\n three\n four\n";
const OTHER: &str = "diff --git a/b.rs b/b.rs\n@@ -1 +1 @@\n-b\n+B\n";

fn tree(c: char) -> String {
    c.to_string().repeat(40)
}

fn app_with(view: bool) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = changes(&["a.rs"], DIFF);
    app.panels.review.reset(REPO);
    app.panels.review.tree = tree('a');
    app.panels.review.base = tree('b');
    if view {
        app.review_open_view();
    }
    app
}

fn changes(files: &[&str], diff: &str) -> Changes {
    Changes {
        repo: REPO.into(),
        files: files
            .iter()
            .map(|p| ChangedFile {
                path: (*p).into(),
                status: 'M',
            })
            .collect(),
        diff: diff.into(),
        ..Changes::default()
    }
}

/// A reading of the changes arrives, as from the background refresh.
fn reading(app: &mut App, files: &[&str], diff: &str, snapshot: char) {
    let files: Vec<Value> = files
        .iter()
        .map(|p| json!({"path":p,"status":"M"}))
        .collect();
    let value = json!({"files":files,"diff":diff,"tree":tree(snapshot),"base":tree('b')});
    app.show_reading(REPO, &value);
}

fn failed_reading(app: &mut App) {
    app.show_reading(REPO, &json!({"error":{"message":"index.lock"}}));
}

fn comments(app: &mut App, value: Value) {
    let ticket = app.panels.review.list_ticket;
    app.review_finished(Reply::List {
        ticket,
        repo: REPO.into(),
        value,
    });
}

fn one_comment() -> Value {
    json!({"comments":[{"id":7,"file":"a.rs","line":2,"text":"check it","state":"current"}]})
}

fn open_box(app: &mut App, line: usize) {
    let (lines, nos) = app.panels.review_rows();
    let target = crate::app::panels::review_target(&lines, &nos, line, line).expect("a line");
    app.open_comment_form(target);
}

fn key(app: &mut App, logical: WinitKey, mods: ModifiersState, text: Option<&str>) {
    app.modifiers = mods;
    app.handle_key(&input(logical, text));
    app.modifiers = ModifiersState::empty();
}

fn named(app: &mut App, k: NamedKey) {
    key(app, WinitKey::Named(k), ModifiersState::empty(), None);
}

fn primary() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

fn screen(app: &App) -> String {
    let view = app.views.iter().find(|v| v.pane == app.focused);
    view.and_then(|v| app.rt.screen(&v.session))
        .map_or_else(String::new, |(screen, _)| {
            screen
                .rows
                .iter()
                .flat_map(|row| row.iter().map(|cell| cell.text.clone()))
                .collect::<String>()
                .trim()
                .to_owned()
        })
}

fn settle() {
    std::thread::sleep(Duration::from_millis(250));
}

/// Every way of putting text in: keys (with the wide view's command letters), the input method,
/// paste and Enter.
fn type_everything(app: &mut App) {
    type_words(app, "zq ur");
    named(app, NamedKey::Delete);
    app.ime_commit("IME".into());
    app.fake_clipboard = Some("PASTE".into());
    key(app, WinitKey::Character("v".into()), primary(), None);
    named(app, NamedKey::Enter);
}

type Trigger = fn(&mut App);

fn triggers() -> [(&'static str, Trigger); 5] {
    [
        ("an agent request arrives", |app| {
            app.call(
                "approval.request",
                json!({"action":"pane.close","params":{"pane":"p1","confirm":true},
                    "requested_by":"builder"}),
            );
            app.reload_pending(false);
            app.open_attention_if_allowed();
        }),
        ("an unfocused request card is up", |app| {
            app.call(
                "approval.request",
                json!({"action":"pane.close","params":{"pane":"p1","confirm":true},
                    "requested_by":"builder"}),
            );
            app.reload_pending(false);
            app.open_attention(false);
        }),
        ("no file is left", |app| reading(app, &[], "", 'c')),
        ("the file leaves, others stay", |app| {
            reading(app, &["b.rs", "c.rs"], OTHER, 'c')
        }),
        ("a reading fails", failed_reading),
    ]
}

#[test]
fn nothing_typed_into_the_box_reaches_a_terminal_whatever_happens_behind_it() {
    for view in [false, true] {
        for (what, trigger) in triggers() {
            let mut app = app_with(view);
            open_box(&mut app, 2);
            type_words(&mut app, "start ");
            settle();
            let before = screen(&app);
            trigger(&mut app);
            type_everything(&mut app);
            settle();
            assert_eq!(screen(&app), before, "{what}, view={view}");
            let text = boxed(&app).editor.text().to_owned();
            assert!(
                text.starts_with("start zq ur") && text.contains("IMEPASTE"),
                "{what}, view={view}: {text:?}"
            );
        }
    }
}

#[test]
fn nothing_typed_into_the_sheet_reaches_a_terminal_whatever_happens_behind_it() {
    for view in [false, true] {
        for (what, trigger) in triggers() {
            let mut app = app_with(view);
            comments(&mut app, one_comment());
            app.open_send_sheet(&json!([{"agent":"fixer","run_id":"r1","cwd":REPO}]));
            settle();
            let before = screen(&app);
            trigger(&mut app);
            type_words(&mut app, "zq ur");
            app.ime_commit("IME".into());
            app.fake_clipboard = Some("PASTE".into());
            key(&mut app, WinitKey::Character("v".into()), primary(), None);
            settle();
            assert_eq!(screen(&app), before, "{what}, view={view}");
            assert_eq!(
                sheet(&app).message.text(),
                "zq urIMEPASTE",
                "{what}, view={view}"
            );
        }
    }
}

#[test]
fn a_second_file_or_a_failed_reading_keeps_the_box_on_screen() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    reading(&mut app, &["0.rs", "a.rs"], DIFF, 'a');
    assert_eq!(app.panels.shown_file(), Some(1));
    assert!(app.composer_parts().is_some());
    failed_reading(&mut app);
    assert!(app.composer_parts().is_some());
}

#[test]
fn once_left_the_box_never_takes_the_keys_back_by_itself() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    type_words(&mut app, "draft");
    reading(&mut app, &[], "", 'c');
    named(&mut app, NamedKey::Escape);
    reading(&mut app, &["a.rs"], DIFF, 'a');
    assert!(!app.composer_focused());
    settle();
    let before = screen(&app);
    type_words(&mut app, "shell");
    settle();
    assert_ne!(screen(&app), before, "the terminal has the keys");
}

#[test]
fn a_new_tab_takes_the_keys_and_leaves_the_draft() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    type_words(&mut app, "draft");
    app.new_tab();
    let held = app.panels.review.composer.as_ref().expect("the draft");
    assert_eq!(held.editor.text(), "draft");
    assert!(
        !held.focused,
        "typing is the new shell's, not the comment's"
    );
}

#[test]
fn editing_another_comment_leaves_a_draft_for_a_vanished_file_alone() {
    let mut app = app_with(false);
    app.panels.changes = changes(&["a.rs", "b.rs"], &format!("{DIFF}{OTHER}"));
    app.open_changed_file(1);
    open_box(&mut app, 2);
    type_words(&mut app, "about b");
    named(&mut app, NamedKey::Escape);
    reading(&mut app, &["a.rs"], DIFF, 'c');
    comments(&mut app, one_comment());
    app.review_edit(0);
    assert_eq!(
        boxed(&app).editor.text(),
        "check it",
        "the comment's own text"
    );
    named(&mut app, NamedKey::Escape);
    named(&mut app, NamedKey::Tab);
    let kept = app
        .panels
        .review
        .composer
        .iter()
        .chain(&app.composer_aside)
        .any(|c| c.editor.text() == "about b");
    assert!(kept, "the draft is still there");
}

#[test]
fn a_draft_taken_up_again_is_about_the_code_as_it_is_now() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    type_words(&mut app, "hello");
    named(&mut app, NamedKey::Escape);
    app.panels.review.tree = tree('e');
    open_box(&mut app, 2);
    assert_eq!(box_params(&app)["tree"], tree('e'));
    assert_eq!(boxed(&app).editor.text(), "hello");
}

#[test]
fn an_open_box_follows_its_lines_or_says_the_code_changed() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    type_words(&mut app, "hello");
    let moved = DIFF.replace("@@ -1,3 +1,4 @@", "@@ -1,3 +11,4 @@");
    reading(&mut app, &["a.rs"], &moved, 'c');
    assert_eq!(box_params(&app)["line"], 12);
    assert_eq!(box_params(&app)["tree"], tree('c'));
    reading(&mut app, &["a.rs"], &DIFF.replace("+two", "+other"), 'd');
    assert!(
        boxed(&app)
            .error
            .as_deref()
            .unwrap()
            .contains("code changed")
    );
    app.composer_submit();
    assert!(!boxed(&app).busy, "not added to code it was not about");
}

#[test]
fn a_comment_deleted_elsewhere_keeps_its_box_on_screen() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    app.review_edit(0);
    comments(&mut app, json!({"comments":[]}));
    assert!(app.composer_parts().is_some());
    assert!(boxed(&app).error.is_some());
}

#[test]
fn edit_from_the_list_shows_the_box_even_for_a_file_with_no_changes() {
    for file in ["a.rs", "gone.rs"] {
        let mut app = app_with(false);
        app.panels.changes = changes(&["a.rs", "b.rs"], &format!("{DIFF}{OTHER}"));
        comments(
            &mut app,
            json!({"comments":[{"id":7,"file":file,"line":2,"text":"t","state":"current"}]}),
        );
        app.panels.keyboard_focus = true;
        app.panels.review.mode = crate::app::panels::ReviewMode::List {
            sel: 0,
            first: 0,
            armed: None,
        };
        let rect = app.geometry().right_panel.expect("panel");
        let layout = panel_layout(rect, &app.panels);
        let list = layout.list;
        let edit = (0..list[2] as i32)
            .flat_map(|x| (26..120).map(move |y| [list[0] + x as f32, list[1] + y as f32]))
            .find(|&p| {
                matches!(
                    review_hit(&layout, &app.panels, p),
                    Some(ReviewHit::Edit(_))
                )
            })
            .expect("the Edit button");
        click_rect(&mut app, [edit[0] + 1.0, edit[1] + 1.0, 2.0, 2.0]);
        assert!(app.composer_parts().is_some(), "{file}: on screen");
        assert!(app.composer_focused(), "{file}");
    }
}

#[test]
fn a_failed_reading_keeps_the_open_file_and_its_place() {
    let mut app = app_with(false);
    app.panels.changes = changes(&["a.rs", "b.rs"], &format!("{DIFF}{OTHER}"));
    app.open_changed_file(1);
    failed_reading(&mut app);
    reading(&mut app, &["a.rs", "b.rs"], &format!("{DIFF}{OTHER}"), 'a');
    assert_eq!(app.panels.shown_file(), Some(1));
}

#[test]
fn comments_that_name_no_line_are_introduced_in_the_panel_too() {
    let mut app = app_with(false);
    comments(
        &mut app,
        json!({"comments":[{"id":7,"file":"a.rs","line":99,"text":"t","state":"outdated"}]}),
    );
    let rect = app.geometry().right_panel.expect("panel");
    let (_, rows, _) = app.panels.panel_rows(&panel_layout(rect, &app.panels));
    assert!(matches!(
        rows[0],
        crate::app::panels::review_model::Row::Note(_)
    ));
    let mut scene = Default::default();
    crate::app::panels::draw_right(&mut scene, rect, &app.panels, [0.0; 2], app.chrome_colors());
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text == "Not on a line of this diff"),
        "drawn"
    );
}

fn agents(rows: &[(&str, &str, bool)]) -> Value {
    rows.iter()
        .map(|(name, run, approval)| {
            json!({"agent":name,"run_id":run,"cwd":REPO,"approval_pending":approval})
        })
        .collect()
}

#[test]
fn a_blocked_last_agent_leaves_the_choice_to_the_person() {
    let mut app = app_with(false);
    comments(
        &mut app,
        json!({"comments":[{"id":7,"file":"a.rs","line":2,"text":"t","state":"current",
            "sent":{"agent":"claude","run_id":"r1","at_ms":5},"edited_ms":9}]}),
    );
    app.open_send_sheet(&agents(&[("claude", "r1", true), ("codex", "r2", false)]));
    assert_eq!(sheet(&app).picked, None);
    app.panels.review.sheet = None;
    app.open_send_sheet(&agents(&[("x", "r3", true), ("y", "r4", false)]));
    assert_eq!(sheet(&app).picked, None, "two run here");
}

#[test]
fn a_nested_worktree_is_not_this_checkout() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    let nested = format!("{REPO}/worktrees/x");
    app.open_send_sheet(&json!([
        {"agent":"wt","run_id":"r1","cwd":nested,"home":{"path":nested,"repo":nested}}
    ]));
    assert_eq!(sheet(&app).picked, None);
}

#[test]
fn a_refused_agent_sends_nothing_to_the_one_chosen_before() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    app.open_send_sheet(&agents(&[("ok", "r1", false), ("busy", "r2", true)]));
    let held = app.panels.review.sheet.as_mut().unwrap();
    held.picked = Some(0);
    held.listing = Some(1);
    key(&mut app, WinitKey::Named(NamedKey::Enter), primary(), None);
    assert!(app.panels.review.sheet.is_some(), "nothing was sent");
    assert!(!sheet(&app).busy && sheet(&app).error.is_none());
}

#[test]
fn comments_on_their_way_cannot_be_sent_again() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    let one = agents(&[("fixer", "r1", false)]);
    app.open_send_sheet(&one);
    super::support::sent_as(&mut app, 50);
    named(&mut app, NamedKey::Escape);
    assert!(app.panels.review.sheet.is_none());
    assert_eq!(app.panels.review.summary(), "Sending\u{2026}");
    assert_eq!(app.panels.review.send_offered(), 0);
    app.open_send_sheet(&one);
    assert!(
        app.panels.review.sheet.is_none(),
        "not while one is unanswered"
    );
    app.review_finished(Reply::Send {
        ticket: 50,
        value: json!({"error":{"message":"lost"}}),
    });
    assert!(app.panels.review.sending.is_empty(), "it always ends");
}

#[test]
fn a_sheet_narrows_to_what_still_waits() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    app.open_send_sheet(&agents(&[("fixer", "r1", false)]));
    comments(
        &mut app,
        json!({"comments":[{"id":7,"file":"a.rs","line":2,"text":"check it",
            "state":"current","sent":{"agent":"fixer","run_id":"r1","at_ms":5}}]}),
    );
    assert!(sheet(&app).ids.is_empty());
    assert_eq!(
        sheet(&app).error.as_deref(),
        Some("These comments were already sent.")
    );
}

#[test]
fn a_box_and_a_sheet_wait_for_their_own_answers() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    open_box(&mut app, 3);
    type_words(&mut app, "hello");
    let c = app.panels.review.composer.as_mut().unwrap();
    (c.busy, c.ticket) = (true, Some(70));
    app.open_send_sheet(&agents(&[("fixer", "r1", false)]));
    app.sheet_submit();
    app.review_finished(Reply::Composer {
        ticket: 70,
        value: json!({"id":9}),
    });
    assert!(app.panels.review.composer.is_none(), "added");
}

#[test]
fn an_add_answered_after_leaving_the_checkout_leaves_no_draft() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    type_words(&mut app, "hello");
    let c = app.panels.review.composer.as_mut().unwrap();
    (c.busy, c.ticket) = (true, Some(70));
    app.release_review_keys();
    app.review_reading("/elsewhere", &json!({"tree":tree('c')}));
    app.review_finished(Reply::Composer {
        ticket: 70,
        value: json!({"id":9}),
    });
    app.review_reading(REPO, &json!({"tree":tree('a')}));
    assert!(app.panels.review.composer.is_none(), "no copy comes back");
}

#[test]
fn a_cancelled_message_is_kept_and_the_sheet_fits_short_windows() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    let one = agents(&[("fixer", "r1", false)]);
    app.open_send_sheet(&one);
    type_words(&mut app, "note");
    named(&mut app, NamedKey::Escape);
    app.open_send_sheet(&one);
    assert_eq!(sheet(&app).message.text(), "note");
    for size in [(700, 400), (600, 330)] {
        for view in [false, true] {
            let mut app = app_with(view);
            app.viewport_size = size;
            comments(&mut app, one_comment());
            let many: Vec<(&str, &str, bool)> = vec![("a", "r", false); 6];
            app.open_send_sheet(&agents(&many));
            app.panels.review.sheet.as_mut().unwrap().listing = Some(0);
            let Some(parts) = app.sheet_parts() else {
                continue;
            };
            let height = app.geometry().viewport[3];
            for (what, r) in [
                ("title", parts.title),
                ("send", parts.send),
                ("cancel", parts.cancel),
            ] {
                assert!(
                    r[1] >= 0.0 && r[1] + r[3] <= height,
                    "{what} {size:?} view={view}: {r:?}"
                );
            }
        }
    }
}

#[test]
fn a_screen_reader_meets_one_expand_and_no_shared_ids() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    let mut names = Vec::new();
    for panel in crate::app::panels::accessible_review(&app.panels) {
        names.extend(panel.rows.into_iter().map(|r| r.1));
    }
    assert!(
        !names.iter().any(|n| n.contains("wide review view")),
        "{names:?}"
    );
    app.review_open_view();
    let wide = app.review_view_accessible();
    for (node, _, _) in &wide.rows {
        assert_eq!(crate::app::panels::changes_node(*node), None, "{node:#x}");
    }
    assert!(crate::app::panels::changes_node(0x7C00_0000).is_some());
}

#[test]
fn the_input_method_never_follows_the_terminal_while_the_box_is_off_screen() {
    let cursor = Some([1.0, 2.0, 3.0, 4.0]);
    let mut app = app_with(false);
    open_box(&mut app, 2);
    assert!(app.ime_area(cursor).is_some_and(|a| Some(a) != cursor));
    reading(&mut app, &[], "", 'c');
    assert!(app.composer_parts().is_none() && app.composer_focused());
    assert_eq!(app.ime_area(cursor), None, "the box");
    comments(&mut app, one_comment());
    app.open_send_sheet(&agents(&[("fixer", "r1", false)]));
    app.set_panel("changes", false, false);
    assert_eq!(app.ime_area(cursor), None, "the sheet");
    named(&mut app, NamedKey::Escape);
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.ime_area(cursor), cursor, "given back");
}

#[test]
fn losing_the_window_ends_a_drag_in_the_box() {
    let mut app = app_with(false);
    open_box(&mut app, 2);
    type_words(&mut app, "some words");
    let text = app.composer_parts().expect("the box").text;
    let at = |x: f32| winit::dpi::PhysicalPosition::new(f64::from(x), f64::from(text[1] + 4.0));
    app.cursor_moved(at(text[0] + 2.0));
    app.left_press();
    app.window_focus_changed(false);
    app.cursor_moved(at(text[0] + 40.0));
    assert!(boxed(&app).editor.selection().is_none());
}

#[test]
fn a_screen_reader_is_put_on_the_button_that_has_the_keys_in_the_wide_view() {
    let mut app = app_with(true);
    open_box(&mut app, 2);
    named(&mut app, NamedKey::Tab);
    let tree = app.accessible_tree(&mut Default::default(), &[], &app.geometry());
    let focus = tree.focus;
    let label = tree
        .nodes
        .iter()
        .find(|(id, _)| *id == focus)
        .and_then(|(_, node)| node.label().map(str::to_owned));
    assert_eq!(label.as_deref(), Some("Cancel"));
}

#[test]
fn the_wheel_scrolls_a_long_sheet_message() {
    let mut app = app_with(false);
    comments(&mut app, one_comment());
    app.open_send_sheet(&agents(&[("fixer", "r1", false)]));
    app.composer_text(&"line\n".repeat(12));
    let parts = app.sheet_parts().expect("the sheet");
    let first = |app: &App| sheet(app).window.get();
    sheet(&app).layout(parts.text[2], parts.lines, "");
    let before = first(&app);
    assert!(before > 0);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(parts.area[0] + 10.0),
        f64::from(parts.area[1] + 10.0),
    ));
    app.wheel(winit::event::MouseScrollDelta::LineDelta(0.0, 2.0));
    sheet(&app).layout(parts.text[2], parts.lines, "");
    assert!(first(&app) < before, "{before} -> {}", first(&app));
}
