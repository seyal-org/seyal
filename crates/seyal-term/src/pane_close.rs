//! Closing one pane: when it just closes (with an undo toast), when it asks, and what the inline
//! strip says. The rule: a confirmation appears where the object is, only when something would
//! actually be lost, and only once.
//!
//! - A pane with nothing running (a shell at its prompt) closes at once and says nothing: the
//!   pane is gone, and Reopen Closed Pane stays in the Edit menu.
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
    /// Every name and program that came from outside, made safe to show (see `text_safe`).
    /// The ids stay as they are: they are only ever sent back to Core.
    fn sanitized(&self) -> Self {
        let clean = super::text_safe::clean;
        let mut f = self.clone();
        f.name = clean(&f.name);
        f.program = f.program.as_deref().map(clean);
        f.waiting_agent = f.waiting_agent.as_deref().map(clean);
        f.other_panes = f.other_panes.iter().map(|n| clean(n)).collect();
        f.tab_name = clean(&f.tab_name);
        f.workspace_name = clean(&f.workspace_name);
        f.other_workspaces = f.other_workspaces.iter().map(|n| clean(n)).collect();
        f.cwd = f.cwd.as_deref().map(clean);
        f
    }

    fn running(&self) -> bool {
        self.program.is_some() || self.waiting_agent.is_some()
    }
}

/// What a close does about asking.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Plan {
    /// Close now. A toast follows only when a program was running in the pane: it says what keeps
    /// running and offers Undo. An idle shell closes silently.
    Now {
        toast: Option<Toast>,
    },
    Ask(Box<Strip>),
}

/// The notice that follows an immediate close.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Toast {
    pub title: String,
    pub body: String,
    pub can_undo: bool,
    /// The pane this notice is about: Undo reopens the most recently closed pane, which must be it.
    pub pane: String,
    pub secs: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Keep,
    Close,
    /// The "Don't ask again" box.
    Remember,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Pending,
    Keep,
    Close,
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
    /// The "Don't ask again" box is offered; never for a workspace close.
    pub can_skip: bool,
    /// The box is ticked: closing also turns `confirm.pane` off. Cancel saves nothing.
    pub dont_ask: bool,
    /// Closing is not undoable: the red button is never the default and there is no skip box.
    pub irreversible: bool,
    pub focus: Focus,
    pub params: Value,
    /// The action the red button runs: `pane.close` for a close, anything else for a generic
    /// question that targets this pane.
    pub action: String,
    /// What the notice says once the close has run (none for a generic action).
    pub toast: Option<Toast>,
    /// The program that runs in the pane, for the dialog's tile.
    pub program: Option<String>,
    /// The way back, shown as a keycap: set when the pane can be reopened.
    pub hint: Option<UndoHint>,
    /// What the safe button says; Cancel for a close.
    pub keep_text: Option<String>,
    /// When the dialog opened, for its entry motion.
    pub opened: std::time::Instant,
}

/// "Reopen with <chord> within <secs> seconds".
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UndoHint {
    pub chord: String,
    pub secs: u64,
}

/// The name a pane goes by in words about it: the title its header shows (the one the person
/// gave it), else the name of the agent in it, else the folder it is in ("Home" for the home
/// folder), else "Shell".
pub(crate) fn display_name(cwd: Option<&str>, pane: Option<&Value>, agent: Option<&str>) -> String {
    // A folder or title can carry characters that reorder or hide text; none reach the strip.
    super::text_safe::clean(&raw_pane_name(cwd, pane, agent))
}

/// [`display_name`] for a pane with no agent in it.
pub(crate) fn pane_name(cwd: Option<&str>, pane: Option<&Value>) -> String {
    display_name(cwd, pane, None)
}

fn raw_pane_name(cwd: Option<&str>, pane: Option<&Value>, agent: Option<&str>) -> String {
    let titled = pane
        .and_then(|p| p["title_override"].as_str())
        .filter(|t| !t.is_empty());
    if let Some(title) = titled {
        return title.to_owned();
    }
    if let Some(agent) = agent.filter(|a| !a.is_empty()) {
        return agent.to_owned();
    }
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

/// The notice after a close, in words that are true of what Core does: it keeps the pane's shell
/// (and a program running in it) for `mux.undo_close_secs` seconds, and the pane can be reopened
/// in that time, with its tab if that closed with it. A pane with nothing running gets none: the result
/// is already visible.
fn closed_toast(f: &Facts) -> Option<Toast> {
    let program = f.program.as_deref()?;
    let tab_closes = f.only_pane_in_tab && f.other_tabs > 0;
    let secs = f.undo_secs;
    if secs == 0 {
        return None;
    }
    let body = if tab_closes {
        format!("The tab closed with it. {program} keeps running for {secs} s, then ends.")
    } else {
        format!("{program} keeps running for {secs} s, then ends.")
    };
    Some(Toast {
        title: format!("{} closed", f.name),
        body,
        can_undo: true,
        pane: f.pane.clone(),
        secs,
    })
}

/// Decides whether to close now or ask, and builds the words. `confirm_pane` is the setting that
/// turns the strip off for a pane running a program (the box in the strip sets it).
pub(crate) fn plan(facts: &Facts, confirm_pane: bool) -> Plan {
    let f = &facts.sanitized();
    let params =
        json!({"pane": f.pane, "confirm": true, "close_empty_workspace": f.closes_workspace});
    let ask = f.closes_workspace || (f.running() && (confirm_pane || f.waiting_agent.is_some()));
    if !ask {
        return Plan::Now {
            toast: closed_toast(f),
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
            "Close Pane".to_owned(),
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
            "The tab and its pane come back together while the shell is kept.".to_owned(),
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
            if secs > 0 && f.reopen_key.is_empty() {
                format!("You can reopen it for {secs} seconds, then it stops for good.")
            } else if secs > 0 {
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
        Some(Toast {
            title: format!("Closed the workspace {}", quoted(&f.workspace_name)),
            body: "A closed workspace can\u{2019}t be reopened.".to_owned(),
            can_undo: false,
            pane: f.pane.clone(),
            secs: 6,
        })
    } else {
        closed_toast(f)
    };
    Plan::Ask(Box::new(Strip {
        pane: f.pane.clone(),
        title,
        lead,
        rows,
        request,
        close_label,
        can_skip: !f.closes_workspace,
        dont_ask: false,
        irreversible: f.closes_workspace,
        focus: Focus::Keep,
        params,
        action: "pane.close".to_owned(),
        toast,
        program: f.program.clone(),
        hint: (!f.closes_workspace && f.undo_secs > 0 && !f.reopen_key.is_empty()).then(|| {
            UndoHint {
                chord: f.reopen_key.clone(),
                secs: f.undo_secs,
            }
        }),
        keep_text: None,
        opened: std::time::Instant::now(),
    }))
}

impl Strip {
    /// The safe button's label.
    pub(crate) fn keep_label(&self) -> String {
        self.keep_text
            .clone()
            .unwrap_or_else(|| "Cancel".to_owned())
    }

    /// Ticks or clears "Don't ask again"; the dialog stays open.
    pub(crate) fn toggle_remember(&mut self) -> Outcome {
        self.dont_ask = !self.dont_ask;
        Outcome::Pending
    }

    pub(crate) fn key(&mut self, key: &WinitKey, shift: bool) -> Outcome {
        let order: Vec<Focus> = if self.can_skip {
            vec![Focus::Keep, Focus::Close, Focus::Remember]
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
                Focus::Remember => self.toggle_remember(),
            },
            WinitKey::Named(NamedKey::Space) if self.focus == Focus::Remember => {
                self.toggle_remember()
            }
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

/// One wrapped line of the dialog's text and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub rect: UiRect,
    pub text: String,
}

/// The undo hint: "Reopen with [chord] within N seconds", the cap drawn between the two parts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HintLine {
    pub rect: UiRect,
    pub before: String,
    pub chord: String,
    /// What follows the cap on the first line.
    pub after: String,
    /// What did not fit beside the cap: wrapped under it, full width, so no text is cut.
    pub more: Vec<Line>,
}

/// The words of `after` that fit in `first` points, and the rest wrapped to `width`.
fn split_hint(after: &str, first: f32, width: f32) -> (String, Vec<String>) {
    let words: Vec<&str> = after.split_whitespace().collect();
    let mut taken = 0;
    let mut line = String::new();
    for word in &words {
        let next = if line.is_empty() {
            (*word).to_owned()
        } else {
            format!("{line} {word}")
        };
        if super::kit::text_width(&next, 12.5) > first {
            break;
        }
        line = next;
        taken += 1;
    }
    let rest = words[taken..].join(" ");
    let more = if rest.is_empty() {
        vec![]
    } else {
        wrapped(&rest, width, 12.5, 8)
    };
    (line, more)
}

/// Where the close dialog's parts are: a centred panel over the whole window, with a scrim behind.
///
/// The panel is 380 points wide (less in a narrow window), its content padded 20: a process tile,
/// the title, what stops, one line per labelled fact, the undo hint and the buttons. Cancel is
/// the focused default; the red button closes. The panel's height follows its text, and the
/// window is never covered by anything the layout cannot place inside the panel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    /// The scrim: the whole window.
    pub scrim: UiRect,
    pub rect: UiRect,
    pub tile: UiRect,
    pub title: Vec<Line>,
    pub lead: Vec<Line>,
    /// "Keeps running", "Reopen" and the like, one wrapped block per fact.
    pub details: Vec<Line>,
    pub request: Vec<Line>,
    pub hint: Option<HintLine>,
    pub keep: UiRect,
    pub close: UiRect,
    /// The "Don't ask again" box and its label.
    pub remember: Option<UiRect>,
    pub keep_label: String,
    pub close_label: String,
}

pub(crate) const DIALOG_WIDTH: f32 = 380.0;
const PAD: f32 = 20.0;
const TILE: f32 = super::icon_metrics::TILE_DIALOG;
const TITLE_LINE: f32 = 20.0;
const TEXT_LINE: f32 = 18.0;
const BUTTON_H: f32 = 30.0;
pub(crate) const REMEMBER_LABEL: &str = "Don\u{2019}t ask again";

fn wrapped(text: &str, width: f32, size: f32, lines: usize) -> Vec<String> {
    let rows = super::kit::wrap_lines(text, width, size, lines);
    if rows.is_empty() {
        vec![String::new()]
    } else {
        rows
    }
}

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
    /// `window` is the window's content area; the panel is centred in it, a little above the
    /// middle. `reopen` is the formatted reopen chord for the hint.
    pub(crate) fn new(window: UiRect, strip: &Strip) -> Self {
        let width = DIALOG_WIDTH.min((window[2] - 32.0).max(120.0));
        let inner = width - 2.0 * PAD;
        let title = wrapped(&strip.title, inner, 14.0, 3);
        let lead = wrapped(&strip.lead, inner, 12.5, 5);
        let request = strip
            .request
            .as_ref()
            .map(|r| wrapped(r, inner, 12.5, 3))
            .unwrap_or_default();
        // With the keycap hint, the Reopen fact would say the same thing twice.
        let details: Vec<Vec<String>> = strip
            .rows
            .iter()
            .filter(|(label, _)| strip.hint.is_none() || label != "Reopen")
            .map(|(label, body)| wrapped(&format!("{label}: {body}"), inner, 12.5, 4))
            .collect();
        let keep_w = super::kit::button_width(&strip.keep_label(), None, false);
        let close_w =
            super::kit::button_width(&strip.close_label, None, false).min(inner - keep_w - 8.0);
        // The box, its gap and the words.
        let box_w = super::kit::text_width(REMEMBER_LABEL, 12.0) + 24.0;
        let box_beside = strip.can_skip && box_w + 12.0 + keep_w + 8.0 + close_w <= inner;
        let box_below = strip.can_skip && !box_beside;

        let mut height = PAD + TILE + 10.0 + title.len() as f32 * TITLE_LINE + 4.0;
        height += lead.len() as f32 * TEXT_LINE;
        height += request.len() as f32 * TEXT_LINE;
        height += details
            .iter()
            .map(|d| d.len() as f32 * TEXT_LINE)
            .sum::<f32>();
        let hint_text = strip.hint.as_ref().map(|h| {
            let after = if h.secs > 0 {
                format!("within {} seconds. The program is not restored.", h.secs)
            } else {
                "to bring the pane back.".to_owned()
            };
            let first = inner
                - (super::kit::text_width("Reopen with", 12.5) + 6.0)
                - super::kit::keycap_width(&h.chord)
                - 6.0;
            split_hint(&after, first, inner)
        });
        if let Some((_, more)) = &hint_text {
            height += TEXT_LINE + 4.0 + more.len() as f32 * TEXT_LINE;
        }
        height += 16.0 + BUTTON_H + PAD;
        if box_below {
            height += BUTTON_H - 6.0;
        }
        let height = height.min((window[3] - 32.0).max(120.0));
        let x = window[0] + (window[2] - width) * 0.5;
        // A little above the middle, as the mockup's -110 margin sits.
        let y = (window[1] + (window[3] - height) * 0.5 - 20.0)
            .max(window[1] + 16.0)
            .min(window[1] + window[3] - height);
        let rect = [x, y, width, height];
        let (left, mut cursor) = (x + PAD, y + PAD);
        let tile = [left, cursor, TILE, TILE];
        cursor += TILE + 10.0;
        let put = |rows: &[String], line: f32, cursor: &mut f32| -> Vec<Line> {
            rows.iter()
                .map(|t| {
                    let l = Line {
                        rect: [left, *cursor, inner, line],
                        text: t.clone(),
                    };
                    *cursor += line;
                    l
                })
                .collect()
        };
        let title_lines = put(&title, TITLE_LINE, &mut cursor);
        cursor += 4.0;
        let lead_lines = put(&lead, TEXT_LINE, &mut cursor);
        let request_lines = put(&request, TEXT_LINE, &mut cursor);
        let mut detail_lines = vec![];
        for d in &details {
            detail_lines.extend(put(d, TEXT_LINE, &mut cursor));
        }
        let hint = strip
            .hint
            .as_ref()
            .zip(hint_text)
            .map(|(h, (after, more))| {
                cursor += 4.0;
                let rect = [left, cursor, inner, TEXT_LINE];
                cursor += TEXT_LINE;
                let more = put(&more, TEXT_LINE, &mut cursor);
                HintLine {
                    rect,
                    before: "Reopen with".to_owned(),
                    chord: h.chord.clone(),
                    after,
                    more,
                }
            });
        cursor += 16.0;
        let right = x + width - PAD;
        let close = [right - close_w, cursor, close_w, BUTTON_H];
        let keep = [close[0] - 8.0 - keep_w, cursor, keep_w, BUTTON_H];
        let remember = if box_beside {
            Some([left, cursor, box_w, BUTTON_H])
        } else if box_below {
            Some([left, cursor + BUTTON_H + 6.0, box_w, BUTTON_H - 6.0])
        } else {
            None
        };
        Self {
            scrim: window,
            rect,
            tile,
            title: title_lines,
            lead: lead_lines,
            details: detail_lines,
            request: request_lines,
            hint,
            keep,
            close,
            remember,
            keep_label: strip.keep_label(),
            close_label: strip.close_label.clone(),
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
        } else if self.remember.is_some_and(inside) {
            Some(Focus::Remember)
        } else {
            None
        }
    }

    /// The panel itself (the scrim around it answers as a click outside).
    pub(crate) fn contains(&self, point: [f32; 2]) -> bool {
        let [x, y, w, h] = self.rect;
        point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
    }
}

/// The undo notice after a close. It runs on the wall clock from the moment the close was
/// asked for, which is never later than Core's own start of the undo window (close time plus
/// `mux.undo_close_secs`), so Undo is never offered after Core has let the pane go. It does not
/// pause under the pointer: Core's window does not either.
#[derive(Clone, Debug)]
pub(crate) struct UndoToast {
    pub toast: Toast,
    /// The history revision and service generation for a saved-layout deletion.
    pub edit: Option<(u64, u64)>,
    pub started: std::time::Instant,
    /// When Dismiss was pressed: the toast slides out for [`EXIT`] and is then gone.
    pub dismissed: Option<std::time::Instant>,
}

/// The toast's entry (the design's `tst`: 14 pt up and a fade, on the spring) and exit (`tout`:
/// 8 pt down and a fade).
pub(crate) const ENTER: std::time::Duration = std::time::Duration::from_millis(500);
pub(crate) const EXIT: std::time::Duration = std::time::Duration::from_millis(200);

/// The last stretch in which the toast fades out.
pub(crate) const FADE: std::time::Duration = std::time::Duration::from_millis(500);

impl UndoToast {
    /// `started` is when the close was requested.
    pub(crate) fn new(toast: Toast, started: std::time::Instant) -> Self {
        Self {
            toast,
            edit: None,
            started,
            dismissed: None,
        }
    }

    /// True while the toast slides in or out, so frames are needed.
    pub(crate) fn animating(&self, now: std::time::Instant) -> bool {
        self.dismissed.is_some() || now.saturating_duration_since(self.started) < ENTER
    }

    /// The opacity factor and the downward offset in points of the entry or exit at `now`
    /// (`(1.0, 0.0)` without motion or at rest).
    pub(crate) fn slide(&self, now: std::time::Instant, motion: bool) -> (f32, f32) {
        use super::motion::Curve;
        if !motion {
            return (1.0, 0.0);
        }
        if let Some(at) = self.dismissed {
            let q = Curve::EASE_OUT
                .at(now.saturating_duration_since(at).as_secs_f32() / EXIT.as_secs_f32());
            return (1.0 - q, 8.0 * q);
        }
        let p = Curve::SPRING
            .at(now.saturating_duration_since(self.started).as_secs_f32() / ENTER.as_secs_f32());
        (p.clamp(0.0, 1.0), 14.0 * (1.0 - p))
    }

    pub(crate) fn remaining(&self, now: std::time::Instant) -> std::time::Duration {
        std::time::Duration::from_secs(self.toast.secs)
            .saturating_sub(now.saturating_duration_since(self.started))
    }

    pub(crate) fn expired(&self, now: std::time::Instant) -> bool {
        self.remaining(now).is_zero()
            || self
                .dismissed
                .is_some_and(|at| now.saturating_duration_since(at) >= EXIT)
    }

    /// 1.0 until the last half second, then down to 0.0 (always 1.0 without motion).
    pub(crate) fn opacity(&self, now: std::time::Instant, motion: bool) -> f32 {
        if !motion {
            return 1.0;
        }
        let left = self.remaining(now);
        if left >= FADE {
            1.0
        } else {
            left.as_secs_f32() / FADE.as_secs_f32()
        }
    }

    /// When the toast next changes on its own: its end.
    pub(crate) fn next_change(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        Some(now + self.remaining(now))
    }
}

/// Undo-toast tile: the same 26 pt prominent tile as the inbox and other toasts.
pub(crate) const TOAST_TILE: f32 = super::icon_metrics::TILE_PROMINENT;
const TOAST_PAD: f32 = 13.0;
/// Gap between the undo-toast tile and the title, kept from the previous 30 pt layout.
const TOAST_TEXT_GAP: f32 = 11.0;
/// Title and buttons start after the pad, tile and gap.
pub(crate) const TOAST_TEXT_X: f32 = TOAST_PAD + TOAST_TILE + TOAST_TEXT_GAP;
const TOAST_RIGHT_INSET: f32 = 14.0;

/// Where the toast and its buttons are, in the workspace's bottom-left corner.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToastLayout {
    pub rect: UiRect,
    pub undo: Option<UiRect>,
    pub dismiss: UiRect,
    pub body: Vec<String>,
    /// The reopen chord the Undo button shows, formatted for the platform.
    pub undo_chord: Option<String>,
}

impl ToastLayout {
    pub(crate) fn new(workspace: UiRect, can_undo: bool, body: &str, chord: Option<&str>) -> Self {
        let w = (workspace[2] - 32.0).clamp(0.0, 360.0);
        // The message wraps: the reopen key and the seconds are never cut off.
        let body_lines = wrap(body, (w - TOAST_TEXT_X - TOAST_RIGHT_INSET).max(40.0), 6.2);
        let h = 13.0 + 18.0 + body_lines.len().max(1) as f32 * 16.0 + 10.0 + 30.0 + 13.0;
        let rect = [
            workspace[0] + 16.0,
            workspace[1] + workspace[3] - 16.0 - h,
            w,
            h,
        ];
        let y = rect[1] + h - 13.0 - 30.0;
        let dismiss_w = super::kit::button_width("Dismiss", None, false);
        let chord = chord.filter(|chord| {
            can_undo
                && super::kit::button_width("Undo", Some(chord), false)
                    + dismiss_w
                    + 8.0
                    + TOAST_TEXT_X
                    + TOAST_RIGHT_INSET
                    <= w
        });
        let undo_w = super::kit::button_width("Undo", chord, false);
        let undo = can_undo.then(|| [rect[0] + TOAST_TEXT_X, y, undo_w, 30.0]);
        let dismiss = [
            rect[0] + TOAST_TEXT_X + if can_undo { undo_w + 8.0 } else { 0.0 },
            y,
            dismiss_w,
            30.0,
        ];
        Self {
            rect,
            undo,
            dismiss,
            body: body_lines,
            undo_chord: chord.map(str::to_owned),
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
    fn an_idle_pane_closes_at_once_and_says_nothing() {
        let Plan::Now { toast } = plan(&facts(), true) else {
            panic!("an idle pane must not ask");
        };
        assert_eq!(toast, None);
    }

    #[test]
    fn closing_a_running_pane_without_asking_gives_one_undo_toast_that_names_what_keeps_running() {
        let f = Facts {
            program: Some("npm test".into()),
            name: "build".into(),
            ..facts()
        };
        let Plan::Now { toast } = plan(&f, false) else {
            panic!("the setting is off, so it closes at once");
        };
        let toast = toast.expect("a running program is worth a notice");
        assert_eq!(toast.title, "build closed");
        assert_eq!(toast.body, "npm test keeps running for 10 s, then ends.");
        assert!(toast.can_undo);
        assert_eq!(toast.secs, 10);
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
        assert_eq!(s.close_label, "Close Pane");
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
    fn a_running_last_pane_of_a_tab_closes_with_an_undo_that_brings_the_tab_back() {
        let f = Facts {
            only_pane_in_tab: true,
            program: Some("node".into()),
            ..facts()
        };
        let Plan::Now { toast } = plan(&f, false) else {
            panic!()
        };
        let toast = toast.expect("a running program is worth a notice");
        assert!(toast.can_undo);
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
        assert_eq!(s.focus, Focus::Remember);
        assert_eq!(s.key(&named(NamedKey::Enter), false), Outcome::Pending);
        assert!(s.dont_ask);
        assert_eq!(s.key(&named(NamedKey::Space), false), Outcome::Pending);
        assert!(!s.dont_ask);
    }

    #[test]
    fn the_dialog_is_centred_380_wide_over_a_scrim_and_its_buttons_are_found() {
        let f = Facts {
            program: Some("node".into()),
            waiting_agent: Some("builder".into()),
            reopen_key: "\u{21e7}\u{2318}T".into(),
            ..facts()
        };
        let Plan::Ask(s) = plan(&f, true) else {
            panic!()
        };
        let window = [0.0, 0.0, 1180.0, 740.0];
        let l = Layout::new(window, &s);
        assert_eq!(l.scrim, window);
        assert_eq!(l.rect[2], 380.0);
        let centre = l.rect[0] + l.rect[2] / 2.0;
        assert!((centre - 590.0).abs() < 0.5, "centred: {centre}");
        assert!(l.rect[1] > 0.0 && l.rect[1] + l.rect[3] < 740.0);
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(l.target(mid(l.keep)), Some(Focus::Keep));
        assert_eq!(l.target(mid(l.close)), Some(Focus::Close));
        assert_eq!(
            l.target(mid(l.remember.expect("box"))),
            Some(Focus::Remember)
        );
        assert!(!l.contains([5.0, 5.0]), "the scrim is not the dialog");
        assert_eq!(l.keep_label, "Cancel");
        assert_eq!(l.close_label, "Close Pane");
        let hint = l.hint.expect("the undo hint");
        assert_eq!(hint.chord, "\u{21e7}\u{2318}T");
    }

    #[test]
    fn the_undo_hint_wraps_whole_instead_of_being_cut() {
        let f = Facts {
            program: Some("node".into()),
            ..facts()
        };
        let Plan::Ask(s) = plan(&f, true) else {
            panic!()
        };
        for width in [260.0, 360.0, 420.0, 700.0] {
            let l = Layout::new([0.0, 0.0, width, 800.0], &s);
            let hint = l.hint.expect("the undo hint");
            let mut text = hint.after.clone();
            for line in &hint.more {
                text.push(' ');
                text.push_str(&line.text);
            }
            assert_eq!(
                text.split_whitespace().collect::<Vec<_>>().join(" "),
                "within 10 seconds. The program is not restored.",
                "{width}: every word is kept"
            );
            assert!(!text.contains('\u{2026}'));
            assert!(
                l.close[1] >= hint.more.last().map_or(hint.rect[1], |m| m.rect[1]),
                "the buttons stay under the text"
            );
        }
        // At the usual width the sentence needs a second line.
        let l = Layout::new([0.0, 0.0, 1180.0, 740.0], &s);
        assert!(!l.hint.expect("hint").more.is_empty());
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
        assert_eq!(
            s.focus,
            Focus::Remember,
            "backward from Keep wraps to the box"
        );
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
    fn the_dialog_never_overflows_or_overlaps_at_any_window_size() {
        let f = Facts {
            program: Some("node".into()),
            waiting_agent: Some("builder".into()),
            ..facts()
        };
        let workspace = Facts {
            closes_workspace: true,
            other_workspaces: vec!["infra".into()],
            workspace_name: "scratch".into(),
            ..f.clone()
        };
        for f in [
            f.clone(),
            Facts {
                waiting_agent: None,
                ..f.clone()
            },
            workspace,
        ] {
            let Plan::Ask(s) = plan(&f, true) else {
                panic!()
            };
            for width in [360.0, 420.0, 700.0, 1400.0] {
                for height in [520.0, 800.0] {
                    let window = [0.0, 0.0, width, height];
                    let l = Layout::new(window, &s);
                    let who = format!("{width}x{height}");
                    assert!(inside(window, l.rect), "{who}: {:?}", l.rect);
                    let mut parts: Vec<(&str, UiRect)> =
                        vec![("tile", l.tile), ("keep", l.keep), ("close", l.close)];
                    parts.extend(l.remember.map(|r| ("remember", r)));
                    parts.extend(l.hint.as_ref().map(|h| ("hint", h.rect)));
                    parts.extend(
                        l.hint
                            .iter()
                            .flat_map(|h| h.more.iter().map(|m| ("hint-more", m.rect))),
                    );
                    for t in l
                        .title
                        .iter()
                        .chain(&l.lead)
                        .chain(&l.request)
                        .chain(&l.details)
                    {
                        parts.push(("text", t.rect));
                    }
                    for (name, p) in &parts {
                        assert!(
                            inside(l.rect, *p),
                            "{who}: {name} {p:?} outside {:?}",
                            l.rect
                        );
                    }
                    for (i, (an, a)) in parts.iter().enumerate() {
                        for (bn, b) in &parts[i + 1..] {
                            assert!(disjoint(*a, *b), "{who}: {an} {a:?} overlaps {bn} {b:?}");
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
    fn the_undo_toast_follows_the_wall_clock_and_never_outlives_cores_window() {
        let t0 = Instant::now();
        let toast = Toast {
            title: "Closed".into(),
            body: String::new(),
            can_undo: true,
            pane: "p1".into(),
            secs: 10,
        };
        let u = UndoToast::new(toast, t0);
        assert_eq!(u.remaining(t0), Duration::from_secs(10));
        assert_eq!(u.opacity(t0 + Duration::from_secs(5), true), 1.0);
        let fading = u.opacity(t0 + Duration::from_millis(9_750), true);
        assert!(fading > 0.0 && fading < 1.0, "{fading}");
        assert_eq!(
            u.opacity(t0 + Duration::from_millis(9_750), false),
            1.0,
            "reduced motion: no fade"
        );
        // Nothing the pointer does stops the clock: at 34 s it is long gone.
        assert!(u.expired(t0 + Duration::from_secs(10)));
        assert!(u.expired(t0 + Duration::from_secs(34)));
        assert_eq!(
            u.next_change(t0 + Duration::from_secs(4)),
            Some(t0 + Duration::from_secs(10))
        );
    }

    #[test]
    fn the_toast_buttons_are_found_and_undo_is_absent_when_it_cannot_be_offered() {
        let ws = [370.0, 60.0, 900.0, 700.0];
        let with = ToastLayout::new(ws, true, "", Some("Ctrl+G P"));
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(
            with.hit(mid(with.undo.expect("undo"))),
            Some(ToastButton::Undo)
        );
        assert_eq!(with.hit(mid(with.dismiss)), Some(ToastButton::Dismiss));
        let without = ToastLayout::new(ws, false, "", None);
        assert!(without.undo.is_none());
        assert!(without.contains(mid(without.dismiss)));
    }

    #[test]
    fn the_strip_names_a_pane_by_its_title_then_its_agent_then_its_folder() {
        let titled = json!({"id": "p1", "title": "terminal", "title_override": "review"});
        let plain = json!({"id": "p2", "title": "terminal"});
        // An agent pane whose folder is called something else: the folder is not its name.
        assert_eq!(
            display_name(Some("/work/payments-api"), Some(&titled), Some("bob")),
            "review"
        );
        assert_eq!(
            display_name(Some("/work/payments-api"), Some(&plain), Some("bob")),
            "bob"
        );
        assert_eq!(
            display_name(Some("/work/payments-api"), Some(&plain), None),
            "payments-api"
        );
        assert_eq!(display_name(None, Some(&plain), None), "Shell");
        assert_eq!(
            display_name(Some("/a/\u{202e}x"), Some(&titled), None),
            "review",
            "titles are cleaned too"
        );
    }
}
