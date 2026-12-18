//! The bell's inbox: one popover under the title-bar bell with three groups. Needs you (approvals
//! and questions with their buttons, agents waiting, problems), Working, and Done or Failed. This
//! file is the pure part: what a row is, where it sits, how it is drawn. The window's side (what a
//! button does) is in `panel_ctl.rs`. Every button runs an action Core already has.

use super::*;
use crate::app::gpu::UiShape;
use crate::app::{
    process_tile,
    tokens::{self, Elevation},
};

/// Entries one inbox lists at most; the rest are counted in a closing line.
pub(in crate::app) const BELL_MAX_ROWS: usize = 12;
const INBOX_W: f32 = 380.0;
const HEAD_H: f32 = 28.0;
const ROW_H: f32 = 50.0;
const ROW_BUTTONS_H: f32 = 34.0;
const BUTTON_H: f32 = 26.0;
const PAD: f32 = 6.0;
const TILE: f32 = 30.0;
const EMPTY_H: f32 = 40.0;
const MORE_H: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Group {
    NeedsYou,
    Working,
    Done,
}

impl Group {
    pub(in crate::app) fn title(self) -> &'static str {
        match self {
            Group::NeedsYou => "Needs you",
            Group::Working => "Working",
            Group::Done => "Done",
        }
    }
}

/// What a button of an entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Act {
    /// Opens the request card, where the whole request is shown and Allow lives.
    Review,
    /// Opens the card of a question.
    Answer,
    /// Answers an approval with no (`request.answer`, approve false).
    Reject,
    /// Goes to the pane (`agent.focus`, `pane.focus`).
    Show,
    /// Drops a notice from the list.
    Clear,
}

impl Act {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Act::Review => "Review",
            Act::Answer => "Answer",
            Act::Reject => "Reject",
            Act::Show => "Show",
            Act::Clear => "Clear",
        }
    }
}

/// One row of the inbox.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct InboxEntry {
    pub group: Group,
    /// Index of the source row in `PanelsState::bell`.
    pub source: usize,
    pub title: String,
    pub detail: String,
    pub age: String,
    /// `blocked`, `working`, `done` or `failed`: the colour of the row's mark.
    pub state: &'static str,
    /// The program whose tile the row carries.
    pub program: String,
    /// Buttons under the text; empty for a row that is only a link to its pane.
    pub acts: Vec<Act>,
    /// What pressing the row (or Enter on it) does.
    pub primary: Act,
}

fn rank(group: Group) -> u8 {
    match group {
        Group::NeedsYou => 0,
        Group::Working => 1,
        Group::Done => 2,
    }
}

/// Groups the bell's source rows (`request`, `notice` and agent rows) into inbox entries, Needs
/// you first, each group in the order the rows came. `workspaces` names a workspace by id.
pub(in crate::app) fn entries(
    rows: &[Value],
    workspaces: &std::collections::HashMap<String, String>,
) -> Vec<InboxEntry> {
    let mut out: Vec<InboxEntry> = rows
        .iter()
        .enumerate()
        .filter_map(|(source, row)| entry(source, row, workspaces))
        .collect();
    out.sort_by_key(|e| rank(e.group));
    out
}

fn entry(
    source: usize,
    row: &Value,
    workspaces: &std::collections::HashMap<String, String>,
) -> Option<InboxEntry> {
    let age = |key: &str| row[key].as_u64().map_or(String::new(), age_text);
    Some(match row["type"].as_str() {
        Some("request") => {
            let approval = row["kind"] == "Approval";
            let aside = row["aside"] == true;
            let mut detail = plain(row["headline"].as_str().unwrap_or(""), 120);
            if aside {
                detail.push_str(" (set aside)");
            }
            let mut acts = if approval {
                vec![Act::Review, Act::Reject]
            } else {
                vec![Act::Answer]
            };
            if row["pane"].is_string() {
                acts.push(Act::Show);
            }
            InboxEntry {
                group: Group::NeedsYou,
                source,
                title: plain(row["kind"].as_str().unwrap_or("Request"), 24),
                detail,
                age: age("age_secs"),
                state: "blocked",
                program: String::new(),
                primary: acts[0],
                acts,
            }
        }
        Some("notice") => {
            let error = row["error"] == true;
            InboxEntry {
                group: if error { Group::NeedsYou } else { Group::Done },
                source,
                title: if error { "Problem" } else { "Notice" }.to_owned(),
                detail: plain(row["headline"].as_str().unwrap_or(""), 120),
                age: age("age_secs"),
                state: if error { "failed" } else { "done" },
                program: String::new(),
                acts: vec![Act::Clear],
                primary: Act::Clear,
            }
        }
        Some("background") => {
            let owner = row["agent"].as_str().map(|o| plain(o, 48));
            let label = plain(row["label"].as_str().unwrap_or(""), 120);
            InboxEntry {
                group: Group::Working,
                source,
                program: label.split_whitespace().next().unwrap_or("").to_owned(),
                detail: match owner {
                    Some(o) => format!("Running for {o}"),
                    None => "Running in the background".to_owned(),
                },
                title: label,
                age: row["secs"].as_u64().map_or(String::new(), age_text),
                state: "working",
                acts: vec![],
                primary: Act::Show,
            }
        }
        _ => {
            let state = match row["state"].as_str()? {
                "blocked" => "blocked",
                "working" => "working",
                "done" => "done",
                "failed" => "failed",
                _ => return None,
            };
            let name = plain(row["agent"].as_str().unwrap_or("agent"), 48);
            let title = match row["workspace"].as_str().and_then(|id| workspaces.get(id)) {
                Some(ws) if !ws.is_empty() => format!("{name} \u{b7} {}", plain(ws, 32)),
                _ => name,
            };
            let message = row["reported_message"]
                .as_str()
                .map(|m| plain(m, 120))
                .filter(|m| !m.is_empty());
            let detail = match (state, Wait::parse(&row["wait"])) {
                ("blocked", Some(wait)) => match message {
                    Some(m) => format!("{}: {m}", wait.headline()),
                    None => wait.headline(),
                },
                _ => match message {
                    Some(m) => format!("{}: {m}", state_text(state)),
                    None => state_text(state).to_owned(),
                },
            };
            let blocked = state == "blocked";
            let detail = format!(
                "{detail} \u{b7} {}",
                evidence_text(row["source"].as_str().unwrap_or("unknown")).to_lowercase()
            );
            InboxEntry {
                group: match state {
                    "blocked" => Group::NeedsYou,
                    "working" => Group::Working,
                    _ => Group::Done,
                },
                source,
                title,
                detail,
                age: age("state_secs"),
                state,
                program: plain(row["kind"].as_str().unwrap_or(""), 48),
                acts: if blocked { vec![Act::Show] } else { vec![] },
                primary: Act::Show,
            }
        }
    })
}

pub(in crate::app) struct RowLayout {
    pub rect: Rect,
    pub entry: usize,
    pub acts: Vec<(Rect, Act)>,
}

pub(in crate::app) struct InboxLayout {
    pub frame: Rect,
    pub heads: Vec<(Rect, Group, usize)>,
    pub rows: Vec<RowLayout>,
    /// Entries that did not fit and are only counted.
    pub hidden: usize,
}

fn button_width(act: Act) -> f32 {
    (act.label().chars().count() as f32 * 6.6 + 26.0).max(56.0)
}

/// The popover under the bell: its frame, group heads and entries (each with its buttons).
pub(in crate::app) fn inbox_layout(
    window_width: f32,
    window_height: f32,
    entries: &[InboxEntry],
) -> InboxLayout {
    let w = INBOX_W.min((window_width - 16.0).max(0.0));
    let x = (window_width - w - 8.0).max(0.0);
    let y = crate::app::scene::TITLE_HEIGHT - 6.0;
    let room = (window_height - y - 12.0).max(0.0);
    let mut used = PAD;
    let mut heads = Vec::new();
    let mut rows = Vec::new();
    let mut last = None;
    let mut shown = 0;
    for (i, e) in entries.iter().enumerate().take(BELL_MAX_ROWS) {
        let height = ROW_H
            + if e.acts.is_empty() {
                0.0
            } else {
                ROW_BUTTONS_H
            };
        let head = if last == Some(e.group) { 0.0 } else { HEAD_H };
        if used + head + height + PAD + MORE_H > room && shown > 0 {
            break;
        }
        if head > 0.0 {
            let count = entries.iter().filter(|o| o.group == e.group).count();
            heads.push(([x + PAD, y + used, w - 2.0 * PAD, HEAD_H], e.group, count));
            used += HEAD_H;
            last = Some(e.group);
        }
        let rect = [x + PAD, y + used, w - 2.0 * PAD, height];
        let mut bx = rect[0] + 10.0 + TILE + 10.0;
        let by = rect[1] + ROW_H - 2.0;
        let acts = e
            .acts
            .iter()
            .map(|a| {
                let r = [bx, by, button_width(*a), BUTTON_H];
                bx += r[2] + 6.0;
                (r, *a)
            })
            .collect();
        rows.push(RowLayout {
            rect,
            entry: i,
            acts,
        });
        used += height;
        shown += 1;
    }
    let hidden = entries.len() - shown;
    if entries.is_empty() {
        used += EMPTY_H;
    }
    if hidden > 0 {
        used += MORE_H;
    }
    InboxLayout {
        frame: [x, y, w, used + PAD],
        heads,
        rows,
        hidden,
    }
}

/// The inbox's heading: what the badge counts.
#[cfg(test)]
pub(in crate::app) fn bell_title(needs_you: usize) -> String {
    format!("Needs you \u{b7} {needs_you}")
}

fn menu_fill(colors: ChromeColors) -> UiColor {
    if colors.dark {
        [38, 39, 44, 255]
    } else {
        [255, 255, 255, 255]
    }
}

fn with_alpha(mut c: UiColor, a: u8) -> UiColor {
    c[3] = a;
    c
}

pub(in crate::app) struct InboxView<'a> {
    pub entries: &'a [InboxEntry],
    pub selected: usize,
    /// The focused button of the selected entry.
    pub act: usize,
    pub pointer: Point,
}

pub(in crate::app) fn draw_inbox(
    scene: &mut UiScene,
    window: (f32, f32),
    view: &InboxView<'_>,
    colors: ChromeColors,
) {
    let layout = inbox_layout(window.0, window.1, view.entries);
    scene.shape(UiShape {
        rect: layout.frame,
        fill: menu_fill(colors),
        border: if colors.dark {
            [255, 255, 255, 26]
        } else {
            [0, 0, 0, 22]
        },
        border_width: Some(0.5),
        radii: [16.0; 4],
        shadows: tokens::elevation(Elevation::Floating, colors.dark),
        ..UiShape::default()
    });
    let need_color = colors.status_color(Status::AwaitingInput);
    for (rect, group, count) in &layout.heads {
        label(
            scene,
            [rect[0] + 10.0, rect[1] + 6.0, 120.0, 18.0],
            group.title(),
            11.5,
            colors.muted,
            true,
        );
        label(
            scene,
            [
                rect[0] + 10.0 + group.title().len() as f32 * 6.4 + 8.0,
                rect[1] + 6.0,
                30.0,
                18.0,
            ],
            &count.to_string(),
            11.5,
            with_alpha(colors.muted, 170),
            false,
        );
    }
    if view.entries.is_empty() {
        label(
            scene,
            [
                layout.frame[0] + 16.0,
                layout.frame[1] + PAD + 10.0,
                layout.frame[2] - 32.0,
                20.0,
            ],
            "Nothing needs you",
            12.5,
            colors.muted,
            false,
        );
    }
    for row in &layout.rows {
        let e = &view.entries[row.entry];
        let r = row.rect;
        let picked = row.entry == view.selected;
        if e.group == Group::NeedsYou {
            shape(
                scene,
                r,
                12.0,
                with_alpha(need_color, if colors.dark { 30 } else { 26 }),
                NONE,
            );
        } else if picked || contains(r, view.pointer) {
            shape(scene, r, 12.0, tokens::hover(colors.dark), NONE);
        }
        if picked {
            shape(scene, r, 12.0, NONE, colors.accent);
        }
        let process = Some(e.program.as_str()).filter(|p| !p.is_empty());
        let status = match e.state {
            "blocked" => Some(Status::AwaitingInput),
            "failed" => Some(Status::Failed),
            _ => None,
        };
        process_tile::draw(
            scene,
            [r[0] + 10.0, r[1] + 10.0],
            TILE,
            process,
            status,
            menu_fill(colors),
            colors,
        );
        let text_x = r[0] + 10.0 + TILE + 10.0;
        label(
            scene,
            [text_x, r[1] + 7.0, r[2] - (text_x - r[0]) - 64.0, 18.0],
            &e.title,
            12.5,
            colors.text,
            true,
        );
        label(
            scene,
            [r[0] + r[2] - 66.0, r[1] + 8.0, 56.0, 16.0],
            &e.age,
            11.0,
            with_alpha(colors.muted, 190),
            false,
        );
        let detail_color = match e.state {
            "failed" => colors.danger,
            _ => colors.muted,
        };
        label(
            scene,
            [text_x, r[1] + 26.0, r[2] - (text_x - r[0]) - 10.0, 16.0],
            &e.detail,
            11.5,
            detail_color,
            false,
        );
        for (j, (rect, act)) in row.acts.iter().enumerate() {
            let primary =
                j == 0 && e.group == Group::NeedsYou && *act != Act::Show && *act != Act::Clear;
            let focused = picked && j == view.act;
            let hot = contains(*rect, view.pointer);
            let (fill, ink) = if primary {
                (colors.accent, [255, 255, 255, 255])
            } else {
                (tokens::tray(colors.dark), colors.text)
            };
            shape(
                scene,
                *rect,
                9.0,
                if hot { with_alpha(fill, 235) } else { fill },
                if focused { colors.text } else { NONE },
            );
            label(
                scene,
                [rect[0] + 12.0, rect[1] + 4.0, rect[2] - 16.0, 18.0],
                act.label(),
                12.0,
                ink,
                true,
            );
        }
    }
    if layout.hidden > 0 {
        label(
            scene,
            [
                layout.frame[0] + 16.0,
                layout.frame[1] + layout.frame[3] - PAD - MORE_H + 2.0,
                layout.frame[2] - 32.0,
                18.0,
            ],
            &format!("{} more not shown", layout.hidden),
            11.5,
            colors.muted,
            false,
        );
    }
}

pub(super) fn age_text(secs: u64) -> String {
    match secs {
        0..=4 => "now".to_owned(),
        5..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

/// The chord that jumps to the agent that needs the person, for the Jump button's key cap.
fn jump_chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "\u{2318}J"
    } else {
        "Ctrl+Shift+J"
    }
}

/// Toasts: a glyph tile, a title, the text (for an agent, `workspace > tab` and the message), and
/// buttons. An agent that waits gets Jump (the key cap names its chord) and Later; the others
/// Dismiss and, with technical detail, Details. Rows are escaped ASCII laid out to fit.
pub(in crate::app) fn draw_popups(
    scene: &mut UiScene,
    popups: &[crate::app::notices::Popup],
    colors: ChromeColors,
) {
    let tray = tokens::tray(colors.dark);
    for p in popups {
        scene.shape(UiShape {
            rect: p.rect,
            fill: menu_fill(colors),
            border: if colors.dark {
                [255, 255, 255, 26]
            } else {
                [0, 0, 0, 22]
            },
            border_width: Some(0.5),
            radii: [16.0; 4],
            shadows: tokens::elevation(Elevation::Floating, colors.dark),
            ..UiShape::default()
        });
        process_tile::draw(
            scene,
            [p.tile[0], p.tile[1]],
            p.tile[2],
            Some(p.program.as_str()).filter(|n| !n.is_empty()),
            if p.attention {
                Some(Status::AwaitingInput)
            } else if p.error {
                Some(Status::Failed)
            } else {
                None
            },
            menu_fill(colors),
            colors,
        );
        let text_x = p.rect[0] + crate::app::notices::POPUP_TEXT_X;
        label(
            scene,
            [
                text_x,
                p.rect[1] + 12.0,
                p.rect[2] - (text_x - p.rect[0]) - 40.0,
                20.0,
            ],
            &p.title,
            13.0,
            colors.text,
            true,
        );
        crate::app::chrome::icon(
            scene,
            [p.close[0] + p.close[2] * 0.5, p.close[1] + p.close[3] * 0.5],
            crate::app::chrome::Icon::Close,
            colors.muted,
        );
        let mut y = p.rect[1] + 34.0;
        for row in &p.rows {
            label(
                scene,
                [text_x, y, p.rect[2] - (text_x - p.rect[0]) - 14.0, 18.0],
                row,
                12.5,
                colors.muted,
                false,
            );
            y += 18.0;
        }
        for row in &p.detail_rows {
            label(
                scene,
                [p.rect[0] + 14.0, y, p.rect[2] - 28.0, 16.0],
                row,
                11.0,
                colors.muted,
                false,
            );
            y += 16.0;
        }
        if let Some(r) = p.jump {
            shape(scene, r, 9.0, colors.accent, NONE);
            label(
                scene,
                [r[0] + 14.0, r[1] + 5.0, 50.0, 18.0],
                "Jump",
                12.0,
                [255, 255, 255, 255],
                true,
            );
            label(
                scene,
                [r[0] + 54.0, r[1] + 6.0, r[2] - 58.0, 16.0],
                jump_chord(),
                11.0,
                [255, 255, 255, 200],
                false,
            );
        }
        let dismiss = if p.attention { "Later" } else { "Dismiss" };
        for (rect, text) in [(Some(p.dismiss), dismiss), (p.details, "Details")] {
            if let Some(r) = rect {
                shape(scene, r, 9.0, tray, NONE);
                label(
                    scene,
                    [r[0] + 12.0, r[1] + 5.0, r[2] - 16.0, 18.0],
                    text,
                    12.0,
                    colors.text,
                    true,
                );
            }
        }
    }
}
