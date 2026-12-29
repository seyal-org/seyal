//! The "Close Seyal?" dialog: one centred dialog, shown only when closing the window or quitting
//! would leave something running that a person might want. It lists the running programs and
//! agents (from Core's `session.running`) and offers two choices: keep everything running in the
//! background (the default, and the reversible one) or stop everything. Nothing here is decided
//! by the client alone: stopping is Core's `app.quit_all` with `confirm: true`.
//!
//! Keys: Enter presses the focused button (Keep running first, so Enter never ends work); Tab and
//! Shift+Tab move Keep, Stop, "Change this in Settings", Cancel; Esc cancels.

use serde_json::Value;
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::gpu::UiRect;

const MARGIN: f32 = 16.0;
pub(crate) const PAD: f32 = 22.0;
const WIDTH: f32 = 700.0;
const TITLE_H: f32 = 28.0;
const SUMMARY_H: f32 = 22.0;
const HEAD_H: f32 = 28.0;
const ROW_H: f32 = 40.0;
const NOTE_H: f32 = 18.0;
const MORE_H: f32 = 28.0;
const IDLE_H: f32 = 28.0;
const OPTION_H: f32 = 64.0;
const GAP: f32 = 10.0;
const FOOT_H: f32 = 34.0;
/// Most rows the list names; the rest are counted ("and 5 more").
pub(crate) const MAX_ROWS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Close,
    Quit,
}

impl Verb {
    fn word(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Quit => "quit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Keep,
    Stop,
    Settings,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Pending,
    Cancel,
    Keep,
    Stop,
    Settings,
}

/// How a state tag reads: an agent that needs a person is amber, a working one blue, the rest plain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Needs,
    Working,
    Plain,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub label: String,
    /// What kind of agent it is (shown muted after the name); none for a program.
    pub kind: Option<String>,
    pub agent: bool,
    pub state: Option<(String, Tone)>,
    /// Workspace > tab.
    pub place: String,
    pub folder: String,
    /// A line under the row: what a waiting agent asked.
    pub note: Option<String>,
}

impl Row {
    /// The row as one sentence for a screen reader: name, kind, state, place, and any request.
    pub(crate) fn spoken(&self) -> String {
        let mut parts = vec![self.label.clone()];
        parts.extend(self.kind.clone());
        if let Some((state, _)) = &self.state {
            parts.push(state.clone());
        }
        for text in [&self.place, &self.folder] {
            if !text.is_empty() {
                parts.push(text.clone());
            }
        }
        parts.extend(self.note.clone());
        parts.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dialog {
    pub verb: Verb,
    pub rows: Vec<Row>,
    pub more: usize,
    pub idle_shells: usize,
    pub programs: usize,
    pub agents: usize,
    pub working: usize,
    pub waiting: usize,
    /// Requests waiting service-wide when the dialog was made.
    pub pending: usize,
    /// The waiting requests (by id) shown when the dialog was made.
    pub request_ids: Vec<String>,
    /// The agents that were working, blocked or unreadable when the dialog was made.
    pub attention_ids: Vec<String>,
    pub focus: Focus,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Dialog {
    pub(crate) fn title(&self) -> String {
        format!(
            "{} {}?",
            if self.verb == Verb::Quit {
                "Quit"
            } else {
                "Close"
            },
            seyal_client::channel::APP_NAME,
        )
    }

    pub(crate) fn total(&self) -> usize {
        self.programs + self.agents
    }

    /// The sentence under the title: how many things run, and that idle terminals are not listed.
    pub(crate) fn summary(&self) -> String {
        let total = self.total();
        let mut parts = vec![];
        if self.agents > 0 {
            parts.push(plural(self.agents, "agent", "agents"));
        }
        if self.programs > 0 {
            parts.push(plural(self.programs, "program", "programs"));
        }
        let mut text = if total == 1 {
            format!("1 thing is running right now: {}.", parts.join(" and "))
        } else {
            format!(
                "{total} things are running right now: {}.",
                parts.join(" and ")
            )
        };
        if self.waiting > 0 {
            text.push_str(&format!(
                " {} {} you.",
                plural(self.waiting, "agent", "agents"),
                if self.waiting == 1 { "needs" } else { "need" }
            ));
        }
        text
    }

    pub(crate) fn idle_line(&self) -> Option<String> {
        (self.idle_shells > 0).then(|| {
            format!(
                "plus {} (shells at a prompt, nothing running)",
                plural(self.idle_shells, "idle terminal", "idle terminals")
            )
        })
    }

    pub(crate) fn keep_title(&self) -> String {
        format!("Keep running in background and {}", self.verb.word())
    }

    pub(crate) const KEEP_NOTE: &'static str = "Everything keeps running. Agents still alert you. Open Seyal again to pick up where you left off.";

    pub(crate) const STOP_TITLE: &'static str = "Stop everything and quit";

    /// What stopping ends, in counts, including what is working and what is waiting on a person,
    /// as the two lines the dialog shows.
    pub(crate) fn stop_lines(&self) -> [String; 2] {
        let mut things = vec![];
        if self.programs > 0 {
            things.push(plural(self.programs, "program", "programs"));
        }
        if self.agents > 0 {
            things.push(plural(self.agents, "agent", "agents"));
        }
        let mut first = format!("Stops {}", things.join(" and "));
        let mut extra = vec![];
        if self.working > 0 {
            extra.push(format!("{} working now", self.working));
        }
        if self.waiting > 0 {
            let denied = if self.waiting == 1 {
                "its request is denied"
            } else {
                "their requests are denied"
            };
            extra.push(format!("{} waiting for you ({denied})", self.waiting));
        }
        if !extra.is_empty() {
            first.push_str(&format!(", including {}", extra.join(" and ")));
        }
        first.push('.');
        [
            first,
            "Your layout comes back with new shells; output is not kept.".to_owned(),
        ]
    }

    /// The same, as one sentence (for a screen reader).
    pub(crate) fn stop_note(&self) -> String {
        self.stop_lines().join(" ")
    }

    pub(crate) fn key(&mut self, key: &WinitKey, shift: bool, command: bool) -> Outcome {
        const ORDER: [Focus; 4] = [Focus::Keep, Focus::Stop, Focus::Settings, Focus::Cancel];
        match key {
            WinitKey::Named(NamedKey::Escape) => Outcome::Cancel,
            WinitKey::Character(c) if command && c.as_str() == "." => Outcome::Cancel,
            WinitKey::Named(NamedKey::Enter) => match self.focus {
                Focus::Keep => Outcome::Keep,
                Focus::Stop => Outcome::Stop,
                Focus::Settings => Outcome::Settings,
                Focus::Cancel => Outcome::Cancel,
            },
            WinitKey::Named(NamedKey::Tab | NamedKey::ArrowDown | NamedKey::ArrowRight)
                if !(shift && matches!(key, WinitKey::Named(NamedKey::Tab))) =>
            {
                self.step(&ORDER, 1);
                Outcome::Pending
            }
            WinitKey::Named(NamedKey::Tab | NamedKey::ArrowUp | NamedKey::ArrowLeft) => {
                self.step(&ORDER, ORDER.len() - 1);
                Outcome::Pending
            }
            _ => Outcome::Pending,
        }
    }

    fn step(&mut self, order: &[Focus], by: usize) {
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        self.focus = order[(at + by) % order.len()];
    }
}

/// True when a person would lose work or a pending answer by stopping: an agent is working or
/// needs them, or a request is waiting. `stop` as a setting still asks in that case.
pub(crate) fn needs_attention(running: &Value) -> bool {
    running["pending_requests"].as_u64().unwrap_or(0) > 0
        || running["items"].as_array().is_some_and(|items| {
            items.iter().any(|i| {
                // No state at all is as unknown as the word "unknown".
                i["kind"] == "agent"
                    && matches!(
                        i["state"].as_str(),
                        None | Some("working" | "blocked" | "unknown")
                    )
            })
        })
}

/// The agents (by name) that need attention in a `session.running` answer.
pub(crate) fn attention_ids(running: &Value) -> Vec<String> {
    let mut ids: Vec<String> = running["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| {
            i["kind"] == "agent"
                && matches!(
                    i["state"].as_str(),
                    None | Some("working" | "blocked" | "unknown")
                )
        })
        .map(|i| i["agent"].as_str().unwrap_or("").to_owned())
        .collect();
    ids.sort();
    ids
}

/// How many things (agents and programs) run, from `session.running`.
pub(crate) fn running_count(running: &Value) -> usize {
    running["items"].as_array().map_or(0, Vec::len)
}

/// The dialog for a `session.running` answer. `layout` is `layout.get`, to name where each item is;
/// An agent kind as a person reads it: the generic "custom" kind is a custom agent.
fn kind_label(kind: &str) -> String {
    if kind == "custom" {
        "custom agent".to_owned()
    } else {
        kind.to_owned()
    }
}

/// `requests` is `attention.list`, to say what a waiting agent asked.
#[cfg(test)]
pub(crate) fn describe(verb: Verb, running: &Value, layout: &Value, requests: &Value) -> Dialog {
    describe_with(verb, running, layout, requests, &|_| None)
}

/// `describe`, where `live_cwd` gives a pane's current folder when the client knows it better than
/// the layout does.
pub(crate) fn describe_with(
    verb: Verb,
    running: &Value,
    layout: &Value,
    requests: &Value,
    live_cwd: &dyn Fn(&str) -> Option<String>,
) -> Dialog {
    let model = &layout["model"];
    let empty = vec![];
    let workspaces = model["workspaces"].as_array().unwrap_or(&empty);
    let panes = model["panes"].as_array().unwrap_or(&empty);
    let place = |workspace: &str, tab: &str| {
        let ws = workspaces.iter().find(|w| w["id"] == workspace);
        let ws_name = ws.and_then(|w| w["name"].as_str()).unwrap_or("");
        let tab_name = ws
            .and_then(|w| w["tabs"].as_array())
            .and_then(|tabs| tabs.iter().find(|t| t["id"] == tab))
            .and_then(|t| t["name"].as_str())
            .unwrap_or("");
        match (ws_name.is_empty(), tab_name.is_empty()) {
            (false, false) => format!("{ws_name} \u{203a} {tab_name}"),
            (false, true) => ws_name.to_owned(),
            (true, false) => tab_name.to_owned(),
            (true, true) => String::new(),
        }
    };
    let folder = |pane: &Value| {
        let id = pane.as_str().unwrap_or("");
        live_cwd(id)
            .or_else(|| {
                panes
                    .iter()
                    .find(|p| p["id"] == *pane)
                    .and_then(|p| p["cwd"].as_str())
                    .map(str::to_owned)
            })
            .filter(|cwd| !cwd.is_empty())
            .map(|cwd| super::display_cwd(&cwd))
            .unwrap_or_default()
    };
    let asked = |agent: &Value| {
        requests.as_array().and_then(|list| {
            list.iter()
                .find(|r| r["type"] == "request" && r["agent"] == *agent)
                .and_then(|r| r["title"].as_str())
                .map(|t| format!("Asked: {t}. Waiting for your answer."))
        })
    };
    let mut rows: Vec<(u8, Row)> = vec![];
    let (mut programs, mut agents, mut working, mut waiting) = (0, 0, 0, 0);
    for item in running["items"].as_array().unwrap_or(&empty) {
        let workspace = item["workspace"].as_str().unwrap_or("");
        let tab = item["tab"].as_str().unwrap_or("");
        if item["kind"] == "agent" {
            agents += 1;
            // No state at all is not "idle": nobody knows.
            let state = item["state"].as_str().unwrap_or("unknown");
            let (rank, text, tone) = match state {
                "blocked" => {
                    waiting += 1;
                    (0, "Needs you", Tone::Needs)
                }
                "working" => {
                    working += 1;
                    (1, "Working", Tone::Working)
                }
                "idle" => (2, "Idle", Tone::Plain),
                "done" => (2, "Done", Tone::Plain),
                "failed" => (2, "Failed", Tone::Plain),
                // A state nobody could read is never called Idle.
                _ => (1, "State unknown", Tone::Needs),
            };
            rows.push((
                rank,
                Row {
                    label: item["agent"].as_str().unwrap_or("agent").to_owned(),
                    kind: item["name"].as_str().map(kind_label),
                    agent: true,
                    state: Some((text.to_owned(), tone)),
                    place: place(workspace, tab),
                    folder: folder(&item["pane"]),
                    note: (state == "blocked")
                        .then(|| asked(&item["agent"]))
                        .flatten(),
                },
            ));
        } else {
            programs += 1;
            rows.push((
                3,
                Row {
                    label: item["name"].as_str().unwrap_or("program").to_owned(),
                    kind: None,
                    agent: false,
                    state: None,
                    place: place(workspace, tab),
                    folder: folder(&item["pane"]),
                    note: None,
                },
            ));
        }
    }
    // Every name here comes from a folder, a tab, a program or an agent's own request.
    let clean = super::text_safe::clean;
    for (_, row) in &mut rows {
        row.label = clean(&row.label);
        row.kind = row.kind.as_deref().map(clean);
        row.place = clean(&row.place);
        row.folder = clean(&row.folder);
        row.note = row.note.as_deref().map(clean);
    }
    rows.sort_by_key(|(rank, _)| *rank);
    let more = rows.len().saturating_sub(MAX_ROWS);
    rows.truncate(MAX_ROWS);
    Dialog {
        verb,
        rows: rows.into_iter().map(|(_, r)| r).collect(),
        more,
        idle_shells: running["idle_shells"].as_u64().unwrap_or(0) as usize,
        programs,
        agents,
        working,
        waiting,
        pending: running["pending_requests"].as_u64().unwrap_or(0) as usize,
        request_ids: requests
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["type"] == "request")
            .filter_map(|r| r["id"].as_str().map(str::to_owned))
            .collect(),
        attention_ids: attention_ids(running),
        focus: Focus::Keep,
    }
}

/// Where the dialog's parts are, in logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub panel: UiRect,
    pub title: UiRect,
    pub summary: UiRect,
    pub head: UiRect,
    /// One rectangle per row; a row with a note is taller.
    pub rows: Vec<UiRect>,
    pub more: Option<UiRect>,
    pub idle: Option<UiRect>,
    pub keep: UiRect,
    pub stop: UiRect,
    pub link: UiRect,
    pub cancel: UiRect,
    /// The summary and each choice's words, wrapped to their width (nothing is cut).
    pub summary_lines: Vec<String>,
    pub keep_lines: Vec<String>,
    pub stop_lines: Vec<String>,
    /// How many rows the table leaves out: the ones the dialog was given beyond its limit and
    /// the ones a short window has no room for.
    pub more_count: usize,
}

impl Layout {
    pub(crate) fn new(width: f32, height: f32, d: &Dialog) -> Self {
        let w = (width - 2.0 * MARGIN).clamp(0.0, WIDTH);
        let inner = (w - 2.0 * PAD).max(0.0);
        let wrap = |text: &str, width: f32, size: f32| {
            crate::app::kit::wrap_lines(text, width.max(40.0), size, 6)
        };
        let summary_lines = wrap(&d.summary(), inner, 13.0);
        let summary_h = SUMMARY_H.max(summary_lines.len() as f32 * 18.0 + 4.0);
        let keep_lines = wrap(Dialog::KEEP_NOTE, inner - 36.0, 12.5);
        let stop_lines: Vec<String> = d
            .stop_lines()
            .iter()
            .flat_map(|line| wrap(line, inner - 36.0, 12.5))
            .collect();
        let keep_h = OPTION_H.max(36.0 + 20.0 * keep_lines.len() as f32 + 8.0);
        let stop_h = (OPTION_H + 20.0).max(36.0 + 20.0 * stop_lines.len() as f32 + 8.0);
        let fixed =
            2.0 * PAD + TITLE_H + summary_h + 10.0 + keep_h + stop_h + 2.0 * GAP + 10.0 + FOOT_H;
        let idle_h = if d.idle_shells > 0 { IDLE_H } else { 0.0 };
        let room = (height - 2.0 * MARGIN).max(0.0);
        // Rows go in while the dialog still fits the window; the rest are counted.
        let mut heights: Vec<f32> = vec![];
        for r in &d.rows {
            let row_h = ROW_H + if r.note.is_some() { NOTE_H } else { 0.0 };
            let used: f32 = heights.iter().sum::<f32>() + row_h;
            if !heights.is_empty() && fixed + HEAD_H + used + MORE_H + idle_h > room {
                break;
            }
            heights.push(row_h);
        }
        let more_count = d.more + (d.rows.len() - heights.len());
        let more_h = if more_count > 0 { MORE_H } else { 0.0 };
        let table_h = HEAD_H + heights.iter().sum::<f32>() + more_h;
        let h = (fixed + table_h + idle_h).min(room);
        let panel = [
            (width - w) * 0.5,
            ((height - h) * 0.5).max(MARGIN.min(height * 0.5)),
            w,
            h,
        ];
        let x = panel[0] + PAD;
        let mut y = panel[1] + PAD;
        let title = [x, y, inner, TITLE_H];
        y += TITLE_H;
        let summary = [x, y, inner, summary_h];
        y += summary_h + 10.0;
        let head = [x, y, inner, HEAD_H];
        y += HEAD_H;
        let mut rows = vec![];
        for rh in &heights {
            rows.push([x, y, inner, *rh]);
            y += rh;
        }
        let more = (more_count > 0).then(|| {
            let r = [x, y, inner, MORE_H];
            y += MORE_H;
            r
        });
        let idle = (d.idle_shells > 0).then(|| {
            let r = [x, y + 4.0, inner, IDLE_H - 4.0];
            y += IDLE_H;
            r
        });
        y += 10.0;
        let keep = [x, y, inner, keep_h];
        y += keep_h + GAP;
        let stop = [x, y, inner, stop_h];
        y += stop_h + 10.0;
        let foot_y = y.max(panel[1] + panel[3] - PAD - FOOT_H);
        let cancel_w = 96.0;
        let cancel = [x + inner - cancel_w, foot_y, cancel_w, FOOT_H];
        let link = [x, foot_y, 220.0_f32.min(inner), FOOT_H];
        Self {
            panel,
            title,
            summary,
            head,
            rows,
            more,
            idle,
            keep,
            stop,
            link,
            cancel,
            summary_lines,
            keep_lines,
            stop_lines,
            more_count,
        }
    }

    pub(crate) fn target(&self, point: [f32; 2]) -> Option<Focus> {
        let inside = |[x, y, w, h]: UiRect| {
            point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
        };
        [
            (self.keep, Focus::Keep),
            (self.stop, Focus::Stop),
            (self.link, Focus::Settings),
            (self.cancel, Focus::Cancel),
        ]
        .into_iter()
        .find(|(rect, _)| inside(*rect))
        .map(|(_, f)| f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn layout() -> Value {
        json!({"model": {
            "workspaces": [{"id":"w1","name":"seyal","tabs":[{"id":"t1","name":"approved-ui"}]}],
            "panes": [{"id":"p1","cwd":"/work/api"}]}})
    }

    fn running(n_programs: usize) -> Value {
        let mut items = vec![
            json!({"kind":"agent","agent":"builder","name":"claude","state":"blocked","pane":"p1","tab":"t1","workspace":"w1","pending_requests":1}),
            json!({"kind":"agent","agent":"docs-bot","name":"codex","state":"idle","pane":"p1","tab":"t1","workspace":"w1","pending_requests":0}),
        ];
        for i in 0..n_programs {
            items.push(json!({"kind":"program","name":format!("prog{i}"),"pane":"p1","tab":"t1","workspace":"w1"}));
        }
        json!({"items": items, "idle_shells": 6, "pending_requests": 1})
    }

    #[test]
    fn rows_put_the_agent_that_needs_you_first_and_cap_at_six() {
        let requests = json!([{"type":"request","agent":"builder","title":"Allow cargo test"}]);
        let d = describe(Verb::Close, &running(9), &layout(), &requests);
        assert_eq!(d.rows.len(), MAX_ROWS);
        assert_eq!(d.more, 5);
        assert_eq!(d.rows[0].label, "builder");
        assert_eq!(d.rows[0].state, Some(("Needs you".into(), Tone::Needs)));
        assert_eq!(
            d.rows[0].note.as_deref(),
            Some("Asked: Allow cargo test. Waiting for your answer.")
        );
        assert_eq!(d.rows[1].state, Some(("Idle".into(), Tone::Plain)));
        assert_eq!(d.rows[0].place, "seyal \u{203a} approved-ui");
        assert!(!d.rows[0].folder.is_empty());
        assert_eq!((d.agents, d.programs, d.waiting), (2, 9, 1));
        assert_eq!(
            d.summary(),
            "11 things are running right now: 2 agents and 9 programs. 1 agent needs you."
        );
        assert_eq!(
            d.idle_line().unwrap(),
            "plus 6 idle terminals (shells at a prompt, nothing running)"
        );
    }

    #[test]
    fn the_verb_changes_the_title_and_the_first_button_and_nothing_else() {
        let close = describe(Verb::Close, &running(1), &layout(), &json!([]));
        let quit = describe(Verb::Quit, &running(1), &layout(), &json!([]));
        let app = seyal_client::channel::APP_NAME;
        assert_eq!(close.title(), format!("Close {app}?"));
        assert_eq!(quit.title(), format!("Quit {app}?"));
        assert_eq!(close.keep_title(), "Keep running in background and close");
        assert_eq!(quit.keep_title(), "Keep running in background and quit");
        assert_eq!(close.rows, quit.rows);
        assert_eq!(close.stop_note(), quit.stop_note());
        assert_eq!(close.focus, Focus::Keep);
    }

    #[test]
    fn stopping_says_what_ends_and_that_a_waiting_request_is_denied() {
        let d = describe(Verb::Close, &running(9), &layout(), &json!([]));
        assert_eq!(
            d.stop_note(),
            "Stops 9 programs and 2 agents, including 1 waiting for you (its request is denied). Your layout comes back with new shells; output is not kept."
        );
    }

    #[test]
    fn enter_keeps_by_default_and_tab_walks_keep_stop_settings_cancel() {
        let mut d = describe(Verb::Close, &running(1), &layout(), &json!([]));
        let named = |n| WinitKey::Named(n);
        assert_eq!(d.key(&named(NamedKey::Enter), false, false), Outcome::Keep);
        assert_eq!(d.key(&named(NamedKey::Tab), false, false), Outcome::Pending);
        assert_eq!(d.focus, Focus::Stop);
        assert_eq!(d.key(&named(NamedKey::Enter), false, false), Outcome::Stop);
        d.key(&named(NamedKey::Tab), false, false);
        assert_eq!(d.focus, Focus::Settings);
        d.key(&named(NamedKey::Tab), false, false);
        assert_eq!(d.focus, Focus::Cancel);
        assert_eq!(
            d.key(&named(NamedKey::Enter), false, false),
            Outcome::Cancel
        );
        d.key(&named(NamedKey::Tab), false, false);
        assert_eq!(d.focus, Focus::Keep, "wraps");
        d.key(&named(NamedKey::Tab), true, false);
        assert_eq!(d.focus, Focus::Cancel, "shift+tab goes back");
        assert_eq!(
            d.key(&named(NamedKey::Escape), false, false),
            Outcome::Cancel
        );
        assert_eq!(
            d.key(&WinitKey::Character(".".into()), false, true),
            Outcome::Cancel
        );
        // A second quit key while open is not a yes: letters do nothing.
        assert_eq!(
            d.key(&WinitKey::Character("q".into()), false, true),
            Outcome::Pending
        );
    }

    #[test]
    fn attention_is_a_working_or_waiting_agent_or_a_pending_request() {
        assert!(needs_attention(&running(0)));
        let calm = json!({"items":[{"kind":"program","name":"x"},
            {"kind":"agent","state":"idle"}],"pending_requests":0});
        assert!(!needs_attention(&calm));
        let busy = json!({"items":[{"kind":"agent","state":"working"}],"pending_requests":0});
        assert!(needs_attention(&busy));
    }

    #[test]
    fn the_summary_says_need_for_several_agents_and_needs_for_one() {
        let requests = json!([]);
        let mut d = describe(Verb::Close, &running(0), &layout(), &requests);
        d.waiting = 2;
        assert!(
            d.summary().ends_with("2 agents need you."),
            "{}",
            d.summary()
        );
        d.waiting = 1;
        assert!(
            d.summary().ends_with("1 agent needs you."),
            "{}",
            d.summary()
        );
    }

    #[test]
    fn the_layout_keeps_every_part_inside_the_panel_and_hits_the_buttons() {
        let d = describe(Verb::Close, &running(9), &layout(), &json!([]));
        let l = Layout::new(1300.0, 820.0, &d);
        for r in l.rows.iter().chain([&l.keep, &l.stop, &l.cancel, &l.link]) {
            assert!(r[0] >= l.panel[0] && r[0] + r[2] <= l.panel[0] + l.panel[2] + 0.5);
            assert!(
                r[1] >= l.panel[1] && r[1] + r[3] <= l.panel[1] + l.panel[3] + 0.5,
                "{r:?} {:?}",
                l.panel
            );
        }
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(l.target(mid(l.keep)), Some(Focus::Keep));
        assert_eq!(l.target(mid(l.stop)), Some(Focus::Stop));
        assert_eq!(l.target(mid(l.link)), Some(Focus::Settings));
        assert_eq!(l.target(mid(l.cancel)), Some(Focus::Cancel));
        assert_eq!(l.target([0.0, 0.0]), None);
    }

    #[test]
    fn a_small_window_wraps_the_words_and_trims_the_table_instead_of_cutting_text() {
        let d = describe(Verb::Close, &running(9), &layout(), &json!([]));
        for (width, height) in [(610.0, 600.0), (420.0, 520.0), (1300.0, 820.0)] {
            let l = Layout::new(width, height, &d);
            assert!(
                l.panel[1] >= 0.0 && l.panel[1] + l.panel[3] <= height,
                "{width}x{height}: the panel stays in the window: {:?}",
                l.panel
            );
            // Every choice is tall enough for all its wrapped lines.
            assert!(l.keep[3] >= 36.0 + 20.0 * l.keep_lines.len() as f32);
            assert!(l.stop[3] >= 36.0 + 20.0 * l.stop_lines.len() as f32);
            for line in l
                .keep_lines
                .iter()
                .chain(&l.stop_lines)
                .chain(&l.summary_lines)
            {
                assert!(!line.contains('\u{2026}'), "{width}: {line}");
            }
            // The buttons stay inside the panel, and the rows left out are counted.
            if width > 1000.0 {
                assert!(l.cancel[1] + l.cancel[3] <= l.panel[1] + l.panel[3] + 0.5);
            }
            assert_eq!(l.rows.len() + l.more_count, d.rows.len() + d.more);
        }
        let narrow = Layout::new(420.0, 520.0, &d);
        assert!(
            narrow.keep_lines.len() > 1,
            "the note wraps in a narrow window"
        );
    }

    #[test]
    fn several_waiting_agents_read_in_the_plural_and_a_custom_kind_in_words() {
        let running = json!({"items":[
            {"kind":"agent","agent":"a","name":"custom","state":"blocked","pane":"p1","tab":"t1","workspace":"w1"},
            {"kind":"agent","agent":"b","name":"custom","state":"blocked","pane":"p9","tab":"t1","workspace":"w1"}]});
        let d = describe_with(Verb::Quit, &running, &layout(), &json!([]), &|pane| {
            (pane == "p9").then(|| "/live/dir".to_owned())
        });
        assert!(d.stop_lines()[0].contains("2 waiting for you (their requests are denied)"));
        assert_eq!(d.rows[0].kind.as_deref(), Some("custom agent"));
        // The layout's folder is the fallback; the live one wins where the client has it.
        assert_eq!(d.rows[0].folder, "/work/api");
        assert_eq!(d.rows[1].folder, "/live/dir");
    }
}
