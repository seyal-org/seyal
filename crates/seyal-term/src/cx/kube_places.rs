//! Where the Kubernetes page draws and is pressed.

use super::*;

pub(super) struct Places {
    pub(super) list: Option<UiRect>,
    pub(super) panel: Option<UiRect>,
    pub(super) context_rows: UiRect,
    pub(super) pod_rows: UiRect,
    pub(super) rows: Vec<(usize, UiRect)>,
    pub(super) field: UiRect,
    pub(super) open: UiRect,
    pub(super) help: Vec<(UiRect, String)>,
    pub(super) rule: f32,
    pub(super) heading: UiRect,
    pub(super) load: UiRect,
    /// The two choices of the filter, and the keys said beside them.
    pub(super) filter: [UiRect; 2],
    /// Where the pod list, or the line in its place, starts.
    pub(super) below: f32,
    pub(super) pods: Vec<(usize, UiRect)>,
    pub(super) buttons: Vec<UiRect>,
    pub(super) suggest: Vec<(usize, UiRect)>,
}

impl Places {
    pub(super) fn context_at(&self, point: [f32; 2]) -> Option<usize> {
        row_at(self.context_rows, &self.rows, point)
    }

    pub(super) fn pod_at(&self, point: [f32; 2]) -> Option<usize> {
        row_at(self.pod_rows, &self.pods, point)
    }

    pub(super) fn filter_at(&self, point: [f32; 2]) -> Option<usize> {
        self.filter
            .iter()
            .position(|r| r[2] > 0.0 && contains(*r, point))
    }

    pub(super) fn pod_button_at(&self, point: [f32; 2]) -> Option<usize> {
        if in_rows(self.pod_rows, point) {
            self.buttons.iter().position(|r| contains(*r, point))
        } else {
            None
        }
    }
}

fn in_rows(area: UiRect, point: [f32; 2]) -> bool {
    area[2] > 0.0 && area[3] > 0.0 && contains(area, point)
}

fn row_at(area: UiRect, rows: &[(usize, UiRect)], point: [f32; 2]) -> Option<usize> {
    if !in_rows(area, point) {
        return None;
    }
    rows.iter()
        .find(|(_, r)| contains(*r, point))
        .map(|(i, _)| *i)
}

pub(super) fn places(app: &App, area: UiRect) -> Places {
    let [x, y, w, h] = area;
    let (focus, first, scroll, pod, suggesting) = {
        let s = app.cx.kube.0.borrow();
        (
            s.focus,
            s.list_first,
            s.scroll,
            s.pod,
            s.suggesting.is_some(),
        )
    };
    let one = w < ONE_COLUMN;
    let panel_w = if one {
        w
    } else {
        PANEL.min((w * PANEL_SHARE).round())
    };
    let in_panel = focus != Focus::List;
    let list = (!one || !in_panel).then_some([x, y, if one { w } else { w - panel_w }, h]);
    let panel = (!one || in_panel).then_some([x + w - panel_w, y, panel_w, h]);
    let context_rows = list.map_or([0.0; 4], |[lx, ly, lw, lh]| {
        let inset = rows_top(app, lw);
        [lx, ly + inset, lw, (lh - inset).max(0.0)]
    });
    let rows = if context_rows[3] > 0.0 {
        let [lx, top, lw, lh] = context_rows;
        (0..shown(app).len())
            .map(|i| (i, [lx + 8.0, top + i as f32 * ROW - first, lw - 16.0, ROW]))
            .filter(|(_, r)| r[1] + r[3] > top && r[1] < top + lh)
            .collect()
    } else {
        Vec::new()
    };
    let mut out = Places {
        list,
        panel,
        context_rows,
        pod_rows: [0.0; 4],
        rows,
        field: [0.0; 4],
        open: [0.0; 4],
        help: Vec::new(),
        rule: 0.0,
        heading: [0.0; 4],
        load: [0.0; 4],
        filter: [[0.0; 4]; 2],
        below: 0.0,
        pods: Vec::new(),
        buttons: Vec::new(),
        suggest: Vec::new(),
    };
    let (Some([px, py, pw, _]), Some(context)) = (panel, selected(app)) else {
        return out;
    };
    let left = px + 14.0;
    let wide = (pw - 28.0).max(0.0);
    let mut top = py + 16.0 + 32.0 + 12.0 + 20.0;
    let open_w = kit::button_width(OPEN_SHELL, None, false) + 18.0;
    out.open = [left + wide - open_w, top, open_w, INPUT];
    out.field = [left, top, wide - open_w - 8.0, INPUT];
    top += INPUT + 8.0;
    let words = open_words(app, &context);
    let error = app.cx.kube.0.borrow().error;
    let status = namespaces::status(app, &context);
    for line in error.map(str::to_owned).into_iter().chain(
        status
            .iter()
            .flat_map(|s| kit::wrap_lines(s, wide, 12.0, 3)),
    ) {
        out.help.push(([left, top, wide, 18.0], line));
        top += 18.0;
    }
    if suggesting {
        out.suggest = namespaces::visible_choices(app, &context, y + h - top - 4.0)
            .enumerate()
            .map(|(at, i)| {
                let row = [
                    left,
                    top + at as f32 * namespaces::ROW_HEIGHT,
                    out.field[2],
                    namespaces::ROW_HEIGHT,
                ];
                (i, row)
            })
            .collect();
    }
    for line in kit::wrap_lines(&words, wide, 12.0, 4) {
        if !suggesting {
            out.help.push(([left, top, wide, 18.0], line));
        }
        top += 18.0;
    }
    top += 10.0;
    out.rule = top;
    top += 12.0;
    let label = if last_read(app, &context).is_some() {
        REFRESH
    } else {
        SHOW_PODS
    };
    let pods = listed(app, &context);
    let load_w = kit::button_width(label, None, true);
    out.heading = [left, top, wide - load_w - 8.0, SMALL];
    out.load = [left + wide - load_w, top, load_w, SMALL];
    if let Some((all, problems)) = pod_counts(app, &context).filter(|(all, _)| *all > 0) {
        let [one, two] = filter_words(all, problems);
        let width = |words: &str| kit::text_width_w(words, 12.0, Weight::Medium) + 22.0;
        let chips = width(&one) + 4.0 + width(&two);
        let name = kit::text_width_w(&heading(pods.as_ref()), 12.0, Weight::Semibold) + 12.0;
        // Beside the heading where there is room, else on a line of its own.
        let (from, own) = if name + chips + 8.0 <= wide - load_w - 8.0 {
            (left + wide - load_w - 8.0 - chips, false)
        } else {
            (left, true)
        };
        let row = if own { top + SMALL + 8.0 } else { top };
        out.filter = [
            [from, row, width(&one), SMALL],
            [from + width(&one) + 4.0, row, width(&two), SMALL],
        ];
        if own {
            top += SMALL + 8.0;
        } else {
            out.heading[2] = (from - left - 8.0).max(0.0);
        }
    }
    top += SMALL + 8.0;
    out.below = top;
    let from = top;
    out.pod_rows = [px, from, pw, (y + h - from).max(0.0)];
    for (i, _) in pods.iter().flat_map(|p| &p.rows).enumerate() {
        let row = [left - 4.0, from + i as f32 * POD - scroll, wide + 8.0, POD];
        if out.pod_rows[3] > 0.0 && row[1] + row[3] > from && row[1] < y + h {
            out.pods.push((i, row));
        }
    }
    if let Some((_, row)) = out.pods.iter().find(|(i, _)| *i == pod) {
        let mut right = row[0] + row[2] - 10.0;
        let mut buttons: Vec<UiRect> = pods::ACTS
            .iter()
            .rev()
            .map(|act| {
                let wide = kit::button_width(&act.shown(), None, true);
                right -= wide;
                // Below the name, beside the state, so the name keeps the whole line.
                let rect = [right, row[1] + row[3] - 27.0, wide, 24.0];
                right -= 6.0;
                rect
            })
            .collect();
        buttons.reverse();
        out.buttons = buttons;
    }
    out
}

// ---------------------------------------------------------------- drawing
