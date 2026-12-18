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
    /// The pane this notice is about: Undo reopens the most recently closed pane, which must be it.
    pub pane: String,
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
    /// The action the red button runs: `pane.close` for a close, anything else for a generic
    /// question that targets this pane.
    pub action: String,
    /// What the notice says once the close has run (none for a generic action).
    pub toast: Option<Toast>,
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
/// in that time unless its tab closed with it.
fn closed_toast(f: &Facts) -> Toast {
    let tab_closes = f.only_pane_in_tab && f.other_tabs > 0;
    let secs = f.undo_secs;
    let can_undo = secs > 0 && !tab_closes;
    let state = match &f.program {
        Some(p) if tab_closes => format!("{p} was running here and stops within {secs} seconds."),
        Some(p) => format!("{p} keeps running for {secs} seconds, then stops."),
        None => "It was idle at a shell prompt, so nothing was stopped.".to_owned(),
    };
    let body = if tab_closes {
        format!("The tab closed with it, so it can\u{2019}t be reopened. {state}")
    } else if can_undo {
        format!("{state} Reopen with {} for {secs} seconds.", f.reopen_key)
    } else {
        format!("{state} Undo is off, so it can\u{2019}t be reopened.")
    };
    Toast {
        title: format!("Closed {}", quoted(&f.name)),
        body,
        can_undo,
        pane: f.pane.clone(),
        secs,
    }
}

/// Decides whether to close now or ask, and builds the words. `confirm_pane` is the setting that
/// turns the strip off for a pane running a program (the link in the strip leads to it).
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
            pane: f.pane.clone(),
            secs: 6,
        }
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
        irreversible: f.closes_workspace,
        focus: Focus::Keep,
        params,
        action: "pane.close".to_owned(),
        toast: Some(toast),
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
/// terminal (the terminal is not resized and the header stays visible).
///
/// The buttons come first and always fit inside the pane: full labels and the link when there is
/// room, then short labels, then icon-only buttons side by side. Text is added above them only
/// while every line of a block fits without touching anything; the title must fit for any other
/// text to show (the strip then reads as just its buttons, and the full words are still the
/// accessibility labels).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub rect: UiRect,
    pub title: Vec<Line>,
    pub esc: Option<UiRect>,
    /// The warning marker left of the title (a ring with "!"), when the pane is wide enough.
    pub icon: Option<UiRect>,
    pub lead: Vec<Line>,
    pub rows: Vec<RowLines>,
    pub request: Vec<Line>,
    pub keep: UiRect,
    pub close: UiRect,
    pub link: Option<UiRect>,
    /// Shown on the button row's right when the strip has no link and there is room.
    pub no_skip: Option<UiRect>,
    pub note: Option<Line>,
    /// What the two buttons say ("Keep \u{21b5}" and the close label, shorter or just a glyph
    /// when the pane is narrow) and the type size and left inset to draw them with.
    pub keep_label: String,
    pub close_label: String,
    pub button_font: f32,
    pub button_inset: f32,
}

const LINE: f32 = 20.0;
const BUTTON_H: f32 = 34.0;
const KEEP_W: f32 = 96.0;
const LINK_W: f32 = 132.0;
/// The link with its "opens Settings" hint, when there is room for both.
const LINK_FULL_W: f32 = 232.0;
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

/// One arrangement of the buttons (and link) at the origin, and its size.
struct Buttons {
    keep: UiRect,
    close: UiRect,
    link: Option<UiRect>,
    no_skip: Option<UiRect>,
    keep_label: String,
    close_label: String,
    font: f32,
    inset: f32,
    height: f32,
}

fn arrange(strip: &Strip, x: f32, inner: f32, mode: u8, room: f32) -> Buttons {
    let right = x + inner;
    let (keep_label, close_label, font, inset) = match mode {
        0 => (
            "Keep  \u{21b5}".to_owned(),
            strip.close_label.clone(),
            14.0,
            14.0,
        ),
        1 => ("Keep".to_owned(), "Close".to_owned(), 12.0, 8.0),
        // One line: the question at the left, the two words at the right.
        3 => ("Keep".to_owned(), strip.close_label.clone(), 13.0, 12.0),
        _ => ("\u{21b5}".to_owned(), "\u{d7}".to_owned(), 14.0, 0.0),
    };
    let h = if mode == 2 && inner < 44.0 {
        // Stacked glyph buttons share the room.
        BUTTON_H.min(((room - 4.0) / 2.0).max(14.0))
    } else if mode >= 2 {
        BUTTON_H.min(room.max(16.0))
    } else {
        BUTTON_H
    };
    let want_keep = match mode {
        0 => KEEP_W,
        1 => 56.0,
        3 => 64.0,
        _ => 0.0,
    };
    let want_close = match mode {
        0 => (strip.close_label.chars().count() as f32 * 8.0 + 36.0).clamp(110.0, 220.0),
        1 => 64.0,
        3 => (strip.close_label.chars().count() as f32 * 8.0 + 28.0).clamp(88.0, 180.0),
        _ => 0.0,
    };
    let beside = mode >= 2 || want_keep + 8.0 + want_close <= inner;
    let (keep, close, first_row_w);
    let mut icon_inset = inset;
    if mode == 3 {
        // Right-aligned at the origin row.
        close = [right - want_close, 0.0, want_close, h];
        keep = [close[0] - 8.0 - want_keep, 0.0, want_keep, h];
        first_row_w = want_keep + 8.0 + want_close;
    } else if mode == 2 && inner < 44.0 {
        // Too narrow for two glyph buttons side by side: one above the other, each centred.
        icon_inset = 0.0;
        keep = [x, 0.0, inner, h];
        close = [x, h + 4.0, inner, h];
        first_row_w = inner;
    } else if mode >= 2 {
        // Icon-only: two halves of the width, side by side.
        let half = ((inner - 4.0) / 2.0).max(1.0);
        icon_inset = 0.0;
        keep = [x, 0.0, half, h];
        close = [x + half + 4.0, 0.0, half, h];
        first_row_w = inner;
    } else if beside {
        keep = [x, 0.0, want_keep, h];
        close = [x + want_keep + 8.0, 0.0, want_close, h];
        first_row_w = want_keep + 8.0 + want_close;
    } else {
        keep = [x, 0.0, want_keep.min(inner), h];
        close = [x, h + 8.0, want_close.min(inner), h];
        first_row_w = want_keep;
    }
    let mut height = close[1] + h;
    let link_fits = mode == 0 && strip.can_skip;
    let link_beside = link_fits && beside && inner - first_row_w - 16.0 >= LINK_W;
    let link_w = if inner - first_row_w - 16.0 >= LINK_FULL_W {
        LINK_FULL_W
    } else {
        LINK_W
    };
    let link = link_fits.then(|| {
        if link_beside {
            [right - link_w, 0.0, link_w, h]
        } else {
            height += 8.0 + LINE;
            [x, close[1] + h + 8.0, LINK_W.min(inner), LINE]
        }
    });
    let no_skip = (mode == 0 && !strip.can_skip && beside && inner - first_row_w - 16.0 >= 200.0)
        .then_some([right - 240.0, 0.0, 240.0, h]);
    Buttons {
        keep,
        close,
        link,
        no_skip,
        keep_label,
        close_label,
        font,
        inset: icon_inset,
        height,
    }
}

fn shift(r: UiRect, dy: f32) -> UiRect {
    [r[0], r[1] + dy, r[2], r[3]]
}

impl Layout {
    /// `card` is the pane's card, `header` its header: the strip starts under the header.
    pub(crate) fn new(card: UiRect, header: UiRect, strip: &Strip) -> Self {
        let top = header[1] + header[3];
        let avail = (card[1] + card[3] - top).max(0.0);
        let narrow = card[2] < 260.0;
        let pad = if narrow { 8.0 } else { 20.0 };
        let x = card[0] + pad;
        let inner = (card[2] - 2.0 * pad).max(1.0);
        let (top_pad, bottom_pad, gap) = if avail < 120.0 {
            (6.0, 6.0, 6.0)
        } else {
            (12.0, 12.0, 10.0)
        };
        // The richest button arrangement that fits the height.
        let mut buttons = arrange(strip, x, inner, 0, avail);
        // Wide but short: the question and both words on one line, never just symbols.
        let line_mode =
            inner >= 300.0 && buttons.height + top_pad + bottom_pad > avail && avail >= 30.0;
        if line_mode {
            buttons = arrange(strip, x, inner, 3, avail - top_pad - bottom_pad);
        }
        for mode in 1..=2 {
            if line_mode {
                break;
            }
            // Short labels need 64 px; below that only glyphs fit.
            let too_narrow = mode == 1 && inner < 64.0;
            if too_narrow || buttons.height + top_pad + bottom_pad > avail {
                buttons = arrange(strip, x, inner, mode, avail - top_pad - bottom_pad);
            }
        }
        if inner < 64.0 && buttons.keep_label != "\u{21b5}" {
            buttons = arrange(strip, x, inner, 2, avail - top_pad - bottom_pad);
        }
        let esc_ok = inner >= 200.0;
        let icon_ok = inner >= 240.0;
        let icon_w = if icon_ok { 28.0 } else { 0.0 };
        let title_w = if esc_ok { inner - 56.0 } else { inner } - icon_w;
        let title_w = if line_mode {
            (buttons.keep[0] - x - 12.0).max(40.0)
        } else {
            title_w
        };
        let title = wrap(&strip.title, title_w.max(40.0), 8.0);
        let lead = wrap(&strip.lead, inner, 6.8);
        let stacked = inner < 240.0;
        let body_w = if stacked {
            inner
        } else {
            inner - LABEL_W - 4.0
        };
        let rows: Vec<(String, Vec<String>)> = strip
            .rows
            .iter()
            .map(|(l, b)| {
                if stacked {
                    (String::new(), wrap(&format!("{l}: {b}"), body_w, 6.8))
                } else {
                    (l.clone(), wrap(b, body_w, 6.8))
                }
            })
            .collect();
        let request = strip
            .request
            .as_ref()
            .map(|r| wrap(r, inner, 6.8))
            .unwrap_or_default();
        let note = wrap(NOTE, inner, 6.2);
        // Add text blocks above the buttons while each fits whole.
        let mut budget = avail - top_pad - bottom_pad - buttons.height - gap;
        let title_h = title.len() as f32 * LINE + 8.0;
        // Words need room: in a pane narrower than about 110 px the strip is just its buttons.
        let show_title = !line_mode && inner >= 90.0 && title.len() <= 3 && title_h <= budget;
        let (mut show_lead, mut show_request, mut shown_rows) = (false, false, 0usize);
        if show_title {
            budget -= title_h;
            let lead_h = lead.len() as f32 * LINE + 4.0;
            if lead_h <= budget {
                show_lead = true;
                budget -= lead_h;
                let req_h = request.len() as f32 * LINE;
                if !request.is_empty() && req_h <= budget {
                    show_request = true;
                    budget -= req_h;
                }
                for (_, lines) in &rows {
                    let h = lines.len() as f32 * LINE;
                    if h <= budget {
                        shown_rows += 1;
                        budget -= h;
                    } else {
                        break;
                    }
                }
            }
        }
        let note_h = LINE + 6.0;
        let show_note = show_lead && note.len() == 1 && note_h <= budget;
        // Place everything top-down.
        let mut y = top + top_pad;
        let mut title_lines = vec![];
        if show_title {
            for t in &title {
                title_lines.push(Line {
                    rect: [x + icon_w, y, title_w.max(0.0), LINE],
                    text: t.clone(),
                });
                y += LINE;
            }
            y += 8.0;
        }
        if line_mode {
            // The question sits on the buttons' row, centred on it (cut with "…" if long).
            title_lines.push(Line {
                rect: [x, y + (buttons.keep[3] - LINE) / 2.0, title_w, LINE],
                text: strip.title.clone(),
            });
        }
        let icon = (show_title && icon_ok).then_some([x, top + top_pad + 1.0, 20.0, 20.0]);
        let esc = (show_title && esc_ok).then_some([x + inner - 40.0, top + top_pad, 40.0, 22.0]);
        let mut lead_lines = vec![];
        if show_lead {
            for t in &lead {
                lead_lines.push(Line {
                    rect: [x, y, inner, LINE],
                    text: t.clone(),
                });
                y += LINE;
            }
            y += 4.0;
        }
        let mut row_out = vec![];
        for (label, lines) in rows.iter().take(shown_rows) {
            let body_x = if stacked { x } else { x + LABEL_W + 4.0 };
            let (first, label_text) = (y, label.clone());
            let body = lines
                .iter()
                .map(|t| {
                    let l = Line {
                        rect: [body_x, y, body_w, LINE],
                        text: t.clone(),
                    };
                    y += LINE;
                    l
                })
                .collect();
            row_out.push(RowLines {
                label: [x, first, if stacked { 0.0 } else { LABEL_W }, LINE],
                text: label_text,
                body,
            });
        }
        let mut request_lines = vec![];
        if show_request {
            for t in &request {
                request_lines.push(Line {
                    rect: [x, y, inner, LINE],
                    text: t.clone(),
                });
                y += LINE;
            }
        }
        if show_title {
            y += gap;
        }
        let keep = shift(buttons.keep, y);
        let close = shift(buttons.close, y);
        let link = buttons.link.map(|r| shift(r, y));
        let no_skip = buttons.no_skip.map(|r| shift(r, y));
        let mut end = y + buttons.height;
        let note_line = show_note.then(|| Line {
            rect: [x, end + 6.0, inner, LINE],
            text: NOTE.to_owned(),
        });
        if note_line.is_some() {
            end += note_h;
        }
        let rect = [card[0], top, card[2], (end + bottom_pad - top).min(avail)];
        Self {
            rect,
            title: title_lines,
            esc,
            icon,
            lead: lead_lines,
            rows: row_out,
            request: request_lines,
            keep,
            close,
            link,
            no_skip,
            note: note_line,
            keep_label: buttons.keep_label,
            close_label: buttons.close_label,
            button_font: buttons.font,
            button_inset: buttons.inset,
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

/// The undo notice after a close. It runs on the wall clock from the moment the close was
/// asked for, which is never later than Core's own start of the undo window (close time plus
/// `mux.undo_close_secs`), so Undo is never offered after Core has let the pane go. It does not
/// pause under the pointer: Core's window does not either.
#[derive(Clone, Debug)]
pub(crate) struct UndoToast {
    pub toast: Toast,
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

/// Where the toast and its buttons are, in the workspace's bottom-left corner.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToastLayout {
    pub rect: UiRect,
    pub undo: Option<UiRect>,
    pub dismiss: UiRect,
    pub body: Vec<String>,
}

impl ToastLayout {
    pub(crate) fn new(workspace: UiRect, can_undo: bool, body: &str) -> Self {
        let w = (workspace[2] - 32.0).clamp(0.0, 420.0);
        // The message wraps: the reopen key and the seconds are never cut off.
        let body_lines = wrap(body, (w - 32.0).max(40.0), 6.2);
        let h = 92.0 + body_lines.len().max(1) as f32 * 16.0;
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
            body: body_lines,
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
            for width in [
                45.0, 60.0, 90.0, 120.0, 150.0, 210.0, 260.0, 300.0, 420.0, 700.0,
            ] {
                for height in [80.0, 100.0, 140.0, 200.0, 260.0, 400.0, 600.0] {
                    let card = [100.0, 50.0, width, height];
                    let header = [100.0, 50.0, width, 36.0];
                    let l = Layout::new(card, header, &s);
                    let who = format!("{width}x{height}");
                    assert!(inside(card, l.rect), "{who}: {:?}", l.rect);
                    assert!(l.rect[1] >= header[1] + header[3] - 0.5, "{who}: header");
                    let mut parts: Vec<(&str, UiRect)> = vec![("keep", l.keep), ("close", l.close)];
                    for (name, r) in [
                        ("icon", l.icon),
                        ("link", l.link),
                        ("no_skip", l.no_skip),
                        ("esc", l.esc),
                        ("note", l.note.as_ref().map(|n| n.rect)),
                    ] {
                        parts.extend(r.map(|r| (name, r)));
                    }
                    for t in l.title.iter().chain(&l.lead).chain(&l.request) {
                        parts.push(("text", t.rect));
                    }
                    for r in &l.rows {
                        if r.label[2] > 0.0 {
                            parts.push(("label", r.label));
                        }
                        parts.extend(r.body.iter().map(|b| ("body", b.rect)));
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
                    for (name, b) in [("keep", l.keep), ("close", l.close)] {
                        assert!(b[2] >= 8.0 && b[3] >= 14.0, "{who}: {name} too small {b:?}");
                    }
                    assert!(
                        !l.keep_label.is_empty() && !l.close_label.is_empty(),
                        "{who}"
                    );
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
        let with = ToastLayout::new(ws, true, "");
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(
            with.hit(mid(with.undo.expect("undo"))),
            Some(ToastButton::Undo)
        );
        assert_eq!(with.hit(mid(with.dismiss)), Some(ToastButton::Dismiss));
        let without = ToastLayout::new(ws, false, "");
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
