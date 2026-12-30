//! Drawing the Changes view's file list and the head of an open file. Static: nothing here
//! animates.

use super::super::changes_split::{self as split, Item};
use super::*;
use crate::app::icon_metrics;
use std::borrow::Cow;

fn button(scene: &mut UiScene, rect: Rect, mark: &str, pointer: Point, colors: ChromeColors) {
    if rect[2] <= 0.0 {
        return;
    }
    scene.shape(UiShape {
        rect,
        fill: if contains(rect, pointer) {
            tokens::hover(colors.dark)
        } else {
            tokens::tray(colors.dark)
        },
        border_width: Some(0.0),
        radii: [6.0; 4],
        ..UiShape::default()
    });
    text(
        scene,
        rect,
        mark,
        13.0,
        colors.text,
        TextStyle {
            center: true,
            middle: true,
            medium: true,
            ..TextStyle::default()
        },
    );
}

/// "13 changed files", the branch, and the files under their folders.
pub(super) fn list(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let files = &state.changes.files;
    let branch = state.focused_row().and_then(|r| r.branch.as_deref());
    let title = layout.title;
    let words = format!("{} changed files", files.len());
    let used = kit::text_width(&words, 12.0) + 16.0;
    text(
        scene,
        [title[0] + 4.0, title[1], title[2] - 8.0, title[3]],
        &words,
        12.0,
        colors.text,
        TextStyle {
            semibold: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    if let Some(branch) = branch.filter(|b| !b.is_empty()) {
        let room = (title[2] - used - 8.0).max(0.0);
        text(
            scene,
            [title[0] + used, title[1], room, title[3]],
            branch,
            11.0,
            t3(colors),
            TextStyle {
                right: true,
                middle: true,
                ..TextStyle::default()
            },
        );
    }
    let area = layout.list;
    if area[3] <= 0.0 {
        return;
    }
    let items = split::items(files);
    let strip = split::strip(&items);
    let first = strip.first(state.first, area[3]);
    let counts = state.line_counts();
    let keyed =
        state.focus == Some(PanelFocus::Right) && state.keyboard_focus && !state.review_moded();
    let mut ring = None;
    let mut shown = 0;
    for i in strip.visible(first, area[3]) {
        let r = [
            area[0],
            area[1] + strip.offset(first, i),
            area[2],
            strip.height(i),
        ];
        shown += 1;
        match &items[i] {
            Item::Folder(folder) => {
                let (head, rest) = folder.split_once('/').unwrap_or((folder, ""));
                let w = kit::text_width_w(head, 11.5, kit::Weight::Semibold).min(r[2] - 16.0);
                text(
                    scene,
                    [r[0] + 8.0, r[1] + 4.0, w, r[3] - 4.0],
                    head,
                    11.5,
                    colors.text,
                    TextStyle {
                        semibold: true,
                        middle: true,
                        ..TextStyle::default()
                    },
                );
                let room = r[2] - 16.0 - w;
                if !rest.is_empty() && room > 20.0 {
                    text(
                        scene,
                        [r[0] + 8.0 + w, r[1] + 4.0, room, r[3] - 4.0],
                        &format!("/{rest}"),
                        11.0,
                        t3(colors),
                        TextStyle {
                            middle: true,
                            ..TextStyle::default()
                        },
                    );
                }
            }
            Item::File { index, name } => {
                let file = &files[*index];
                let selected = *index == state.selected;
                if (selected && keyed) || contains(r, pointer) {
                    row_wash(scene, r, colors);
                }
                if selected && keyed {
                    ring = Some(r);
                }
                let tile = icon_metrics::TILE_FILE;
                kit::glyph_tile(
                    scene,
                    [r[0] + 8.0, r[1] + (r[3] - tile) * 0.5],
                    tile,
                    TileKind::FileStatus(file.status),
                    None,
                    colors.surface,
                    colors,
                );
                let mut right = r[0] + r[2] - 8.0;
                if let Some(&(added, removed)) = counts.get(file.path.as_str()) {
                    for (n, mark, is_add) in [(removed, '\u{2212}', false), (added, '+', true)] {
                        if n == 0 {
                            continue;
                        }
                        let words = format!("{mark}{n}");
                        let w = kit::text_width(&words, 11.0) + 2.0;
                        right -= w;
                        text(
                            scene,
                            [right, r[1], w + 2.0, r[3]],
                            &words,
                            11.0,
                            tokens::diff_ink(is_add, colors.dark),
                            TextStyle {
                                middle: true,
                                ..TextStyle::default()
                            },
                        );
                        right -= 6.0;
                    }
                }
                let comments = state
                    .review
                    .comments
                    .iter()
                    .filter(|c| c.file == file.path)
                    .count();
                let left = r[0] + 8.0 + tile + 9.0;
                let room =
                    split::name_room(r[2], counts.get(file.path.as_str()).copied(), comments);
                let used = (kit::text_width(name, 12.5) + 4.0).min(room);
                let mark = if comments > 0 {
                    kit::text_width(&comments.to_string(), 11.0) + 20.0
                } else {
                    0.0
                };
                text(
                    scene,
                    [left, r[1], used + 2.0, r[3]],
                    name,
                    12.5,
                    colors.text,
                    TextStyle {
                        middle: true,
                        ..TextStyle::default()
                    },
                );
                if comments > 0 {
                    let at = left + used + 6.0;
                    scene.shape(UiShape {
                        rect: [at, r[1] + r[3] * 0.5 - 3.0, 6.0, 6.0],
                        fill: colors.accent,
                        border_width: Some(0.0),
                        radii: [3.0; 4],
                        ..UiShape::default()
                    });
                    text(
                        scene,
                        [at + 9.0, r[1], mark, r[3]],
                        &comments.to_string(),
                        11.0,
                        colors.accent,
                        TextStyle {
                            middle: true,
                            semibold: true,
                            ..TextStyle::default()
                        },
                    );
                }
            }
        }
    }
    if let Some(r) = ring {
        kit::row_focus_ring(scene, r, colors);
    }
    kit::scroll_affordance(
        scene,
        area,
        first,
        shown,
        items.len(),
        colors.surface,
        colors,
    );
}

/// Back, which of how many, the steps and Expand, then the file's name and folder.
pub(super) fn head(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let Some(at) = state.shown_file() else {
        return;
    };
    let files = &state.changes.files;
    let many = files.len() > 1;
    let head = split::head(layout.body, many);
    if many {
        text(
            scene,
            head.back,
            split::BACK,
            12.0,
            colors.accent,
            TextStyle {
                middle: true,
                medium: true,
                ..TextStyle::default()
            },
        );
        let order = split::order(&split::items(files));
        let n = order.iter().position(|&i| i == at).map_or(1, |n| n + 1);
        text(
            scene,
            head.of,
            &format!("{n} of {}", files.len()),
            11.5,
            t2(colors),
            TextStyle {
                right: true,
                middle: true,
                ..TextStyle::default()
            },
        );
        button(scene, head.prev, "\u{2039}", pointer, colors);
        button(scene, head.next, "\u{203a}", pointer, colors);
    }
    button(scene, head.expand, "\u{2922}", pointer, colors);
    let (name, folder) = split::split_name(&files[at].path);
    text(
        scene,
        head.name,
        name,
        13.0,
        colors.text,
        TextStyle {
            semibold: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    if state
        .selected_file()
        .is_some_and(|f| state.changes.usable(&f.path))
    {
        kit::keycap(
            scene,
            head.open[0],
            head.open[1] + head.open[3] * 0.5,
            split::OPEN_CAP,
            kit::CapSurface::Plain,
            colors,
        );
    }
    text(
        scene,
        head.folder,
        folder,
        11.0,
        t3(colors),
        TextStyle {
            middle: true,
            ..TextStyle::default()
        },
    );
    scene.shape(UiShape {
        rect: [
            layout.body[0],
            layout.body[1] + layout.head - 2.0,
            layout.body[2],
            1.0,
        ],
        fill: tokens::line(colors.dark),
        border_width: Some(0.0),
        ..UiShape::default()
    });
}

/// A diff line with a cell between its sign and its code.
fn spaced(line: &str) -> String {
    let mut chars = line.chars();
    match chars.next() {
        Some(sign @ ('+' | '-' | ' ')) => format!("{sign} {}", chars.as_str()),
        _ => line.to_owned(),
    }
}

pub(super) fn diff(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let body = layout.body;
    let split = state.split_changes();
    if body[3] < layout.head + DIFF_LINE {
        return;
    }
    let Some(file) = state.selected_file() else {
        return;
    };
    let file_rows = state.file_rows(&file.path);
    let lines = &file_rows.0;
    // The tray fits its content: the path row, the rows it shows and a little padding below,
    // never taller than the room under the list.
    let (area, rows, strip) = state.panel_rows(layout);
    let first = strip.first(state.diff_first, area[3]);
    let shown = strip.visible(first, area[3]);
    let used: f32 = shown.clone().map(|i| strip.height(i)).sum();
    let cut = state.changes.truncated && shown.end == rows.len();
    let wanted = layout.head + used.max(DIFF_LINE) + if cut { DIFF_LINE } else { 0.0 } + 8.0;
    let tray = [body[0], body[1], body[2], wanted.min(body[3])];
    if !split {
        diff_head(scene, layout, state, file, tray, pointer, colors);
    }
    review_draw::hint(scene, layout, state, tray, colors);
    let marks = review_draw::Rows::new(state, lines);
    let left = marks.as_ref().map_or(10.0, review_draw::Rows::text_left);
    let place = |i: usize| {
        [
            area[0],
            area[1] + strip.offset(first, i),
            area[2],
            strip.height(i),
        ]
    };
    let look = super::review::card::Look {
        state,
        inset: super::review::PANEL_INSET,
        pointer,
        hovered: shown
            .clone()
            .find(|&i| contains(place(i), pointer))
            .and_then(|i| rows[i].comment()),
        colors,
    };
    for i in shown.clone() {
        let row = &rows[i];
        let r = place(i);
        if super::review::card::draw(scene, &look, row, r) {
            continue;
        }
        if let super::review::rows::Row::Note(words) = row {
            text(
                scene,
                [r[0] + 10.0, r[1], r[2] - 20.0, r[3]],
                words,
                11.5,
                t3(colors),
                TextStyle::default(),
            );
            continue;
        }
        let at = match row {
            super::review::rows::Row::Line { left, right } => left.or(*right),
            super::review::rows::Row::Hunk(at) => Some(*at),
            _ => None,
        };
        let Some((at, (kind, line))) = at.and_then(|at| Some((at, lines.get(at)?))) else {
            continue;
        };
        let fill = diff_fill(*kind);
        if fill[3] > 0 {
            scene.shape(UiShape {
                rect: r,
                fill,
                border_width: Some(0.0),
                ..UiShape::default()
            });
        }
        let taken = marks.as_ref().map_or(0.0, |marks| {
            marks.row(scene, state, at, *kind, r, pointer, colors)
        });
        let (left, words) = match kind {
            DiffKind::Hunk => (10.0, Cow::Owned(super::review::hunk_label(line))),
            _ => (left, Cow::Owned(spaced(line))),
        };
        text(
            scene,
            [r[0] + left, r[1], r[2] - left - 10.0 - taken, r[3]],
            &words,
            11.5,
            diff_text(*kind, colors),
            TextStyle {
                mono: *kind != DiffKind::Hunk,
                medium: *kind == DiffKind::Hunk,
                ..TextStyle::default()
            },
        );
    }
    if cut {
        text(
            scene,
            [body[0] + 10.0, area[1] + used + 1.0, body[2] - 20.0, 16.0],
            "Diff cut short",
            11.0,
            t3(colors),
            TextStyle::default(),
        );
    }
}

/// The tray and path row of a diff under its list.
fn diff_head(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    file: &ChangedFile,
    tray: Rect,
    pointer: Point,
    colors: ChromeColors,
) {
    let body = layout.body;
    scene.shape(UiShape {
        rect: tray,
        fill: tokens::tray(colors.dark),
        border_width: Some(0.0),
        radii: [DIFF_RADIUS; 4],
        ..UiShape::default()
    });
    // The path on the left, the Enter cap on the right.
    let cap = super::review::OPEN_CAP;
    let cap_w = kit::keycap_width(cap);
    let head_w = review_draw::head(scene, layout, state, pointer, colors);
    kit::keycap(
        scene,
        body[0] + body[2] - 8.0 - cap_w,
        body[1] + DIFF_HEAD * 0.5 + 2.0,
        cap,
        kit::CapSurface::Plain,
        colors,
    );
    text(
        scene,
        [
            body[0] + 10.0,
            body[1] + 4.0,
            (body[2] - 28.0 - cap_w - head_w).max(0.0),
            DIFF_HEAD - 4.0,
        ],
        &file.path,
        11.5,
        t2(colors),
        TextStyle {
            medium: true,
            start: true,
            ..TextStyle::default()
        },
    );
}
