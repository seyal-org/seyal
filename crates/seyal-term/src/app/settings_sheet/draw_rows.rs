use super::*;

pub(super) fn hairline(out: &mut Out, x: f32, y: f32, w: f32) {
    let c = out.c;
    out.shape(
        [x + PAD_X, y, w - 2.0 * PAD_X, 1.0],
        mix(c.surface, c.text, 0.08),
        [0; 4],
        0.0,
        0.0,
    );
}

/// Title and help of a simple row, leaving `right` points free at the right.
pub(super) fn plain_text(out: &mut Out, rect: UiRect, title: &str, help: &str, right: f32) {
    let c = out.c;
    let w = rect[2] - 2.0 * PAD_X - right;
    out.text(
        [rect[0] + PAD_X, rect[1] + 11.0, w, 17.0],
        title,
        c.text,
        13.0,
        false,
    );
    for (i, line) in wrap(help, 11.0, w, 3).iter().enumerate() {
        out.text(
            [rect[0] + PAD_X, rect[1] + 28.0 + i as f32 * 14.0, w, 14.0],
            line,
            c.muted,
            11.0,
            false,
        );
    }
}

pub(in crate::app) fn integration_name(kind: &str) -> String {
    let mut c = kind.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

pub(super) fn draw_binding(
    out: &mut Out,
    sheet: &SettingsSheet,
    b: &super::super::model::Binding,
    rect: UiRect,
    active: bool,
) {
    let c = out.c;
    let index = sheet
        .bindings
        .iter()
        .position(|x| x.chord == b.chord && x.context == b.context && x.action == b.action)
        .unwrap_or(0);
    let recording = sheet.recording_binding(index);
    let w = rect[2] - 2.0 * PAD_X - 220.0;
    out.text(
        [rect[0] + PAD_X, rect[1], w, rect[3]],
        &b.title,
        c.text,
        14.0,
        false,
    );
    let button = [
        rect[0] + rect[2] - PAD_X - 130.0,
        rect[1] + (rect[3] - CTL_H) * 0.5,
        130.0,
        CTL_H,
    ];
    // Remove (keys.unbind) sits left of the key, in the danger role.
    let remove = [button[0] - 78.0, button[1], 70.0, CTL_H];
    out.text_aligned(
        remove,
        "Remove",
        readable(c.danger, c.surface, c.text),
        12.0,
        false,
        1,
    );
    out.hit(
        remove,
        Target::RemoveBinding(index),
        &format!(
            "Remove shortcut {} for {}",
            super::super::rows::pretty_chord(&b.chord),
            b.title
        ),
        HitKind::Button,
        "",
        None,
        active,
    );
    let label = if recording {
        "Press keys…".to_owned()
    } else {
        super::super::rows::pretty_chord(&b.chord)
    };
    super::super::rows::record_button(
        out,
        button,
        &label,
        recording,
        Target::RecordBinding(index),
        &format!(
            "{}: record a new shortcut, now {}",
            b.title,
            super::super::rows::pretty_chord(&b.chord)
        ),
        active,
    );
}

pub(super) fn preview_height(p: Preview) -> f32 {
    match p {
        Preview::Font => 128.0,
        Preview::Cursor => 84.0,
        Preview::Signals => 176.0,
    }
}

pub(super) fn draw_row(
    out: &mut Out,
    sheet: &SettingsSheet,
    row: &Row,
    layout: &RowLayout,
    rect: UiRect,
    env: &Env,
) {
    let c = out.c;
    let [x, y, w, h] = rect;
    let base = !out.modal;
    #[cfg(test)]
    let n = out.row_rects.len() - 1;
    let tx = x + PAD_X;
    let text_w = layout.text_w;
    for (i, line) in layout.title.iter().enumerate() {
        out.text(
            [tx, y + 11.0 + i as f32 * 17.0, text_w, 17.0],
            line,
            c.text,
            13.0,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "title",
        [tx, y + 11.0, text_w, layout.title.len() as f32 * 17.0],
    ));
    for (i, line) in layout.help.iter().enumerate() {
        out.text(
            [tx, y + layout.help_y + i as f32 * 14.0, text_w, 14.0],
            line,
            c.muted,
            11.0,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "help",
        [
            tx,
            y + layout.help_y,
            text_w,
            layout.help.len() as f32 * 14.0,
        ],
    ));
    // What Core says about this switch: accent text, like the Reset word, so it reads as news
    // about the row and not as more help.
    for (i, line) in layout.status.iter().enumerate() {
        out.text(
            [tx, y + layout.status_y + i as f32 * 14.0, text_w, 14.0],
            line,
            readable(c.accent, c.surface, c.text),
            11.0,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "status_note",
        [
            tx,
            y + layout.status_y,
            text_w,
            layout.status.len() as f32 * 14.0,
        ],
    ));
    let members: Vec<&super::super::model::Setting> = row
        .members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect();
    let first = members[0];
    for (i, line) in layout.caption.iter().enumerate() {
        out.text(
            [tx, y + layout.caption_y + i as f32 * 13.0, text_w, 13.0],
            line,
            caption_color(&c),
            10.5,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "caption",
        [
            tx,
            y + layout.caption_y,
            text_w,
            layout.caption.len() as f32 * 13.0,
        ],
    ));
    let described_from = out.hits.len();
    for (s, r) in members.iter().zip(&layout.controls) {
        let rect = [x + r[0], y + r[1], r[2], r[3]];
        #[cfg(test)]
        out.parts.push((n, "control", rect));
        super::super::rows::draw_control(out, sheet, s, rect, members.len() > 1, base);
    }
    let mut description = row.help.clone();
    if !first.consequence.is_empty() && first.ctl == Ctl::Toggle && !first.is_on() {
        description = format!("{description} If you turn it on: {}", first.consequence);
    }
    for hit in &mut out.hits[described_from..] {
        hit.description.clone_from(&description);
    }
    // A changed row carries a small accent dot. Reset and copy sit left of the control and show
    // only while the row is hovered or one of them has focus; both stay in the tab order.
    let any_changed = members.iter().any(|s| s.changed && s.ctl != Ctl::ReadOnly);
    let row_hover = out.hovered([x, y, w, h]) && base;
    let slots_top = y + layout.slots_y;
    let mut slot_x = x + layout.slots_x;
    let slot_focus =
        matches!(&out.focus, Target::Reset(k) | Target::CopyToml(k) if *k == first.key);
    if (row_hover || slot_focus) && (any_changed || !first.file_only) {
        // The buttons may overlap the end of the text column: they sit on the card's own fill.
        let width =
            if any_changed { RESET_W } else { 0.0 } + if first.file_only { 0.0 } else { COPY_W };
        out.shape(
            [slot_x - 4.0, slots_top - 1.0, width + 8.0, 24.0],
            c.surface,
            [0; 4],
            6.0,
            0.0,
        );
    }
    if any_changed {
        let dot = [x + 4.0, y + 11.0 + 5.0, 5.0, 5.0];
        out.shape(dot, c.accent, [0; 4], 2.5, 0.0);
        let reset = [slot_x, slots_top, RESET_W, 22.0];
        slot_x += RESET_W;
        let target = Target::Reset(first.key.clone());
        if row_hover || out.focus == target {
            out.text_aligned(
                reset,
                "Reset",
                readable(c.accent, c.surface, c.text),
                11.0,
                true,
                1,
            );
        }
        #[cfg(test)]
        out.parts.push((n, "status", reset));
        out.hit(
            reset,
            target,
            &format!("Reset {}", row.title),
            HitKind::Button,
            "",
            None,
            base,
        );
    }
    // A config-file-only row already has its own "Copy TOML" button.
    if !first.file_only {
        let copy = [slot_x, slots_top, COPY_W, 22.0];
        let copy_focus = out.focus == Target::CopyToml(first.key.clone());
        if row_hover || copy_focus {
            // Two overlapped squares.
            let ink = readable(c.muted, c.surface, c.text);
            out.shape(
                [copy[0] + 5.0, copy[1] + 4.0, 9.0, 10.0],
                [0; 4],
                ink,
                2.5,
                0.0,
            );
            out.shape(
                [copy[0] + 8.0, copy[1] + 7.0, 9.0, 10.0],
                c.surface,
                ink,
                2.5,
                0.0,
            );
        }
        out.hit(
            copy,
            Target::CopyToml(first.key.clone()),
            &format!("Copy {} as TOML", row.title),
            HitKind::Button,
            &first.toml(),
            None,
            base,
        );
        if out.hovered(copy) && base {
            out.tip = Some((copy, first.toml()));
        }
    } else if out.hovered([x, y, w, h]) && base && layout.help_cut {
        out.tip = Some(([tx, y, text_w, h], row.help.clone()));
    }
    if layout.help_cut && out.hovered([tx, y, text_w, h]) && base && out.tip.is_none() {
        out.tip = Some(([tx, y, text_w, h], row.help.clone()));
    }
    let _ = env;
    // The consequence of turning a consent setting on.
    if !first.consequence.is_empty() && first.ctl == Ctl::Toggle && !first.is_on() {
        let lines = super::super::rows::consequence_lines(&first.consequence, w);
        let bh = 22.0 + lines.len() as f32 * 18.0;
        consent_box(
            out,
            &first.consequence,
            [x + PAD_X, y + h - bh - 14.0, w - 2.0 * PAD_X, bh],
        );
    }
}
