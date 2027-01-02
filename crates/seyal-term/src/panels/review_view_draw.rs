//! Drawing the wide review view. Static: nothing here animates, and every string was made
//! printable when it was kept.

use super::super::super::right::{LIST_ROW, diff_fill, diff_text, split_path};
use super::*;
use crate::app::gpu::{UiShape, UiText};
use crate::app::process_tile::TileKind;
use crate::app::{icon_metrics, tokens};

/// How a text is set.
#[derive(Clone, Copy, Default)]
struct Style {
    medium: bool,
    semibold: bool,
    mono: bool,
    right: bool,
    start: bool,
}

const REGULAR: Style = Style {
    medium: false,
    semibold: false,
    mono: false,
    right: false,
    start: false,
};
const MONO: Style = Style {
    mono: true,
    ..REGULAR
};

fn say(scene: &mut UiScene, rect: Rect, words: &str, size: f32, color: UiColor, style: Style) {
    if rect[2] > 0.0 && rect[3] > 0.0 && !words.is_empty() {
        scene.text(UiText {
            rect,
            text: words.to_owned(),
            color,
            size,
            medium: style.medium,
            weight: style.semibold,
            mono: style.mono,
            align_right: style.right,
            ellipsize_start: style.start,
            ..UiText::default()
        });
    }
}

fn fill(scene: &mut UiScene, rect: Rect, color: UiColor, radius: f32) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        scene.shape(UiShape {
            rect,
            fill: color,
            border_width: Some(0.0),
            radii: [radius; 4],
            ..UiShape::default()
        });
    }
}

fn button(
    scene: &mut UiScene,
    rect: Rect,
    label: &str,
    kind: kit::ButtonKind,
    pointer: Point,
    colors: ChromeColors,
) {
    kit::pill_button(
        scene,
        rect,
        label,
        kind,
        kit::ButtonState {
            hot: contains(rect, pointer),
            ..kit::ButtonState::default()
        },
        None,
        colors,
    );
}

/// The small Undo on a `@@` row.
pub(in crate::app) fn hunk_undo_draw(
    scene: &mut UiScene,
    rect: Rect,
    pointer: Point,
    colors: ChromeColors,
) {
    fill(
        scene,
        rect,
        if contains(rect, pointer) {
            tokens::hover(colors.dark)
        } else {
            tokens::tray(colors.dark)
        },
        5.0,
    );
    say(
        scene,
        [rect[0] + 8.0, rect[1], rect[2] - 8.0, rect[3]],
        UNDO_LABEL,
        12.0,
        colors.text,
        Style {
            medium: true,
            ..REGULAR
        },
    );
}

/// The whole view over `region` (everything right of the sidebar, under the title bar).
pub(in crate::app) fn draw(
    scene: &mut UiScene,
    region: Rect,
    layout: &ViewLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    // What is underneath must not show through the gap around the card.
    fill(scene, region, colors.canvas, 0.0);
    scene.shape(UiShape {
        rect: layout.card,
        fill: colors.surface,
        border: colors.border,
        border_width: Some(colors.metrics.border * 0.5),
        radii: [14.0; 4],
        shadows: tokens::elevation(tokens::Elevation::Card, colors.dark),
        ..UiShape::default()
    });
    head(scene, layout, state, pointer, colors);
    footer(scene, layout, state, pointer, colors);
    let files = files(state);
    if let Some((title, detail)) = empty_words(state, files.is_empty()) {
        let body = [
            layout.card[0],
            layout.card[1] + 40.0,
            layout.card[2],
            (layout.card[3] - 70.0).max(0.0),
        ];
        kit::empty_state(
            scene,
            body,
            TileKind::Process(None),
            title,
            &detail,
            None,
            colors,
        );
        return;
    }
    let current = current_file(state, &files);
    file_list(scene, layout, state, &files, current, pointer, colors);
    file_head(scene, layout, state, &files, current, pointer, colors);
    diff(scene, layout, state, pointer, colors);
}

/// The Send sheet, over the view.
pub(in crate::app) fn draw_sheet(
    scene: &mut UiScene,
    state: &PanelsState,
    parts: &super::super::sheet::Parts,
    pointer: Point,
    colors: ChromeColors,
) {
    if let Some(sheet) = &state.review.sheet {
        super::super::sheet::draw(scene, sheet, parts, &state.review.preedit, pointer, colors);
    }
}

/// What the view says when there is no diff to show.
pub(in crate::app) fn empty_words(
    state: &PanelsState,
    no_files: bool,
) -> Option<(&'static str, String)> {
    let changes = &state.changes;
    if let Some(error) = &changes.error {
        return Some(("Changes unavailable", error.clone()));
    }
    if changes.repo.is_empty() {
        return Some(if state.loading.is_some() {
            ("Reading changes", "Looking at the repository.".into())
        } else {
            (
                "No repository",
                "The focused pane is not in a git repository.".into(),
            )
        });
    }
    if !no_files {
        return None;
    }
    Some(if state.loading.is_some() {
        ("Reading changes", "Looking at the repository.".into())
    } else if state.review.show_since {
        (
            "Nothing changed since you sent",
            "Choose All changes to see every change.".into(),
        )
    } else {
        (
            "No changes",
            "Everything here matches the last commit.".into(),
        )
    })
}

fn head(
    scene: &mut UiScene,
    layout: &ViewLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    say(
        scene,
        layout.title,
        "Review",
        15.0,
        colors.text,
        Style {
            semibold: true,
            ..REGULAR
        },
    );
    // The project, its files and the agents they came from, beside the name.
    let repo = &state.changes.repo;
    if !repo.is_empty() {
        let files = state.changes.files.len();
        let mut agents: Vec<&str> = state
            .changes
            .attribution
            .values()
            .flat_map(|file| file.contributors.iter().map(|c| c.agent.as_str()))
            .collect();
        agents.sort_unstable();
        agents.dedup();
        let mut words = format!(
            "{}, {files} file{}",
            folder_name(repo),
            if files == 1 { "" } else { "s" }
        );
        if agents.len() > 1 {
            words.push_str(&format!(" from {} agents", agents.len()));
        }
        let at = kit::text_width_w("Review", 15.0, kit::Weight::Semibold) + 12.0;
        let room = (layout.title[2] - at).max(0.0);
        say(
            scene,
            [layout.title[0] + at, layout.title[1], room, layout.title[3]],
            &words,
            13.0,
            tokens::text_secondary(colors.dark),
            REGULAR,
        );
    }
    if layout.since[2] > 0.0 {
        kit::segmented_sized(
            scene,
            layout.since,
            &SINCE_LABELS,
            Some(&since_widths()),
            usize::from(state.review.show_since),
            kit::SegSize::Standard,
            colors,
        );
    }
    let split = state.review.view.split && layout.split_allowed;
    let items = kit::segmented(
        scene,
        layout.mode,
        &["Unified", "Side by side"],
        usize::from(split),
        kit::SegSize::Standard,
        colors,
    );
    if !layout.split_allowed
        && let Some(item) = items.get(1)
    {
        // Too narrow for two columns: the choice shows as off.
        fill(
            scene,
            *item,
            [colors.surface[0], colors.surface[1], colors.surface[2], 160],
            7.0,
        );
    }
    // The sheet under it has its own Send.
    if state.review.sheet.is_none() {
        let sendable = state.review.sendable();
        kit::pill_button(
            scene,
            layout.send,
            &send_label(sendable),
            if sendable == 0 {
                kit::ButtonKind::Secondary
            } else {
                kit::ButtonKind::Primary
            },
            kit::ButtonState {
                hot: contains(layout.send, pointer),
                disabled: sendable == 0,
                ..kit::ButtonState::default()
            },
            None,
            colors,
        );
    }
    fill(
        scene,
        [layout.card[0], layout.card[1] + 40.0, layout.card[2], 1.0],
        tokens::line(colors.dark),
        0.0,
    );
}

fn footer(
    scene: &mut UiScene,
    layout: &ViewLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let footer = layout.footer;
    fill(
        scene,
        [layout.card[0], footer[1], layout.card[2], 1.0],
        tokens::line(colors.dark),
        0.0,
    );
    let undo = state.review.undo.is_some();
    let right = if undo {
        layout.undo()[0] - 8.0
    } else {
        footer[0] + footer[2]
    };
    let summary = state.review.summary();
    let used = kit::text_width(&summary, 12.0) + 8.0;
    say(
        scene,
        [footer[0], footer[1], used.min(right - footer[0]), footer[3]],
        &summary,
        12.0,
        tokens::text_secondary(colors.dark),
        REGULAR,
    );
    // Two at most: the other keys are in the tooltips and the docs.
    let hints = "Drag over lines to comment";
    let hint_w = kit::text_width(hints, 12.0) + 8.0;
    if right - hint_w > footer[0] + used + 16.0 {
        say(
            scene,
            [right - hint_w, footer[1], hint_w, footer[3]],
            hints,
            12.0,
            tokens::text_tertiary(colors.dark),
            Style {
                right: true,
                ..REGULAR
            },
        );
    }
    if undo {
        button(
            scene,
            layout.undo(),
            "Undo",
            kit::ButtonKind::Secondary,
            pointer,
            colors,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn file_list(
    scene: &mut UiScene,
    layout: &ViewLayout,
    state: &PanelsState,
    files: &[FileItem],
    current: Option<usize>,
    pointer: Point,
    colors: ChromeColors,
) {
    if layout.files[2] <= 0.0 {
        return;
    }
    let area = layout.files;
    let visible = layout.file_rows();
    let rows = list_rows(state, files);
    let grouped = rows.len() != files.len();
    let first = first_row(state.review.view.file_first, rows.len(), visible);
    for (n, row) in rows.iter().enumerate().skip(first).take(visible) {
        let r = [
            area[0],
            area[1] + (n - first) as f32 * LIST_ROW,
            area[2],
            LIST_ROW,
        ];
        let i = match row {
            ListRow::File(i) => *i,
            ListRow::Heading(name) => {
                let inset = if name == "You, or not known" {
                    8.0
                } else {
                    let tile = icon_metrics::TILE_FILE;
                    let token = crate::app::process_tile::agent_token("");
                    kit::glyph_tile(
                        scene,
                        [r[0] + 8.0, r[1] + (r[3] - tile) * 0.5],
                        tile,
                        TileKind::Process(Some(&token)),
                        None,
                        colors.surface,
                        colors,
                    );
                    17.0 + tile
                };
                say(
                    scene,
                    [r[0] + inset, r[1], r[2] - inset - 8.0, r[3]],
                    name,
                    12.5,
                    colors.text,
                    Style {
                        semibold: true,
                        ..REGULAR
                    },
                );
                continue;
            }
        };
        let f = &files[i];
        if current == Some(i) || contains(r, pointer) {
            fill(scene, r, tokens::hover(colors.dark), 8.0);
        }
        let tile = icon_metrics::TILE_FILE;
        kit::glyph_tile(
            scene,
            [r[0] + 8.0, r[1] + (r[3] - tile) * 0.5],
            tile,
            TileKind::FileStatus(f.status.unwrap_or(' ')),
            None,
            colors.surface,
            colors,
        );
        let (dir, leaf) = split_path(&f.path);
        let left = r[0] + 8.0 + tile + 9.0;
        let marks = if f.comments > 0 {
            let words = f.comments.to_string();
            let w = kit::text_width(&words, 12.0) + 16.0;
            let at = r[0] + r[2] - 8.0 - w;
            fill(
                scene,
                [at, r[1] + r[3] * 0.5 - 3.0, 6.0, 6.0],
                colors.accent,
                3.0,
            );
            say(
                scene,
                [at + 10.0, r[1], w - 10.0, r[3]],
                &words,
                12.0,
                tokens::text_secondary(colors.dark),
                REGULAR,
            );
            w + 6.0
        } else {
            0.0
        };
        let right = r[0] + r[2] - 8.0 - marks;
        let attribution = grouped
            .then(|| state.changes.attribution.get(&f.path))
            .flatten();
        let extra = attribution.map_or(0.0, |evidence| {
            let Some(label) = evidence.marks().next() else {
                return 0.0;
            };
            let size = kit::MarkSize::List;
            let mark = size.points();
            let available = (right - left - 64.0 - mark - 12.0).max(0.0);
            let words = (kit::text_width(label, 12.0) + 5.0).min(available);
            if right - left < mark + 16.0 {
                return 0.0;
            }
            kit::state_mark(
                scene,
                [right - words - mark * 0.5 - 3.0, r[1] + r[3] * 0.5],
                Status::Approval,
                size,
                colors,
            );
            say(
                scene,
                [right - words, r[1], words, r[3]],
                label,
                12.0,
                colors.status_color(Status::Approval),
                REGULAR,
            );
            words + mark + 10.0
        });
        let room = (right - extra - left).max(0.0);
        let name_w = (kit::text_width(leaf, 12.5) + 6.0).min(room);
        say(
            scene,
            [left, r[1], name_w, r[3]],
            leaf,
            12.5,
            colors.text,
            Style {
                medium: current == Some(i),
                ..REGULAR
            },
        );
        if !dir.is_empty() && room - name_w > 20.0 {
            say(
                scene,
                [left + name_w + 4.0, r[1], room - name_w - 4.0, r[3]],
                dir,
                12.0,
                tokens::text_tertiary(colors.dark),
                Style {
                    start: true,
                    ..REGULAR
                },
            );
        }
    }
    kit::scroll_affordance(
        scene,
        area,
        first,
        rows.len().saturating_sub(first).min(visible),
        rows.len(),
        colors.surface,
        colors,
    );
    fill(
        scene,
        [area[0] + area[2] + 3.0, area[1], 1.0, area[3]],
        tokens::line(colors.dark),
        0.0,
    );
}

#[allow(clippy::too_many_arguments)]
fn file_head(
    scene: &mut UiScene,
    layout: &ViewLayout,
    state: &PanelsState,
    files: &[FileItem],
    current: Option<usize>,
    pointer: Point,
    colors: ChromeColors,
) {
    let head = layout.file_head;
    let stepper = layout.files[2] <= 0.0 && files.len() > 1;
    let end = if stepper {
        layout.prev[0] - 8.0
    } else {
        head[0] + head[2] - 8.0
    };
    let file = shown_path(state).unwrap_or_default();
    let mut path = file.clone();
    if !path.is_empty() && list_rows(state, files).len() != files.len() {
        if layout.files[2] <= 0.0
            && let Some(contributor) = file_contributor(state, &file)
        {
            path.push_str(" · ");
            path.push_str(contributor);
        }
        if let Some(evidence) = state.changes.attribution.get(&file) {
            for mark in evidence
                .marks()
                .filter(|mark| layout.files[2] <= 0.0 || *mark == "Changed since")
            {
                path.push_str(" · ");
                path.push_str(mark);
            }
        }
    }
    say(
        scene,
        [
            head[0] + 8.0,
            head[1],
            (end - head[0] - 8.0).max(0.0),
            head[3],
        ],
        &path,
        12.0,
        tokens::text_secondary(colors.dark),
        Style {
            medium: true,
            start: true,
            ..REGULAR
        },
    );
    if stepper {
        for (rect, mark) in [(layout.prev, "\u{2039}"), (layout.next, "\u{203a}")] {
            button(
                scene,
                rect,
                mark,
                kit::ButtonKind::Secondary,
                pointer,
                colors,
            );
        }
        let order = file_step_order(state, files);
        let position = current.and_then(|current| order.iter().position(|file| *file == current));
        say(
            scene,
            [
                layout.prev[0] + layout.prev[2],
                layout.prev[1],
                layout.next[0] - layout.prev[0] - layout.prev[2],
                layout.prev[3],
            ],
            &format!("  file {}/{}", position.map_or(0, |at| at + 1), files.len()),
            12.0,
            tokens::text_secondary(colors.dark),
            REGULAR,
        );
    }
}

/// What one frame of the diff column is drawn from.
struct Frame<'a> {
    state: &'a PanelsState,
    lines: &'a [(DiffKind, String)],
    nos: &'a [LineNo],
    path: String,
    /// The selected lines, when there is a selection.
    range: Option<(usize, usize)>,
    pointer: Point,
    colors: ChromeColors,
    /// The box is open: no keyboard ring or `+` competes with it.
    writing: bool,
    boxed_side: Option<bool>,
}

fn diff(
    scene: &mut UiScene,
    layout: &ViewLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let view = &state.review.view;
    let split = view.split && layout.split_allowed;
    let all = rows(state, split, layout.diff[2]);
    let held = held_lines(state);
    let (lines, nos) = &*held;
    let boxed = state
        .review
        .composer
        .as_ref()
        .filter(|c| c.open && Some(c.place.file()) == shown_path(state).as_deref());
    let frame = Frame {
        writing: boxed.is_some(),
        boxed_side: boxed.and_then(|c| match c.place {
            super::super::composer::Place::New { new_side, .. } if split => Some(new_side),
            _ => None,
        }),
        state,
        lines,
        nos,
        path: shown_path(state).unwrap_or_default(),
        range: view
            .anchor
            .map(|a| (a.min(view.cursor), a.max(view.cursor)))
            .filter(|_| state.review.drag.is_none()),
        pointer,
        colors,
    };
    let strip = strip(state, &all, layout);
    let first = strip.first(view.first, layout.height());
    let shown = strip.visible(first, layout.height());
    let hovered = shown
        .clone()
        .find(|&i| contains(layout.place(&strip, first, i), pointer))
        .and_then(|i| all[i].comment());
    let look = super::super::card::Look {
        state,
        inset: COMMENT_INSET,
        pointer,
        hovered,
        colors,
    };
    for n in shown.clone() {
        let row = &all[n];
        let r = layout.place(&strip, first, n);
        if super::super::card::draw(scene, &look, row, r) {
            continue;
        }
        match row {
            Row::Note(words) => say(
                scene,
                [r[0] + 10.0, r[1], r[2] - 20.0, r[3]],
                words,
                12.0,
                tokens::text_tertiary(colors.dark),
                REGULAR,
            ),
            Row::Head(_) | Row::Body(..) | Row::Foot(_) | Row::Compose => {}
            Row::Hunk(i) => hunk(scene, &frame, r, *i),
            Row::Line { left, right } if split => {
                let half = r[2] * 0.5;
                let right_side = frame.state.review.view.right_side;
                let ring = cursor_half(*left, *right, frame.state.review.view.cursor, right_side);
                let (a, b) = (ring == Some(false), ring == Some(true));
                half_line(scene, &frame, [r[0], r[1], half, r[3]], *left, false, a);
                half_line(
                    scene,
                    &frame,
                    [r[0] + half, r[1], half, r[3]],
                    *right,
                    true,
                    b,
                );
                fill(
                    scene,
                    [r[0] + half - 0.5, r[1], 1.0, r[3]],
                    tokens::line(colors.dark),
                    0.0,
                );
            }
            Row::Line { left, right } => {
                if let Some(i) = left.or(*right) {
                    unified_line(scene, &frame, r, i);
                }
            }
        }
    }
    kit::scroll_affordance(
        scene,
        layout.diff,
        first,
        shown.len(),
        all.len(),
        colors.surface,
        colors,
    );
}

impl Frame<'_> {
    fn selected(&self, i: usize, right: bool) -> bool {
        match self.state.review.drag.as_ref().filter(|d| d.view) {
            Some(drag) => drag.covers(i, right),
            // Side by side, the box's lines show on the half they are of.
            None => {
                self.range.is_some_and(|(a, b)| i >= a && i <= b)
                    && self.boxed_side.is_none_or(|side| side == right)
            }
        }
    }

    fn commented(&self, i: usize) -> bool {
        self.state
            .review
            .comments
            .iter()
            .any(|c| marks(c, &self.path, self.lines[i].0, self.nos[i]))
    }

    fn can_comment(&self, i: usize) -> bool {
        !self.state.review.tree.is_empty()
            && commentable(self.nos[i])
            && self.state.changes.usable(&self.path)
    }

    /// The wash, the selection and the cursor under one line.
    fn under(&self, scene: &mut UiScene, r: Rect, i: usize, right: bool, on_cursor: bool) {
        let wash = diff_fill(self.lines[i].0);
        if wash[3] > 0 {
            fill(scene, r, wash, 0.0);
        }
        if self.selected(i, right) {
            let wash = tokens::line_select(self.colors.accent, self.colors.dark);
            fill(scene, r, wash, 0.0);
            fill(scene, [r[0], r[1], 3.0, r[3]], self.colors.accent, 0.0);
        }
        if on_cursor {
            kit::row_focus_ring(scene, r, self.colors);
        }
    }

    /// The comment dot, or the `+` under the pointer.
    fn mark(&self, scene: &mut UiScene, r: Rect, i: usize) {
        if self.commented(i) {
            fill(
                scene,
                [r[0] + 5.0, r[1] + (r[3] - 6.0) * 0.5, 6.0, 6.0],
                self.colors.accent,
                3.0,
            );
        } else if self.state.review.drag.is_none()
            && !self.writing
            && contains(r, self.pointer)
            && self.can_comment(i)
        {
            say(
                scene,
                [r[0] + 3.0, r[1], 12.0, r[3]],
                "+",
                13.0,
                self.colors.accent,
                Style {
                    semibold: true,
                    ..REGULAR
                },
            );
        }
    }

    fn number(&self, scene: &mut UiScene, at: Rect, n: Option<u64>) {
        if let Some(n) = n {
            say(
                scene,
                at,
                &n.to_string(),
                12.0,
                tokens::text_tertiary(self.colors.dark),
                Style {
                    right: true,
                    ..MONO
                },
            );
        }
    }

    fn code(&self, scene: &mut UiScene, at: Rect, i: usize) {
        let (kind, words) = &self.lines[i];
        say(scene, at, words, 12.0, diff_text(*kind, self.colors), MONO);
    }
}

fn unified_line(scene: &mut UiScene, f: &Frame, r: Rect, i: usize) {
    let on_cursor = !f.writing && f.state.review.drag.is_none() && f.state.review.view.cursor == i;
    f.under(scene, r, i, true, on_cursor);
    f.mark(scene, r, i);
    let no = f.nos[i];
    f.number(scene, [r[0] + 14.0, r[1], 38.0, r[3]], no.old);
    f.number(scene, [r[0] + 58.0, r[1], 38.0, r[3]], no.new);
    f.code(
        scene,
        [
            r[0] + UNIFIED_GUTTER,
            r[1],
            r[2] - UNIFIED_GUTTER - 6.0,
            r[3],
        ],
        i,
    );
}

fn half_line(
    scene: &mut UiScene,
    f: &Frame,
    r: Rect,
    line: Option<usize>,
    right: bool,
    ring: bool,
) {
    let Some(i) = line else {
        // Nothing on this side of the pair.
        fill(scene, r, tokens::tray(f.colors.dark), 0.0);
        return;
    };
    let ring = ring && !f.writing && f.state.review.drag.is_none();
    f.under(scene, r, i, right, ring);
    f.mark(scene, r, i);
    let no = f.nos[i];
    f.number(
        scene,
        [r[0] + 14.0, r[1], 38.0, r[3]],
        if right { no.new } else { no.old },
    );
    f.code(
        scene,
        [r[0] + SPLIT_GUTTER, r[1], r[2] - SPLIT_GUTTER - 6.0, r[3]],
        i,
    );
}

fn hunk(scene: &mut UiScene, f: &Frame, r: Rect, i: usize) {
    let view = &f.state.review.view;
    let on_cursor = !f.writing && f.state.review.drag.is_none() && view.cursor == i;
    f.under(scene, r, i, view.right_side, on_cursor);
    let undo = f.state.review.drag.is_none()
        && hunk_undoable(f.state, f.lines, i)
        && (contains(r, f.pointer) || view.cursor == i);
    let cut = if undo { UNDO_WIDTH + 12.0 } else { 0.0 };
    say(
        scene,
        [r[0] + 10.0, r[1], r[2] - 20.0 - cut, r[3]],
        &hunk_label(&f.lines[i].1),
        12.0,
        tokens::text_tertiary(f.colors.dark),
        Style {
            medium: true,
            ..REGULAR
        },
    );
    if undo {
        hunk_undo_draw(scene, hunk_undo_button(r), f.pointer, f.colors);
    }
}
