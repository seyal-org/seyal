//! Drawing of the "Close Seyal?" dialog (see `quit.rs` for what it says and how it is operated),
//! on the kit: dot-and-tint status chips, process tiles, sentence-case captions.

use super::{CLEAR, Colors, button, column, inset, shape, text};
use crate::app::App;
use crate::app::appearance::Status;
use crate::app::gpu::{UiColor, UiRect, UiScene};
use crate::app::kit::{ButtonKind, ButtonState, CapSurface, keycap, keycap_width, pill_button};
use crate::app::process_tile::TileKind;
use crate::app::quit::{Dialog, Focus, Layout, Row, Tone};

/// The status a row's state word stands for, so its chip is the kit's.
fn row_status(word: &str, tone: Tone) -> Option<Status> {
    match (word, tone) {
        ("Working", Tone::Working) => Some(Status::Working),
        ("Needs you", Tone::Needs) => Some(Status::AwaitingInput),
        ("Done", _) => Some(Status::Completed),
        ("Failed", _) => Some(Status::Failed),
        _ => None,
    }
}

fn row(scene: &mut UiScene, rect: UiRect, r: &Row, inner: [f32; 3], colors: &Colors) {
    let chrome = colors.chrome;
    let needs = r
        .state
        .as_ref()
        .is_some_and(|(word, tone)| row_status(word, *tone) == Some(Status::AwaitingInput));
    if needs {
        // A warm tint under a row that needs the person.
        let mut tint = chrome.status_color(Status::AwaitingInput);
        tint[3] = crate::app::tokens::NEEDS_ROW_ALPHA;
        shape(scene, rect, tint, CLEAR, 0.0, 0.0);
    }
    let mid = rect[1] + 20.0;
    let tile = crate::app::icon_metrics::TILE_TWO_LINE;
    // An agent's tile follows the one rule every surface uses; a program's is its own name.
    let token = r.agent.then(|| {
        crate::app::process_tile::agent_token(r.kind.as_deref().unwrap_or(r.label.as_str()))
    });
    let name = token.as_deref().or(Some(r.label.as_str()));
    crate::app::kit::glyph_tile(
        scene,
        [rect[0] + 12.0, mid - tile * 0.5],
        tile,
        TileKind::Process(name),
        None,
        colors.surface,
        chrome,
    );
    let label_x = rect[0] + 44.0;
    text(
        scene,
        [label_x, mid - 10.0, inner[0] - 40.0, 20.0],
        &r.label,
        colors.primary,
        13.5,
        true,
    );
    let mut x = label_x + r.label.chars().count() as f32 * 7.6 + 8.0;
    let chip = r.state.as_ref().map(|(word, tone)| {
        let status = row_status(word, *tone);
        let width = status.map_or_else(
            || crate::app::kit::text_width(word, 10.5) + 12.0,
            |_| crate::app::chrome::status_pill_width_for(word),
        );
        (word, status, width)
    });
    // The kind goes first when the row is too narrow for name, kind and chip before the next column.
    let kind = r.kind.as_deref().filter(|_| r.agent);
    let kind_w = kind.map_or(0.0, |k| k.chars().count() as f32 * 6.6 + 10.0);
    let room = inner[1] - 8.0;
    let kind = kind.filter(|_| x + kind_w + chip.map_or(0.0, |(_, _, w)| w) <= room);
    if let Some(kind) = kind {
        text(
            scene,
            [x, mid - 10.0, 90.0, 20.0],
            kind,
            colors.muted,
            12.0,
            false,
        );
        x += kind_w;
    }
    if let Some((word, status, width)) = chip.filter(|(_, _, w)| x + w <= room) {
        if let Some(status) = status {
            crate::app::chrome::status_pill_words(
                scene,
                [x, mid - 12.0, width, 24.0],
                status,
                word,
                chrome,
            );
        } else {
            text(
                scene,
                [x + 6.0, mid - 9.0, width - 12.0, 18.0],
                word,
                colors.muted,
                10.5,
                false,
            );
        }
    }
    text(
        scene,
        [inner[1], mid - 10.0, inner[2] - inner[1], 20.0],
        &r.place,
        colors.muted,
        12.5,
        false,
    );
    text(
        scene,
        [
            inner[2],
            mid - 10.0,
            (rect[0] + rect[2] - inner[2] - 12.0).max(0.0),
            20.0,
        ],
        &r.folder,
        colors.muted,
        12.5,
        false,
    );
    if let Some(note) = &r.note {
        text(
            scene,
            [label_x, rect[1] + 36.0, rect[2] - 56.0, 18.0],
            note,
            chrome.status_ink(Status::AwaitingInput),
            12.5,
            false,
        );
    }
    // Row separator.
    shape(
        scene,
        [rect[0], rect[1] + rect[3] - 1.0, rect[2], 1.0],
        crate::app::tokens::line(chrome.dark),
        CLEAR,
        0.0,
        0.0,
    );
}

/// A tall choice: the kit's button surface for `kind`, then two lines of words on it.
fn choice(scene: &mut UiScene, rect: UiRect, kind: ButtonKind, focused: bool, colors: &Colors) {
    pill_button(
        scene,
        rect,
        "",
        kind,
        ButtonState {
            focused,
            ..ButtonState::default()
        },
        None,
        colors.chrome,
    );
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(d) = &app.quit else { return };
    let l = Layout::new(width, height, d);
    let danger: UiColor = colors.chrome.danger;
    super::dialog_surface(scene, l.panel, colors);
    text(scene, l.title, d.title(), colors.primary, 17.0, true);
    for (n, line) in l.summary_lines.iter().enumerate() {
        text(
            scene,
            [
                l.summary[0],
                l.summary[1] + 18.0 * n as f32,
                l.summary[2],
                20.0,
            ],
            line,
            colors.muted,
            13.0,
            false,
        );
    }

    // The table: caption row, rows, "and N more".
    let top = l.head[1];
    let bottom = l.more.map_or_else(
        || l.rows.last().map_or(l.head[1] + l.head[3], |r| r[1] + r[3]),
        |m| m[1] + m[3],
    );
    shape(
        scene,
        [l.head[0], top, l.head[2], bottom - top],
        colors.inset,
        CLEAR,
        12.0,
        0.0,
    );
    let inner_w = l.head[2];
    let place_x = l.head[0] + inner_w * 0.46;
    let folder_x = l.head[0] + inner_w * 0.74;
    for (label, x) in [
        ("Running", l.head[0] + 44.0),
        ("Workspace \u{203a} tab", place_x),
        ("Folder", folder_x),
    ] {
        text(
            scene,
            [x, l.head[1], 200.0, l.head[3]],
            label,
            crate::app::tokens::text_secondary(colors.chrome.dark),
            11.5,
            false,
        );
    }
    for (rect, r) in l.rows.iter().zip(&d.rows) {
        row(scene, *rect, r, [inner_w, place_x, folder_x], colors);
    }
    if let Some(m) = l.more {
        text(
            scene,
            column(inset(m, 12.0, 0.0), 0.0, m[2]),
            format!("and {} more", l.more_count),
            colors.muted,
            12.5,
            false,
        );
    }
    if let (Some(idle), Some(line)) = (l.idle, d.idle_line()) {
        text(scene, idle, line, colors.muted, 12.5, false);
    }

    // The two choices: keeping is the accent button and first, stopping is a plain button with
    // red words.
    choice(
        scene,
        l.keep,
        ButtonKind::Primary,
        d.focus == Focus::Keep,
        colors,
    );
    text(
        scene,
        [l.keep[0] + 18.0, l.keep[1] + 10.0, l.keep[2] - 90.0, 22.0],
        d.keep_title(),
        crate::app::tokens::ON_LENS,
        14.5,
        true,
    );
    for (n, line) in l.keep_lines.iter().enumerate() {
        text(
            scene,
            [
                l.keep[0] + 18.0,
                l.keep[1] + 36.0 + 20.0 * n as f32,
                l.keep[2] - 36.0,
                20.0,
            ],
            line,
            crate::app::tokens::ON_LENS_MUTED,
            12.5,
            false,
        );
    }
    choice(
        scene,
        l.stop,
        ButtonKind::Secondary,
        d.focus == Focus::Stop,
        colors,
    );
    text(
        scene,
        [l.stop[0] + 18.0, l.stop[1] + 10.0, l.stop[2] - 90.0, 22.0],
        Dialog::STOP_TITLE,
        danger,
        14.5,
        true,
    );
    for (n, line) in l.stop_lines.iter().enumerate() {
        text(
            scene,
            [
                l.stop[0] + 18.0,
                l.stop[1] + 36.0 + 20.0 * n as f32,
                l.stop[2] - 36.0,
                20.0,
            ],
            line,
            colors.muted,
            12.5,
            false,
        );
    }
    // The focused choice shows the key that presses it: a kit keycap.
    if let Some((r, surface)) = match d.focus {
        Focus::Keep => Some((l.keep, CapSurface::OnPrimary)),
        Focus::Stop => Some((l.stop, CapSurface::Plain)),
        _ => None,
    } {
        keycap(
            scene,
            r[0] + r[2] - 18.0 - keycap_width("Enter"),
            r[1] + 23.0,
            "Enter",
            surface,
            colors.chrome,
        );
    }

    // Footer: the settings link, Esc and Cancel.
    button(
        scene,
        [l.link[0], l.link[1] + 4.0, 190.0, l.link[3] - 8.0],
        "Change this in Settings",
        ButtonKind::Plain,
        d.focus == Focus::Settings,
        false,
        colors,
    );
    button(
        scene,
        l.cancel,
        "Cancel",
        ButtonKind::Secondary,
        d.focus == Focus::Cancel,
        false,
        colors,
    );
    keycap(
        scene,
        l.cancel[0] - 12.0 - keycap_width("esc"),
        l.cancel[1] + l.cancel[3] * 0.5,
        "esc",
        CapSurface::Plain,
        colors.chrome,
    );
}

#[cfg(test)]
#[test]
fn p10_quit_only_marks_recognised_agent_states() {
    assert_eq!(row_status("State unknown", Tone::Needs), None);
    assert_eq!(row_status("Idle", Tone::Plain), None);
    assert_eq!(
        row_status("Needs you", Tone::Needs),
        Some(Status::AwaitingInput)
    );
}
