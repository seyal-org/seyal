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
const FOOTER_HEIGHT: f32 = 20.0;

/// The vertical room each part of a run's view takes above and below its list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RunHeights {
    pub head: f32,
    pub title: f32,
    pub card: f32,
    pub context: f32,
    pub footer: f32,
}

pub(super) fn run_heights(run: &RunEvidence, width: f32) -> RunHeights {
    if run.view == RunView::Now {
        let summary = now_summary(run, now_ms());
        let note_lines = summary
            .nothing_note
            .as_deref()
            .map_or(0, |note| kit::wrap_lines(note, width, 10.5, 4).len());
        return RunHeights {
            head: NAME_ROW
                + kit::wrap_lines(&summary.context, width, 10.5, 2)
                    .len()
                    .max(1) as f32
                    * FACTS_ROW
                + CONTEXT_GAP,
            title: 0.0,
            card: if summary.needs.is_some() {
                CARD_HEIGHT + 6.0
            } else if let Some(failure) = &run.failure {
                failure.height(width) + 6.0
            } else {
                0.0
            },
            context: if note_lines > 0 {
                note_lines as f32 * CONTEXT_LINE_HEIGHT + 6.0
            } else {
                0.0
            },
            footer: FOOTER_HEIGHT,
        };
    }
    RunHeights {
        head: CONTEXT_LINE_HEIGHT + 2.0,
        title: kit::GROUP_HEIGHT,
        card: 0.0,
        context: context_notes(run, width).len() as f32 * CONTEXT_LINE_HEIGHT + CONTEXT_GAP,
        footer: 0.0,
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
    kit::section_header(
        scene,
        [
            layout.title[0] - 4.0,
            layout.title[1],
            layout.title[2] + 8.0,
            layout.title[3],
        ],
        &title,
        match run.view {
            RunView::Timeline => Some(run.timeline.len()),
            _ => None,
        },
        hint,
        kit::HeaderStyle::Group,
        colors,
    );
    draw_identity(scene, layout, run, colors);
    draw_notes(scene, layout, run, colors);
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

/// The run's name and short id above the segments of every view but the Summary.
fn draw_identity(
    scene: &mut UiScene,
    layout: &RightLayout,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let agent = if run.agent.is_empty() {
        "Run".into()
    } else {
        plain(&run.agent, 24)
    };
    let identity = format!(
        "{agent} \u{b7} {}",
        run.run_id.chars().take(12).collect::<String>()
    );
    text(
        scene,
        [
            layout.run_head[0] + 8.0,
            layout.run_head[1],
            layout.run_head[2] - 16.0,
            CONTEXT_LINE_HEIGHT,
        ],
        &identity,
        11.0,
        colors.muted,
        TextStyle {
            middle: true,
            ..TextStyle::default()
        },
    );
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
            let policy = if run.timeline_text_available {
                "Retained excerpts"
            } else {
                "Metadata only"
            };
            notes.push(policy.into());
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
    // Header: the agent on the left, its state on the right, then the facts that are known.
    let head = layout.run_head;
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
    text(
        scene,
        [
            head[0] + 8.0,
            head[1],
            (head[2] - 16.0 - pill_w - 8.0).max(0.0),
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
    for (index, line) in kit::wrap_lines(&summary.context, (head[2] - 16.0).max(0.0), 10.5, 2)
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
    if let Some(note) = &summary.nothing_note {
        for (index, line) in kit::wrap_lines(note, (layout.context[2] - 16.0).max(0.0), 10.5, 4)
            .iter()
            .enumerate()
        {
            text(
                scene,
                [
                    layout.context[0] + 8.0,
                    layout.context[1] + index as f32 * CONTEXT_LINE_HEIGHT,
                    layout.context[2] - 16.0,
                    CONTEXT_LINE_HEIGHT,
                ],
                line,
                10.5,
                colors.muted,
                TextStyle::default(),
            );
        }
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
        let actionable = row.link.is_some() || row.kind == NowRowKind::Toggle;
        if (selected && keyed) || (actionable && contains(rect, pointer)) {
            row_wash(scene, rect, colors);
        }
        match row.kind {
            NowRowKind::Fact => {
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
                let chevron = if row.link.is_some() { 16.0 } else { 0.0 };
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
                    colors.text,
                    TextStyle {
                        medium: selected,
                        // A reply excerpt reads from its start, so it is cut at the end.
                        middle: row.label != "Last reply",
                        ..TextStyle::default()
                    },
                );
                if row.link.is_some() {
                    text(
                        scene,
                        [rect[0] + rect[2] - 22.0, rect[1], 14.0, rect[3]],
                        "\u{203a}",
                        13.0,
                        t3(colors),
                        TextStyle {
                            right: true,
                            ..TextStyle::default()
                        },
                    );
                }
            }
            NowRowKind::Toggle => text(
                scene,
                [rect[0] + 8.0, rect[1], rect[2] - 16.0, rect[3]],
                &format!(
                    "{} {}",
                    if summary.details_open {
                        "\u{25be}"
                    } else {
                        "\u{25b8}"
                    },
                    row.label
                ),
                11.5,
                t2(colors),
                TextStyle {
                    medium: true,
                    ..TextStyle::default()
                },
            ),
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
    text(
        scene,
        [
            layout.footer[0] + 8.0,
            layout.footer[1],
            layout.footer[2] - 16.0,
            layout.footer[3],
        ],
        summary.footer,
        10.5,
        t3(colors),
        TextStyle::default(),
    );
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
        text(
            scene,
            [rect[0] + 8.0, rect[1], rect[2] - 16.0, rect[3]],
            event,
            11.5,
            colors.text,
            TextStyle {
                medium: selected,
                middle: true,
                ..TextStyle::default()
            },
        );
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
        .map(|task| task.display_label(&run.run_id, false))
        .collect::<Vec<_>>();
    rows.extend(run.approvals.iter().map(|approval| {
        format!(
            "Pending approval · {} · {} · {} · Enter reviews",
            approval.title, approval.kind, approval.id
        )
    }));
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
        "History remains.".into()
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
