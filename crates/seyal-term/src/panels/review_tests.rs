use super::*;
use serde_json::json;

const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs
index 1..2 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
@@ -20,3 +20,4 @@ fn later() {
 x
+y
 z
\\ No newline at end of file
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-first
-second
diff --git a/old.rs b/new.rs
similarity index 90%
rename from old.rs
rename to new.rs
--- a/old.rs
+++ b/new.rs
@@ -7 +7 @@
-before
+after
";

fn rows(file: &str) -> (Vec<(DiffKind, String)>, Vec<LineNo>) {
    let lines = diff_lines(DIFF, file);
    let nos = line_numbers(&lines);
    (lines, nos)
}

fn numbers(nos: &[LineNo]) -> Vec<(usize, Option<u64>, Option<u64>)> {
    nos.iter().map(|n| (n.hunk, n.old, n.new)).collect()
}

#[test]
fn rows_are_numbered_across_hunks_and_a_missing_newline_note_has_none() {
    let (_, nos) = rows("src/a.rs");
    assert_eq!(
        numbers(&nos),
        [
            (0, None, None),
            (0, Some(1), Some(1)),
            (0, Some(2), None),
            (0, None, Some(2)),
            (0, Some(3), Some(3)),
            (0, Some(4), Some(4)),
            (1, None, None),
            (1, Some(20), Some(20)),
            (1, None, Some(21)),
            (1, Some(21), Some(22)),
            (1, None, None),
        ]
    );
}

#[test]
fn deletions_and_renames_are_numbered_from_their_headers() {
    let (lines, nos) = rows("gone.rs");
    assert_eq!(numbers(&nos)[1..], [(0, Some(1), None), (0, Some(2), None)]);
    let all = target(&lines, &nos, 1, 2).unwrap();
    assert_eq!((all.new_side, all.line, all.end_line), (false, 1, 2));
    assert!(all.hunk.is_some(), "the whole hunk is labelled");
    let (_, renamed) = rows("new.rs");
    assert_eq!(
        numbers(&renamed)[1..],
        [(0, Some(7), None), (0, None, Some(7))]
    );
}

#[test]
fn a_truncated_diff_numbers_only_the_rows_it_has() {
    let cut = "diff --git a/f b/f\n@@ -5,100 +5,100 @@\n a\n+b\n";
    let lines = diff_lines(cut, "f");
    let nos = line_numbers(&lines);
    assert_eq!(
        numbers(&nos)[1..],
        [(0, Some(5), Some(5)), (0, None, Some(6))]
    );
    assert_eq!(target(&lines, &nos, 2, 99).unwrap().line, 6);
}

#[test]
fn a_selection_takes_the_new_side_unless_every_row_is_removed_and_stays_in_its_hunk() {
    let (lines, nos) = rows("src/a.rs");
    let removed = target(&lines, &nos, 2, 2).unwrap();
    assert_eq!(
        (removed.new_side, removed.line, removed.end_line),
        (false, 2, 2)
    );
    assert_eq!(removed.quote, "-two");
    let mixed = target(&lines, &nos, 2, 4).unwrap();
    assert_eq!((mixed.new_side, mixed.line, mixed.end_line), (true, 2, 3));
    assert_eq!(mixed.hunk, None);
    // Dragging into the next hunk stops at the end of the first.
    let clamped = target(&lines, &nos, 4, 9).unwrap();
    assert_eq!((clamped.line, clamped.end_line), (3, 4));
    assert_eq!(within_hunk(&nos, 8, 1), 6);
    let hunk = target(&lines, &nos, 6, 6).unwrap();
    assert_eq!((hunk.new_side, hunk.line, hunk.end_line), (true, 20, 22));
    assert_eq!(hunk.hunk.as_deref(), Some("@@ -20,3 +20,4 @@ fn later() {"));
    // The note below the last line cannot take a comment on its own.
    assert_eq!(target(&lines, &nos, 10, 10), None);
    assert!(!commentable(nos[10]) && commentable(nos[1]));
    assert_eq!(hunk_rows(&lines, &nos, 1), Some((7, 10)));
}

pub(super) fn answer() -> Value {
    json!({"comments":[
        {"id":1,"file":"src/a.rs","side":"new","line":2,"end_line":3,"text":"check this\nsecond",
         "state":"current","resolved":null,"sent":null,"edited_ms":null},
        {"id":2,"file":"src/a.rs","side":"old","line":2,"end_line":2,"text":"why dropped?",
         "state":"moved","resolved":{"at_ms":5,"by":"grant"},"sent":null},
        {"id":3,"file":"src/a.rs","side":"new","line":21,"text":"gone","state":"outdated",
         "resolved":null,"sent":{"agent":"fixer","run_id":"r1","at_ms":10},"edited_ms":20},
        {"id":4,"file":"src/a.rs","side":"new","line":1,"text":"sent\u{1b}[31m\u{202e}",
         "state":"changed_around","sent":{"agent":"fixer","run_id":"r1","at_ms":10},"edited_ms":null},
    ]})
}

#[test]
fn comments_are_parsed_clean_and_marks_follow_their_side() {
    let comments = parse_comments(&answer());
    assert_eq!(comments.len(), 4);
    assert_eq!(comments[0].location(), "src/a.rs:2-3");
    assert_eq!(comments[0].first_line(), "check this");
    assert_eq!(comments[1].location(), "src/a.rs:2 (removed)");
    assert_eq!(comments[1].meta(), "Fixed by grant");
    assert_eq!(comments[2].meta(), "Sent to fixer, edited since");
    assert_eq!(comments[3].meta(), "Sent to fixer");
    assert!(!comments[3].text.contains('\u{1b}') && !comments[3].text.contains('\u{202e}'));
    assert_eq!(comments[3].anchor, Anchor::ChangedAround);
    // Unsent and open: the first only. The third is outdated, the fourth sent and unedited.
    let sendable: Vec<u64> = comments
        .iter()
        .filter(|c| c.sendable())
        .map(|c| c.id)
        .collect();
    assert_eq!(sendable, [1]);
    assert!(comments[2].unsent() && !comments[3].unsent());

    let (lines, nos) = rows("src/a.rs");
    let marked = |c: &Comment| -> Vec<usize> {
        (0..lines.len())
            .filter(|&i| marks(c, "src/a.rs", lines[i].0, nos[i]))
            .collect()
    };
    assert_eq!(marked(&comments[0]), [3, 4]);
    assert_eq!(marked(&comments[1]), [2]);
    assert!(marked(&comments[2]).is_empty(), "outdated marks nothing");
    assert_eq!(row_of(&comments[1], &nos), Some(2));
    assert_eq!(
        row_words(&lines, &nos, 3, &comments, "src/a.rs"),
        "Added line 2: TWO, has comment: check this"
    );
    assert_eq!(
        row_words(&lines, &nos, 6, &comments, "src/a.rs"),
        "Lines 20\u{2013}23 \u{b7} fn later"
    );
}

#[test]
fn a_file_name_that_cannot_be_used_as_written_leaves_its_comment_out() {
    let value = json!({"comments":[
        {"id":1,"file":"a\u{1b}b","line":1,"text":"x"},
        {"id":2,"file":"ok","line":1,"text":"x"},
        {"file":"noid","line":1,"text":"x"},
    ]});
    assert_eq!(
        parse_comments(&value)
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>(),
        [2]
    );
}

fn state() -> PanelsState {
    let mut state = PanelsState::new();
    state.changes = Changes {
        repo: "/repo".into(),
        files: vec![ChangedFile {
            path: "src/a.rs".into(),
            status: 'M',
        }],
        diff: DIFF.into(),
        ..Changes::default()
    };
    state.review.repo = "/repo".into();
    state.review.tree = "ab".into();
    state
}

const CARD: Rect = [0.0, 0.0, 320.0, 600.0];

#[test]
fn the_footer_takes_its_strip_only_when_there_are_comments() {
    let mut state = state();
    let plain = panel_layout(CARD, &state);
    assert_eq!(plain.footer[3], 0.0);
    state.review.comments = parse_comments(&answer());
    let layout = panel_layout(CARD, &state);
    assert_eq!(layout.footer[3], FOOTER);
    assert!(layout.body[3] <= plain.body[3] - FOOTER);
    assert!(layout.body[1] + layout.body[3] <= layout.footer[1]);
    assert_eq!(state.review.summary(), "1 fixed \u{b7} 3 still open");
    // Comments on files that no longer differ stay reachable.
    state.changes.files.clear();
    let empty = panel_layout(CARD, &state);
    assert_eq!(empty.footer[3], FOOTER);
    assert_eq!(list_area(&empty, &state), empty.list);
    // Another checkout's comments reserve nothing.
    state.review.repo = "/other".into();
    assert_eq!(panel_layout(CARD, &state).footer[3], 0.0);
}

fn middle(r: Rect) -> Point {
    [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]
}

#[test]
fn presses_find_rows_gutter_footer_and_list_buttons() {
    let mut state = state();
    state.review.comments = parse_comments(&answer());
    // A card tall enough to matter, with every line still on screen.
    let layout = panel_layout(CARD, &state);
    let state_rows = {
        let mut copy = self::state();
        copy.review.comments = state.review.comments.clone();
        copy
    };
    let body = layout.body;
    // Cards sit between the lines, so a line's row is looked up.
    let row = |line: usize| {
        let (area, rows, strip) = state_rows.panel_rows(&layout);
        let at = view::row_index(&rows, line).expect("the row");
        area[1] + strip.offset(0, at) + 9.0
    };
    let hit = |state: &PanelsState, p| review_hit(&layout, state, p);
    assert_eq!(
        hit(&state, [body[0] + 4.0, row(3)]),
        Some(ReviewHit::Gutter(3))
    );
    assert_eq!(
        hit(&state, [body[0] + 80.0, row(3)]),
        Some(ReviewHit::Line(3))
    );
    assert_eq!(hit(&state, [body[0] + 80.0, body[1] + 10.0]), None);
    let send = send_button(layout.footer, state.review.send_offered());
    let comments = [layout.footer[0], layout.footer[1], 60.0, layout.footer[3]];
    assert_eq!(hit(&state, middle(comments)), Some(ReviewHit::Comments));
    assert_eq!(hit(&state, middle(send)), Some(ReviewHit::Send));

    state.review.mode = Mode::List {
        sel: 1,
        first: 0,
        armed: None,
    };
    let area = list_area(&layout, &state);
    assert_eq!(
        hit(&state, middle(back_button(area))),
        Some(ReviewHit::Back)
    );
    assert_eq!(
        hit(&state, middle(comment_row(area, 0, Some(1)))),
        Some(ReviewHit::Row(0))
    );
    let [(edit, _), (resolve, label), (delete, _)] =
        row_buttons(comment_row(area, 1, Some(1)), true, false);
    assert_eq!(label, "Reopen");
    assert_eq!(hit(&state, middle(edit)), Some(ReviewHit::Edit(1)));
    assert_eq!(hit(&state, middle(resolve)), Some(ReviewHit::Resolve(1)));
    assert_eq!(hit(&state, middle(delete)), Some(ReviewHit::Delete(1)));
}

#[test]
fn accessibility_rows_say_the_line_or_the_comment_and_their_ids_press_back() {
    let mut state = state();
    assert!(accessible_review(&state).is_empty(), "nothing to say yet");
    state.review.comments = parse_comments(&answer());
    state.review.mode = Mode::Cursor {
        at: 3,
        anchor: None,
    };
    let panels = accessible_review(&state);
    let rows = &panels[0].rows;
    let at = rows.iter().find(|r| r.2).unwrap();
    assert_eq!(at.1, "Added line 2: TWO, has comment: check this");
    assert_eq!(accessible_hit(at.0), Some(ReviewHit::Line(3)));
    assert_eq!(accessible_hit(rows[0].0), Some(ReviewHit::Comments));
    assert_eq!(accessible_hit(rows[1].0), Some(ReviewHit::Send));

    state.review.mode = Mode::List {
        sel: 1,
        first: 0,
        armed: Some(2),
    };
    let panels = accessible_review(&state);
    let rows = &panels[0].rows;
    let selected = rows.iter().find(|r| r.2).unwrap();
    assert!(
        selected
            .1
            .contains("(removed). Moved. Fixed by grant. Comment: why dropped?"),
        "{}",
        selected.1
    );
    assert_eq!(accessible_hit(selected.0), Some(ReviewHit::Row(1)));
    let press = |label: &str| {
        let row = rows.iter().find(|r| r.1.starts_with(label)).unwrap();
        accessible_hit(row.0)
    };
    assert_eq!(
        press("Confirm delete comment on src/a.rs:2 (removed)"),
        Some(ReviewHit::Delete(1))
    );
    assert_eq!(press("Reopen comment"), Some(ReviewHit::Resolve(1)));
    assert_eq!(
        press("Edit comment on src/a.rs:2-3"),
        Some(ReviewHit::Edit(0))
    );
    assert_eq!(accessible_hit(0x7100_0001), None);
}

#[test]
fn hunk_rows_and_chips_read_in_plain_words() {
    for (header, words) in [
        (
            "@@ -8,5 +8,5 @@ fn mean(items: &[u32]) -> u32 {",
            "Lines 8\u{2013}12 \u{b7} fn mean",
        ),
        ("@@ -3 +3 @@", "Line 3"),
        ("@@ -0,0 +1,195 @@", "New file \u{b7} 195 lines"),
        ("@@ -1,4 +0,0 @@", "Deleted file"),
        (
            "@@ -7,2 +6,0 @@ class Foo:",
            "Removed after line 6 \u{b7} class Foo",
        ),
    ] {
        assert_eq!(hunk_label(header), words, "{header}");
    }
    let comments = parse_comments(&json!({"comments":[
        {"id":1,"file":"a","line":1,"text":"t","state":"current"},
        {"id":2,"file":"a","line":1,"text":"t","state":"outdated"},
        {"id":3,"file":"a","line":1,"text":"t","resolved":{"by":"claude"}},
        {"id":4,"file":"a","line":1,"text":"t","sent":{"agent":"claude","at_ms":5}},
    ]}));
    let words: Vec<Vec<String>> = comments
        .iter()
        .map(|c| c.chips().into_iter().map(|(w, _)| w).collect())
        .collect();
    assert_eq!(
        words,
        [
            vec![],
            vec!["Code changed since".to_owned()],
            vec!["Fixed by claude".to_owned()],
            vec!["Sent to claude".to_owned()],
        ]
    );
}

#[test]
fn the_footer_shortens_its_words_and_offers_no_second_send() {
    let mut state = ReviewState {
        comments: parse_comments(&json!({"comments":[
            {"id":1,"file":"a","line":1,"text":"t","resolved":{"by":"claude"}},
            {"id":2,"file":"a","line":1,"text":"t"},
        ]})),
        ..ReviewState::default()
    };
    assert_eq!(state.summary_fit(400.0), "1 fixed \u{b7} 1 still open");
    assert!(state.summary_fit(90.0).len() < state.summary().len());
    assert_eq!(
        state.summary_fit(10.0),
        state.summary(),
        "nothing shorter fits"
    );
    assert_eq!(state.send_offered(), 1);
    assert_eq!(send_label(1), "Send 1 comment");
    assert_eq!(send_label(2), "Send 2 comments");
    state.sheet = Some(sheet::SendSheet::new(vec![2], Vec::new(), None));
    assert_eq!(state.send_offered(), 0);
    let outdated = parse_comments(&json!({"comments":[
        {"id":3,"file":"a","line":1,"text":"t","state":"outdated"}]}));
    assert_eq!(outdated[0].chips()[0].1, ChipTone::Need);
}
