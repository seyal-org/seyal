//! Drawing the review additions to the Changes view: the marks in the diff's left inset, the
//! selection and line cursor, the footer strip and the comment list. Static: nothing here
//! animates, and every string was made printable when it was kept.

use super::super::review::{self, LineNo, Mode};
use super::*;

/// The diff rows of the selected file, numbered once per frame.
pub(super) struct Rows {
    nos: Vec<LineNo>,
    file: String,
    /// The `@@` rows that can be undone.
    undoable: Vec<usize>,
    /// The rows lit by a drag, a selection or the line cursor's range.
    lit: Option<(usize, usize)>,
    number_width: f32,
    cursor: Option<usize>,
}

impl Rows {
    pub(super) fn new(state: &PanelsState, lines: &[(DiffKind, String)]) -> Option<Self> {
        if !state.review_here() {
            return None;
        }
        let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
        let span = |a: usize, b: usize| (a.min(b), a.max(b));
        let dragged = state.review.drag.as_ref().filter(|d| !d.view);
        let (lit, cursor) = match state.review.mode {
            _ if dragged.is_some() => (dragged.map(|d| d.span()), None),
            Mode::Cursor { at, anchor } if keyed => {
                (Some(span(anchor.unwrap_or(at), at)), Some(at))
            }
            _ => (state.review.select.map(|(a, b)| span(a, b)), None),
        };
        let nos = review::line_numbers(lines);
        Some(Self {
            number_width: review::number_width(&nos),
            nos,
            file: state.selected_file()?.path.clone(),
            undoable: (0..lines.len())
                .filter(|&i| review::hunk_undoable(state, lines, i))
                .collect(),
            lit,
            cursor,
        })
    }

    /// Where the text of a row starts: after the mark and the number.
    pub(super) fn text_left(&self) -> f32 {
        review::GUTTER + 2.0 + self.number_width + 4.0
    }

    /// One diff row's marks: drawn before its text, so a wash never covers it. Returns how much
    /// of the row's right end the row's own button takes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn row(
        &self,
        scene: &mut UiScene,
        state: &PanelsState,
        index: usize,
        kind: DiffKind,
        r: Rect,
        pointer: Point,
        colors: ChromeColors,
    ) -> f32 {
        let Some(&no) = self.nos.get(index) else {
            return 0.0;
        };
        if self.lit.is_some_and(|(a, b)| index >= a && index <= b) {
            scene.shape(UiShape {
                rect: r,
                fill: tokens::line_select(colors.accent, colors.dark),
                border_width: Some(0.0),
                ..UiShape::default()
            });
            scene.shape(UiShape {
                rect: [r[0], r[1], 3.0, r[3]],
                fill: colors.accent,
                border_width: Some(0.0),
                ..UiShape::default()
            });
        }
        if self.cursor == Some(index) {
            kit::row_focus_ring(scene, r, colors);
        }
        let hovered = contains(r, pointer);
        let writing = state.review.composer.as_ref().is_some_and(|c| c.open);
        let commented = state
            .review
            .comments
            .iter()
            .any(|c| review::marks(c, &self.file, kind, no));
        if let Some(n) = no.new.or(no.old) {
            text(
                scene,
                [r[0] + review::GUTTER + 2.0, r[1], self.number_width, r[3]],
                &n.to_string(),
                10.5,
                t3(colors),
                TextStyle {
                    mono: true,
                    right: true,
                    ..TextStyle::default()
                },
            );
        }
        let can_add = (!state.review.tree.is_empty() || state.review.off)
            && (review::commentable(no) || kind == DiffKind::Hunk);
        if commented {
            scene.shape(UiShape {
                rect: [r[0] + 3.0, r[1] + (r[3] - 6.0) * 0.5, 6.0, 6.0],
                fill: colors.accent,
                border_width: Some(0.0),
                radii: [3.0; 4],
                ..UiShape::default()
            });
        } else if hovered && can_add && state.review.drag.is_none() && !writing {
            text(
                scene,
                [r[0] + 1.0, r[1], review::GUTTER, r[3]],
                "+",
                13.0,
                colors.accent,
                TextStyle {
                    semibold: true,
                    ..TextStyle::default()
                },
            );
        }
        if self.undoable.contains(&index) && (hovered || self.cursor == Some(index)) {
            review::view::hunk_undo_draw(scene, review::hunk_undo_button(r), pointer, colors);
            return review::UNDO_WIDTH + 8.0;
        }
        0.0
    }
}

fn small_button(
    scene: &mut UiScene,
    rect: Rect,
    label: &str,
    danger: bool,
    pointer: Point,
    colors: ChromeColors,
) {
    kit::pill_button(
        scene,
        rect,
        label,
        if danger {
            kit::ButtonKind::Destructive
        } else {
            kit::ButtonKind::Secondary
        },
        kit::ButtonState {
            hot: contains(rect, pointer),
            ..kit::ButtonState::default()
        },
        None,
        colors,
    );
}

/// The comment list, in place of the diff tray. True when it was drawn there.
pub(super) fn list(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) -> bool {
    let Mode::List { sel, first, armed } = state.review.mode else {
        return false;
    };
    if !state.review_listing() {
        return false;
    }
    let area = review::list_area(layout, state);
    if area[3] < review::LIST_HEAD {
        return true;
    }
    let comments = &state.review.comments;
    let count = comments.len();
    text(
        scene,
        [area[0] + 6.0, area[1], area[2] - 12.0, 22.0],
        &format!("{count} comment{}", if count == 1 { "" } else { "s" }),
        12.0,
        colors.text,
        TextStyle {
            semibold: true,
            right: true,
            ..TextStyle::default()
        },
    );
    text(
        scene,
        review::back_button(area),
        review::ALL_FILES,
        12.0,
        colors.accent,
        TextStyle {
            medium: true,
            ..TextStyle::default()
        },
    );
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let visible = review::list_rows(area);
    for (n, comment) in comments.iter().skip(first).take(visible).enumerate() {
        let index = first + n;
        let row = review::comment_row(area, n);
        let selected = index == sel;
        if selected || contains(row, pointer) {
            scene.shape(UiShape {
                rect: row,
                fill: tokens::hover(colors.dark),
                border_width: Some(0.0),
                radii: [8.0; 4],
                ..UiShape::default()
            });
        }
        if selected && keyed {
            kit::row_focus_ring(scene, row, colors);
        }
        let buttons =
            review::row_buttons(row, comment.resolved.is_some(), armed == Some(comment.id));
        // The chips sit beside where it is; with the buttons there, beside the first line.
        let chips_at = if selected { 15.0 } else { 36.0 };
        let mut chips_end = row[0] + row[2] - 8.0;
        // Beside the first line there is room for the one that matters most.
        let most = if selected { 1 } else { usize::MAX };
        for (word, tone) in comment.chips().into_iter().take(most) {
            chips_end -= chip(scene, chips_end, row[1] + chips_at, &word, tone, colors) + 4.0;
        }
        let first_end = if selected {
            chips_end
        } else {
            row[0] + row[2] - 8.0
        };
        text(
            scene,
            [
                row[0] + 8.0,
                row[1] + 6.0,
                (first_end - row[0] - 8.0).max(0.0),
                18.0,
            ],
            &comment.first_line(),
            12.5,
            if comment.resolved.is_some() {
                t3(colors)
            } else {
                colors.text
            },
            TextStyle::default(),
        );
        let end = if selected {
            buttons[0].0[0] - 6.0
        } else {
            chips_end
        };
        let lines = if comment.end_line > comment.line {
            format!("lines {}\u{2013}{}", comment.line, comment.end_line)
        } else {
            format!("line {}", comment.line)
        };
        text(
            scene,
            [
                row[0] + 8.0,
                row[1] + 28.0,
                (end - row[0] - 12.0).max(0.0),
                16.0,
            ],
            &format!("{} \u{b7} {lines}", comment.file),
            11.0,
            t3(colors),
            TextStyle {
                start: true,
                ..TextStyle::default()
            },
        );
        scene.shape(UiShape {
            rect: [row[0], row[1] + row[3] - 1.0, row[2], 1.0],
            fill: tokens::line(colors.dark),
            border_width: Some(0.0),
            ..UiShape::default()
        });
        if selected {
            for (i, (rect, label)) in buttons.into_iter().enumerate() {
                let danger = i == 2 && armed == Some(comment.id);
                small_button(scene, rect, label, danger, pointer, colors);
            }
        }
    }
    kit::scroll_affordance(
        scene,
        [
            area[0],
            area[1] + review::LIST_HEAD,
            area[2],
            area[3] - review::LIST_HEAD,
        ],
        first,
        visible.min(comments.len().saturating_sub(first)),
        comments.len(),
        colors.surface,
        colors,
    );
    true
}

/// All | Since sent at the right of the list's header. Returns the width it takes.
pub(super) fn since(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    colors: ChromeColors,
) -> f32 {
    if !state.since_shown() {
        return 0.0;
    }
    let rect = layout.since;
    kit::segmented_sized(
        scene,
        rect,
        &review::SINCE_LABELS,
        Some(&review::since_widths()),
        usize::from(state.review.show_since),
        kit::SegSize::Standard,
        colors,
    );
    rect[2] + 6.0
}

/// The button that opens the wide view. Returns the width it takes left of the keycap.
pub(super) fn head(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) -> f32 {
    if !state.review_here() || state.selected_file().is_none() {
        return 0.0;
    }
    let button = review::expand_button(layout.body);
    small_button(scene, button, "Expand", false, pointer, colors);
    layout.body[0] + layout.body[2] - 8.0 - kit::keycap_width(review::OPEN_CAP) - button[0] + 6.0
}

/// How to comment, under the diff, until there is a comment.
pub(super) fn hint(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    tray: Rect,
    colors: ChromeColors,
) {
    let under = tray[1] + tray[3];
    if !state.review_here()
        || !state.review.comments.is_empty()
        || state.review.off
        || state.review.tree.is_empty()
        || under + 20.0 > layout.body[1] + layout.body[3]
    {
        return;
    }
    text(
        scene,
        [tray[0] + 10.0, under + 4.0, tray[2] - 20.0, 16.0],
        "Drag over lines to comment",
        11.0,
        t3(colors),
        TextStyle::default(),
    );
}

/// The footer strip: counts or the last outcome, then Comments and Send….
pub(super) fn footer(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    if !state.review_footer() {
        return;
    }
    let footer = layout.footer;
    scene.shape(UiShape {
        rect: [footer[0], footer[1] - 2.0, footer[2], 1.0],
        fill: tokens::line(colors.dark),
        border_width: Some(0.0),
        ..UiShape::default()
    });
    let sendable = state.review.sendable();
    let send = review::send_button(footer, sendable);
    let undo = state.review.undo.is_some();
    let right = if undo {
        review::footer_undo_button(footer, sendable)[0] - 6.0
    } else {
        send[0] - 6.0
    };
    let words = [
        footer[0] + 4.0,
        footer[1],
        (right - footer[0] - 4.0).max(0.0),
        footer[3],
    ];
    let listable = !state.review.comments.is_empty() && !state.review.listed();
    text(
        scene,
        words,
        &state.review.summary(),
        11.5,
        if listable && contains(words, pointer) {
            colors.accent
        } else {
            t2(colors)
        },
        TextStyle::default(),
    );
    if undo {
        let rect = review::footer_undo_button(footer, sendable);
        small_button(scene, rect, "Undo", false, pointer, colors);
    }
    if sendable > 0 {
        kit::pill_button(
            scene,
            send,
            &review::send_label(sendable),
            kit::ButtonKind::Primary,
            kit::ButtonState {
                hot: contains(send, pointer),
                ..kit::ButtonState::default()
            },
            None,
            colors,
        );
    }
}
