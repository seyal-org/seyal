use super::*;
use seyal_protocol::screen::{Cell, Cursor, Rgb, Screen, ScrollState};

fn screen(lines: &[&str], cursor: Option<(u16, u16)>, scroll: u64) -> Screen {
    let cols = lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
        .max(36);
    let rows = lines
        .iter()
        .map(|line| {
            let cells: Vec<Cell> = line
                .chars()
                .map(|ch| Cell {
                    text: ch.to_string(),
                    ..Cell::default()
                })
                .collect();
            let mut cells = cells;
            cells.resize(cols, Cell::default());
            cells
        })
        .collect();
    Screen {
        cols: cols as u16,
        rows,
        cursor: cursor.map(|(x, y)| Cursor { x, y }),
        scroll: ScrollState {
            history: scroll,
            offset: scroll,
        },
        ..Screen::default()
    }
}

fn loaded() -> Loaded {
    Loaded {
        manifest: Manifest::builtin(),
        source: "test".into(),
        sha256: String::new(),
        loaded_ms: 0,
    }
}

fn empty_manifest() -> Loaded {
    Loaded {
        manifest: serde_json::from_str(r#"{"version":1}"#).unwrap(),
        source: "test".into(),
        sha256: String::new(),
        loaded_ms: 0,
    }
}

fn recorded_grid(capture: &str) -> (String, Screen) {
    #[derive(Deserialize)]
    struct WireCell(String, u8, u8, u8, u8, u8, u8, u8);
    #[derive(Deserialize)]
    struct Capture {
        kind: String,
        cols: u16,
        cursor: Option<Cursor>,
        rows: Vec<Vec<WireCell>>,
    }
    let capture: Capture = serde_json::from_str(capture).unwrap();
    (
        capture.kind,
        Screen {
            cols: capture.cols,
            cursor: capture.cursor,
            rows: capture
                .rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|WireCell(text, r, g, b, br, bg, bb, flags)| Cell {
                            text,
                            fg: Rgb(r, g, b),
                            bg: Rgb(br, bg, bb),
                            flags,
                        })
                        .collect()
                })
                .collect(),
            ..Screen::default()
        },
    )
}

// Each fixture contains four unchanged rows from session.screen on Claude Code 2.1.352
// after a synthetic turn. The light profile uses a dedicated foreground without SGR faint.
const CLAUDE_FAINT_SUGGESTION: &str =
    include_str!("../../../tests/fixtures/screens/claude-painted-suggestion.json");
const CLAUDE_PLAIN_SUGGESTION: &str =
    include_str!("../../../tests/fixtures/screens/claude-painted-suggestion-light.json");

#[test]
fn claude_painted_suggestion_is_idle_without_a_person_draft() {
    let loaded = loaded();
    for capture in [CLAUDE_FAINT_SUGGESTION, CLAUDE_PLAIN_SUGGESTION] {
        let (kind, view) = recorded_grid(capture);
        let profile = loaded.manifest.input_for(&kind);
        assert_eq!(view.cursor, None);
        assert_eq!(
            input_line(&view, &profile),
            (Draft::Absent, "Check the synthetic widget behavior".into())
        );
        let detection = loaded.detect_live(&kind, &view);
        assert_eq!(detection.state, "idle");
        assert_eq!(detection.rule.unwrap().id, "composer-idle");
        assert_eq!(loaded.detect_live("generic", &view).state, "unknown");
        assert_eq!(
            read_draft(&view, &loaded.manifest.input_for("generic")),
            Draft::Present
        );
    }

    // Equivalent evidence when the effective foreground and background have other theme colors.
    let (kind, mut view) = recorded_grid(CLAUDE_FAINT_SUGGESTION);
    let profile = loaded.manifest.input_for(&kind);
    let (ink, paper) = (Rgb(176, 229, 211), Rgb(20, 27, 33));
    view.rows[1][2].fg = paper;
    view.rows[1][2].bg = ink;
    let (prefix, tail) = view.rows[1][..=36].split_at_mut(3);
    for cell in prefix[..2].iter_mut().chain(tail) {
        cell.fg = ink;
        cell.bg = paper;
    }
    assert_eq!(read_draft(&view, &profile), Draft::Absent);
    assert_eq!(loaded.detect_live(&kind, &view).state, "idle");
}

#[test]
fn claude_plain_or_partly_faint_text_still_holds_delivery() {
    let loaded = loaded();
    let (kind, original) = recorded_grid(CLAUDE_FAINT_SUGGESTION);
    let profile = loaded.manifest.input_for(&kind);
    let mut grey = original.clone();
    for cell in &mut grey.rows[1][2..] {
        cell.flags = 0;
    }
    let mut home = grey.clone();
    home.cursor = Some(Cursor { x: 2, y: 1 });
    let mut wrong_color = original.clone();
    wrong_color.rows[1][2].fg = Rgb(149, 149, 149);
    let mut plain_suffix = original.clone();
    plain_suffix.rows[1][36].flags = 0;
    let mut wrong_frame = original.clone();
    wrong_frame.rows[2][0].text = "x".into();
    let mut unrecognized_grey = recorded_grid(CLAUDE_PLAIN_SUGGESTION).1;
    for cell in &mut unrecognized_grey.rows[1][3..=36] {
        cell.fg = Rgb(96, 96, 96);
    }
    let mut wrong_mark = recorded_grid(CLAUDE_PLAIN_SUGGESTION).1;
    wrong_mark.rows[1][0].fg = Rgb(56, 65, 83);
    let mut colored_draft = recorded_grid(CLAUDE_PLAIN_SUGGESTION).1;
    colored_draft.cursor = Some(Cursor { x: 2, y: 1 });
    let mut later_output = original.clone();
    later_output
        .rows
        .push(screen(&["later output"], None, 0).rows.remove(0));
    for view in [
        grey,
        home,
        wrong_color,
        plain_suffix,
        wrong_frame,
        unrecognized_grey,
        wrong_mark,
        colored_draft,
        later_output,
    ] {
        assert_eq!(read_draft(&view, &profile), Draft::Present);
        assert_eq!(loaded.detect_live(&kind, &view).state, "unknown");
    }
}

#[test]
fn usage_limit_needs_a_live_error_banner_at_the_empty_composer() {
    let loaded = loaded();
    let kind = crate::agents::profile::parse(include_str!("../profiles/codex.toml"))
        .unwrap()
        .id;
    let fixture = include_str!("../../../tests/fixtures/screens/codex-0.180.0-usage-limit.txt");
    let lines = fixture.lines().collect::<Vec<_>>();
    let mut view = screen(&lines, Some((2, 4)), 0);
    view.cols = 105;
    for (row, text) in view.rows.iter_mut().zip(&lines) {
        *row = text
            .chars()
            .map(|ch| Cell {
                text: ch.to_string(),
                ..Cell::default()
            })
            .collect();
        row.resize(105, Cell::default());
    }
    assert_eq!(
        loaded.detect_live(&kind, &view).state,
        "idle",
        "ordinary text"
    );
    view.rows[..2]
        .iter_mut()
        .flatten()
        .for_each(|cell| cell.fg = Rgb(180, 35, 60));
    let failure = loaded.detect_live(&kind, &view);
    assert_eq!(failure.state, "failed");
    assert!(failure.evidence[0].ends_with("try again at 9:30 PM."));
    assert_ne!(
        loaded.detect(&kind, fixture).state,
        "failed",
        "text-only matching"
    );
    view.scroll.offset = 1;
    assert_ne!(
        loaded.detect_live(&kind, &view).state,
        "failed",
        "scrollback"
    );
    view.scroll.offset = 0;
    view.rows[3][0].text = "later output".into();
    assert_eq!(
        loaded.detect_live(&kind, &view).state,
        "idle",
        "older banner"
    );
}

#[test]
fn background_evidence_belongs_to_the_live_composer_status_row() {
    let loaded = loaded();
    let (kind, _) = loaded
        .manifest
        .kinds
        .iter()
        .find(|(_, profile)| {
            profile
                .rules
                .iter()
                .any(|rule| rule.id == "background-terminal")
        })
        .unwrap();
    let profile = loaded.manifest.input_for(kind);
    let composer = format!("{} {}", profile.marks[0], profile.placeholders[0]);
    let status = "  1 background terminal running · /ps to view · /stop to close";
    let mut lines = [status, "", "", composer.as_str(), " keyboard hint"];
    let draw = |lines: &[&str], scroll| screen(lines, Some((2, 3)), scroll);
    let wait = |view: Screen| loaded.detect_live(kind, &view).rule.and_then(|r| r.wait);
    assert_eq!(
        wait(draw(&lines, 0)),
        Some(crate::agents::manifest::HookWait::Background)
    );
    assert_eq!(wait(draw(&lines, 1)), None);
    lines.swap(0, 1);
    assert_eq!(wait(draw(&lines, 0)), None);
    lines[0] = "  0 background terminal running · /ps to view · /stop to close";
    lines[1] = "";
    assert_eq!(wait(draw(&lines, 0)), None);
}

#[test]
fn idle_cursor_prompt_is_supported_at_real_viewport_heights() {
    let loaded = loaded();
    for height in [14, 36, 72] {
        let mut lines = vec![""; height - 1];
        lines.push("›");
        let view = screen(&lines, Some((1, (height - 1) as u16)), 0);
        assert_eq!(loaded.detect_live("generic", &view).state, "idle");

        lines[height - 2] = "›";
        lines[height - 1] = "answer";
        let stale = screen(&lines, Some((6, (height - 1) as u16)), 0);
        assert_eq!(loaded.detect_live("generic", &stale).state, "unknown");
    }
}

#[test]
fn idle_tail_rejects_hidden_scrolled_or_draft_rows() {
    let loaded = loaded();
    let below = screen(&["›", "footer"], Some((1, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &below).state, "unknown");

    let draft = screen(&["› do this"], Some((1, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &draft).state, "unknown");

    let scrolled = screen(&["›"], Some((1, 0)), 1);
    assert_eq!(loaded.detect_live("generic", &scrolled).state, "unknown");

    let hidden = screen(&["›"], None, 0);
    assert_eq!(loaded.detect_live("generic", &hidden).state, "unknown");
    let edge = screen(&["›"], Some((36, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &edge).state, "unknown");
    let outside = screen(&["›"], Some((37, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &outside).state, "unknown");
    let mut mismatch = screen(&["›"], Some((1, 0)), 0);
    mismatch.cols = 1;
    assert_eq!(loaded.detect_live("generic", &mismatch).state, "unknown");
    let mut wide = screen(&["界›"], Some((1, 0)), 0);
    wide.rows[0][0].flags = seyal_protocol::screen::WIDE;
    wide.rows[0][1].text.clear();
    assert_eq!(loaded.detect_live("generic", &wide).state, "unknown");
    let working = screen(&["output", "esc to interrupt"], None, 0);
    assert_eq!(loaded.detect_live("generic", &working).state, "working");
    let blocked = screen(&["output", "Press enter to confirm"], None, 0);
    assert_eq!(loaded.detect_live("generic", &blocked).state, "blocked");
}

#[test]
fn cursor_status_reuses_its_exact_window_when_the_tail_window_starts_later() {
    let loaded = loaded();
    let mut lines = vec!["output"; 250];
    lines[30] = "long-tail-work-marker";
    lines[249] = "footer";
    let view = screen(&lines, Some((0, 220)), 0);
    let cursor_window = lines[21..=220].join("\n");
    let mut long_tail = loaded.clone();
    long_tail
        .manifest
        .kinds
        .get_mut("generic")
        .expect("generic profile")
        .rules
        .push(Rule {
            id: "long-tail-working".into(),
            state: "working".into(),
            contains: vec!["long-tail-work-marker".into()],
            last_line: vec![],
            last_line_contains: vec![],
            footer_count: None,
            tail: 200,
            confidence: "high".into(),
            approve_keys: vec![],
            deny_keys: vec![],
            selected: None,
            selected_rows: None,
            auto: false,
            wait: None,
            background_row: None,
            detail: None,
        });
    let expected = long_tail.detect("generic", &cursor_window);
    let got = long_tail.detect_live("generic", &view);
    assert_eq!(got.state, "working");
    assert_eq!(got.fingerprint, expected.fingerprint);

    let mut scrolled = view;
    scrolled.scroll.offset = 1;
    let scrolled = long_tail.detect_live("generic", &scrolled);
    assert_eq!(scrolled.state, "working");
    assert_eq!(scrolled.fingerprint, expected.fingerprint);
}

#[test]
fn a_single_row_cursor_window_reuses_its_exact_detection() {
    let loaded = loaded();
    let view = screen(&["›"], Some((1, 0)), 0);
    let expected = loaded.detect("generic", "›");
    assert_eq!(expected.state, "idle");
    assert_eq!(loaded.detect_live("generic", &view), expected);
}

#[test]
fn active_manifest_marker_is_fresh_for_equal_overlay_and_rollback() {
    let mut store = Store::default();
    let initial = store.active_marker.clone();
    store
        .load(r#"{"version":1,"kinds":{}}"#, "overlay", None)
        .expect("empty overlay is valid");
    let overlay = store.active_marker.clone();
    assert_ne!(initial, overlay);
    store.rollback().expect("the overlay can be rolled back");
    assert_ne!(overlay, store.active_marker);
    assert_ne!(initial, store.active_marker);
}

#[test]
fn gemini_requires_the_styled_cursor_and_footer_to_read_the_placeholder_as_ready() {
    let loaded = loaded();
    let mut ready = screen(
        &[
            "▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄",
            " >   Type your message or @path/to/file",
            "▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀",
            " workspace (/directory)   sandbox   /model",
            " ~/project      no sandbox      Gemini",
        ],
        None,
        0,
    );
    let text = Rgb(54, 65, 83);
    let background = Rgb(217, 217, 217);
    let subdued = Rgb(95, 95, 95);
    ready.rows[1][0].fg = text;
    ready.rows[1][0].bg = background;
    ready.rows[1][3].fg = background;
    ready.rows[1][3].bg = text;
    for cell in &mut ready.rows[1][4..] {
        cell.fg = subdued;
        cell.bg = background;
    }
    ready.rows[3][1].fg = subdued;

    assert_eq!(loaded.detect_live("gemini", &ready).state, "idle");
    assert_eq!(loaded.draft("gemini", &ready), Draft::Absent);
    assert_eq!(loaded.detect_live("generic", &ready).state, "unknown");

    let mut typed_same_text = ready.clone();
    typed_same_text.rows[1][5].fg = text;
    assert_eq!(
        loaded.detect_live("gemini", &typed_same_text).state,
        "unknown"
    );
    assert_eq!(loaded.draft("gemini", &typed_same_text), Draft::Present);

    let mut without_cursor = ready.clone();
    without_cursor.rows[1][3].bg = background;
    assert_eq!(
        loaded.detect_live("gemini", &without_cursor).state,
        "unknown"
    );
    assert_eq!(loaded.draft("gemini", &without_cursor), Draft::Present);

    let mut wrong_footer = ready.clone();
    wrong_footer.rows[3][1].text = "x".into();
    assert_eq!(loaded.detect_live("gemini", &wrong_footer).state, "unknown");

    ready.scroll.offset = 1;
    assert_eq!(loaded.detect_live("gemini", &ready).state, "unknown");
}

#[test]
fn copilot_reads_each_recorded_composer_only_with_the_cursor_on_its_empty_row() {
    let loaded = loaded();
    for (mark, border) in [("❯", "──────────────"), ("┃", "╹▀▀▀▀▀▀▀▀▀▀▀▀▀")]
    {
        let lines = [
            mark,
            border,
            "· Interactive · Manual Approval · / commands · ? help",
        ];
        assert_eq!(
            loaded
                .detect_live("copilot", &screen(&lines, Some((2, 0)), 0))
                .state,
            "idle"
        );
        assert_eq!(
            loaded
                .detect_live("copilot", &screen(&lines, None, 0))
                .state,
            "unknown"
        );
        let draft = format!("{mark} Person's draft");
        let lines = [draft.as_str(), border, lines[2]];
        let draft = screen(&lines, Some((3, 0)), 0);
        assert_eq!(loaded.detect_live("copilot", &draft).state, "unknown");
        assert_eq!(loaded.draft("copilot", &draft), Draft::Present);
    }
}

#[test]
fn an_inverted_letter_needs_the_exact_styled_hint_to_count_as_empty() {
    let kind = "fixture-editor";
    let mut loaded = loaded();
    let profile = crate::agents::profile::parse(
        r#"
id = "fixture-editor"
version = "1"
engine = 1
display = "Fixture editor"
[launch]
command = ["editor"]
[detect]
drop_rules = ["*"]
[[detect.rules]]
id = "editor"
state = "idle"
tail = 8
contains = ["❯", "────────"]
[[detect.rules]]
id = "failed"
state = "failed"
tail = 3
contains = ["API Error:"]
[input]
marks = ["❯"]
placeholders = ["Send a message to try again"]
[input.painted_suggestion]
border = "─"
plain_foreground = [95, 95, 95]
[input.rendered_cursor]
inverted_hint = true
column = 2
footer_rows = 0
footer_rows_max = 4
footer_indent = 2
separators = ["─"]
[input.failure]
chrome = ["─"]
optional_chrome = ["◐ medium · /effort", "○ low · /effort"]
"#,
    )
    .unwrap();
    loaded.manifest.kinds.insert(kind.into(), profile.kind);

    let rule = "─".repeat(80);
    let status = " ".repeat(62) + "◐ medium · /effort";
    let mut view = screen(
        &[
            "∷ API Error: fixture failure",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            &status,
            &rule,
            "❯\u{a0}Send a message to try again",
            &rule,
            "  ⏸ manual mode on · ? for shortcuts",
        ],
        None,
        0,
    );
    let foreground = Rgb(54, 65, 83);
    let background = Rgb(255, 255, 255);
    let error = Rgb(171, 0, 63);
    for cell in &mut view.rows[0] {
        cell.fg = error;
    }
    for cell in &mut view.rows[10] {
        cell.fg = foreground;
        cell.bg = background;
    }
    view.rows[10][2].fg = background;
    view.rows[10][2].bg = foreground;
    for cell in &mut view.rows[10][3.."❯ Send a message to try again".chars().count()] {
        cell.fg = Rgb(95, 95, 95);
    }
    assert_eq!(loaded.draft(kind, &view), Draft::Absent);
    assert_eq!(loaded.detect_live(kind, &view).state, "failed");

    let mut ordinary_box = view.clone();
    ordinary_box.rows[10][2].fg = foreground;
    ordinary_box.rows[10][2].bg = background;
    assert_eq!(loaded.detect_live(kind, &ordinary_box).state, "unknown");

    let mut stale_box = view.clone();
    stale_box
        .rows
        .extend((0..4).map(|_| screen(&["subsequent output"], None, 0).rows.remove(0)));
    assert_eq!(loaded.detect_live(kind, &stale_box).state, "unknown");

    let mut unrelated_footer = view.clone();
    unrelated_footer
        .rows
        .push(screen(&["ordinary output"], None, 0).rows.remove(0));
    assert_eq!(loaded.detect_live(kind, &unrelated_footer).state, "unknown");

    let mut scrolled = view.clone();
    scrolled.scroll.offset = 1;
    assert_eq!(loaded.detect_live(kind, &scrolled).state, "unknown");

    let mut absent_effort = view.clone();
    absent_effort.rows[8]
        .iter_mut()
        .for_each(|cell| cell.text.clear());
    absent_effort.rows.truncate(12);
    assert_eq!(loaded.detect_live(kind, &absent_effort).state, "failed");

    let mut varied_effort = view.clone();
    varied_effort.rows[8] = screen(&["○ low · /effort"], None, 0).rows.remove(0);
    varied_effort
        .rows
        .extend((0..3).map(|_| screen(&["  dynamic status"], None, 0).rows.remove(0)));
    assert_eq!(loaded.detect_live(kind, &varied_effort).state, "failed");
    varied_effort.rows[8][2].text = "unfamiliar".into();
    assert_eq!(loaded.detect_live(kind, &varied_effort).state, "idle");

    let mut multiline = view.clone();
    multiline
        .rows
        .insert(11, screen(&["more draft text"], None, 0).rows.remove(0));
    assert_eq!(loaded.draft(kind, &multiline), Draft::Present);
    assert_eq!(loaded.detect_live(kind, &multiline).state, "unknown");

    let mut draft = view.clone();
    for cell in &mut draft.rows[10][3..] {
        cell.fg = foreground;
    }
    assert_eq!(loaded.draft(kind, &draft), Draft::Present);
    assert_eq!(loaded.detect_live(kind, &draft).state, "unknown");
    let mut other = view.clone();
    other.rows[10][2].text = "T".into();
    assert_eq!(loaded.draft(kind, &other), Draft::Present);

    view.rows[10][2].text = " ".into();
    for cell in &mut view.rows[10][3..] {
        cell.text.clear();
        cell.fg = foreground;
    }
    assert_eq!(loaded.detect_live(kind, &view).state, "failed");
    view.cursor = Some(Cursor { x: 2, y: 10 });
    assert_eq!(loaded.detect_live(kind, &view).state, "failed");
    view.rows[9][0].text = "newer output".into();
    assert_eq!(loaded.detect_live(kind, &view).state, "idle");
}

#[test]
fn enclosed_editor_requires_complete_live_geometry_and_unique_blank_cursor() {
    let mut loaded = empty_manifest();
    let kind = "boxed-fixture";
    let top = format!("╭{} status ─╮", "─".repeat(25));
    let bottom = format!("╰{} context ─╯", "─".repeat(24));
    let body = format!("│{}│", " ".repeat(top.chars().count() - 2));
    for markless in [true, false] {
        let rows = if markless { 3 } else { 1 };
        let x = if markless { 2 } else { 4 };
        let profile = crate::agents::profile::parse(&format!(
            r#"
id = "{kind}"
version = "1"
engine = 1
display = "Boxed fixture"
[launch]
command = ["editor"]
[detect]
drop_rules = ["*"]
[[detect.rules]]
id = "composer"
state = "idle"
tail = 5
contains = ["╭─────", "╰─────"]
[input]
marks = [">"]
[input.rendered_cursor]
column = {x}
footer_rows = 0
footer_rows_max = 0
separators = ["─"]
[input.rendered_cursor.boxed]
corners = ["╭", "╮", "╰", "╯"]
side = "│"
rows = {rows}
markless = {markless}
rail_labels = true
"#
        ))
        .unwrap();
        loaded.manifest.kinds.insert(kind.into(), profile.kind);

        let mut lines = vec![top.as_str()];
        lines.extend(std::iter::repeat_n(body.as_str(), rows));
        lines.push(&bottom);
        let mut view = screen(&lines, None, 0);
        let foreground = Rgb(54, 65, 83);
        let background = Rgb(255, 255, 255);
        for cell in view.rows.iter_mut().flatten() {
            cell.fg = foreground;
            cell.bg = background;
        }
        if !markless {
            view.rows[1][2].text = ">".into();
        }
        view.rows[1][x].fg = background;
        view.rows[1][x].bg = foreground;
        assert_eq!(loaded.detect_live(kind, &view).state, "idle");
        assert_eq!(loaded.draft(kind, &view), Draft::Absent);

        let mut draft = view.clone();
        let inside = &mut draft.rows[rows][x + 1];
        inside.text = "a".into();
        inside.flags = seyal_protocol::screen::FAINT;
        assert_eq!(loaded.detect_live(kind, &draft).state, "unknown");
        assert_eq!(loaded.draft(kind, &draft), Draft::Present);

        let mut ordinary = view.clone();
        ordinary.rows[1][x].fg = foreground;
        ordinary.rows[1][x].bg = background;
        assert_eq!(loaded.detect_live(kind, &ordinary).state, "unknown");
        assert_eq!(loaded.draft(kind, &ordinary), Draft::Unknown);

        let mut double_cursor = view.clone();
        double_cursor.rows[1][x + 2] = view.rows[1][x].clone();
        assert_eq!(loaded.detect_live(kind, &double_cursor).state, "unknown");
        double_cursor = view.clone();
        double_cursor.rows[1][1] = view.rows[1][x].clone();
        assert_eq!(loaded.detect_live(kind, &double_cursor).state, "unknown");

        let mut stale = view.clone();
        stale.rows.push(
            screen(&["output follows the editor"], None, 0)
                .rows
                .remove(0),
        );
        assert_eq!(loaded.detect_live(kind, &stale).state, "unknown");
        assert_eq!(loaded.draft(kind, &stale), Draft::Unknown);

        let mut broken = view.clone();
        broken.rows[rows][0].text = "!".into();
        assert_eq!(loaded.detect_live(kind, &broken).state, "unknown");
        assert_eq!(loaded.draft(kind, &broken), Draft::Unknown);

        view.scroll.offset = 1;
        assert_eq!(loaded.detect_live(kind, &view).state, "unknown");
        assert_eq!(loaded.draft(kind, &view), Draft::Unknown);
    }
}

#[test]
fn a_numbered_notice_keeps_the_error_banner_adjacent_to_the_editor() {
    let mut loaded = empty_manifest();
    let kind = "failure-fixture";
    let profile = crate::agents::profile::parse(
        r#"
id = "failure-fixture"
version = "1"
engine = 1
display = "Failure fixture"
[launch]
command = ["editor"]
[detect]
drop_rules = ["*"]
[[detect.rules]]
id = "composer"
state = "idle"
tail = 3
contains = ["❯", "────────"]
[[detect.rules]]
id = "transport-failure"
state = "failed"
tail = 2
contains = ["transport failed:"]
[input]
marks = ["❯"]
[input.failure]
chrome = ["─"]
notice_id_prefix = "Error ID:"
"#,
    )
    .unwrap();
    loaded.manifest.kinds.insert(kind.into(), profile.kind);
    let rail = "─".repeat(58);
    let mut view = screen(
        &[
            "Transport failed: synthetic error",
            "Error ID: 10560801-3049-4351-8512-434956400001-1",
            "",
            &rail,
            "❯ ",
            &rail,
        ],
        Some((2, 4)),
        0,
    );
    for cell in &mut view.rows[0] {
        cell.fg = Rgb(180, 35, 60);
    }
    for cell in &mut view.rows[1] {
        cell.fg = Rgb(91, 98, 122);
    }
    assert_eq!(loaded.detect_live(kind, &view).state, "failed");
    let mut wrong = view.clone();
    wrong.rows[1][10].text = "Z".into();
    assert_eq!(loaded.detect_live(kind, &wrong).state, "idle");
    view.rows[0].iter_mut().for_each(|c| c.fg = Rgb(54, 65, 83));
    assert_eq!(loaded.detect_live(kind, &view).state, "idle");
}

#[test]
fn recorded_opencode_cold_composer_is_idle_at_each_pane_size() {
    let loaded = loaded();
    for capture in [
        include_str!("../../../tests/fixtures/agents/opencode/2.5.1-cold-80x24.cells.json"),
        include_str!("../../../tests/fixtures/agents/opencode/2.5.1-cold-120x36.cells.json"),
        include_str!("../../../tests/fixtures/agents/opencode/2.5.1-cold-120x72.cells.json"),
    ] {
        let (kind, mut screen) = recorded_grid(capture);
        let detection = loaded.detect_live(&kind, &screen);
        assert_eq!(
            detection.state,
            "idle",
            "{}x{}",
            screen.cols,
            screen.rows.len()
        );
        assert_eq!(detection.rule.unwrap().id, "composer-idle");

        // The panel, cursor and footer text alone cannot stand in for a verified railing.
        let cursor = screen.cursor.unwrap();
        screen.rows[usize::from(cursor.y) + 3][usize::from(cursor.x)].text = "x".into();
        assert_eq!(loaded.detect_live(&kind, &screen).state, "unknown");
    }
}

#[test]
fn recorded_http_failure_takes_priority_over_the_native_background_counter() {
    let loaded = loaded();
    for capture in [
        include_str!("../../../tests/fixtures/agents/codex/http-400-background-80.cells.json"),
        include_str!("../../../tests/fixtures/agents/gemini/http-400-background-80.cells.json"),
    ] {
        let (kind, mut screen) = recorded_grid(capture);
        assert_eq!(loaded.detect_live(&kind, &screen).state, "failed", "{kind}");
        let status = screen
            .rows
            .iter_mut()
            .find(|row| {
                row.iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
                    .to_lowercase()
                    .contains("1 background")
            })
            .unwrap();
        status
            .iter_mut()
            .find(|cell| cell.text == "1")
            .unwrap()
            .text = "0".into();
        assert_ne!(loaded.detect_live(&kind, &screen).state, "failed", "{kind}");
    }
}

#[test]
fn recorded_gemini_redirection_warning_only_allows_answers_on_the_one_time_row() {
    let loaded = loaded();
    for (capture, answerable) in [
        (
            include_str!("../../../tests/fixtures/agents/gemini/redirection-approve-80.cells.json"),
            true,
        ),
        (
            include_str!(
                "../../../tests/fixtures/agents/gemini/redirection-session-choice-80.cells.json"
            ),
            false,
        ),
        (
            include_str!(
                "../../../tests/fixtures/agents/gemini/redirection-reject-choice-80.cells.json"
            ),
            false,
        ),
    ] {
        let (kind, screen) = recorded_grid(capture);
        let detected = loaded.detect_live(&kind, &screen);
        assert_eq!(detected.state, "blocked");
        let rule = detected.rule.unwrap();
        assert_eq!(rule.wait, Some(HookWait::Approval));
        assert_eq!(
            rule.approve_keys,
            if answerable { vec!["Enter"] } else { vec![] }
        );
        assert_eq!(
            rule.deny_keys,
            if answerable { vec!["Escape"] } else { vec![] }
        );
    }
}

#[test]
fn a_quoted_menu_row_never_lends_its_approve_key_to_another_choice() {
    let loaded = loaded();
    let menu = |command: &str, at: usize| {
        let row =
            |n: usize, text: &str| format!(" {} {n}. {text}", if n == at { "❯" } else { " " });
        [
            " Bash command".to_owned(),
            command.to_owned(),
            " Do you want to proceed?".to_owned(),
            row(1, "Yes"),
            row(2, "Yes, and always allow access to"),
            "      <workdir>".to_owned(),
            row(3, "Yes, and switch to auto mode"),
            row(4, "No"),
            String::new(),
            " tab to amend · esc to cancel".to_owned(),
        ]
        .join("\n")
    };
    let approve = |text: &str| {
        let found = loaded.detect("claude", text);
        assert_eq!(found.state, "blocked", "{text}");
        found.rule.unwrap().approve_keys
    };
    assert_eq!(approve(&menu(" touch a", 1)), ["Enter"]);
    assert_eq!(approve(&menu(" echo '❯ 1. Yes'", 1)), ["Enter"]);
    for command in [" touch a", " echo '❯ 1. Yes'", " ❯ 1. Yes"] {
        assert!(approve(&menu(command, 2)).is_empty(), "{command}");
        assert!(approve(&menu(command, 4)).is_empty(), "{command}");
    }
    assert!(approve(&menu(" ❯ 1. Yes", 1)).is_empty(), "two cursors");
}
