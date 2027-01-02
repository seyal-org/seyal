//! Drawing the Open Output view and what a screen reader meets. Static: nothing here animates.
//! Only the rows in view are built, so the cost does not grow with the size of the output.

use super::output_doc::{Doc, Pos, cells, display, runs};
use super::output_view::{
    A11Y_CLOSE, A11Y_COPY, A11Y_FIND, A11Y_HEADER, A11Y_LINE, Body, Geo, OutputView,
};
use super::*;
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Radius};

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

/// The part of row `[from, to)` (bytes of `line`) a range `[a, b)` covers, as cell columns.
fn covered(doc: &Doc, seg: super::output_doc::Seg, a: usize, b: usize) -> Option<(usize, usize)> {
    let (a, b) = (a.max(seg.from), b.min(seg.to));
    (a < b).then(|| (doc.col_of(seg, a), doc.col_of(seg, b)))
}

impl App {
    pub(super) fn output_view_draw(&self, scene: &mut UiScene, width: f32, height: f32) {
        let Some(view) = self.commands.output.as_ref() else {
            return;
        };
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let geo = self.output_geo(view);
        view.refit(geo.cols, geo.rows);
        scene.start_overlay();
        scene.start_popover();
        draw(
            scene,
            view,
            &geo,
            self.logical_pointer(),
            self.chrome_colors(),
            &self.preedit,
        );
    }

    pub(super) fn output_view_accessible(&self) -> panels::AccessiblePanel {
        let Some(view) = self.commands.output.as_ref() else {
            return panels::AccessiblePanel {
                id: super::output_view::A11Y_OUTPUT,
                label: "Command output".to_owned(),
                rows: Vec::new(),
            };
        };
        let geo = self.output_geo(view);
        view.refit(geo.cols, geo.rows);
        accessible(view)
    }
}

pub(super) fn draw(
    scene: &mut UiScene,
    view: &OutputView,
    geo: &Geo,
    pointer: Point,
    colors: ChromeColors,
    preedit: &str,
) {
    kit::popover_surface(scene, geo.rect, Radius::Popover, colors);
    let title = if view.command.is_empty() {
        "Command output"
    } else {
        view.command.as_str()
    };
    let [hx, hy, hw, _] = geo.header;
    chrome::label(
        scene,
        [hx, hy + 12.0, hw, 20.0],
        title,
        14.0,
        colors.text,
        true,
    );
    let sub = match &view.body {
        Body::Loading => "Reading the output".to_owned(),
        _ => format!(
            "{}  \u{b7}  {}",
            view.result,
            super::command_results::lines_label(Some(view.lines))
        ),
    };
    let ink = if view.result.starts_with("Failed") {
        colors.danger
    } else {
        colors.muted
    };
    chrome::label(scene, [hx, hy + 32.0, hw, 16.0], &sub, 12.0, ink, false);
    if view.beginning_gone {
        for (i, words) in [
            "The beginning is gone: Seyal keeps only the latest output",
            "(Settings, term.scrollback_bytes)",
        ]
        .into_iter()
        .enumerate()
        {
            chrome::label(
                scene,
                [hx, hy + 50.0 + 16.0 * i as f32, geo.rect[2] - 24.0, 16.0],
                words,
                12.0,
                colors.muted,
                false,
            );
        }
    }
    let hot = |r: Rect| ButtonState {
        hot: contains(r, pointer),
        ..ButtonState::default()
    };
    let copy_label = if view.has_selection() {
        "Copy Selection"
    } else {
        "Copy All"
    };
    if geo.find_button[2] > 30.0 {
        kit::pill_button(
            scene,
            geo.find_button,
            "Find",
            ButtonKind::Secondary,
            hot(geo.find_button),
            None,
            colors,
        );
    } else {
        // A small window: an icon, as a button, with the same press.
        kit::pill_button(
            scene,
            geo.find_button,
            "",
            ButtonKind::Secondary,
            hot(geo.find_button),
            None,
            colors,
        );
        chrome::icon(
            scene,
            [
                geo.find_button[0] + geo.find_button[2] * 0.5,
                geo.find_button[1] + geo.find_button[3] * 0.5,
            ],
            chrome::Icon::Search,
            colors.text,
        );
    }
    kit::pill_button(
        scene,
        geo.copy,
        copy_label,
        ButtonKind::Secondary,
        hot(geo.copy),
        None,
        colors,
    );
    kit::pill_button(
        scene,
        geo.close,
        "Close",
        ButtonKind::Secondary,
        hot(geo.close),
        None,
        colors,
    );
    if let (Some(bar), Some(find)) = (geo.find_bar, &view.find) {
        fill(scene, bar, tokens::tray(colors.dark), 8.0);
        chrome::label(
            scene,
            [bar[0] + 10.0, bar[1], 40.0, bar[3]],
            "Find",
            12.0,
            colors.muted,
            false,
        );
        let status = view.find_status();
        let sw = kit::text_width(&status, 12.0) + 8.0;
        chrome::label(
            scene,
            [bar[0] + bar[2] - sw - 10.0, bar[1], sw, bar[3]],
            &status,
            12.0,
            colors.muted,
            false,
        );
        let field = [bar[0] + 52.0, bar[1], (bar[2] - 62.0 - sw).max(0.0), bar[3]];
        super::field_editor::Line {
            text: &find.text,
            edit: &find.edit,
            preedit: Some(preedit),
        }
        .draw(scene, field, 13.0, "Find in this output", colors);
    }

    match &view.body {
        Body::Loading => {
            chrome::label(
                scene,
                [geo.body[0], geo.body[1], geo.body[2], 20.0],
                "Reading the output\u{2026}",
                13.0,
                colors.muted,
                false,
            );
        }
        Body::Failed(why) => {
            chrome::label(
                scene,
                [geo.body[0], geo.body[1], geo.body[2], 20.0],
                why,
                13.0,
                colors.danger,
                false,
            );
        }
        Body::Ready(doc) => draw_text(scene, view, doc, geo, colors),
    }
}

fn draw_text(scene: &mut UiScene, view: &OutputView, doc: &Doc, geo: &Geo, colors: ChromeColors) {
    let fit = view.fit.borrow();
    if fit.segs.is_empty() {
        chrome::label(
            scene,
            [geo.body[0], geo.body[1], geo.body[2], 20.0],
            "This command printed no output",
            13.0,
            colors.muted,
            false,
        );
        return;
    }
    let top = view.top.get();
    let end = (top + geo.rows).min(fit.segs.len());
    let wash = tokens::field_selection(colors.accent, colors.dark);
    let current = [colors.accent[0], colors.accent[1], colors.accent[2], 170];
    let sel = view.sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
    for (i, seg) in fit.segs[top..end].iter().enumerate() {
        let y = geo.body[1] + i as f32 * geo.ch;
        let lead = doc.lead(*seg);
        // A wrapped row does not show the space it was broken at; the columns follow.
        let shift = |(c0, c1): (usize, usize)| (c0.saturating_sub(lead), c1.saturating_sub(lead));
        if let Some((a, b)) = sel
            && let Some((c0, c1)) = selected_cols(doc, *seg, a, b).map(shift)
            && c1 > c0
        {
            fill(
                scene,
                [
                    geo.body[0] + c0 as f32 * geo.cw,
                    y,
                    (c1 - c0).max(1) as f32 * geo.cw,
                    geo.ch,
                ],
                wash,
                2.0,
            );
        }
        if let Some(find) = &view.find {
            let first = find.hits.partition_point(|h| h.line < seg.line);
            for (n, h) in find.hits[first..]
                .iter()
                .take_while(|h| h.line == seg.line)
                .enumerate()
            {
                if let Some((c0, c1)) = covered(doc, *seg, h.from, h.to).map(shift)
                    && c1 > c0
                {
                    let shade = if first + n == find.at { current } else { wash };
                    fill(
                        scene,
                        [
                            geo.body[0] + c0 as f32 * geo.cw,
                            y,
                            (c1 - c0).max(1) as f32 * geo.cw,
                            geo.ch,
                        ],
                        shade,
                        2.0,
                    );
                }
            }
        }
        // Each piece at its own column, and a rectangle wider than the piece: the row is never
        // shortened with an ellipsis, and the font's own advance cannot carry text off the grid.
        let row = &doc.line(seg.line)[seg.from + lead..seg.to];
        for run in runs(row) {
            let cols = run.text.chars().map(cells).sum::<usize>().max(1);
            scene.text(UiText {
                rect: [
                    geo.body[0] + (run.col as f32) * geo.cw,
                    y,
                    (cols as f32 + 2.0) * geo.cw * 1.5,
                    geo.ch,
                ],
                text: run.text,
                color: colors.text,
                size: geo.size,
                mono: true,
                ..UiText::default()
            });
        }
    }
    let total = fit.segs.len();
    if total > geo.rows && geo.bar[3] > 0.0 {
        fill(scene, geo.bar, tokens::tray(colors.dark), 3.0);
        let thumb = (geo.bar[3] * geo.rows as f32 / total as f32)
            .max(24.0)
            .min(geo.bar[3]);
        let at = if total > geo.rows {
            top as f32 / (total - geo.rows) as f32
        } else {
            0.0
        };
        fill(
            scene,
            [
                geo.bar[0],
                geo.bar[1] + (geo.bar[3] - thumb) * at,
                geo.bar[2],
                thumb,
            ],
            colors.muted,
            3.0,
        );
    }
}

/// The columns of row `seg` a selection from `a` to `b` covers; a row inside it is covered whole,
/// and a line break inside it adds one cell.
fn selected_cols(doc: &Doc, seg: super::output_doc::Seg, a: Pos, b: Pos) -> Option<(usize, usize)> {
    let here = |byte: usize| Pos {
        line: seg.line,
        byte,
    };
    if b < here(seg.from) || a > here(seg.to) || (a == b) {
        return None;
    }
    let from = if a >= here(seg.from) {
        a.byte
    } else {
        seg.from
    };
    let to = if b <= here(seg.to) { b.byte } else { seg.to };
    let c0 = doc.col_of(seg, from);
    let mut c1 = doc.col_of(seg, to);
    if b > here(seg.to) && seg.to == doc.line(seg.line).len() {
        c1 += 1;
    }
    (c1 > c0).then_some((c0, c1))
}

/// A list: the header, Copy, Find and Close as buttons, then the lines in view.
pub(super) fn accessible(view: &OutputView) -> panels::AccessiblePanel {
    let mut rows = vec![(
        A11Y_HEADER,
        match &view.body {
            Body::Loading => "Reading the output".to_owned(),
            _ => format!(
                "{}. {}. {}",
                if view.command.is_empty() {
                    "Command output"
                } else {
                    view.command.as_str()
                },
                view.result,
                super::command_results::lines_label(Some(view.lines))
            ),
        },
        false,
    )];
    if view.beginning_gone {
        rows.push((
            A11Y_HEADER + 1,
            "The beginning is gone: Seyal keeps only the latest output".to_owned(),
            false,
        ));
    }
    let writing = view.find.is_some();
    rows.push((
        A11Y_COPY,
        if view.has_selection() {
            "Copy Selection"
        } else {
            "Copy All"
        }
        .to_owned(),
        false,
    ));
    rows.push((
        A11Y_FIND,
        if writing {
            format!("Find, {}", view.find_status())
        } else {
            "Find in this output".to_owned()
        },
        false,
    ));
    rows.push((
        A11Y_CLOSE,
        "Close. Escape closes the view".to_owned(),
        false,
    ));
    match &view.body {
        Body::Failed(why) => rows.push((A11Y_LINE, why.clone(), true)),
        Body::Ready(doc) => {
            let fit = view.fit.borrow();
            let top = view.top.get();
            let end = (top + fit.rows.max(1)).min(fit.segs.len());
            for (i, seg) in fit.segs[top.min(end)..end].iter().enumerate() {
                rows.push((
                    A11Y_LINE + i as u64,
                    display(&doc.line(seg.line)[seg.from..seg.to]),
                    i == 0,
                ));
            }
        }
        Body::Loading => {}
    }
    panels::AccessiblePanel {
        id: super::output_view::A11Y_OUTPUT,
        label: "Command output, read only".to_owned(),
        rows,
    }
}
