//! Choosing diff lines by holding the button and moving, through the window's own press, move,
//! release, wheel and key handlers, in the side panel and the wide view.

use super::super::panels::review_composer::Place;
use super::super::panels::review_view::{self as view, Row};
use super::super::panels::{ChangedFile, Changes, ReviewMode, SCROLL_EVERY, panel_layout};
use super::super::ui_tests::app_with_real_tabs;
use super::support::box_params;
use super::*;
use crate::app::keyboard::KeyInput;
use winit::dpi::PhysicalPosition;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

const REPO: &str = "/nonexistent/review-repo";
/// Lines: 0 `@@`, 1 one, 2 -two, 3 -old, 4 +TWO, 5 +NEW, 6 three, 7 `@@`, 8 x, 9 +y, 10 z.
const DIFF: &str = "diff --git a/a.rs b/a.rs\n@@ -1,4 +1,4 @@\n one\n-two\n-old\n+TWO\n+NEW\n three\n\
@@ -20,2 +20,3 @@\n x\n+y\n z\ndiff --git a/b.rs b/b.rs\n@@ -1 +1 @@\n-b\n+B\n";

/// One hunk of 80 added lines: line `n` of the file is diff line `n`.
fn long_diff() -> String {
    let body: String = (1..=80).map(|n| format!("+line {n}\n")).collect();
    format!("diff --git a/a.rs b/a.rs\n@@ -0,0 +1,80 @@\n{body}")
}

fn app_with(diff: &str) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = Changes {
        repo: REPO.into(),
        files: ["a.rs", "b.rs"]
            .map(|path| ChangedFile {
                path: path.into(),
                status: 'M',
            })
            .to_vec(),
        diff: diff.into(),
        ..Changes::default()
    };
    app.panels.review.reset(REPO);
    app.panels.review.tree = "ab".repeat(20);
    app.panels.review.base = "cd".repeat(20);
    app.open_changed_file(0);
    app
}

fn comments(app: &mut App, value: Value) {
    let ticket = app.panels.review.list_ticket;
    app.review_finished(Reply::List {
        ticket,
        repo: REPO.into(),
        value,
    });
}

fn commented(app: &mut App) {
    comments(
        app,
        json!({"comments":[{"id":7,"file":"a.rs","side":"new","line":2,"text":"check overflow",
            "state":"current","revision":"cd".repeat(20)}]}),
    );
}

#[derive(Clone, Copy)]
enum At {
    Mark,
    Number,
    Code,
}

/// Where line `i` of the side panel's diff is, in the zone given.
fn panel_point(app: &App, i: usize, zone: At) -> [f32; 2] {
    let layout = panel_layout(app.geometry().right_panel.expect("panel"), &app.panels);
    let (area, rows, strip) = app.panels.panel_rows(&layout);
    let at = view::row_index(&rows, i).expect("the row");
    let first = strip.first(app.panels.diff_first, area[3]);
    let y = if at < first {
        area[1] - 9.0
    } else {
        area[1] + strip.offset(first, at) + 9.0
    };
    let x = match zone {
        At::Mark => 4.0,
        At::Number => 18.0,
        At::Code => 120.0,
    };
    [area[0] + x, y]
}

fn view_rows(app: &App) -> Vec<Row> {
    let layout = app.review_view_layout();
    let split = app.panels.review.view.split && layout.split_allowed;
    view::rows(&app.panels, split, layout.diff[2])
}

/// Where line `i` of the wide view is, in the zone and (side by side) the half given.
fn view_point(app: &App, i: usize, zone: At, right: bool) -> [f32; 2] {
    let layout = app.review_view_layout();
    let rows = view_rows(app);
    let at = view::row_index(&rows, i).expect("the row");
    let strip = view::strip(&app.panels, &rows, &layout);
    let r = layout.place(&strip, app.panels.review.view.first, at);
    let split = app.panels.review.view.split && layout.split_allowed;
    let start = if split && right {
        r[0] + r[2] * 0.5
    } else {
        r[0]
    };
    let x = match zone {
        At::Mark => 6.0,
        At::Number => 30.0,
        At::Code => 160.0,
    };
    [start + x, r[1] + r[3] * 0.5]
}

fn move_to(app: &mut App, p: [f32; 2]) {
    let at = PhysicalPosition::new(f64::from(p[0] * app.scale), f64::from(p[1] * app.scale));
    app.cursor_moved(at);
}

fn down(app: &mut App, p: [f32; 2]) {
    move_to(app, p);
    app.left_press();
}

fn click(app: &mut App, p: [f32; 2]) {
    down(app, p);
    app.left_release();
}

fn drag(app: &mut App, from: [f32; 2], to: [f32; 2]) {
    down(app, from);
    move_to(app, to);
    app.left_release();
}

fn key(app: &mut App, named: NamedKey) {
    let logical = WinitKey::Named(named);
    app.handle_key(&KeyInput {
        logical: logical.clone(),
        bare: logical,
        text: None,
        repeat: false,
    });
}

/// What the open comment box is about, as (first line, last line, side).
fn form_range(app: &App) -> Option<(u64, u64, String)> {
    let composer = app.panels.review.composer.as_ref().filter(|c| c.open)?;
    let Place::New {
        line,
        end_line,
        new_side,
        ..
    } = composer.place
    else {
        return None;
    };
    let side = if new_side { "new" } else { "old" };
    Some((line, end_line, side.to_owned()))
}

fn range(a: u64, b: u64, side: &str) -> Option<(u64, u64, String)> {
    Some((a, b, side.to_owned()))
}

fn close_form(app: &mut App) {
    app.panels.review.composer = None;
}

fn panel_drag(app: &App) -> Option<(usize, usize)> {
    app.panels.review.drag.as_ref().map(|d| d.span())
}

#[test]
fn a_drag_from_the_mark_the_number_or_the_code_comments_on_the_range_both_ways() {
    for zone in [At::Mark, At::Number, At::Code] {
        for (from, to) in [(4, 6), (6, 4)] {
            let mut app = app_with(DIFF);
            let (a, b) = (panel_point(&app, from, zone), panel_point(&app, to, zone));
            down(&mut app, a);
            move_to(&mut app, b);
            // Live while the button is held, and nothing is open yet.
            assert_eq!(panel_drag(&app), Some((4, 6)));
            assert!(app.panels.review.composer.is_none());
            app.left_release();
            assert_eq!(form_range(&app), range(2, 4, "new"), "{from}->{to}");
            assert_eq!(app.panels.review.select, Some((from, to)));
            assert!(app.panels.review.drag.is_none());
        }
    }
    let mut app = app_with(DIFF);
    let (a, b) = (
        panel_point(&app, 2, At::Number),
        panel_point(&app, 3, At::Code),
    );
    drag(&mut app, a, b);
    assert_eq!(form_range(&app), range(2, 3, "old"));
}

#[test]
fn a_press_without_movement_comments_from_the_margin_and_only_selects_in_the_code() {
    for zone in [At::Mark, At::Number] {
        let mut app = app_with(DIFF);
        let p = panel_point(&app, 4, zone);
        click(&mut app, p);
        assert_eq!(form_range(&app), range(2, 2, "new"));
    }
    let mut app = app_with(DIFF);
    let p = panel_point(&app, 4, At::Code);
    down(&mut app, p);
    move_to(&mut app, [p[0] + 40.0, p[1]]);
    app.left_release();
    assert_eq!(app.panels.review.select, Some((4, 4)));
    assert!(app.panels.review.composer.is_none());
    // Shift+click still extends, without a form.
    app.modifiers = ModifiersState::SHIFT;
    let p = panel_point(&app, 6, At::Code);
    click(&mut app, p);
    assert_eq!(app.panels.review.select, Some((4, 6)));
    assert!(app.panels.review.composer.is_none());
    app.modifiers = ModifiersState::default();
    // The `+` inside that selection comments on all of it; a number on its own line only.
    let p = panel_point(&app, 5, At::Mark);
    click(&mut app, p);
    assert_eq!(form_range(&app), range(2, 4, "new"));
    close_form(&mut app);
    let p = panel_point(&app, 5, At::Number);
    click(&mut app, p);
    assert_eq!(form_range(&app), range(3, 3, "new"));
}

#[test]
fn the_dot_still_shows_the_comments_and_dragging_from_it_takes_a_range() {
    let mut app = app_with(DIFF);
    commented(&mut app);
    let p = panel_point(&app, 4, At::Mark);
    click(&mut app, p);
    assert!(app.panels.review.listed() && app.panels.review.composer.is_none());
    app.panels.review.mode = ReviewMode::Normal;
    let to = panel_point(&app, 6, At::Mark);
    drag(&mut app, p, to);
    assert_eq!(form_range(&app), range(2, 4, "new"));
}

#[test]
fn a_range_stops_at_the_edges_of_its_hunk() {
    let mut app = app_with(DIFF);
    let (from, past) = (
        panel_point(&app, 5, At::Number),
        panel_point(&app, 9, At::Code),
    );
    down(&mut app, from);
    move_to(&mut app, past);
    assert_eq!(panel_drag(&app), Some((5, 6)));
    // Up onto and past the `@@` row: the hunk's first line, not the whole hunk.
    let header = panel_point(&app, 0, At::Code);
    move_to(&mut app, header);
    assert_eq!(panel_drag(&app), Some((1, 5)));
    move_to(&mut app, [header[0], 2.0]);
    app.left_release();
    assert_eq!(form_range(&app), range(1, 3, "new"));
    assert!(box_params(&app).get("hunk").is_none());
}

#[test]
fn the_drag_never_starts_a_resize_or_pane_drag_and_nothing_reaches_a_terminal() {
    let mut app = app_with(DIFF);
    let from = panel_point(&app, 4, At::Mark);
    down(&mut app, from);
    // Out over the panes and the title bar, the button held.
    for p in [[300.0, 300.0], [300.0, 10.0], [1.0, 800.0]] {
        move_to(&mut app, p);
        assert!(app.panels.review.drag.is_some());
        assert!(app.pane_drag.is_none() && app.resize_drag.is_none() && app.right_drag.is_none());
        assert!(app.selecting.is_none() && app.mouse_drag.is_none() && app.sidebar_drag.is_none());
    }
    app.left_release();
    assert!(app.panels.review.drag.is_none() && app.selection_to_finish.is_none());
}

#[test]
fn escape_cancels_and_puts_the_selection_back() {
    let mut app = app_with(DIFF);
    app.panels.review.select = Some((9, 9));
    let (a, b) = (
        panel_point(&app, 4, At::Code),
        panel_point(&app, 6, At::Code),
    );
    down(&mut app, a);
    move_to(&mut app, b);
    key(&mut app, NamedKey::Escape);
    assert!(app.panels.review.drag.is_none());
    assert_eq!(app.panels.review.select, Some((9, 9)));
    // The button coming up afterwards does nothing.
    app.left_release();
    assert!(app.panels.review.composer.is_none());
    assert_eq!(app.panels.review.select, Some((9, 9)));
}

#[test]
fn a_change_under_the_drag_ends_it_without_opening_anything() {
    type Change = fn(&mut App);
    let changes: [(&str, Change); 5] = [
        ("diff", |app| {
            app.panels.changes.diff = DIFF.replace("+TWO", "+two").into();
        }),
        ("file", |app| {
            app.panels.selected = 1;
            app.panels.review.file_changed();
        }),
        ("pane", |app| app.focused = "another".into()),
        ("workspace", |app| app.workspace = "another".into()),
        ("overlay", |app| app.overlay = Overlay::Sessions),
    ];
    for (what, change) in changes {
        let mut app = app_with(DIFF);
        let (a, b) = (
            panel_point(&app, 4, At::Number),
            panel_point(&app, 6, At::Number),
        );
        down(&mut app, a);
        move_to(&mut app, b);
        change(&mut app);
        assert_eq!(app.review_drag_tick(Instant::now()), None, "{what}");
        assert!(app.panels.review.drag.is_none(), "{what}");
        app.left_release();
        assert!(app.panels.review.composer.is_none(), "{what}");
    }
    // Losing the window.
    let mut app = app_with(DIFF);
    let a = panel_point(&app, 4, At::Number);
    down(&mut app, a);
    app.window_focus_changed(false);
    assert!(app.panels.review.drag.is_none());
    app.left_release();
    assert!(app.panels.review.composer.is_none());
    // A change seen only at the release opens nothing either.
    let mut app = app_with(DIFF);
    down(&mut app, a);
    app.focused = "another".into();
    app.left_release();
    assert!(app.panels.review.composer.is_none() && app.panels.review.drag.is_none());
}

#[test]
fn past_an_edge_the_diff_scrolls_while_held_and_nothing_is_scheduled_otherwise() {
    let mut app = app_with(&long_diff());
    let now = Instant::now();
    assert_eq!(app.review_drag_tick(now), None, "idle");
    let from = panel_point(&app, 3, At::Number);
    down(&mut app, from);
    assert_eq!(app.review_drag_tick(now), None, "held inside");
    let layout = panel_layout(app.geometry().right_panel.unwrap(), &app.panels);
    let area = app.panels.panel_rows(&layout).0;
    let below = area[1] + area[3] + 4.0;
    move_to(&mut app, [from[0], below]);
    let mut at = Instant::now() + SCROLL_EVERY * 2;
    for _ in 0..3 {
        let next = app.review_drag_tick(at).expect("another step");
        assert_eq!(next, at + SCROLL_EVERY);
        at = next;
    }
    assert_eq!(app.panels.diff_first, 3);
    assert!(panel_drag(&app).unwrap().1 >= layout.diff_rows() + 2);
    // Back inside: the steps stop.
    let inside = panel_point(&app, 6, At::Number);
    move_to(&mut app, inside);
    assert_eq!(app.review_drag_tick(at + SCROLL_EVERY), None);
    assert_eq!(app.panels.diff_first, 3);
    // Past the top edge it comes back, and stops at the first row with nothing left to wake for.
    let top = layout.body[1] + layout.head - 8.0;
    move_to(&mut app, [from[0], top]);
    for _ in 0..6 {
        at += SCROLL_EVERY * 2;
        app.review_drag_tick(at);
    }
    assert_eq!(app.panels.diff_first, 0);
    assert_eq!(app.review_drag_tick(at + SCROLL_EVERY * 2), None);
    move_to(&mut app, [from[0], below]);
    app.left_release();
    assert_eq!(
        app.review_drag_tick(at + SCROLL_EVERY * 4),
        None,
        "released"
    );
    assert!(app.panels.review.composer.is_some());
}

#[test]
fn the_wheel_under_a_held_drag_extends_the_range() {
    let mut app = app_with(&long_diff());
    let from = panel_point(&app, 2, At::Number);
    down(&mut app, from);
    move_to(&mut app, [from[0], from[1] + 36.0]);
    assert_eq!(panel_drag(&app), Some((2, 4)));
    app.wheel(MouseScrollDelta::LineDelta(0.0, -5.0));
    assert!(app.panels.diff_first > 0);
    assert_eq!(panel_drag(&app), Some((2, 4 + app.panels.diff_first)));
}

fn view_app(diff: &str) -> App {
    let mut app = app_with(diff);
    commented(&mut app);
    app.panels.keyboard_focus = true;
    app.review_open_view();
    assert!(app.overlay == Overlay::ReviewView);
    app
}

#[test]
fn the_wide_view_drags_the_same_way_across_comment_rows() {
    for zone in [At::Mark, At::Number, At::Code] {
        for (from, to) in [(1, 6), (6, 1)] {
            let mut app = view_app(DIFF);
            // The comment sits under line 4, inside the range.
            assert!(view_rows(&app).contains(&Row::Head(7)));
            let (a, b) = (
                view_point(&app, from, zone, true),
                view_point(&app, to, zone, true),
            );
            down(&mut app, a);
            move_to(&mut app, b);
            assert_eq!(app.panels.review.drag.as_ref().unwrap().span(), (1, 6));
            app.left_release();
            assert_eq!(form_range(&app), range(1, 4, "new"), "{from}->{to}");
            assert_eq!(app.panels.review.view.anchor, Some(from));
            assert_eq!(app.panels.review.view.cursor, to);
        }
    }
    // Over the comment row the range ends at the line before it; past the hunk it clamps.
    let mut app = view_app(DIFF);
    let start = view_point(&app, 1, At::Number, true);
    down(&mut app, start);
    let under = view_point(&app, 4, At::Code, true);
    move_to(&mut app, [under[0], under[1] + view::ROW]);
    assert_eq!(app.panels.review.drag.as_ref().unwrap().span(), (1, 4));
    let other = view_point(&app, 9, At::Code, true);
    move_to(&mut app, other);
    assert_eq!(app.panels.review.drag.as_ref().unwrap().span(), (1, 6));
}

#[test]
fn a_press_in_the_wide_view_comments_from_the_margin_and_selects_in_the_code() {
    let mut app = view_app(DIFF);
    let p = view_point(&app, 6, At::Number, true);
    click(&mut app, p);
    assert_eq!(form_range(&app), range(4, 4, "new"));
    let mut app = view_app(DIFF);
    let p = view_point(&app, 5, At::Code, true);
    click(&mut app, p);
    assert_eq!(app.panels.review.view.cursor, 5);
    assert!(app.panels.review.view.anchor.is_none() && app.panels.review.composer.is_none());
    app.modifiers = ModifiersState::SHIFT;
    let p = view_point(&app, 6, At::Code, true);
    click(&mut app, p);
    assert_eq!(app.panels.review.view.anchor, Some(5));
    assert!(app.panels.review.composer.is_none());
    app.modifiers = ModifiersState::default();
    let p = view_point(&app, 4, At::Mark, true);
    click(&mut app, p);
    assert_eq!(app.panels.review.view.comment, Some(7), "the dot's comment");
    assert!(app.panels.review.composer.is_none());
}

#[test]
fn side_by_side_a_drag_stays_on_the_side_it_started_on() {
    for right in [true, false] {
        let mut app = view_app(DIFF);
        app.panels.review.view.split = true;
        let from = if right { 4 } else { 2 };
        let to = if right { 5 } else { 3 };
        let a = view_point(&app, from, At::Number, right);
        // The other half of the last row: the side does not change.
        let b = view_point(&app, to, At::Code, !right);
        down(&mut app, a);
        move_to(&mut app, b);
        let held = app.panels.review.drag.as_ref().expect("a drag");
        assert!(held.covers(from, right) && !held.covers(from, !right));
        app.left_release();
        let want = if right {
            range(2, 3, "new")
        } else {
            range(2, 3, "old")
        };
        assert_eq!(form_range(&app), want, "right half {right}");
    }
    // Over lines on both sides, only the half dragged counts: the added lines between do not
    // make an old-side drag theirs.
    let mut app = view_app(DIFF);
    app.panels.review.view.split = true;
    let (a, b) = (
        view_point(&app, 1, At::Number, false),
        view_point(&app, 6, At::Number, false),
    );
    drag(&mut app, a, b);
    assert_eq!(form_range(&app), range(1, 4, "new"));
    assert!(box_params(&app).get("hunk").is_none());
}

#[test]
fn escape_and_a_file_step_end_a_drag_in_the_wide_view_and_the_edge_scrolls_it() {
    let mut app = view_app(DIFF);
    let a = view_point(&app, 4, At::Number, true);
    let b = view_point(&app, 6, At::Number, true);
    let before = (app.panels.review.view.anchor, app.panels.review.view.cursor);
    down(&mut app, a);
    move_to(&mut app, b);
    key(&mut app, NamedKey::Escape);
    assert!(app.panels.review.drag.is_none() && app.overlay == Overlay::ReviewView);
    assert_eq!(
        (app.panels.review.view.anchor, app.panels.review.view.cursor),
        before
    );
    app.left_release();
    assert!(app.panels.review.composer.is_none());
    down(&mut app, a);
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("]".into()),
        bare: WinitKey::Character("]".into()),
        text: Some("]".into()),
        repeat: false,
    });
    assert_eq!(app.review_drag_tick(Instant::now()), None);
    assert!(app.panels.review.drag.is_none());

    let mut app = view_app(&long_diff());
    let layout = app.review_view_layout();
    let from = view_point(&app, 5, At::Number, true);
    down(&mut app, from);
    move_to(&mut app, [from[0], layout.diff[1] + layout.diff[3] + 10.0]);
    let at = Instant::now() + SCROLL_EVERY * 2;
    assert!(app.review_drag_tick(at).is_some());
    assert!(app.panels.review.view.first > 0);
    app.left_release();
    assert_eq!(app.review_drag_tick(at + SCROLL_EVERY * 2), None);
    assert!(app.panels.review.composer.is_some());
}

#[test]
fn an_edit_of_another_file_does_not_end_the_drag_and_the_release_names_the_new_tree() {
    let mut app = app_with(DIFF);
    let (a, b) = (
        panel_point(&app, 4, At::Number),
        panel_point(&app, 6, At::Number),
    );
    down(&mut app, a);
    move_to(&mut app, b);
    let tree = "ee".repeat(20);
    app.panels.changes.diff = DIFF.replace("+B\n", "+B2\n").into();
    app.review_reading(REPO, &json!({"tree":tree,"base":"cd".repeat(20)}));
    assert!(app.review_drag_tick(Instant::now()).is_none());
    assert!(app.panels.review.drag.is_some());
    app.left_release();
    assert_eq!(box_params(&app)["tree"], tree);
}
