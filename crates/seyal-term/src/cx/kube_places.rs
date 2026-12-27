//! Where the Kubernetes page draws and is pressed.

use super::*;

pub(super) struct Places {
    pub(super) list: Option<UiRect>,
    pub(super) panel: Option<UiRect>,
    pub(super) rows: Vec<(usize, UiRect)>,
    pub(super) field: UiRect,
    pub(super) open: UiRect,
    pub(super) help: Vec<(UiRect, String)>,
    pub(super) rule: f32,
    pub(super) heading: UiRect,
    pub(super) load: UiRect,
    /// Where the pod list, or the line in its place, starts.
    pub(super) below: f32,
    pub(super) pods: Vec<(usize, UiRect)>,
    pub(super) buttons: Vec<UiRect>,
    pub(super) suggest: Vec<(usize, UiRect)>,
}

pub(super) fn places(app: &App, area: UiRect) -> Places {
    let [x, y, w, h] = area;
    let (focus, first, scroll, pod, suggesting) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.list_first, s.scroll, s.pod, s.suggesting)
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
    let rows = list.map_or_else(Vec::new, |[lx, ly, lw, lh]| {
        let count = shown(app).len();
        let top = ly + rows_top(app, lw);
        (0..count)
            .map(|i| (i, [lx + 8.0, top + i as f32 * ROW - first, lw - 16.0, ROW]))
            .filter(|(_, r)| r[1] + r[3] > top && r[1] < ly + lh)
            .collect()
    });
    let mut out = Places {
        list,
        panel,
        rows,
        field: [0.0; 4],
        open: [0.0; 4],
        help: Vec::new(),
        rule: 0.0,
        heading: [0.0; 4],
        load: [0.0; 4],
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
    if suggesting.is_some() {
        let count = suggestions(app, &context).len();
        out.suggest = (0..count)
            .map(|i| {
                let row = [
                    left,
                    top + INPUT + 6.0 + i as f32 * 30.0,
                    out.field[2],
                    30.0,
                ];
                (i, row)
            })
            .collect();
    }
    top += INPUT + 8.0;
    let words = format!(
        "Opens a pane set to {} and {}. Your other panes and kubeconfig stay as they are.",
        context.name,
        namespace(app, &context)
    );
    let error = app.cx.kube.0.borrow().error;
    for line in error
        .map(str::to_owned)
        .into_iter()
        .chain(kit::wrap_lines(&words, wide, 12.0, 4))
    {
        out.help.push(([left, top, wide, 18.0], line));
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
    top += SMALL + 8.0;
    out.below = top;
    let from = top;
    for (i, _) in pods.iter().flat_map(|p| &p.rows).enumerate() {
        let row = [left - 4.0, from + i as f32 * POD - scroll, wide + 8.0, POD];
        if row[1] + row[3] > from && row[1] < y + h {
            out.pods.push((i, row));
        }
    }
    if let Some((_, row)) = out.pods.iter().find(|(i, _)| *i == pod) {
        let mut right = row[0] + row[2] - 10.0;
        let mut buttons: Vec<UiRect> = pods::ACTS
            .iter()
            .rev()
            .map(|act| {
                let wide = kit::button_width(act.label(), None, true);
                right -= wide;
                let rect = [right, row[1] + (POD - SMALL) * 0.5, wide, SMALL];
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
