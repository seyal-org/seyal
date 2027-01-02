//! The bell's inbox: one popover under the title-bar bell with four groups. Needs you (approvals
//! and questions with their buttons, agents waiting, problems), Working, Failed, and Done. This
//! file is the pure part: what a row is, where it sits, how it is drawn. The window's side (what a
//! button does) is in `panel_ctl.rs`. Every button runs an action Core already has.

use super::*;
use crate::app::kit;
use crate::app::process_tile::TileKind;
use crate::app::tokens;

fn with_alpha(mut c: UiColor, a: u8) -> UiColor {
    c[3] = a;
    c
}

/// Entries one inbox holds at most (a screen reader numbers this many). A longer list scrolls.
pub(in crate::app) const BELL_MAX_ROWS: usize = 64;
const INBOX_W: f32 = 380.0;
const ROW_H: f32 = 50.0;
const ROW_BUTTONS_H: f32 = 34.0;
const PAD: f32 = 6.0;
const TILE: f32 = crate::app::icon_metrics::TILE_PROMINENT;
/// The empty state's room: tile, title and two lines of detail.
const EMPTY_H: f32 = 132.0;
/// The inbox is never taller than the window less this, and never shorter than `MIN_HEIGHT`.
const WINDOW_MARGIN: f32 = 120.0;
const MIN_HEIGHT: f32 = 160.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Group {
    NeedsYou,
    Working,
    Failed,
    Done,
}

impl Group {
    pub(in crate::app) fn title(self) -> &'static str {
        match self {
            Group::NeedsYou => "Needs you",
            Group::Working => "Working",
            Group::Failed => "Failed",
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
    /// Hides a pane's outcome for `ui.attention_snooze_minutes` (`inbox.snooze`).
    Snooze,
    AgentSettings,
    /// A message that was not sent: copies its text.
    CopyText,
    /// A message that was not sent: the agent picker, with its text.
    SendText,
    /// A message that was not sent: erases it.
    RemoveText,
    /// Drops a notice from the list, or clears a pane's outcome (`inbox.dismiss`).
    Clear,
}

impl Act {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Act::Review => "Review",
            Act::Answer => "Answer",
            Act::Reject => "Reject",
            Act::Show => "Show",
            Act::Snooze => "Snooze",
            Act::Clear => "Clear",
            Act::AgentSettings => "Agent Settings",
            Act::CopyText => "Copy",
            Act::SendText => "Send to Another Agent",
            Act::RemoveText => "Remove",
        }
    }
}

/// What the tile of an entry shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Tile {
    /// The agent's program (its `program` text).
    Program,
    Notice,
    Problem,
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
    pub tile: Tile,
    /// How Core knows (`claimed`, `observed`, ...): for a screen reader and a tooltip, not the
    /// subtitle.
    pub evidence: String,
    /// Buttons under the text; empty for a row that is only a link to its pane.
    pub acts: Vec<Act>,
    /// What pressing the row (or Enter on it) does.
    pub primary: Act,
}

fn rank(group: Group) -> u8 {
    match group {
        Group::NeedsYou => 0,
        Group::Working => 1,
        Group::Failed => 2,
        Group::Done => 3,
    }
}

impl InboxEntry {
    /// Gives a program-tiled entry the tile token its pane's sidebar row resolves, so an agent
    /// shows its own glyph and hue. A notice or problem tile is left alone.
    pub(in crate::app) fn retile(&mut self, token: &str) {
        if self.tile == Tile::Program {
            self.program = token.to_owned();
        }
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
            let agent_prompt = row["kind"] == "Agent permission prompt";
            let aside = row["aside"] == true;
            let mut detail = plain(row["headline"].as_str().unwrap_or(""), 120);
            if aside {
                detail.push_str(" (set aside)");
            }
            let mut acts = if approval {
                vec![Act::Review, Act::Reject]
            } else if agent_prompt {
                let mut acts = vec![Act::Review];
                if row["can_reject"] == true {
                    acts.push(Act::Reject);
                }
                acts
            } else {
                vec![Act::Answer]
            };
            if row["pane"].is_string() && !agent_prompt {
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
                tile: Tile::Program,
                evidence: String::new(),
                primary: acts[0],
                acts,
            }
        }
        Some("alert") => {
            // Finished its turn: the agent is idle, so it has no row of its own.
            let name = plain(row["agent"].as_str().unwrap_or("agent"), 48);
            let title = match row["workspace"].as_str().and_then(|id| workspaces.get(id)) {
                Some(ws) if !ws.is_empty() => format!("{name} \u{b7} {}", plain(ws, 32)),
                _ => name,
            };
            InboxEntry {
                group: Group::Done,
                source,
                title,
                detail: if row["pane"].is_string() || row["agent"].is_string() {
                    "Finished its turn".to_owned()
                } else {
                    String::new()
                },
                age: age("age_secs"),
                state: "done",
                program: plain(row["program"].as_str().unwrap_or(""), 48),
                tile: Tile::Program,
                evidence: String::new(),
                acts: vec![Act::Show, Act::Clear],
                primary: Act::Show,
            }
        }
        Some("mail") => return mail_entry(source, row, workspaces),
        Some("unsent") => {
            let agent = plain(row["agent"].as_str().unwrap_or("an agent"), 48);
            let said = plain(row["text"].as_str().unwrap_or(""), 120);
            let when = age("age_secs");
            let maybe = if row["maybe_sent"] == true {
                "May have been sent: "
            } else {
                ""
            };
            InboxEntry {
                group: Group::NeedsYou,
                source,
                title: format!("Not sent, written for {agent}"),
                detail: format!("{maybe}{said}"),
                age: when,
                state: "blocked",
                program: String::new(),
                tile: Tile::Notice,
                evidence: String::new(),
                acts: vec![Act::CopyText, Act::SendText, Act::RemoveText],
                primary: Act::CopyText,
            }
        }
        Some("notice") => {
            let error = row["error"] == true;
            let (acts, primary) = if row["agent_settings"] == true {
                (vec![Act::AgentSettings, Act::Clear], Act::AgentSettings)
            } else {
                (vec![Act::Clear], Act::Clear)
            };
            InboxEntry {
                group: if error { Group::NeedsYou } else { Group::Done },
                source,
                title: if error { "Problem" } else { "Notice" }.to_owned(),
                detail: plain(row["headline"].as_str().unwrap_or(""), 120),
                age: age("age_secs"),
                state: if error { "failed" } else { "done" },
                program: String::new(),
                tile: if error { Tile::Problem } else { Tile::Notice },
                evidence: String::new(),
                acts,
                primary,
            }
        }
        Some("background") => {
            // Work an agent started belongs here. A plain process in a terminal does not: it is
            // listed in Activity, not in the inbox.
            let owner = row["agent"].as_str().map(|o| plain(o, 48))?;
            let label = plain(row["label"].as_str().unwrap_or(""), 120);
            InboxEntry {
                group: Group::Working,
                source,
                program: row["program"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(|p| plain(p, 48))
                    .unwrap_or_else(|| label.split_whitespace().next().unwrap_or("").to_owned()),
                detail: format!("Running for {owner}"),
                title: label,
                age: row["secs"].as_u64().map_or(String::new(), age_text),
                state: "working",
                tile: Tile::Program,
                evidence: String::new(),
                acts: vec![],
                primary: Act::Show,
            }
        }
        _ => {
            let state = match row["state"].as_str().unwrap_or_default() {
                "blocked" => "blocked",
                "working" => "working",
                "done" => "done",
                "failed" => "failed",
                _ if unwoken_mail(row) => return mail_entry(source, row, workspaces),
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
            // The design's captions: "Approve: ..." for an approval, the bare message for a
            // question or work in progress, "Finished: ..." and "Failed: ...".
            let detail = match (state, Wait::parse(&row["wait"])) {
                ("blocked", Some(wait)) => match (message, wait.kind) {
                    (Some(m), WaitKind::Approval) => format!("Approve: {m}"),
                    (Some(m), _) => m,
                    (None, _) => wait.headline(),
                },
                ("blocked" | "working", None) => {
                    message.unwrap_or_else(|| state_text(state).to_owned())
                }
                ("working", Some(_)) => message.unwrap_or_else(|| state_text(state).to_owned()),
                ("done", _) => match message {
                    Some(m) => format!("Finished: {m}"),
                    None => state_text(state).to_owned(),
                },
                _ => match message {
                    Some(m) => format!("{}: {m}", state_text(state)),
                    None => state_text(state).to_owned(),
                },
            };
            let mail = super::mail_summary(&row["mail"]);
            let detail = mail
                .as_ref()
                .map(|mail| format!("{detail} · {}", mail.detail))
                .unwrap_or(detail);
            let blocked = state == "blocked";
            let unwoken = unwoken_mail(row);
            // An outcome Core lets a person clear (its pane's attention key) can be snoozed or
            // cleared from here; waiting for a person never can.
            let clearable = !blocked && row["attention_key"].is_string();
            let evidence =
                evidence_text(row["source"].as_str().unwrap_or("unknown")).to_lowercase();
            InboxEntry {
                group: match state {
                    "blocked" => Group::NeedsYou,
                    _ if unwoken => Group::NeedsYou,
                    "working" => Group::Working,
                    "failed" => Group::Failed,
                    _ => Group::Done,
                },
                source,
                title,
                detail,
                age: age("state_secs"),
                state,
                program: plain(row["kind"].as_str().unwrap_or(""), 48),
                tile: Tile::Program,
                evidence,
                acts: if clearable {
                    vec![Act::Show, Act::Snooze, Act::Clear]
                } else if blocked || unwoken {
                    vec![Act::Show]
                } else {
                    vec![]
                },
                primary: Act::Show,
            }
        }
    })
}

fn mail_entry(
    source: usize,
    row: &Value,
    workspaces: &std::collections::HashMap<String, String>,
) -> Option<InboxEntry> {
    let mail = super::mail_summary(&row["mail"])?;
    let name = plain(row["agent"].as_str().unwrap_or("agent"), 48);
    let title = match row["workspace"].as_str().and_then(|id| workspaces.get(id)) {
        Some(ws) if !ws.is_empty() => format!("{name} · {}", plain(ws, 32)),
        _ => name,
    };
    Some(InboxEntry {
        group: if mail.unwoken > 0 {
            Group::NeedsYou
        } else {
            Group::Working
        },
        source,
        title,
        detail: mail.detail,
        age: row["age_secs"].as_u64().map_or(String::new(), age_text),
        state: if mail.unwoken > 0 {
            "blocked"
        } else {
            "working"
        },
        program: plain(row["kind"].as_str().unwrap_or(""), 48),
        tile: Tile::Program,
        evidence: "mail metadata".to_owned(),
        acts: vec![Act::Show],
        primary: Act::Show,
    })
}

pub(in crate::app) struct RowLayout {
    pub rect: Rect,
    pub entry: usize,
    pub acts: Vec<(Rect, Act)>,
}

pub(in crate::app) struct InboxLayout {
    pub frame: Rect,
    /// Where the list sits inside the frame (the scroll cues are drawn over it).
    pub list: Rect,
    pub heads: Vec<(Rect, Group, usize)>,
    pub rows: Vec<RowLayout>,
    /// The first entry shown and how many are (a list that does not fit scrolls by whole rows).
    pub first: usize,
    pub shown: usize,
    pub total: usize,
}

/// Whether the agent has unread mail that could not wake it.
pub(in crate::app) fn unwoken_mail(row: &Value) -> bool {
    row["mail"]["unread_count"].as_u64().is_some_and(|n| n > 0)
        && row["mail"]["unwoken_count"].as_u64().is_some_and(|n| n > 0)
}

/// The pane id an agent row names: the pane in the layout, else the id held for an agent that
/// is not in it (`held_pane`). Read this, not `pane`, wherever the agent is the subject.
pub(in crate::app) fn agent_pane(row: &Value) -> Option<&str> {
    row["pane"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| row["held_pane"].as_str().filter(|s| !s.is_empty()))
}

/// An unwoken message and an input wait are separate reasons a row can need attention.
pub(in crate::app) fn agent_needs_you<'a>(
    row: &Value,
    request_panes: impl Iterator<Item = &'a str>,
) -> bool {
    unwoken_mail(row)
        || (row["state"] == "blocked"
            && !request_panes
                .into_iter()
                .any(|pane| agent_pane(row) == Some(pane)))
}

fn row_height(e: &InboxEntry) -> f32 {
    ROW_H
        + if e.acts.is_empty() {
            0.0
        } else {
            ROW_BUTTONS_H
        }
}

/// The window viewport and the Bell button it contains.
#[derive(Clone, Copy)]
pub(in crate::app) struct InboxBounds {
    pub width: f32,
    pub height: f32,
    pub bell: Rect,
}

impl InboxBounds {
    fn top(self) -> f32 {
        (self.bell[1] + self.bell[3] + 6.0).min((self.height - MIN_HEIGHT - 8.0).max(0.0))
    }

    fn list_room(self) -> f32 {
        (self.height - self.top() - 8.0)
            .min(self.height - WINDOW_MARGIN)
            .max(0.0)
    }
}

/// How many entries from `first` fit, counting a group head above the first one and wherever the
/// group changes.
fn fit(entries: &[InboxEntry], first: usize, room: f32) -> usize {
    let mut used = PAD;
    let mut shown = 0;
    for (i, e) in entries.iter().enumerate().skip(first).take(BELL_MAX_ROWS) {
        let head = if i == first || entries[i - 1].group != e.group {
            kit::GROUP_HEIGHT
        } else {
            0.0
        };
        used += head + row_height(e);
        if used + PAD > room && shown > 0 {
            break;
        }
        shown += 1;
    }
    shown
}

/// `first`, moved only as far as needed for entry `selected` to be shown in a window
/// `window_height` high.
pub(in crate::app) fn inbox_first(
    bounds: InboxBounds,
    entries: &[InboxEntry],
    selected: usize,
    first: usize,
) -> usize {
    let room = bounds.list_room();
    let mut first = first.min(entries.len().saturating_sub(1));
    if selected < first {
        return selected;
    }
    while selected >= first + fit(entries, first, room).max(1) && first < selected {
        first += 1;
    }
    first
}

/// `first` moved by `rows` whole entries, kept within the list.
pub(in crate::app) fn inbox_wheel(
    bounds: InboxBounds,
    entries: &[InboxEntry],
    first: usize,
    rows: isize,
) -> usize {
    let room = bounds.list_room();
    let mut last_first = entries.len().saturating_sub(1);
    // The last position that still fills the window: from there to the end fits.
    while last_first > 0 && fit(entries, last_first - 1, room) >= entries.len() - (last_first - 1) {
        last_first -= 1;
    }
    first.saturating_add_signed(rows).min(last_first)
}

/// The popover under the bell: its frame, group heads and entries (each with its buttons), from
/// entry `first` on.
pub(in crate::app) fn inbox_layout(
    bounds: InboxBounds,
    entries: &[InboxEntry],
    first: usize,
) -> InboxLayout {
    let w = INBOX_W.min((bounds.width - 16.0).max(0.0));
    let centered = bounds.bell[0] + (bounds.bell[2] - w) * 0.5;
    let x = centered.clamp(8.0, (bounds.width - w - 8.0).max(8.0));
    let y = bounds.top();
    let room = bounds.list_room();
    let first = first.min(entries.len().saturating_sub(1));
    let shown = fit(entries, first, room);
    let mut used = PAD;
    let mut heads = Vec::new();
    let mut rows = Vec::new();
    for (i, e) in entries.iter().enumerate().skip(first).take(shown) {
        if i == first || entries[i - 1].group != e.group {
            let count = entries.iter().filter(|o| o.group == e.group).count();
            heads.push((
                [x + PAD, y + used, w - 2.0 * PAD, kit::GROUP_HEIGHT],
                e.group,
                count,
            ));
            used += kit::GROUP_HEIGHT;
        }
        let height = row_height(e);
        let rect = [x + PAD, y + used, w - 2.0 * PAD, height];
        let mut bx = rect[0] + 10.0 + TILE + 10.0;
        let by = rect[1] + ROW_H - 2.0;
        let acts = e
            .acts
            .iter()
            .map(|a| {
                let r = [
                    bx,
                    by,
                    kit::button_width(a.label(), None, true),
                    kit::BUTTON_HEIGHT_SMALL,
                ];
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
    }
    if entries.is_empty() {
        used += EMPTY_H;
    }
    let frame = [x, y, w, used + PAD];
    InboxLayout {
        frame,
        list: [x + PAD, y + PAD, w - 2.0 * PAD, used - PAD],
        heads,
        rows,
        first,
        shown,
        total: entries.len(),
    }
}

pub(in crate::app) struct InboxView<'a> {
    /// A key has moved the pick since the inbox opened.
    pub keyed: bool,
    pub entries: &'a [InboxEntry],
    pub needs_you: usize,
    pub selected: usize,
    /// The focused button of the selected entry.
    pub act: usize,
    pub pointer: Point,
    /// The first entry shown.
    pub first: usize,
    /// A row just cleared, where it was and how far its slide-out has got (0 to 1).
    pub leaving: Option<(InboxEntry, Rect, f32)>,
}

/// The hint on the Needs-you head: the key that goes to the next one waiting.
fn needs_you_hint() -> String {
    format!(
        "{} jumps",
        kit::format_chord(if kit::MAC { "cmd+j" } else { "ctrl+shift+j" }, kit::MAC)
    )
}

pub(in crate::app) fn draw_inbox(
    scene: &mut UiScene,
    bounds: InboxBounds,
    view: &InboxView<'_>,
    colors: ChromeColors,
) {
    let layout = inbox_layout(bounds, view.entries, view.first);
    kit::popover_surface(scene, layout.frame, kit::Radius::Popover, colors);
    let surface = kit::surface_fill(colors);
    let hint = needs_you_hint();
    for (rect, group, count) in &layout.heads {
        kit::section_header(
            scene,
            *rect,
            group.title(),
            Some(if *group == Group::NeedsYou {
                view.needs_you
            } else {
                *count
            }),
            (*group == Group::NeedsYou).then_some(hint.as_str()),
            kit::HeaderStyle::Group,
            colors,
        );
    }
    if view.entries.is_empty() {
        kit::empty_state(
            scene,
            [
                layout.frame[0] + PAD,
                layout.frame[1] + PAD,
                layout.frame[2] - 2.0 * PAD,
                EMPTY_H,
            ],
            TileKind::Notice,
            "You\u{2019}re all caught up",
            "Agents that need you, finish or fail show up here.",
            None,
            colors,
        );
    }
    for row in &layout.rows {
        let e = &view.entries[row.entry];
        draw_inbox_row(
            scene,
            e,
            row.rect,
            &row.acts,
            // The pick (wash and focus ring) shows once a key moved it, not on open.
            view.keyed && row.entry == view.selected,
            view,
            colors,
        );
    }
    // A row that was just cleared slides 10 pt right and fades out over 200 ms.
    if let Some((e, rect, progress)) = &view.leaving {
        let start = scene.len();
        draw_inbox_row(scene, e, *rect, &[], false, view, colors);
        scene.fade_from(start, 1.0 - progress);
        scene.transform_from_x(start, 10.0 * progress);
    }
    if layout.total > layout.shown {
        kit::scroll_affordance(
            scene,
            layout.list,
            layout.first,
            layout.shown,
            layout.total,
            surface,
            colors,
        );
    }
}

fn draw_inbox_row(
    scene: &mut UiScene,
    e: &InboxEntry,
    r: Rect,
    acts: &[(Rect, Act)],
    picked: bool,
    view: &InboxView<'_>,
    colors: ChromeColors,
) {
    let surface = kit::surface_fill(colors);
    let need_color = colors.status_color(Status::AwaitingInput);
    let t2 = tokens::text_secondary(colors.dark);
    if e.group == Group::NeedsYou {
        shape(
            scene,
            r,
            12.0,
            with_alpha(need_color, tokens::NEEDS_ROW_ALPHA),
            NONE,
        );
    }
    if picked || contains(r, view.pointer) {
        shape(scene, r, 12.0, tokens::hover(colors.dark), NONE);
    }
    let status = match e.state {
        "blocked" => Some(Status::AwaitingInput),
        "failed" => Some(Status::Failed),
        _ => None,
    };
    let tile = match e.tile {
        Tile::Program => TileKind::Process(Some(e.program.as_str()).filter(|p| !p.is_empty())),
        Tile::Notice => TileKind::Notice,
        Tile::Problem => TileKind::Problem,
    };
    kit::glyph_tile(
        scene,
        [r[0] + 10.0, r[1] + 10.0],
        TILE,
        tile,
        status,
        surface,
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
        12.0,
        t2,
        false,
    );
    let detail_color = match e.state {
        "failed" => colors.danger,
        _ => t2,
    };
    label(
        scene,
        [text_x, r[1] + 26.0, r[2] - (text_x - r[0]) - 10.0, 16.0],
        &e.detail,
        12.0,
        detail_color,
        false,
    );
    for (j, (rect, act)) in acts.iter().enumerate() {
        let primary =
            j == 0 && e.group == Group::NeedsYou && *act != Act::Show && *act != Act::Clear;
        kit::pill_button(
            scene,
            *rect,
            act.label(),
            if primary {
                kit::ButtonKind::Primary
            } else {
                kit::ButtonKind::Secondary
            },
            kit::ButtonState {
                hot: contains(*rect, view.pointer),
                focused: picked && j == view.act,
                ..kit::ButtonState::default()
            },
            None,
            colors,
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

/// Toasts (K10): a glyph tile, a title, `workspace › tab · message`, and buttons. An agent toast
/// gets Jump (Primary, with the chord on an OnPrimary cap) and Later; the others Dismiss and, with
/// technical detail, Details. The kit lays them out and draws them.
pub(in crate::app) fn draw_popups(
    scene: &mut UiScene,
    popups: &[crate::app::notices::Popup],
    pointer: Point,
    colors: ChromeColors,
    now: std::time::Instant,
    motion: bool,
) {
    use crate::app::motion::{Curve, TOAST};
    for p in popups {
        let start = scene.len();
        let spec = crate::app::kit::ToastSpec {
            kind: p.kind,
            program: &p.program,
            title: &p.title,
            body: &p.body,
            secondary: crate::app::notices::secondary_label(
                p.details.is_some(),
                p.agent_settings.is_some(),
            ),
            jump_chord: p.jump_chord.as_deref(),
        };
        crate::app::kit::toast(
            scene,
            &spec,
            &p.layout,
            crate::app::notices::popup_hot(p, pointer),
            colors,
        );
        // The entry (the design's `tst`): translateY 14 and scale .96 to rest, on the spring,
        // fading in. Settled or with motion off, nothing changes.
        let age = now.saturating_duration_since(p.at);
        if motion && age < TOAST {
            let t = Curve::SPRING.at(age.as_secs_f32() / TOAST.as_secs_f32());
            scene.fade_from(start, t.clamp(0.0, 1.0));
            let centre = [p.rect[0] + p.rect[2] * 0.5, p.rect[1] + p.rect[3] * 0.5];
            scene.transform_from(start, centre, 14.0 * (1.0 - t), 0.96 + 0.04 * t);
        }
    }
}
