//! Drawing the wide review view. Static: nothing here animates, and every string was made
//! printable when it was kept.

use super::super::super::right::{ChipTone, LIST_ROW, chip, diff_fill, diff_text, split_path};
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
        "Undo",
        11.0,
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
            "Choose All to see every change.".into(),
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
    let repo = &state.changes.repo;
    let title = if repo.is_empty() {
        "Review".to_owned()
    } else {
        format!("Review \u{b7} {}", folder_name(repo))
    };
    say(
        scene,
        layout.title,
        &title,
        13.5,
        colors.text,
        Style {
            semibold: true,
            ..REGULAR
        },
    );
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
        &["Unified", "Split"],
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
    button(
        scene,
        layout.send,
        "Send\u{2026}",
        kit::ButtonKind::Secondary,
        pointer,
        colors,
    );
    if contains(layout.close, pointer) {
        fill(scene, layout.close, tokens::hover(colors.dark), 8.0);
    }
    crate::app::chrome::icon(
        scene,
        [
            layout.close[0] + layout.close[2] * 0.5,
            layout.close[1] + layout.close[3] * 0.5,
        ],
        crate::app::chrome::Icon::Close,
        tokens::text_tertiary(colors.dark),
    );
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
    let used = kit::text_width(&summary, 11.5) + 8.0;
    say(
        scene,
        [footer[0], footer[1], used.min(right - footer[0]), footer[3]],
        &summary,
        11.5,
        tokens::text_secondary(colors.dark),
        REGULAR,
    );
    let put_back = if undo { " \u{b7} Z put back" } else { "" };
    let hints = format!(
        "\u{23ce} comment \u{b7} S send \u{b7} L next comment \u{b7} [ ] file \u{b7} R undo{put_back} \u{b7} U split \u{b7} Esc close"
    );
    let hint_w = kit::text_width(&hints, 11.0) + 8.0;
    if right - hint_w > footer[0] + used + 16.0 {
        say(
            scene,
            [right - hint_w, footer[1], hint_w, footer[3]],
            &hints,
            11.0,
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
    let first = first_row(state.review.view.file_first, files.len(), visible);
    for (n, f) in files.iter().enumerate().skip(first).take(visible) {
        let r = [
            area[0],
            area[1] + (n - first) as f32 * LIST_ROW,
            area[2],
            LIST_ROW,
        ];
        if current == Some(n) || contains(r, pointer) {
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
            let w = kit::text_width(&words, 11.0) + 16.0;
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
                11.0,
                tokens::text_secondary(colors.dark),
                REGULAR,
            );
            w + 6.0
        } else {
            0.0
        };
        let room = (r[0] + r[2] - 8.0 - marks - left).max(0.0);
        let name_w = (kit::text_width(leaf, 12.5) + 6.0).min(room);
        say(
            scene,
            [left, r[1], name_w, r[3]],
            leaf,
            12.5,
            colors.text,
            Style {
                medium: current == Some(n),
                ..REGULAR
            },
        );
        if !dir.is_empty() && room - name_w > 20.0 {
            say(
                scene,
                [left + name_w + 4.0, r[1], room - name_w - 4.0, r[3]],
                dir,
                11.0,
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
        files.len().saturating_sub(first).min(visible),
        files.len(),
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
    let path = shown_path(state).unwrap_or_default();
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
        say(
            scene,
            [
                layout.prev[0] + layout.prev[2],
                layout.prev[1],
                layout.next[0] - layout.prev[0] - layout.prev[2],
                layout.prev[3],
            ],
            &format!("  file {}/{}", current.map_or(0, |c| c + 1), files.len()),
            11.0,
            tokens::text_secondary(colors.dark),
            REGULAR,
        );
    }
}

fn anchor_tone(anchor: Anchor) -> ChipTone {
    match anchor {
        Anchor::Current => ChipTone::Run,
        Anchor::Moved => ChipTone::Work,
        Anchor::ChangedAround => ChipTone::Need,
        Anchor::Outdated => ChipTone::Bad,
    }
}

/// What one frame of the diff column is drawn from.
struct Frame<'a> {
    state: &'a PanelsState,
    lines: Vec<(DiffKind, String)>,
    nos: Vec<LineNo>,
    path: String,
    /// The selected lines, when there is a selection.
    range: Option<(usize, usize)>,
    pointer: Point,
    colors: ChromeColors,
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
    let (lines, nos) = lines(state);
    let frame = Frame {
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
    let first = first_row(view.first, all.len(), layout.visible());
    for (n, row) in all.iter().skip(first).take(layout.visible()).enumerate() {
        let r = layout.row(n);
        match row {
            Row::Note(words) => say(
                scene,
                [r[0] + 10.0, r[1], r[2] - 20.0, r[3]],
                words,
                11.5,
                tokens::text_tertiary(colors.dark),
                REGULAR,
            ),
            Row::Head(id) => comment_head(scene, &frame, r, *id),
            Row::Body(id, words) => comment_body(scene, &frame, r, *id, words),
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
        all.len().saturating_sub(first).min(layout.visible()),
        all.len(),
        colors.surface,
        colors,
    );
}

impl Frame<'_> {
    fn selected(&self, i: usize, right: bool) -> bool {
        match self.state.review.drag.as_ref().filter(|d| d.view) {
            Some(drag) => drag.covers(i, right),
            None => self.range.is_some_and(|(a, b)| i >= a && i <= b),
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
        !self.state.review.tree.is_empty() && commentable(self.nos[i])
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
                10.5,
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
        say(scene, at, words, 11.5, diff_text(*kind, self.colors), MONO);
    }
}

fn unified_line(scene: &mut UiScene, f: &Frame, r: Rect, i: usize) {
    let on_cursor = f.state.review.drag.is_none() && f.state.review.view.cursor == i;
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
    f.under(scene, r, i, right, ring && f.state.review.drag.is_none());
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
    let on_cursor = f.state.review.drag.is_none() && view.cursor == i;
    f.under(scene, r, i, view.right_side, on_cursor);
    let undo = f.state.review.drag.is_none()
        && hunk_undoable(f.state, &f.lines, i)
        && (contains(r, f.pointer) || view.cursor == i);
    let cut = if undo { UNDO_WIDTH + 12.0 } else { 0.0 };
    f.code(scene, [r[0] + 10.0, r[1], r[2] - 20.0 - cut, r[3]], i);
    if undo {
        hunk_undo_draw(scene, hunk_undo_button(r), f.pointer, f.colors);
    }
}

fn comment_rect(r: Rect) -> Rect {
    [r[0] + COMMENT_INSET, r[1], r[2] - COMMENT_INSET - 6.0, r[3]]
}

fn comment_under(scene: &mut UiScene, f: &Frame, r: Rect, id: u64) -> Rect {
    let at = comment_rect(r);
    fill(scene, at, tokens::tray(f.colors.dark), 0.0);
    fill(scene, [at[0], at[1], 2.0, at[3]], f.colors.accent, 0.0);
    if f.state.review.view.comment == Some(id) {
        fill(scene, at, tokens::hover(f.colors.dark), 0.0);
    }
    at
}

fn comment_head(scene: &mut UiScene, f: &Frame, r: Rect, id: u64) {
    let Some(c) = f.state.review.comments.iter().find(|c| c.id == id) else {
        return;
    };
    let at = comment_under(scene, f, r, id);
    let view = &f.state.review.view;
    let buttons = head_buttons(r, c.resolved.is_some(), view.armed == Some(id));
    let mut x = buttons[0].0[0] - 8.0;
    let used = chip(
        scene,
        x,
        r[1] + r[3] * 0.5,
        c.anchor.label(),
        anchor_tone(c.anchor),
        f.colors,
    );
    x -= used + 8.0;
    let location = c.location();
    let w = (kit::text_width(&location, 11.5) + 10.0).min((x - at[0] - 10.0).max(0.0));
    say(
        scene,
        [at[0] + 10.0, r[1], w, r[3]],
        &location,
        11.5,
        tokens::text_secondary(f.colors.dark),
        Style {
            medium: true,
            start: true,
            ..REGULAR
        },
    );
    let from = at[0] + 16.0 + w;
    say(
        scene,
        [from, r[1], (x - from).max(0.0), r[3]],
        &c.meta(),
        11.0,
        tokens::text_tertiary(f.colors.dark),
        REGULAR,
    );
    for (i, (rect, label)) in buttons.into_iter().enumerate() {
        let danger = i == 2 && view.armed == Some(id);
        button(
            scene,
            rect,
            label,
            if danger {
                kit::ButtonKind::Destructive
            } else {
                kit::ButtonKind::Plain
            },
            f.pointer,
            f.colors,
        );
    }
}

fn comment_body(scene: &mut UiScene, f: &Frame, r: Rect, id: u64, words: &str) {
    let at = comment_under(scene, f, r, id);
    let resolved = f
        .state
        .review
        .comments
        .iter()
        .any(|c| c.id == id && c.resolved.is_some());
    say(
        scene,
        [at[0] + 10.0, r[1], (at[2] - 14.0).max(0.0), r[3]],
        words,
        12.5,
        if resolved {
            tokens::text_tertiary(f.colors.dark)
        } else {
            f.colors.text
        },
        REGULAR,
    );
}
