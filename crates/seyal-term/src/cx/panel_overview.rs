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

/// The first button always opens a pane; the header's button is the one that goes to an open one.
pub(super) fn pane_label(_host: &Host) -> &'static str {
    "New Pane"
}

/// A pane by the names a person sees (its title and its tab's name), never by an id.
fn pane_words(app: &App, pane: &super::hosts::PaneRef) -> String {
    let title = app
        .panels
        .rows
        .iter()
        .find(|row| row.pane == pane.pane)
        .map(|row| row.title.trim())
        .filter(|t| !t.is_empty())
        .unwrap_or("A pane");
    let tab = app.last_layout["model"]["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|w| w["tabs"].as_array().into_iter().flatten().enumerate())
        .find(|(_, t)| t["id"] == pane.tab.as_str())
        .map(|(index, t)| crate::app::tab_jump::title_of(app, t, index))
        .filter(|n| !n.trim().is_empty() && n != title);
    match tab {
        Some(tab) => crate::app::panels::plain(&format!("{title} in {tab}"), 80),
        None => crate::app::panels::plain(title, 80),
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
            out.push(pane_words(app, pane));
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
    // With a pane open the header holds the one primary button, Go to Pane.
    let (first, kind) = if open {
        (pane_label(host).to_owned(), ButtonKind::Secondary)
    } else {
        (format!("{} {enter}", pane_label(host)), ButtonKind::Primary)
    };
    pen.button(Stop::NewPane, [x, at, w, ROW], &first, kind, false);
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
