//! Chips, danger buttons and the rows of the moved commands' homes, in the palette's and the
//! forms' language: flat rows, one muted help line, a chip outline for the chosen value.

use super::*;

/// Width of a chip holding `label`.
pub(in crate::app::settings_sheet) fn chip_width(label: &str) -> f32 {
    tw(label, 12.0) + 16.0
}

/// One choice among a few: the chosen chip has an accent outline, the others a quiet fill.
#[allow(
    clippy::too_many_arguments,
    reason = "one call draws and records one chip"
)]
pub(in crate::app::settings_sheet) fn chip(
    out: &mut Out,
    rect: UiRect,
    label: &str,
    selected: bool,
    target: Target,
    name: &str,
    kind: HitKind,
    active: bool,
) {
    let c = out.c;
    let fill = if selected {
        mix(c.surface, c.accent, 0.1)
    } else {
        mix(c.surface, c.text, 0.07)
    };
    out.shape(
        rect,
        fill,
        if selected { c.accent } else { [0; 4] },
        rect[3] * 0.5,
        0.0,
    );
    if !selected && out.hovered(rect) && active {
        out.shape(rect, tokens::hover(c.dark), [0; 4], rect[3] * 0.5, 0.0);
    }
    out.text_aligned(
        rect,
        label,
        if selected { c.text } else { c.muted },
        12.0,
        selected,
        1,
    );
    out.hit(rect, target, name, kind, "", Some(selected), active);
}

/// A button that destroys something: the danger ink on a quiet fill, outlined in the same role.
pub(super) fn danger_button(
    out: &mut Out,
    rect: UiRect,
    label: &str,
    target: Target,
    name: &str,
    active: bool,
) {
    let c = out.c;
    out.shape(
        rect,
        mix(c.surface, c.danger, 0.08),
        mix(c.surface, c.danger, 0.55),
        rect[3] * 0.5,
        0.0,
    );
    if out.hovered(rect) && active {
        out.shape(rect, tokens::hover(c.dark), [0; 4], rect[3] * 0.5, 0.0);
    }
    out.text_aligned(
        rect,
        label,
        readable(c.danger, c.surface, c.text),
        12.0,
        true,
        1,
    );
    out.hit(rect, target, name, HitKind::Button, "", None, active);
}

/// Title and one muted help line, with the width the control at the right keeps free.
fn title_help(out: &mut Out, rect: UiRect, title: &str, help: &str, right: f32) {
    plain_text(out, rect, title, help, right);
}

pub(super) const CHOICE_H: f32 = 92.0;

pub(super) fn draw_choice(out: &mut Out, ch: &Choice, rect: UiRect, active: bool) {
    let [x, y, w, _] = rect;
    title_help(out, rect, &ch.title, &ch.help, 0.0);
    let mut cx = x + PAD_X;
    let row_y = y + 52.0;
    let limit = x + w - PAD_X;
    for (i, (value, label)) in ch.options.iter().enumerate() {
        let cw = chip_width(label);
        if cx + cw > limit {
            break;
        }
        chip(
            out,
            [cx, row_y, cw, CTL_H],
            label,
            ch.current.as_deref() == Some(value.as_str()),
            Target::Chosen(ch.pick, i),
            &format!("{}: {label}", ch.title),
            HitKind::Radio,
            active,
        );
        cx += cw + 8.0;
    }
    let description = ch.help.clone();
    for hit in out.hits.iter_mut().rev().take(ch.options.len()) {
        hit.description.clone_from(&description);
    }
}

pub(in crate::app::settings_sheet) const STATUS_HELP: &str = "Agents report working, needs you and done. Adds Seyal's status hook to each agent found; turning it off removes it.";

fn status_help_lines(width: f32) -> usize {
    wrap(STATUS_HELP, 11.0, width - 2.0 * PAD_X - 56.0, 3).len()
}

pub(super) fn agent_status_height(hooks: &[HookState], width: f32) -> f32 {
    let top = 11.0 + 17.0 + status_help_lines(width) as f32 * 14.0 + 10.0;
    top + if hooks.is_empty() { 26.0 } else { CTL_H } + 14.0
}

pub(super) fn draw_agent_status(
    out: &mut Out,
    hooks: &[HookState],
    loading: bool,
    rect: UiRect,
    active: bool,
) {
    let c = out.c;
    let [x, y, w, _] = rect;
    let lines = wrap(STATUS_HELP, 11.0, w - 2.0 * PAD_X - 56.0, 3);
    out.text(
        [x + PAD_X, y + 11.0, w, 17.0],
        "Agent status",
        c.text,
        13.0,
        false,
    );
    for (i, line) in lines.iter().enumerate() {
        out.text(
            [
                x + PAD_X,
                y + 28.0 + i as f32 * 14.0,
                w - 2.0 * PAD_X - 56.0,
                14.0,
            ],
            line,
            c.muted,
            11.0,
            false,
        );
    }
    let on = !hooks.is_empty() && hooks.iter().all(|h| h.connected);
    let before = out.hits.len();
    draw_toggle(
        out,
        [x + w - PAD_X - 38.0, y + 11.0, 38.0, 22.0],
        on,
        "agent-status",
        Target::AgentStatus,
        "Agent status",
        active,
    );
    for hit in &mut out.hits[before..] {
        hit.description = STATUS_HELP.to_owned();
    }
    let chips_y = y + 11.0 + 17.0 + lines.len() as f32 * 14.0 + 10.0;
    if hooks.is_empty() {
        let text = if loading {
            "Looking for agent programs\u{2026}"
        } else {
            "No installed agent was found that can report its status."
        };
        out.text(
            [x + PAD_X, chips_y, w - 2.0 * PAD_X, 26.0],
            text,
            c.muted,
            12.0,
            false,
        );
        return;
    }
    let mut cx = x + PAD_X;
    for (i, h) in hooks.iter().enumerate() {
        let name = integration_name(&h.kind);
        let state = if h.connected {
            "connected"
        } else {
            "not connected"
        };
        let label = format!("{name} \u{b7} {state}");
        let cw = chip_width(&label);
        if cx + cw > x + w - PAD_X {
            break;
        }
        chip(
            out,
            [cx, chips_y, cw, CTL_H],
            &label,
            h.connected,
            Target::AgentChip(i),
            &format!("{name} status reporting"),
            HitKind::Switch,
            active,
        );
        cx += cw + 8.0;
    }
    out.notes.push(format!(
        "Agents found: {}",
        hooks
            .iter()
            .map(|h| integration_name(&h.kind))
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

/// A moved command in the results: its name, where it lives, and the key that goes there.
pub(super) fn draw_found(out: &mut Out, index: usize, f: &Found, rect: UiRect, active: bool) {
    let c = out.c;
    let hint = 52.0;
    if out.hovered(rect) && active {
        out.shape(rect, tokens::hover(c.dark), [0; 4], 8.0, 0.0);
    }
    plain_text(out, rect, &f.title, &f.help, hint);
    out.text_aligned(
        [rect[0] + rect[2] - PAD_X - hint, rect[1], hint, rect[3]],
        "\u{21b5} go",
        c.muted,
        11.0,
        false,
        2,
    );
    out.hit(
        rect,
        Target::Found(index),
        &f.title,
        HitKind::Button,
        "",
        None,
        active,
    );
    if let Some(hit) = out.hits.last_mut() {
        hit.description.clone_from(&f.help);
    }
}

/// The footer's key hints, right-aligned to `right`; hints that do not leave 235 points for the
/// save note are dropped from the end. Returns where the hints begin.
pub(super) fn hint_line(out: &mut Out, left: f32, right: f32, foot_y: f32, searching: bool) -> f32 {
    let c = out.c;
    let all: [(&str, &str); 5] = [
        ("\u{2191}\u{2193}", "move"),
        ("\u{21b5}", if searching { "go" } else { "open" }),
        ("esc", "back"),
        ("\u{2190}\u{2192}", "choose"),
        ("space", "switch"),
    ];
    let width = |h: &(&str, &str)| tw(h.0, 11.0) + 4.0 + tw(h.1, 11.0) + 12.0;
    let room = (right - left - 235.0).max(0.0);
    let mut shown = all.len();
    while shown > 0 && all[..shown].iter().map(width).sum::<f32>() > room {
        shown -= 1;
    }
    let total: f32 = all[..shown].iter().map(width).sum();
    let mut x = right - total;
    for h in &all[..shown] {
        let kw = tw(h.0, 11.0);
        out.text(
            [x, foot_y, kw + 2.0, FOOTER_H - 2.0],
            h.0,
            c.text,
            11.0,
            true,
        );
        out.text(
            [x + kw + 4.0, foot_y, tw(h.1, 11.0) + 2.0, FOOTER_H - 2.0],
            h.1,
            c.muted,
            11.0,
            false,
        );
        x += width(h);
    }
    if shown == 0 { right } else { right - total }
}
