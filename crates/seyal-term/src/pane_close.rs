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
    pub(crate) fn key(&mut self, key: &WinitKey) -> Outcome {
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

    pub(crate) fn height(&self) -> f32 {
        let mut h = 44.0 + 22.0 + 22.0 * self.rows.len() as f32 + 10.0 + 34.0 + 12.0;
        if self.request.is_some() {
            h += 22.0;
        }
        h + 22.0
    }
}

/// Where the strip's parts are: inside a pane's card, under its header, over the top of the
/// terminal (the terminal is not resized and the header stays visible).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub rect: UiRect,
    pub title: UiRect,
    pub esc: UiRect,
    pub lead: UiRect,
    pub rows: Vec<UiRect>,
    pub request: Option<UiRect>,
    pub keep: UiRect,
    pub close: UiRect,
    pub link: Option<UiRect>,
    pub note: UiRect,
}

impl Layout {
    /// `card` is the pane's card, `header` its header: the strip starts under the header.
    pub(crate) fn new(card: UiRect, header: UiRect, strip: &Strip) -> Self {
        let top = header[1] + header[3];
        let h = strip.height().min((card[1] + card[3] - top).max(0.0));
        let rect = [card[0], top, card[2], h];
        let x = rect[0] + 20.0;
        let inner = (rect[2] - 40.0).max(0.0);
        let mut y = rect[1] + 12.0;
        let title = [x, y, (inner - 60.0).max(0.0), 24.0];
        let esc = [rect[0] + rect[2] - 20.0 - 40.0, y + 1.0, 40.0, 22.0];
        y += 32.0;
        let lead = [x, y, inner, 22.0];
        y += 22.0;
        let rows = strip
            .rows
            .iter()
            .map(|_| {
                let r = [x, y, inner, 22.0];
                y += 22.0;
                r
            })
            .collect();
        let request = strip.request.as_ref().map(|_| {
            let r = [x, y, inner, 22.0];
            y += 22.0;
            r
        });
        y += 10.0;
        let keep = [x, y, 96.0, 34.0];
        let close_w = (strip.close_label.chars().count() as f32 * 8.0 + 36.0).clamp(110.0, 220.0);
        let close = [x + 96.0 + 8.0, y, close_w, 34.0];
        let link = strip
            .can_skip
            .then(|| [rect[0] + rect[2] - 20.0 - 220.0, y, 220.0, 34.0]);
        let note = [x, y + 34.0 + 6.0, inner, 20.0];
        Self {
            rect,
            title,
            esc,
            lead,
            rows,
            request,
            keep,
            close,
            link,
            note,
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
        s.key(&WinitKey::Named(NamedKey::Tab));
        s.key(&WinitKey::Named(NamedKey::Tab));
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
        assert_eq!(s.key(&named(NamedKey::Enter)), Outcome::Keep);
        assert_eq!(s.key(&named(NamedKey::Escape)), Outcome::Keep);
        assert_eq!(
            s.key(&WinitKey::Character("x".into())),
            Outcome::Pending,
            "swallowed"
        );
        s.key(&named(NamedKey::Tab));
        assert_eq!(s.focus, Focus::Close);
        assert_eq!(s.key(&named(NamedKey::Enter)), Outcome::Close);
        s.key(&named(NamedKey::Tab));
        assert_eq!(s.focus, Focus::Link);
        assert_eq!(s.key(&named(NamedKey::Enter)), Outcome::Settings);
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
        for r in [l.keep, l.close, l.note]
            .into_iter()
            .chain(l.rows.iter().copied())
        {
            assert!(r[1] + r[3] <= l.rect[1] + l.rect[3] + 0.5, "{r:?}");
        }
        let mid = |r: UiRect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(l.target(mid(l.keep)), Some(Focus::Keep));
        assert_eq!(l.target(mid(l.close)), Some(Focus::Close));
        assert_eq!(l.target(mid(l.link.expect("link"))), Some(Focus::Link));
        assert!(!l.contains([header[0] + 5.0, header[1] + 5.0]));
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
