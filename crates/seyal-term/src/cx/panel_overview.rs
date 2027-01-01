//! The Overview tab of a host: what can be done with it, and what is open on it now. It asks
//! nothing of the machine; the three buttons are the same actions as the header's Return,
//! Option-Return and the Upload flow.

use super::*;

/// The most panes named; the rest are counted.
const PANES_SHOWN: usize = 4;
const ROW: f32 = 34.0;

pub(super) const NEW_SPLIT: &str = "New Split";
pub(super) const COPY_FILES: &str = "Copy Files\u{2026}";
pub(super) const PROTECTED_SENTENCE: &str =
    "This is a protected server. Seyal asks before pasting several lines.";

/// The first button: a new pane when none is open, else the way to the one that is.
pub(super) fn pane_label(host: &Host) -> &'static str {
    if host.panes.is_empty() {
        "New Pane"
    } else {
        GO_TO_PANE
    }
}

/// What is open on the host, one sentence each. The tab draws them and a screen reader hears them.
pub(super) fn facts(app: &App, host: &Host) -> Vec<String> {
    let mut out = Vec::new();
    if host.panes.is_empty() {
        out.push("No pane is open on this server.".to_owned());
    } else {
        let n = host.panes.len();
        out.push(format!(
            "{n} {} open",
            if n == 1 { "pane" } else { "panes" }
        ));
        for pane in host.panes.iter().take(PANES_SHOWN) {
            let name = |s: &str, default: &str| {
                if s.is_empty() {
                    default.to_owned()
                } else {
                    s.to_owned()
                }
            };
            out.push(format!(
                "{} in {}",
                name(&pane.tab, "A pane"),
                name(&pane.workspace, "this workspace")
            ));
        }
        if n > PANES_SHOWN {
            out.push(format!("and {} more", n - PANES_SHOWN));
        }
    }
    out.push(match host.forwards_open {
        0 => "No forwards are on.".to_owned(),
        1 => "1 forward is on.".to_owned(),
        n => format!("{n} forwards are on."),
    });
    out.push(match view::grants(app, &host.id) {
        0 => "No agent has access.".to_owned(),
        1 => "1 agent has access.".to_owned(),
        n => format!("{n} agents have access."),
    });
    if host.env.as_ref().is_some_and(|env| env.protected) {
        out.push(PROTECTED_SENTENCE.to_owned());
    }
    out
}

/// The return chord of each button, as the header writes it.
pub(super) fn chords() -> (String, String) {
    (
        kit::format_chord("enter", kit::MAC),
        kit::format_chord("alt+enter", kit::MAC),
    )
}

/// Draws the tab; returns what it used.
pub(super) fn overview(app: &App, pen: &mut Pen<'_>, [x, y, w]: [f32; 3], host: &Host) -> f32 {
    let open = !host.panes.is_empty();
    let (enter, alt) = chords();
    let mut at = y;
    label(pen, [x, at], w, "What you can do");
    at += CAP;
    let first = format!("{} {enter}", pane_label(host));
    pen.button(
        Stop::NewPane,
        [x, at, w, ROW],
        &first,
        ButtonKind::Primary,
        false,
    );
    at += ROW + 8.0;
    let split = format!("{NEW_SPLIT} {alt}");
    pen.button(
        Stop::NewSplit,
        [x, at, w, ROW],
        &split,
        ButtonKind::Secondary,
        false,
    );
    at += ROW + 8.0;
    pen.button(
        Stop::CopyFiles,
        [x, at, w, ROW],
        COPY_FILES,
        ButtonKind::Secondary,
        !open,
    );
    at += ROW;
    if !open {
        at += 6.0;
        let second = pen.second();
        pen.cut([x, at, w, HELP], NEED_PANE, 12.0, second, Weight::Regular);
        at += HELP;
    }
    at += GAP + 6.0;
    label(pen, [x, at], w, "Open now");
    at += CAP;
    let colors = pen.colors;
    for line in facts(app, host) {
        for part in kit::wrap_lines(&line, w, 13.0, 3) {
            pen.text([x, at, w, HELP], &part, 13.0, colors.text, Weight::Regular);
            at += HELP + 2.0;
        }
    }
    at - y
}
