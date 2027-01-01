//! Run-specific views inside the existing Changes surface.

use super::*;
use crate::app::appearance::Status;
use crate::app::chrome;
use crate::app::panels::run_now::{NowRowKind, now_ms, now_summary, run_segments, tasks_heading};

impl PanelsState {
    /// Run detail occupies the Activity tab; only its explicit Git Changes view uses the
    /// two-column Changes geometry while the tab itself remains Activity.
    pub(crate) fn segment_mode(&self) -> RightMode {
        if self.run_evidence.is_some() {
            RightMode::Activity
        } else {
            self.mode
        }
    }

    pub(crate) fn content_mode(&self) -> RightMode {
        match self.run_evidence.as_ref() {
            Some(run) if run.view == RunView::Changes && run.git_loaded => RightMode::Changes,
            Some(_) => RightMode::Activity,
            None => self.mode,
        }
    }
}

#[cfg(test)]
#[path = "run_evidence_tests.rs"]
mod context_tests;

const CONTEXT_LINE_HEIGHT: f32 = 15.0;
const CONTEXT_GAP: f32 = 4.0;
/// The agent name and state pill line, and the facts line under it.
const NAME_ROW: f32 = 22.0;
const FACTS_ROW: f32 = 16.0;
const CARD_HEIGHT: f32 = 44.0;
/// The Summary's button row: a 30 pt button with room around it.
const BUTTON_FOOTER: f32 = 46.0;
/// What the Timeline's note says about an agent that sends no reports.
pub(in crate::app) const NO_REPORTS_NOTE: &str = "An agent that sends no reports shows only start, finish and changed files. Seyal says so and never guesses.";

/// The vertical room each part of a run's view takes above and below its list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RunHeights {
    pub head: f32,
    pub title: f32,
    pub card: f32,
    pub context: f32,
    pub footer: f32,
}

/// The run's name, state and facts above every view, so the person always knows whose story it is.
fn head_height(run: &RunEvidence, width: f32) -> f32 {
    let summary = now_summary(run, now_ms());
    NAME_ROW
        + kit::wrap_lines(&summary.context, width, 10.5, 3)
            .len()
            .max(1) as f32
            * FACTS_ROW
        + CONTEXT_GAP
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoryLine {
    Heading,
    Body,
    Note,
}

/// The paragraphs of the Summary's story and the sentence that stands for them, wrapped.
fn story_lines(run: &RunEvidence, width: f32) -> Vec<(StoryLine, String)> {
    let summary = now_summary(run, now_ms());
    let mut lines = Vec::new();
    for block in &summary.story {
        lines.push((StoryLine::Heading, block.heading.to_owned()));
        lines.extend(
            kit::wrap_lines(&block.text, width, 12.0, 4)
                .into_iter()
                .map(|line| (StoryLine::Body, line)),
        );
    }
    for note in summary.story_note.iter().chain(summary.nothing_note.iter()) {
        lines.extend(
            kit::wrap_lines(note, width, 10.5, 4)
                .into_iter()
                .map(|line| (StoryLine::Note, line)),
        );
    }
    lines
}

const STORY_LINE: f32 = 17.0;
/// The clock column of a timeline row: `10:02`.
const TIME_COLUMN: f32 = 38.0;

/// The Timeline's note under the list: the rule for agents that send no reports, and how to
/// load more events.
pub(super) fn timeline_footer(run: &RunEvidence, width: f32) -> Vec<String> {
    let mut note = String::new();
    if run.source == "observed" && !run.reports_seen {
        note.push_str(NO_REPORTS_NOTE);
    }
    if run.timeline_more {
        if !note.is_empty() {
            note.push(' ');
        }
        note.push_str("More events are saved. Page Down loads them.");
    }
    if note.is_empty() {
        Vec::new()
    } else {
        kit::wrap_lines(&note, width, 10.5, 4)
    }
}

pub(super) fn run_heights(run: &RunEvidence, width: f32) -> RunHeights {
    let head = head_height(run, width);
    if run.view == RunView::Now {
        let summary = now_summary(run, now_ms());
        let story = story_lines(run, width);
        return RunHeights {
            head,
            title: 0.0,
            card: if summary.needs.is_some() {
                CARD_HEIGHT + 6.0
            } else if let Some(failure) = &run.failure {
                failure.height(width) + 6.0
            } else {
                0.0
            },
            context: if story.is_empty() {
                0.0
            } else {
                story
                    .iter()
                    .map(|(kind, _)| match kind {
                        StoryLine::Heading => STORY_LINE + 2.0,
                        _ => CONTEXT_LINE_HEIGHT,
                    })
                    .sum::<f32>()
                    + 8.0
            },
            footer: if summary.buttons.is_empty() {
                0.0
            } else {
                BUTTON_FOOTER
            },
        };
    }
    let footer = if run.view == RunView::Timeline {
        let lines = timeline_footer(run, width).len();
        if lines == 0 {
            0.0
        } else {
            lines as f32 * CONTEXT_LINE_HEIGHT + 12.0
        }
    } else {
        0.0
    };
    RunHeights {
        head,
        // The timeline is a list of sentences: no heading, count or key hint above it.
        title: if run.view == RunView::Timeline {
            0.0
        } else {
            kit::GROUP_HEIGHT
        },
        card: 0.0,
        context: context_notes(run, width).len() as f32 * CONTEXT_LINE_HEIGHT + CONTEXT_GAP,
        footer,
    }
}

pub(super) fn draw(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    pointer: Point,
    colors: ChromeColors,
) {
    if run.view == RunView::Now {
        draw_now(scene, layout, state, run, pointer, colors);
        return;
    }
    let title: String = match run.view {
        RunView::Timeline => "Timeline".into(),
        RunView::Reply => "Reply".into(),
        RunView::Changes => "Changes".into(),
        RunView::Tasks => "Tasks".into(),
        RunView::Now => String::new(),
    };
    let hint: Option<&str> = match run.view {
        RunView::Now => None,
        RunView::Reply => Some("\u{2190}\u{2192} turns"),
        RunView::Timeline => {
            if run.timeline_more {
                Some("PgDn more")
            } else {
                Some("T changes")
            }
        }
        RunView::Changes => Some("R refresh"),
        RunView::Tasks => Some("Enter inspect"),
    };
    if run.view != RunView::Timeline {
        kit::section_header(
            scene,
            [
                layout.title[0] - 4.0,
                layout.title[1],
                layout.title[2] + 8.0,
                layout.title[3],
            ],
            &title,
            None,
            hint,
            kit::HeaderStyle::Group,
            colors,
        );
    }
    draw_head(scene, layout, run, colors);
    draw_notes(scene, layout, run, colors);
    if run.view == RunView::Timeline {
        for (index, line) in timeline_footer(run, (layout.footer[2] - 16.0).max(0.0))
            .iter()
            .enumerate()
        {
            text(
                scene,
                [
                    layout.footer[0] + 8.0,
                    layout.footer[1] + 6.0 + index as f32 * CONTEXT_LINE_HEIGHT,
                    layout.footer[2] - 16.0,
                    CONTEXT_LINE_HEIGHT,
                ],
                line,
                10.5,
                t3(colors),
                TextStyle::default(),
            );
        }
    }
    match run.view {
        RunView::Timeline => draw_timeline(scene, layout, state, run, pointer, colors),
        RunView::Reply => draw_reply(scene, layout, state, run, colors),
        RunView::Tasks => draw_tasks(scene, layout, state, run, colors),
        RunView::Changes => draw_unloaded_changes(scene, layout, run, colors),
        RunView::Now => {}
    }
}

/// The segment row: one segment per view, the current one raised, a view with nothing recorded
/// dimmed. Drawn on every run view so the person always knows where they are.
pub(super) fn draw_segments(
    scene: &mut UiScene,
    layout: &RightLayout,
    run: &RunEvidence,
    pointer: Point,
    colors: ChromeColors,
) {
    let at = layout.segments;
    if at[2] <= 0.0 || at[3] <= 0.0 {
        return;
    }
    let segments = run_segments(run);
    let labels = segments
        .iter()
        .map(|segment| match segment.badge {
            Some(count) => format!("{} {count}", segment.label),
            None => segment.label.to_owned(),
        })
        .collect::<Vec<_>>();
    let items = segments
        .iter()
        .zip(&labels)
        .map(|(segment, label)| (label.as_str(), segment.enabled))
        .collect::<Vec<_>>();
    let selected = segments
        .iter()
        .position(|segment| segment.view == run.view)
        .unwrap_or(0);
    let rects = kit::segmented_items(
        scene,
        at,
        &items,
        selected,
        kit::SegSize::Standard,
        11.0,
        colors,
    );
    for (index, rect) in rects.iter().enumerate() {
        if index != selected && segments[index].enabled && contains(*rect, pointer) {
            row_wash(scene, *rect, colors);
            text(
                scene,
                *rect,
                &labels[index],
                11.0,
                colors.text,
                TextStyle::default(),
            );
        }
    }
}

/// The run's header, the same above every view: its tile and name, its state on the right, then
/// the sentences about who gave it and when. Ids are not here; they are under Details.
fn draw_head(scene: &mut UiScene, layout: &RightLayout, run: &RunEvidence, colors: ChromeColors) {
    let summary = now_summary(run, now_ms());
    let head = layout.run_head;
    if head[2] <= 0.0 || head[3] <= 0.0 {
        return;
    }
    let pill_room = [head[0], head[1], head[2] - 8.0, NAME_ROW];
    let pill_w = if summary.pill.words.is_empty() {
        0.0
    } else {
        chrome::status_pill_words(
            scene,
            pill_room,
            summary.pill.status,
            &summary.pill.words,
            colors,
        )
    };
    let tile = crate::app::icon_metrics::TILE_COMPACT;
    kit::glyph_tile(
        scene,
        [head[0] + 8.0, head[1] + (NAME_ROW - tile) * 0.5],
        tile,
        TileKind::Process(Some("agent")),
        None,
        colors.surface,
        colors,
    );
    let name_x = head[0] + 8.0 + tile + 8.0;
    text(
        scene,
        [
            name_x,
            head[1],
            (head[0] + head[2] - 8.0 - pill_w - 8.0 - name_x).max(0.0),
            NAME_ROW,
        ],
        &summary.name,
        13.0,
        colors.text,
        TextStyle {
            semibold: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    for (index, line) in kit::wrap_lines(&summary.context, (head[2] - 16.0).max(0.0), 10.5, 3)
        .iter()
        .enumerate()
    {
        text(
            scene,
            [
                head[0] + 8.0,
                head[1] + NAME_ROW + index as f32 * FACTS_ROW,
                head[2] - 16.0,
                FACTS_ROW,
            ],
            line,
            10.5,
            colors.muted,
            TextStyle::default(),
        );
    }
}

fn draw_notes(scene: &mut UiScene, layout: &RightLayout, run: &RunEvidence, colors: ChromeColors) {
    let notes = context_notes(run, (layout.context[2] - 16.0).max(0.0));
    for (index, note) in notes.iter().enumerate() {
        text(
            scene,
            [
                layout.context[0] + 8.0,
                layout.context[1] + index as f32 * CONTEXT_LINE_HEIGHT,
                layout.context[2] - 16.0,
                CONTEXT_LINE_HEIGHT,
            ],
            note,
            10.5,
            colors.muted,
            TextStyle {
                middle: true,
                ..TextStyle::default()
            },
        );
    }
}

fn context_notes(run: &RunEvidence, width: f32) -> Vec<String> {
    let mut notes = match run.view {
        RunView::Timeline => {
            let mut notes = Vec::new();
            if run.timeline_error.is_some() {
                notes.push("Timeline unavailable".to_string());
            } else if run.timeline_gap {
                notes.push("Earlier events omitted".to_string());
            }
            if run.timeline_new_activity {
                notes.push("New activity".into());
            }
            notes
        }
        RunView::Tasks => {
            // Leave the heading room for its keyboard hint; let the totals wrap below it.
            let mut notes = kit::wrap_lines(&tasks_heading(run), width, 10.5, 3);
            notes.push(format!(
                "Showing {} of {} task receipts",
                run.tasks.len(),
                run.task_count.unwrap_or(run.tasks.len())
            ));
            if run.unresolved_tasks_omitted > 0 {
                notes.push(format!(
                    "{} older unresolved hidden",
                    run.unresolved_tasks_omitted
                ));
            } else if run.tasks_truncated {
                notes.push("Older task receipts hidden".into());
            }
            if run.approvals_error.is_some() {
                notes.push("Approvals unavailable".into());
            }
            notes
        }
        RunView::Reply => {
            if run.reply_history_gap {
                vec!["Earlier turns were omitted from retained history".into()]
            } else if !run.reply_history_complete && !run.reply_history_loading {
                vec!["Turn history is incomplete".into()]
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    if run.view == RunView::Tasks
        && let Some(task) = run
            .expanded_task_id
            .as_ref()
            .and_then(|id| run.tasks.iter().find(|task| &task.id == id))
    {
        notes.extend(kit::wrap_lines(
            &task.display_label(&run.run_id, true),
            width,
            10.5,
            16,
        ));
    }
    notes
}

fn draw_reply(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    draw_rows(
        scene,
        layout,
        run.reply_rows((state.right_width - 40.0).max(60.0)),
        state.first,
        state.selected,
        colors,
    );
}

fn draw_now(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    pointer: Point,
    colors: ChromeColors,
) {
    let summary = now_summary(run, now_ms());
    draw_head(scene, layout, run, colors);
    if let Some(needs) = &summary.needs {
        let card = layout.card;
        let tone = colors.status_color(Status::AwaitingInput);
        let mut wash = tone;
        wash[3] = if colors.dark { 40 } else { 36 };
        let linked = needs.hint.is_some();
        scene.shape(UiShape {
            rect: card,
            fill: wash,
            border: tone,
            border_width: Some(1.0),
            radii: [10.0; 4],
            ..UiShape::default()
        });
        if linked && contains(card, pointer) {
            row_wash(scene, card, colors);
        }
        text(
            scene,
            [card[0] + 12.0, card[1] + 6.0, card[2] - 24.0, 16.0],
            "Needs you",
            10.5,
            colors.status_ink(Status::AwaitingInput),
            TextStyle {
                semibold: true,
                ..TextStyle::default()
            },
        );
        text(
            scene,
            [card[0] + 12.0, card[1] + 6.0, card[2] - 24.0, 16.0],
            needs.hint.unwrap_or(""),
            10.5,
            t2(colors),
            TextStyle {
                right: true,
                ..TextStyle::default()
            },
        );
        text(
            scene,
            [card[0] + 12.0, card[1] + 22.0, card[2] - 24.0, 16.0],
            &needs.title,
            12.0,
            colors.text,
            TextStyle {
                medium: true,
                middle: true,
                ..TextStyle::default()
            },
        );
    }
    if summary.needs.is_none()
        && let Some(failure) = &run.failure
    {
        super::failed_draw::draw(scene, layout.card, failure, pointer, colors);
    }
    // The story: what it was asked and answered, or one sentence on why there is nothing to say.
    let mut y = layout.context[1] + 4.0;
    for (kind, line) in story_lines(run, (layout.context[2] - 16.0).max(0.0)) {
        let heading = kind == StoryLine::Heading;
        let (size, color, height) = match kind {
            StoryLine::Heading => (11.5, colors.text, STORY_LINE + 2.0),
            StoryLine::Body => (12.0, colors.text, CONTEXT_LINE_HEIGHT),
            StoryLine::Note => (10.5, colors.muted, CONTEXT_LINE_HEIGHT),
        };
        text(
            scene,
            [layout.context[0] + 8.0, y, layout.context[2] - 16.0, height],
            &line,
            size,
            color,
            TextStyle {
                semibold: heading,
                ..TextStyle::default()
            },
        );
        y += height;
    }
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let list = layout.list;
    let shown = summary
        .rows
        .len()
        .saturating_sub(state.first)
        .min(layout.list_rows());
    let mut ring = None;
    for (index, row) in summary
        .rows
        .iter()
        .enumerate()
        .skip(state.first)
        .take(layout.list_rows())
    {
        let rect = [
            list[0],
            list[1] + (index - state.first) as f32 * LIST_ROW,
            list[2],
            LIST_ROW,
        ];
        let selected = index == state.selected;
        let actionable =
            row.link.is_some() || row.kind != NowRowKind::Detail && row.kind != NowRowKind::Fact;
        if (selected && keyed) || (actionable && contains(rect, pointer)) {
            row_wash(scene, rect, colors);
        }
        match row.kind {
            NowRowKind::Fact | NowRowKind::Toggle | NowRowKind::Action(_) => {
                let label_w = 84.0_f32.min((rect[2] - 16.0) * 0.4);
                text(
                    scene,
                    [rect[0] + 8.0, rect[1], label_w, rect[3]],
                    &row.label,
                    11.5,
                    t2(colors),
                    TextStyle {
                        medium: true,
                        middle: true,
                        ..TextStyle::default()
                    },
                );
                let mark = match row.kind {
                    NowRowKind::Toggle if summary.details_open => Some("\u{25b4}"),
                    NowRowKind::Toggle => Some("\u{25be}"),
                    _ if row.link.is_some() => Some("\u{203a}"),
                    _ => None,
                };
                let chevron = if mark.is_some() { 16.0 } else { 0.0 };
                text(
                    scene,
                    [
                        rect[0] + 8.0 + label_w,
                        rect[1],
                        (rect[2] - 16.0 - label_w - chevron).max(0.0),
                        rect[3],
                    ],
                    &row.value,
                    11.5,
                    if row.kind == NowRowKind::Fact {
                        colors.text
                    } else {
                        t2(colors)
                    },
                    TextStyle {
                        medium: selected,
                        // A reply excerpt reads from its start, so it is cut at the end.
                        middle: row.label != "Last reply",
                        ..TextStyle::default()
                    },
                );
                if let Some(mark) = mark {
                    text(
                        scene,
                        [rect[0] + rect[2] - 22.0, rect[1], 14.0, rect[3]],
                        mark,
                        13.0,
                        t3(colors),
                        TextStyle {
                            right: true,
                            ..TextStyle::default()
                        },
                    );
                }
            }
            NowRowKind::Detail => text(
                scene,
                [rect[0] + 20.0, rect[1], rect[2] - 28.0, rect[3]],
                &row.value,
                11.0,
                t2(colors),
                TextStyle {
                    medium: selected,
                    middle: true,
                    ..TextStyle::default()
                },
            ),
        }
        if selected && keyed {
            ring = Some(rect);
        }
    }
    if let Some(rect) = ring {
        kit::row_focus_ring(scene, rect, colors);
    }
    kit::scroll_affordance(
        scene,
        list,
        state.first,
        shown,
        summary.rows.len(),
        colors.surface,
        colors,
    );
    let selected_button = keyed.then(|| summary.button_at(state.selected)).flatten();
    for (index, (rect, button)) in button_rects(layout.footer, &summary.buttons)
        .into_iter()
        .zip(&summary.buttons)
        .enumerate()
    {
        kit::pill_button(
            scene,
            rect,
            &button.label,
            if button.primary {
                kit::ButtonKind::Primary
            } else {
                kit::ButtonKind::Secondary
            },
            kit::ButtonState {
                hot: contains(rect, pointer),
                focused: selected_button == Some(index),
                disabled: !button.enabled,
                ..kit::ButtonState::default()
            },
            None,
            colors,
        );
    }
}

/// Where the Summary's buttons sit in its footer, left to right.
pub(in crate::app) fn button_rects(
    footer: Rect,
    buttons: &[crate::app::panels::run_now::NowButton],
) -> Vec<Rect> {
    let mut x = footer[0] + 8.0;
    buttons
        .iter()
        .map(|button| {
            let width = kit::button_width(&button.label, None, false);
            let rect = [
                x,
                footer[1] + (footer[3] - kit::BUTTON_HEIGHT) * 0.5,
                width,
                kit::BUTTON_HEIGHT,
            ];
            x += width + 8.0;
            rect
        })
        .collect()
}

fn draw_timeline(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    pointer: Point,
    colors: ChromeColors,
) {
    if run.timeline.is_empty() {
        empty(
            scene,
            layout,
            if run.timeline_error.is_some() {
                "Timeline unavailable"
            } else {
                "No timeline events"
            },
            run.timeline_error
                .as_deref()
                .unwrap_or("Core retained no events for this run."),
            colors,
        );
        return;
    }
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let shown = run
        .timeline
        .len()
        .saturating_sub(state.first)
        .min(layout.list_rows());
    let mut ring = None;
    for (index, event) in run
        .timeline
        .iter()
        .enumerate()
        .skip(state.first)
        .take(layout.list_rows())
    {
        let rect = [
            layout.list[0],
            layout.list[1] + (index - state.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let selected = keyed && index == state.selected;
        if selected || contains(rect, pointer) {
            row_wash(scene, rect, colors);
        }
        let clock = event
            .at_ms
            .map(|at| super::local_time::local(at).clock())
            .unwrap_or_default();
        text(
            scene,
            [rect[0] + 8.0, rect[1], TIME_COLUMN, rect[3]],
            &clock,
            11.0,
            t3(colors),
            TextStyle::default(),
        );
        let left = rect[0] + 8.0 + TIME_COLUMN + 6.0;
        let room = (rect[0] + rect[2] - 8.0 - left).max(0.0);
        // The sentence first; its muted second part follows when there is room for it.
        let sentence_w = match &event.detail {
            Some(_) => (kit::text_width(&event.text, 11.5) * 1.15 + 6.0).min(room * 0.72),
            None => room,
        };
        text(
            scene,
            [left, rect[1], sentence_w, rect[3]],
            &event.text,
            11.5,
            colors.text,
            TextStyle {
                medium: selected,
                middle: true,
                ..TextStyle::default()
            },
        );
        if let Some(detail) = &event.detail {
            text(
                scene,
                [
                    left + sentence_w + 8.0,
                    rect[1],
                    (room - sentence_w - 8.0).max(0.0),
                    rect[3],
                ],
                detail,
                10.5,
                colors.muted,
                TextStyle {
                    middle: true,
                    ..TextStyle::default()
                },
            );
        }
        if selected {
            ring = Some(rect);
        }
    }
    if let Some(rect) = ring {
        kit::row_focus_ring(scene, rect, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        state.first,
        shown,
        run.timeline.len(),
        colors.surface,
        colors,
    );
}

fn draw_tasks(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let mut rows = run
        .tasks
        .iter()
        .map(|task| task.words(&run.run_id))
        .collect::<Vec<_>>();
    rows.extend(
        run.approvals
            .iter()
            .map(|approval| format!("Waiting for your approval: {}", approval.title)),
    );
    if rows.is_empty() {
        let message = run
            .approvals_error
            .as_deref()
            .unwrap_or("Core recorded no task receipts or pending approvals for this run.");
        empty(scene, layout, "No tasks or approvals", message, colors);
    } else {
        draw_rows(scene, layout, rows, state.first, state.selected, colors);
    }
}

fn draw_unloaded_changes(
    scene: &mut UiScene,
    layout: &RightLayout,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let title = if run.details_loading {
        "Loading run details"
    } else if run.worktrees_known && run.worktrees == 0 {
        "No recorded Git evidence"
    } else if !run.worktrees_known {
        "Git evidence unavailable"
    } else {
        "Changes not loaded"
    };
    let message = if run.details_loading {
        "Run history and timeline are loading.".to_owned()
    } else if let Some(error) = &run.git_error {
        error.clone()
    } else if run.worktrees_known && run.worktrees == 0 {
        run.home_path.as_deref().map_or_else(
            || "History remains.".into(),
            |home| format!("Home: {home}. History remains."),
        )
    } else if !run.worktrees_known {
        "Core did not return Git evidence metadata. History and tasks remain available.".into()
    } else {
        "Press R to refresh this run's recorded Git evidence.".into()
    };
    empty(scene, layout, title, &message, colors);
}

fn draw_rows(
    scene: &mut UiScene,
    layout: &RightLayout,
    rows: Vec<String>,
    first: usize,
    selected: usize,
    colors: ChromeColors,
) {
    if rows.is_empty() {
        empty(
            scene,
            layout,
            "No run details",
            "Core retained no additional details.",
            colors,
        );
        return;
    }
    let shown = rows.len().saturating_sub(first).min(layout.list_rows());
    for (index, row) in rows.iter().enumerate().skip(first).take(layout.list_rows()) {
        let rect = [
            layout.list[0],
            layout.list[1] + (index - first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let is_selected = index == selected;
        if is_selected {
            row_wash(scene, rect, colors);
        }
        text(
            scene,
            [rect[0] + 8.0, rect[1], rect[2] - 16.0, rect[3]],
            row,
            11.5,
            colors.text,
            TextStyle {
                medium: is_selected,
                middle: true,
                ..TextStyle::default()
            },
        );
        if is_selected {
            kit::row_focus_ring(scene, rect, colors);
        }
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        first,
        shown,
        rows.len(),
        colors.surface,
        colors,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_task_projection_contains_receipt_metadata_without_prompt_text() {
        let task = RunTask {
            id: "t5".into(),
            kind: "delegate".into(),
            status: "done".into(),
            state_id: "done".into(),
            state_word: "Done".into(),
            delivery: "delivered".into(),
            source: "hook".into(),
            inferred_source: Some("screen".into()),
            run_id: Some("run-current".into()),
            verified: Some(false),
            submission_generation: Some(4),
            thread: Some("thread-1".into()),
        };
        assert_eq!(
            task.display_label("run-current", true),
            "t5 · delegate · Done · delivered · hook · verified false · inferred source screen · submission generation 4 · thread thread-1"
        );
        assert_eq!(
            RunTask {
                run_id: Some("run-other".into()),
                ..task
            }
            .display_label("run-current", false),
            "t5 · delegate · Done · delivered · hook · worker run run-other"
        );
    }
}
