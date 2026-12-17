//! Closing one pane: when it just closes (with an undo toast), when it asks, and what the inline
//! strip says. The rule: a confirmation appears where the object is, only when something would
//! actually be lost, and only once.
//!
//! - A pane with nothing running (a shell at its prompt) closes at once; the undo toast offers
//!   the way back.
//! - A pane running a program (or an agent) asks in ONE strip inside that pane, under its header:
//!   what stops, what keeps running, how to reopen. Keep is the default.
//! - The last pane of a workspace (another one remains) closes the workspace, which cannot be
//!   undone: the strip says so, its red button is never the default and there is no "don't ask
//!   again" for it.
//! - A pane an agent is waiting on says in one line that closing denies the request.
//!
//! Pure decisions and text; the window draws and operates what this returns.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::gpu::UiRect;

/// Everything the decision and the words need to know about one pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Facts {
    pub pane: String,
    pub name: String,
    /// The foreground program (or the agent's kind) when something runs in the pane.
    pub program: Option<String>,
    /// An agent request is waiting on this pane; closing denies it.
    pub waiting_agent: Option<String>,
    pub other_panes: Vec<String>,
    /// How many other panes the tab holds (names may repeat or be missing).
    pub other_count: usize,
    pub tab_name: String,
    pub only_pane_in_tab: bool,
    pub other_tabs: usize,
    pub workspace_name: String,
    /// The pane is the last one of the last tab and another workspace remains: the workspace closes.
    pub closes_workspace: bool,
    pub other_workspaces: Vec<String>,
    pub cwd: Option<String>,
    /// How long a closed pane can be brought back, in seconds (`mux.undo_close_secs`).
    pub undo_secs: u64,
    /// The platform's reopen chord, as text.
    pub reopen_key: String,
}

impl Facts {
    fn running(&self) -> bool {
        self.program.is_some() || self.waiting_agent.is_some()
    }
}

/// What a close does about asking.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Plan {
    /// Close now; `undo` says whether the toast can offer to bring it back.
    Now {
        toast: Toast,
    },
    Ask(Box<Strip>),
}

/// The notice that follows an immediate close.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Toast {
    pub title: String,
    pub body: String,
    pub can_undo: bool,
    pub secs: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Keep,
    Close,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Pending,
    Keep,
    Close,
    Settings,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Strip {
    pub pane: String,
    pub title: String,
    /// The first sentence: what stops.
    pub lead: String,
    /// Labelled rows: ("Keeps running", ...), ("Reopen" or "Undo", ...).
    pub rows: Vec<(String, String)>,
    /// One line when closing denies an agent's waiting request.
    pub request: Option<String>,
    pub close_label: String,
    /// "Don't ask again" is offered (a link to Settings); never for a workspace close.
    pub can_skip: bool,
    /// Closing is not undoable: the red button is never the default and there is no skip link.
    pub irreversible: bool,
    pub focus: Focus,
    pub params: Value,
    /// What the notice says once the close has run.
    pub toast: Toast,
}

/// The name a pane goes by, as its header shows it: the folder it is in ("Home" for the home
/// folder), else its own title, else "Shell".
pub(crate) fn pane_name(cwd: Option<&str>, pane: Option<&Value>) -> String {
    if let Some(cwd) = cwd {
        let home = std::env::var("HOME").unwrap_or_default();
        if !home.is_empty() && cwd.trim_end_matches('/') == home.trim_end_matches('/') {
            return "Home".to_owned();
        }
        if let Some(name) = std::path::Path::new(cwd)
            .file_name()
            .and_then(|n| n.to_str())
        {
            return name.to_owned();
        }
    }
    pane.and_then(|p| p["title"].as_str())
        .filter(|t| !t.is_empty() && *t != "terminal")
        .unwrap_or("Shell")
        .to_owned()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn quoted(name: &str) -> String {
    format!("\u{201c}{name}\u{201d}")
}

/// Decides whether to close now or ask, and builds the words. `confirm_pane` is the setting that
/// turns the strip off for a pane running a program (the link in the strip leads to it).
pub(crate) fn plan(f: &Facts, confirm_pane: bool) -> Plan {
    let params =
        json!({"pane": f.pane, "confirm": true, "close_empty_workspace": f.closes_workspace});
    let ask = f.closes_workspace || (f.running() && (confirm_pane || f.waiting_agent.is_some()));
    if !ask {
        let tab_closes = f.only_pane_in_tab && f.other_tabs > 0;
        let body = match (&f.program, tab_closes) {
            (Some(p), _) => format!(
                "{p} was running here and keeps running for {} seconds; it stops after that.",
                f.undo_secs
            ),
            (None, true) => {
                "The tab closed with it. It was idle at a shell prompt, so nothing was stopped."
                    .to_owned()
            }
            (None, false) => "It was idle at a shell prompt, so nothing was stopped.".to_owned(),
        };
        return Plan::Now {
            toast: Toast {
                title: format!("Closed {}", quoted(&f.name)),
                body,
                // The last pane of a tab takes the tab with it, and a closed tab cannot be reopened.
                can_undo: f.undo_secs > 0 && !tab_closes,
                secs: f.undo_secs,
            },
        };
    }
    let program = f.program.clone().unwrap_or_default();
    let stops = if f.program.is_some() {
        format!("{program} stops")
    } else {
        String::new()
    };
    let (title, lead, close_label) = if f.closes_workspace {
        let lead = if f.program.is_some() {
            format!("This is the last pane of the last tab. The workspace closes and {stops}.")
        } else {
            "This is the last pane of the last tab. The workspace closes.".to_owned()
        };
        (
            format!(
                "Close {} and the workspace {}?",
                quoted(&f.name),
                quoted(&f.workspace_name)
            ),
            lead,
            "Close Workspace".to_owned(),
        )
    } else if f.only_pane_in_tab && f.other_tabs > 0 {
        (
            format!(
                "Close {} and the tab {}?",
                quoted(&f.name),
                quoted(&f.tab_name)
            ),
            format!(
                "This is the only pane in the tab, so the tab closes too.{}",
                if stops.is_empty() {
                    String::new()
                } else {
                    format!(" {stops}.")
                }
            ),
            "Close Pane and Tab".to_owned(),
        )
    } else {
        let lead = match &f.program {
            Some(p) => format!("{p} is running here. Closing the pane stops it."),
            None => "Closing the pane ends its shell.".to_owned(),
        };
        (
            format!("Close {}?", quoted(&f.name)),
            lead,
            "Close pane".to_owned(),
        )
    };
    let mut rows = vec![];
    if f.closes_workspace {
        let names = match f.other_workspaces.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        rows.push((
            "Keeps running".to_owned(),
            format!(
                "Your other {}: {names}.",
                plural(f.other_workspaces.len(), "workspace", "workspaces")
            ),
        ));
        rows.push((
            "Undo".to_owned(),
            "This can\u{2019}t be undone. A closed workspace can\u{2019}t be reopened.".to_owned(),
        ));
    } else if f.only_pane_in_tab && f.other_tabs > 0 {
        rows.push((
            "Keeps running".to_owned(),
            format!(
                "The other {} in this workspace, and every other workspace.",
                plural(f.other_tabs, "tab", "tabs")
            ),
        ));
        rows.push((
            "Reopen".to_owned(),
            "The tab can\u{2019}t be reopened, and closing it ends the pane for good.".to_owned(),
        ));
    } else {
        let others = match f.other_count.max(f.other_panes.len()) {
            0 => "Nothing else in this tab.".to_owned(),
            n => {
                let named = f
                    .other_panes
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if named.is_empty() {
                    format!("The other {} in this tab.", plural(n, "pane", "panes"))
                } else {
                    format!(
                        "The other {} in this tab, including {named}.",
                        plural(n, "pane", "panes")
                    )
                }
            }
        };
        rows.push(("Keeps running".to_owned(), others));
        let secs = f.undo_secs;
        rows.push((
            "Reopen".to_owned(),
            if secs > 0 {
                format!(
                    "{} brings it back for {secs} seconds, then it stops for good.",
                    f.reopen_key
                )
            } else {
                "Undo is off (mux.undo_close_secs is 0): it cannot be brought back.".to_owned()
            },
        ));
    }
    let request = f
        .waiting_agent
        .as_ref()
        .map(|a| format!("Closing also denies the request {a} is waiting on."));
    let toast = if f.closes_workspace {
        Toast {
            title: format!("Closed the workspace {}", quoted(&f.workspace_name)),
            body: "A closed workspace can\u{2019}t be reopened.".to_owned(),
            can_undo: false,
            secs: 6,
        }
    } else {
        Toast {
            title: format!("Closed {}", quoted(&f.name)),
            body: match (&f.program, f.only_pane_in_tab && f.other_tabs > 0) {
                (Some(p), false) => {
                    format!("{p} keeps running for {} seconds, then stops.", f.undo_secs)
                }
                (Some(p), true) => format!("The tab closed with it and {p} stopped."),
                (None, _) => "Its shell ended.".to_owned(),
            },
            can_undo: f.undo_secs > 0 && !(f.only_pane_in_tab && f.other_tabs > 0),
            secs: f.undo_secs,
        }
    };
    Plan::Ask(Box::new(Strip {
        pane: f.pane.clone(),
        title,
        lead,
        rows,
        request,
        close_label,
        can_skip: !f.closes_workspace,
        irreversible: f.closes_workspace,
        focus: Focus::Keep,
        params,
        toast,
    }))
}

impl Strip {
    pub(crate) fn key(&mut self, key: &WinitKey, shift: bool) -> Outcome {
        let order: Vec<Focus> = if self.can_skip {
            vec![Focus::Keep, Focus::Close, Focus::Link]
        } else {
            vec![Focus::Keep, Focus::Close]
        };
        let step = |from: Focus, by: usize| {
            let at = order.iter().position(|f| *f == from).unwrap_or(0);
            order[(at + by) % order.len()]
        };
        match key {
            // Esc is Keep; the strip answers every key, so nothing reaches the terminal.
            WinitKey::Named(NamedKey::Escape) => Outcome::Keep,
            WinitKey::Named(NamedKey::Enter) => match self.focus {
                Focus::Keep => Outcome::Keep,
                Focus::Close => Outcome::Close,
                Focus::Link => Outcome::Settings,
            },
            // Shift+Tab goes backward.
            WinitKey::Named(NamedKey::Tab) if shift => {
                self.focus = step(self.focus, order.len() - 1);
                Outcome::Pending
            }
            WinitKey::Named(NamedKey::Tab | NamedKey::ArrowRight | NamedKey::ArrowDown) => {
                self.focus = step(self.focus, 1);
                Outcome::Pending
            }
            WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => {
                self.focus = step(self.focus, order.len() - 1);
                Outcome::Pending
            }
            _ => Outcome::Pending,
        }
    }
}

/// One wrapped line of the strip's text and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub rect: UiRect,
    pub text: String,
}

/// A labelled row: the label's place and the wrapped body.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowLines {
    pub label: UiRect,
    pub text: String,
    pub body: Vec<Line>,
}

/// Where the strip's parts are: inside a pane's card, under its header, over the top of the
/// terminal (the terminal is not resized and the header stays visible). Text wraps to the pane's
/// width. When the pane is too short for everything, the note goes first, then rows from the
/// bottom, then the request line; the title, the buttons and the link are always inside.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub rect: UiRect,
    pub title: Vec<Line>,
    pub esc: Option<UiRect>,
    pub lead: Vec<Line>,
    pub rows: Vec<RowLines>,
    pub request: Vec<Line>,
    pub keep: UiRect,
    pub close: UiRect,
    pub link: Option<UiRect>,
    /// Shown on the button row's right when the strip has no link and there is room.
    pub no_skip: Option<UiRect>,
    pub note: Option<Line>,
}

const LINE: f32 = 20.0;
const BUTTON_H: f32 = 34.0;
const KEEP_W: f32 = 96.0;
const LINK_W: f32 = 132.0;
const LABEL_W: f32 = 104.0;
const NOTE: &str = "Typing in this pane is paused until you answer.";

/// Words wrapped to `width` pixels at roughly `em` pixels a character; a single word longer than
/// a line is cut. At least one line.
pub(crate) fn wrap(text: &str, width: f32, em: f32) -> Vec<String> {
    let max = ((width / em).floor() as usize).max(4);
    let mut lines: Vec<String> = vec![];
    let mut current = String::new();
    for word in text.split_whitespace() {
        let mut word = word.to_owned();
        while word.chars().count() > max {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            let head: String = word.chars().take(max).collect();
            word = word.chars().skip(max).collect();
            lines.push(head);
        }
        let joined =
            current.chars().count() + usize::from(!current.is_empty()) + word.chars().count();
        if joined > max && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(&word);
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

impl Layout {
    /// `card` is the pane's card, `header` its header: the strip starts under the header.
    pub(crate) fn new(card: UiRect, header: UiRect, strip: &Strip) -> Self {
        let top = header[1] + header[3];
        let avail = (card[1] + card[3] - top).max(0.0);
        let x = card[0] + 20.0;
        let inner = (card[2] - 40.0).max(0.0);
        let right = x + inner;
        let lines_of = |text: &str, width: f32, em: f32| wrap(text, width, em);
        let title = lines_of(&strip.title, (inner - 56.0).max(40.0), 8.0);
        let lead = lines_of(&strip.lead, inner, 6.8);
        // In a narrow pane the label joins its text instead of taking a column.
        let stacked = inner < 260.0;
        let body_w = if stacked {
            inner
        } else {
            inner - LABEL_W - 4.0
        };
        let rows: Vec<(String, String, Vec<String>)> = strip
            .rows
            .iter()
            .map(|(l, b)| {
                if stacked {
                    (
                        String::new(),
                        b.clone(),
                        lines_of(&format!("{l}: {b}"), body_w, 6.8),
                    )
                } else {
                    (l.clone(), b.clone(), lines_of(b, body_w, 6.8))
                }
            })
            .collect();
        let request = strip
            .request
            .as_ref()
            .map(|r| lines_of(r, inner, 6.8))
            .unwrap_or_default();
        let note = lines_of(NOTE, inner, 6.2);
        // The buttons: Keep, then Close beside it when it fits, else under it; the link beside
        // them when there is room, else on its own row.
        let close_w = (strip.close_label.chars().count() as f32 * 8.0 + 36.0)
            .clamp(110.0, 220.0)
            .min(inner.max(60.0));
        let close_beside = KEEP_W + 8.0 + close_w <= inner;
        let first_row_w = if close_beside {
            KEEP_W + 8.0 + close_w
        } else {
            KEEP_W
        };
        let link_beside = strip.can_skip && inner - first_row_w - 16.0 >= LINK_W && close_beside;
        let button_rows = if close_beside { 1.0 } else { 2.0 };
        let link_row = if strip.can_skip && !link_beside {
            1.0
        } else {
            0.0
        };
        let buttons_h =
            button_rows * BUTTON_H + (button_rows - 1.0) * 8.0 + link_row * (LINE + 8.0);
        let title_h = 12.0 + 4.0 + title.len() as f32 * LINE + 8.0;
        let lead_h = lead.len() as f32 * LINE + 4.0;
        let row_h: Vec<f32> = rows.iter().map(|r| r.2.len() as f32 * LINE).collect();
        let request_h = request.len() as f32 * LINE;
        let note_h = if note.len() == 1 { LINE + 6.0 } else { 0.0 };
        let fixed = title_h + buttons_h + 12.0 + 10.0;
        let mut show_note = note_h > 0.0;
        let mut shown_rows = rows.len();
        let mut show_request = !request.is_empty();
        let mut show_lead = true;
        let total = |show_note: bool, shown_rows: usize, show_request: bool, show_lead: bool| {
            fixed
                + if show_lead { lead_h } else { 0.0 }
                + row_h.iter().take(shown_rows).sum::<f32>()
                + if show_request { request_h } else { 0.0 }
                + if show_note { note_h } else { 0.0 }
        };
        while total(show_note, shown_rows, show_request, show_lead) > avail {
            if show_note {
                show_note = false;
            } else if shown_rows > 0 {
                shown_rows -= 1;
            } else if show_request {
                show_request = false;
            } else if show_lead {
                show_lead = false;
            } else {
                break;
            }
        }
        let height = total(show_note, shown_rows, show_request, show_lead).min(avail);
        let rect = [card[0], top, card[2], height];
        let mut y = rect[1] + 12.0;
        let title_lines: Vec<Line> = title
            .iter()
            .map(|t| {
                let l = Line {
                    rect: [x, y, (inner - 56.0).max(0.0), LINE],
                    text: t.clone(),
                };
                y += LINE;
                l
            })
            .collect();
        let esc = (inner >= 120.0).then_some([right - 40.0, rect[1] + 12.0, 40.0, 22.0]);
        y += 12.0;
        let lead_lines: Vec<Line> = if show_lead {
            lead.iter()
                .map(|t| {
                    let l = Line {
                        rect: [x, y, inner, LINE],
                        text: t.clone(),
                    };
                    y += LINE;
                    l
                })
                .collect()
        } else {
            vec![]
        };
        y += 4.0;
        let mut row_out = vec![];
        for (label, text, lines) in rows.iter().take(shown_rows) {
            let label_rect = [x, y, LABEL_W, LINE];
            let body = lines
                .iter()
                .map(|t| {
                    let l = Line {
                        rect: [
                            x + if stacked { 0.0 } else { LABEL_W + 4.0 },
                            y,
                            body_w,
                            LINE,
                        ],
                        text: t.clone(),
                    };
                    y += LINE;
                    l
                })
                .collect();
            row_out.push(RowLines {
                label: label_rect,
                text: label.clone(),
                body,
            });
            let _ = text;
        }
        let request_lines: Vec<Line> = if show_request {
            request
                .iter()
                .map(|t| {
                    let l = Line {
                        rect: [x, y, inner, LINE],
                        text: t.clone(),
                    };
                    y += LINE;
                    l
                })
                .collect()
        } else {
            vec![]
        };
        y += 10.0;
        // Even in a pane too short for the minimum, the buttons stay inside the strip.
        let need = buttons_h;
        let room = (rect[1] + rect[3] - 6.0) - y;
        if room < need {
            y = (rect[1] + rect[3] - 6.0 - need).max(rect[1]);
        }
        let keep = [x, y, KEEP_W.min(inner), BUTTON_H];
        let close = if close_beside {
            [x + KEEP_W + 8.0, y, close_w, BUTTON_H]
        } else {
            [x, y + BUTTON_H + 8.0, close_w, BUTTON_H]
        };
        let button_bottom = close[1] + BUTTON_H;
        let link = strip.can_skip.then_some(if link_beside {
            [right - LINK_W.min(inner), y, LINK_W.min(inner), BUTTON_H]
        } else {
            [x, button_bottom + 8.0, LINK_W.min(inner), LINE]
        });
        let no_skip = (!strip.can_skip && close_beside && inner - first_row_w - 16.0 >= 200.0)
            .then_some([right - 240.0, y, 240.0, BUTTON_H]);
        let blocks_bottom = link
            .map_or(button_bottom, |l| l[1] + l[3])
            .max(button_bottom);
        let note_line = show_note.then(|| Line {
            rect: [x, blocks_bottom + 6.0, inner, LINE],
            text: NOTE.to_owned(),
        });
        Self {
            rect,
            title: title_lines,
            esc,
            lead: lead_lines,
            rows: row_out,
            request: request_lines,
            keep,
            close,
            link,
            no_skip,
            note: note_line,
        }
    }

    pub(crate) fn target(&self, point: [f32; 2]) -> Option<Focus> {
        let inside = |[x, y, w, h]: UiRect| {
            point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
        };
        if inside(self.keep) {
            Some(Focus::Keep)
        } else if inside(self.close) {
            Some(Focus::Close)
        } else if self.link.is_some_and(inside) {
            Some(Focus::Link)
        } else {
            None
        }
    }

    pub(crate) fn contains(&self, point: [f32; 2]) -> bool {
        let [x, y, w, h] = self.rect;
        point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
    }
}

/// The undo notice after an immediate close: how long it stays, paused while the pointer is over it.
#[derive(Clone, Debug)]
pub(crate) struct UndoToast {
    pub toast: Toast,
    pub started: std::time::Instant,
    /// Time already spent paused under the pointer.
    pub paused: std::time::Duration,
    pub paused_at: Option<std::time::Instant>,
}

/// The last stretch in which the toast fades out.
pub(crate) const FADE: std::time::Duration = std::time::Duration::from_millis(500);

impl UndoToast {
    pub(crate) fn new(toast: Toast, now: std::time::Instant) -> Self {
        Self {
            toast,
            started: now,
            paused: std::time::Duration::ZERO,
            paused_at: None,
        }
    }

    /// Time on screen so far, not counting time spent paused.
    pub(crate) fn shown(&self, now: std::time::Instant) -> std::time::Duration {
        let live = self.paused_at.unwrap_or(now);
        live.saturating_duration_since(self.started)
            .saturating_sub(self.paused)
    }

    pub(crate) fn remaining(&self, now: std::time::Instant) -> std::time::Duration {
        std::time::Duration::from_secs(self.toast.secs).saturating_sub(self.shown(now))
    }

    pub(crate) fn expired(&self, now: std::time::Instant) -> bool {
        self.remaining(now).is_zero()
    }

    /// 1.0 until the last half second, then down to 0.0; 1.0 while paused.
    pub(crate) fn opacity(&self, now: std::time::Instant, motion: bool) -> f32 {
        if self.paused_at.is_some() || !motion {
            return 1.0;
        }
        let left = self.remaining(now);
        if left >= FADE {
            1.0
        } else {
            left.as_secs_f32() / FADE.as_secs_f32()
        }
    }

    /// The pointer is over the toast: time stops. Moving off resumes it.
    pub(crate) fn hover(&mut self, over: bool, now: std::time::Instant) {
        match (over, self.paused_at) {
            (true, None) => self.paused_at = Some(now),
            (false, Some(at)) => {
                self.paused += now.saturating_duration_since(at);
                self.paused_at = None;
            }
            _ => {}
        }
    }

    /// When the toast next changes on its own: the start of its fade, then its end.
    pub(crate) fn next_change(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        if self.paused_at.is_some() {
            return None;
        }
        let left = self.remaining(now);
        Some(now + left)
    }
}

/// Where the toast and its buttons are, in the workspace's bottom-left corner.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToastLayout {
    pub rect: UiRect,
    pub undo: Option<UiRect>,
    pub dismiss: UiRect,
}

impl ToastLayout {
    pub(crate) fn new(workspace: UiRect, can_undo: bool) -> Self {
        let w = (workspace[2] - 32.0).clamp(0.0, 420.0);
        let h = 112.0;
        let rect = [
            workspace[0] + 16.0,
            workspace[1] + workspace[3] - 16.0 - h,
            w,
            h,
        ];
        let y = rect[1] + h - 44.0;
        let undo = can_undo.then(|| [rect[0] + 14.0, y, 130.0, 32.0]);
        let dismiss = [
            rect[0] + 14.0 + if can_undo { 130.0 + 8.0 } else { 0.0 },
            y,
            88.0,
            32.0,
        ];
        Self {
            rect,
            undo,
            dismiss,
        }
    }

    pub(crate) fn contains(&self, point: [f32; 2]) -> bool {
        let [x, y, w, h] = self.rect;
        point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
    }

    pub(crate) fn hit(&self, point: [f32; 2]) -> Option<ToastButton> {
        let inside = |[x, y, w, h]: UiRect| {
            point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
        };
        if self.undo.is_some_and(inside) {
            Some(ToastButton::Undo)
        } else if inside(self.dismiss) {
            Some(ToastButton::Dismiss)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastButton {
    Undo,
    Dismiss,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn facts() -> Facts {
        Facts {
            pane: "p1".into(),
            name: "api".into(),
            other_panes: vec!["builder".into(), "web".into(), "core".into()],
            tab_name: "approved-ui".into(),
            other_tabs: 2,
            workspace_name: "scratch".into(),
            undo_secs: 10,
            reopen_key: "Cmd+Shift+T".into(),
            ..Facts::default()
        }
    }

    #[test]
    fn an_idle_pane_closes_at_once_with_an_undo_toast() {
        let Plan::Now { toast } = plan(&facts(), true) else {
            panic!("an idle pane must not ask");
        };
        assert_eq!(toast.title, "Closed \u{201c}api\u{201d}");
        assert!(toast.can_undo);
        assert_eq!(toast.secs, 10);
        assert!(toast.body.contains("idle at a shell prompt"));
    }

    #[test]
    fn a_running_program_asks_in_one_strip_with_keep_first() {
        let f = Facts {
            program: Some("node".into()),
            ..facts()
        };
        let Plan::Ask(s) = plan(&f, true) else {
            panic!("a running pane asks");
        };
        assert_eq!(s.title, "Close \u{201c}api\u{201d}?");
        assert_eq!(s.lead, "node is running here. Closing the pane stops it.");
        assert_eq!(s.focus, Focus::Keep);
        assert!(s.can_skip && !s.irreversible);
        assert_eq!(
            s.rows[0].1,
            "The other 3 panes in this tab, including builder, web."
        );
        assert!(
            s.rows[1]
                .1
                .starts_with("Cmd+Shift+T brings it back for 10 seconds")
        );
        assert_eq!(s.close_label, "Close pane");
        assert!(s.request.is_none());
        assert_eq!(s.params["confirm"], true);
    }

    #[test]
    fn the_setting_off_closes_a_running_pane_at_once_but_never_one_with_a_waiting_request() {
        let f = Facts {
            program: Some("node".into()),
            ..facts()
        };
        assert!(matches!(plan(&f, false), Plan::Now { .. }));
        let waiting = Facts {
            waiting_agent: Some("builder".into()),
            ..f
        };
        let Plan::Ask(s) = plan(&waiting, false) else {
            panic!("a waiting request always asks");
        };
        assert_eq!(
            s.request.as_deref(),
            Some("Closing also denies the request builder is waiting on.")
        );
    }

    #[test]
    fn the_last_pane_of_a_tab_names_the_tab_and_the_workspace_says_it_cannot_be_undone() {
        let tab = Facts {
            program: Some("node".into()),
            only_pane_in_tab: true,
            ..facts()
        };
        let Plan::Ask(s) = plan(&tab, true) else {
            panic!()
        };
        assert_eq!(
            s.title,
            "Close \u{201c}api\u{201d} and the tab \u{201c}approved-ui\u{201d}?"
        );
        assert_eq!(s.close_label, "Close Pane and Tab");
        assert!(s.lead.starts_with("This is the only pane in the tab"));
        let ws = Facts {
            program: Some("tail".into()),
            only_pane_in_tab: true,
            closes_workspace: true,
            other_workspaces: vec!["seyal".into(), "infra".into()],
            ..facts()
        };
        let Plan::Ask(mut s) = plan(&ws, false) else {
            panic!("a workspace close always asks, even with the setting off");
        };
        assert!(s.irreversible && !s.can_skip);
        assert_eq!(s.close_label, "Close Workspace");
        assert_eq!(s.rows[0].1, "Your other 2 workspaces: seyal and infra.");
        assert!(s.rows[1].1.starts_with("This can\u{2019}t be undone."));
        assert_eq!(s.focus, Focus::Keep, "the red button is never the default");
        assert_eq!(s.params["close_empty_workspace"], true);
        // No skip link to reach by Tab: Keep and Close only.
        s.key(&WinitKey::Named(NamedKey::Tab), false);
        s.key(&WinitKey::Named(NamedKey::Tab), false);
        assert_eq!(s.focus, Focus::Keep);
        // An idle last pane of a workspace still asks.
        let idle = Facts {
            program: None,
            ..ws
        };
        assert!(matches!(plan(&idle, true), Plan::Ask(_)));
    }

    #[test]
    fn an_idle_last_pane_of_a_tab_closes_without_an_undo_because_the_tab_cannot_come_back() {
        let f = Facts {
            only_pane_in_tab: true,
            ..facts()
        };
        let Plan::Now { toast } = plan(&f, true) else {
            panic!()
        };
        assert!(!toast.can_undo);
        assert!(toast.body.contains("The tab closed with it"));
    }

    #[test]
    fn keys_are_answered_esc_keeps_and_enter_presses_the_focused_button() {
        let f = Facts {
            program: Some("node".into()),
            ..facts()
        };
        let Plan::Ask(mut s) = plan(&f, true) else {
            panic!()
        };
        let named = |n| WinitKey::Named(n);
        assert_eq!(s.key(&named(NamedKey::Enter), false), Outcome::Keep);
        assert_eq!(s.key(&named(NamedKey::Escape), false), Outcome::Keep);
        assert_eq!(
            s.key(&WinitKey::Character("x".into()), false),
            Outcome::Pending,
            "swallowed"
        );
        s.key(&named(NamedKey::Tab), false);
        assert_eq!(s.focus, Focus::Close);
        assert_eq!(s.key(&named(NamedKey::Enter), false), Outcome::Close);
        s.key(&named(NamedKey::Tab), false);
        assert_eq!(s.focus, Focus::Link);
        assert_eq!(s.key(&named(NamedKey::Enter), false), Outcome::Settings);
    }

    #[test]
    fn the_strip_sits_under_the_header_inside_the_card_and_never_covers_the_header() {
        let f = Facts {
            program: Some("node".into()),
            waiting_agent: Some("builder".into()),
            ..facts()
        };
        let Plan::Ask(s) = plan(&f, true) else {
            panic!()
        };
        let card = [370.0, 120.0, 700.0, 600.0];
        let header = [370.0, 120.0, 700.0, 36.0];
        let l = Layout::new(card, header, &s);
        assert!(l.rect[1] >= header[1] + header[3]);
        assert!(l.rect[1] + l.rect[3] <= card[1] + card[3]);
        for r in [l.keep, l.close] {
            assert!(r[1] + r[3] <= l.rect[1] + l.rect[3] + 0.5, "{r:?}");
        }
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(l.target(mid(l.keep)), Some(Focus::Keep));
        assert_eq!(l.target(mid(l.close)), Some(Focus::Close));
        assert_eq!(l.target(mid(l.link.expect("link"))), Some(Focus::Link));
        assert!(!l.contains([header[0] + 5.0, header[1] + 5.0]));
    }

    #[test]
    fn shift_tab_goes_backward() {
        let f = Facts {
            program: Some("node".into()),
            ..facts()
        };
        let Plan::Ask(mut s) = plan(&f, true) else {
            panic!()
        };
        assert_eq!(s.focus, Focus::Keep);
        s.key(&WinitKey::Named(NamedKey::Tab), true);
        assert_eq!(s.focus, Focus::Link, "backward from Keep wraps to the link");
        s.key(&WinitKey::Named(NamedKey::Tab), true);
        assert_eq!(s.focus, Focus::Close);
    }

    fn inside(outer: UiRect, r: UiRect) -> bool {
        r[0] >= outer[0] - 0.5
            && r[1] >= outer[1] - 0.5
            && r[0] + r[2] <= outer[0] + outer[2] + 0.5
            && r[1] + r[3] <= outer[1] + outer[3] + 0.5
    }

    fn disjoint(a: UiRect, b: UiRect) -> bool {
        a[0] + a[2] <= b[0] + 0.5
            || b[0] + b[2] <= a[0] + 0.5
            || a[1] + a[3] <= b[1] + 0.5
            || b[1] + b[3] <= a[1] + 0.5
    }

    #[test]
    fn the_strip_never_overflows_or_overlaps_at_any_pane_width_or_height() {
        let f = Facts {
            program: Some("node".into()),
            waiting_agent: Some("builder".into()),
            ..facts()
        };
        for f in [
            f.clone(),
            Facts {
                waiting_agent: None,
                ..f.clone()
            },
        ] {
            let Plan::Ask(s) = plan(&f, true) else {
                panic!()
            };
            for width in [150.0, 210.0, 300.0, 420.0, 700.0] {
                for height in [150.0, 200.0, 260.0, 400.0, 600.0] {
                    let card = [100.0, 50.0, width, height];
                    let header = [100.0, 50.0, width, 36.0];
                    let l = Layout::new(card, header, &s);
                    let who = format!("{width}x{height}");
                    assert!(inside(card, l.rect), "{who}: {:?}", l.rect);
                    let mut parts = vec![l.keep, l.close];
                    parts.extend(l.link);
                    parts.extend(l.note.as_ref().map(|n| n.rect));
                    for p in &parts {
                        assert!(inside(l.rect, *p), "{who}: {p:?} outside {:?}", l.rect);
                    }
                    for (i, a) in parts.iter().enumerate() {
                        for b in &parts[i + 1..] {
                            assert!(disjoint(*a, *b), "{who}: {a:?} overlaps {b:?}");
                        }
                    }
                    // Buttons are always reachable: nothing of the text sits on them.
                    let text: Vec<UiRect> = l
                        .title
                        .iter()
                        .chain(&l.lead)
                        .chain(&l.request)
                        .map(|t| t.rect)
                        .chain(l.rows.iter().flat_map(|r| r.body.iter().map(|b| b.rect)))
                        .collect();
                    if height >= 260.0 {
                        for t in &text {
                            for b in [l.keep, l.close] {
                                assert!(disjoint(*t, b), "{who}: text {t:?} over button {b:?}");
                            }
                            assert!(inside(l.rect, *t), "{who}: text {t:?} outside");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wrapping_keeps_words_and_cuts_only_what_cannot_fit() {
        assert_eq!(wrap("one two three", 70.0, 7.0), vec!["one two", "three"]);
        assert_eq!(wrap("", 70.0, 7.0), vec![String::new()]);
        assert!(wrap("a-very-long-unbroken-word", 40.0, 8.0).len() > 1);
    }

    #[test]
    fn the_undo_toast_runs_its_time_pauses_on_hover_and_fades_at_the_end() {
        let t0 = Instant::now();
        let toast = Toast {
            title: "Closed".into(),
            body: String::new(),
            can_undo: true,
            secs: 10,
        };
        let mut u = UndoToast::new(toast, t0);
        assert_eq!(u.remaining(t0), Duration::from_secs(10));
        assert_eq!(u.opacity(t0 + Duration::from_secs(5), true), 1.0);
        let fading = u.opacity(t0 + Duration::from_millis(9_750), true);
        assert!(fading > 0.0 && fading < 1.0, "{fading}");
        assert_eq!(
            u.opacity(t0 + Duration::from_millis(9_750), false),
            1.0,
            "reduced motion: no fade"
        );
        // Hover at 4 s for 30 s: nothing is lost.
        u.hover(true, t0 + Duration::from_secs(4));
        assert_eq!(
            u.remaining(t0 + Duration::from_secs(34)),
            Duration::from_secs(6)
        );
        assert!(
            u.next_change(t0 + Duration::from_secs(20)).is_none(),
            "paused: no wake"
        );
        u.hover(false, t0 + Duration::from_secs(34));
        assert_eq!(
            u.remaining(t0 + Duration::from_secs(34)),
            Duration::from_secs(6)
        );
        assert!(!u.expired(t0 + Duration::from_secs(39)));
        assert!(u.expired(t0 + Duration::from_secs(40)));
    }

    #[test]
    fn the_toast_buttons_are_found_and_undo_is_absent_when_it_cannot_be_offered() {
        let ws = [370.0, 60.0, 900.0, 700.0];
        let with = ToastLayout::new(ws, true);
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(
            with.hit(mid(with.undo.expect("undo"))),
            Some(ToastButton::Undo)
        );
        assert_eq!(with.hit(mid(with.dismiss)), Some(ToastButton::Dismiss));
        let without = ToastLayout::new(ws, false);
        assert!(without.undo.is_none());
        assert!(without.contains(mid(without.dismiss)));
    }
}
