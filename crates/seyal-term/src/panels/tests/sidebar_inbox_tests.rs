use super::*;

// ------------------------------------------------------------------ the inbox

fn inbox_rows() -> Vec<Value> {
    vec![
        json!({"agent":"done-one","state":"done","source":"claimed","state_secs":200,"workspace":"w1"}),
        json!({"agent":"busy","state":"working","source":"observed","state_secs":12}),
        json!({"type":"background","bg":0,"label":"cargo test","agent":"busy","secs":3}),
        json!({"agent":"ask","state":"blocked","source":"observed","state_secs":4,
            "workspace":"w1","reported_message":"edit x"}),
        json!({"type":"request","request_id":"r1","kind":"Approval","headline":"Run it?",
            "pane":"p1","aside":false,"age_secs":5}),
        json!({"type":"notice","notice_id":1,"error":true,"headline":"Broke","age_secs":1}),
        json!({"agent":"bad","state":"failed","source":"observed","state_secs":9,
            "attention_key":"p2:failed","reported_message":"Build broke"}),
        json!({"agent":"idle-one","state":"idle","source":"observed"}),
    ]
}

#[test]
fn the_inbox_groups_needs_you_then_working_failed_and_done() {
    let names: std::collections::HashMap<String, String> =
        [("w1".to_owned(), "api".to_owned())].into();
    let entries = inbox_entries(&inbox_rows(), &names);
    // The idle agent gets no row.
    let sources: Vec<usize> = entries.iter().map(|e| e.source).collect();
    assert_eq!(sources, [3, 4, 5, 1, 2, 6, 0]);
    let groups: Vec<Group> = entries.iter().map(|e| e.group).collect();
    assert_eq!(
        groups,
        [
            Group::NeedsYou,
            Group::NeedsYou,
            Group::NeedsYou,
            Group::Working,
            Group::Working,
            Group::Failed,
            Group::Done
        ]
    );
    assert_eq!(entries[0].title, "ask \u{b7} api");
    // The design's captions: the bare message for a question, "Finished: ..." and "Failed: ...".
    assert_eq!(entries[0].detail, "edit x");
    assert_eq!(entries[0].evidence, "observed", "not part of the subtitle");
    assert_eq!(entries[1].acts, [Act::Review, Act::Reject, Act::Show]);
    assert_eq!(entries[2].acts, [Act::Clear]);
    assert_eq!(entries[3].state, "working");
    assert_eq!(entries[4].title, "cargo test", "background work is working");
    assert_eq!(entries[5].state, "failed");
    assert_eq!(entries[5].detail, "Failed: Build broke");
    assert_eq!(entries[5].acts, [Act::Show, Act::Snooze, Act::Clear]);
    assert!(
        entries[6].acts.is_empty(),
        "a finished agent is a link to its pane"
    );
    assert_eq!(entries[6].primary, Act::Show);
}

#[test]
fn a_question_is_answered_not_approved() {
    let rows = [
        json!({"type":"request","request_id":"q","kind":"Question","headline":"Which?",
        "aside":true,"age_secs":1}),
    ];
    let entries = inbox_entries(&rows, &Default::default());
    assert_eq!(entries[0].acts, [Act::Answer]);
    assert!(entries[0].detail.ends_with("(set aside)"));
}

#[test]
fn inbox_rows_and_buttons_sit_inside_the_popover_and_nothing_overflows_the_window() {
    let entries = inbox_entries(&inbox_rows(), &Default::default());
    let layout = inbox_layout(bounds(1000.0, 900.0), &entries, 0);
    let frame = layout.frame;
    let headings: Vec<_> = layout
        .heads
        .iter()
        .map(|(_, group, count)| (group.title(), *count))
        .collect();
    assert_eq!(
        headings,
        [("Needs you", 3), ("Working", 2), ("Failed", 1), ("Done", 1)]
    );
    assert_eq!(layout.rows.len(), entries.len());
    assert_eq!(
        (layout.first, layout.shown, layout.total),
        (0, entries.len(), entries.len())
    );
    for row in &layout.rows {
        let r = row.rect;
        assert!(r[0] >= frame[0] && r[0] + r[2] <= frame[0] + frame[2]);
        assert!(r[1] + r[3] <= frame[1] + frame[3]);
        for (b, _) in &row.acts {
            assert!(b[0] + b[2] <= r[0] + r[2] && b[1] + b[3] <= r[1] + r[3]);
        }
    }
    // The request's three buttons do not overlap.
    let request = layout.rows.iter().find(|r| r.entry == 1).unwrap();
    assert!(request.acts[0].0[0] + request.acts[0].0[2] <= request.acts[1].0[0]);
    // A short window shows whole entries and scrolls the rest; nothing says "not shown".
    let short = inbox_layout(bounds(1000.0, 300.0), &entries, 0);
    assert!(short.shown < entries.len() && short.frame[1] + short.frame[3] <= 300.0);
    assert_eq!(short.total, entries.len());
    // The empty inbox has a frame to say so in; a narrow window keeps it on screen.
    assert!(inbox_layout(bounds(1000.0, 800.0), &[], 0).frame[3] > 0.0);
    assert!(inbox_layout(bounds(200.0, 800.0), &entries, 0).frame[0] >= 0.0);
    assert_eq!(age_text(1), "now");
    assert_eq!(age_text(5), "5s ago");
    assert_eq!(age_text(125), "2m ago");
    const { assert!(BELL_MAX_ROWS >= 8) };
}

fn drawn_inbox(entries: &[InboxEntry], selected: usize, act: usize, first: usize) -> UiScene {
    use crate::app::appearance::Appearance;
    let mut scene = UiScene::default();
    draw_inbox(
        &mut scene,
        bounds(1180.0, 740.0),
        &InboxView {
            keyed: true,
            entries,
            needs_you: entries
                .iter()
                .filter(|e| e.group == Group::NeedsYou)
                .count(),
            selected,
            act,
            pointer: [-1.0, -1.0],
            first,
            leaving: None,
        },
        Appearance::default().colors(false, false),
    );
    scene
}

#[test]
fn the_empty_inbox_says_all_caught_up_and_the_old_words_are_gone() {
    let scene = drawn_inbox(&[], 0, 0, 0);
    let words: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(words.contains(&"You\u{2019}re all caught up"), "{words:?}");
    assert!(!words.iter().any(|w| w.contains("Nothing needs you")));
}

#[test]
fn error_notices_get_the_problem_tile_and_the_needs_you_head_hints_the_jump_key() {
    let rows =
        [json!({"type":"notice","notice_id":1,"error":true,"headline":"Broke","age_secs":1})];
    let entries = inbox_entries(&rows, &Default::default());
    assert_eq!(entries[0].tile, Tile::Problem);
    assert_eq!(entries[0].title, "Problem");
    let scene = drawn_inbox(&entries, 0, 0, 0);
    let words: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(
        words
            .iter()
            .any(|w| w.ends_with(" jumps") && w.contains('J')),
        "{words:?}"
    );
}

#[test]
fn a_primary_button_has_a_gradient_and_the_focused_one_the_accent_ring() {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let entries = inbox_entries(&inbox_rows(), &Default::default());
    let review = entries
        .iter()
        .position(|e| e.acts.first() == Some(&Act::Review))
        .unwrap();
    let scene = drawn_inbox(&entries, review, 0, 0);
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.fill_end.is_some() && s.fill[3] == 255),
        "Review is a Primary button"
    );
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.border == colors.accent && s.border_width == Some(2.0)),
        "the focused button has the accent ring"
    );
    // Not a black outline.
    assert!(
        !scene
            .shapes()
            .iter()
            .any(|s| s.border == colors.text && s.border_width.is_some_and(|w| w >= 1.5))
    );
}

#[test]
fn twenty_entries_scroll_by_whole_rows_with_no_more_not_shown_line() {
    let rows: Vec<Value> = (0..20)
        .map(|i| json!({"agent":format!("a{i}"),"state":"done","source":"observed","state_secs":5}))
        .collect();
    let entries = inbox_entries(&rows, &Default::default());
    let top = inbox_layout(bounds(1180.0, 740.0), &entries, 0);
    assert!(top.shown < 20 && top.shown > 3);
    assert_eq!(top.total, 20);
    let scene = drawn_inbox(&entries, 0, 0, 0);
    assert!(!scene.texts().iter().any(|t| t.text.contains("not shown")));
    // The thumb: a 3 pt wide shape at the list's right edge.
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.rect[2] == 3.0 && s.rect[3] >= 24.0)
    );
    // The wheel moves whole entries, and the last position still fills the window.
    let moved = inbox_wheel(bounds(1180.0, 740.0), &entries, 0, 3);
    assert_eq!(moved, 3);
    let end = inbox_wheel(bounds(1180.0, 740.0), &entries, 0, 100);
    let bottom = inbox_layout(bounds(1180.0, 740.0), &entries, end);
    assert_eq!(bottom.first + bottom.shown, 20, "the end is reachable");
    // Keyboard selection stays in view.
    let first = inbox_first(bounds(1180.0, 740.0), &entries, 15, 0);
    let seen = inbox_layout(bounds(1180.0, 740.0), &entries, first);
    assert!((seen.first..seen.first + seen.shown).contains(&15));
    assert_eq!(inbox_first(bounds(1180.0, 740.0), &entries, 0, first), 0);
}

#[test]
fn a_finished_turn_is_a_done_row_with_show_and_clear() {
    let rows = [
        json!({"type":"alert","alert_id":"n3","agent":"bot","pane":"p1",
        "program":"claude","workspace":"w1","age_secs":30}),
    ];
    let names = [("w1".to_owned(), "api".to_owned())].into();
    let entries = inbox_entries(&rows, &names);
    assert_eq!(entries[0].group, Group::Done);
    assert_eq!(entries[0].title, "bot \u{b7} api");
    assert_eq!(entries[0].detail, "Finished its turn");
    assert_eq!(entries[0].acts, [Act::Show, Act::Clear]);
}

#[test]
fn p10_attention_list_keeps_only_one_copy_of_each_pending_request() {
    let mut state = PanelsState::new();
    state.bell = inbox_rows();
    state
        .bell
        .iter_mut()
        .find(|row| row["state"] == "blocked")
        .unwrap()["pane"] = json!("p1");
    let repeated = state
        .bell
        .iter()
        .find(|row| row["type"] == "request")
        .unwrap()
        .clone();
    state.bell.push(repeated);
    let mut entries = inbox_entries(&state.bell, &state.workspace_names);
    state.keep_attention_entries(&mut entries);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.title == "Approval")
            .count(),
        1
    );
    assert!(
        entries
            .iter()
            .filter(|entry| entry.group == Group::NeedsYou)
            .all(|entry| matches!(entry.title.as_str(), "Approval" | "Problem"))
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.group == Group::Failed && entry.acts.contains(&Act::Clear))
    );
}

fn bounds(width: f32, height: f32) -> InboxBounds {
    InboxBounds {
        width,
        height,
        bell: [width - 55.0, 10.0, 24.0, 24.0],
    }
}
