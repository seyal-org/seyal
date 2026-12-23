//! Notices: what Seyal tells the person outside a card, and where each one goes. `ui.toasts`
//! decides whether anything pops up. Errors are kept for the notification centre, so a quiet
//! setting never loses one; action feedback and agent news are not (an agent's own row is the
//! centre's record of it). Pure logic: the window only draws what this returns.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::app::kit::{self, ToastKind};

/// How long action feedback stays on screen.
pub(super) const CONFIRMATION_SECS: u64 = 4;
/// How long news that an agent finished stays on screen (`ui.toasts = all`).
pub(super) const FINISHED_SECS: u64 = 10;
/// Notices kept for the centre; the oldest drop first.
const KEEP: usize = 50;
/// How long a waiting toast is kept whatever the agent list says: that list may be a read that
/// started before the toast's news.
const SETTLE_GRACE: Duration = Duration::from_secs(2);
/// Pop-ups drawn at once; the rest wait in the centre.
pub(super) const MAX_POPUPS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    All,
    Important,
    Off,
}

impl Mode {
    /// An unknown value falls back to the documented default.
    pub(super) fn parse(value: Option<&str>) -> Self {
        match value {
            Some("all") => Self::All,
            Some("off") => Self::Off,
            _ => Self::Important,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    /// Feedback for something the person just did (a copy, a key with nothing to do). Shows
    /// briefly under `important` and `all`, repeats merge, and it never reaches the centre, its
    /// count or the unseen mark.
    Transient,
    /// Something failed and a person should know.
    Error,
    /// News about an agent (see [`News`]). Not in the centre: the agent's own row is.
    Attention,
}

/// What an agent's toast says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum News {
    /// The agent waits for the person. Stays until dismissed or until it no longer waits.
    Request,
    /// The agent finished a turn or exited. Shown for `ui.toasts = all`, and it fades.
    Finished,
    /// The agent failed. Stays until dismissed.
    Failed,
}

#[derive(Clone, Debug)]
pub(super) struct Notice {
    pub id: u64,
    pub level: Level,
    pub text: String,
    /// Technical detail (an action name and error code): behind a disclosure, never the headline.
    pub detail: Option<String>,
    pub at: Instant,
    /// The pop-up was dismissed (the notice stays in the centre until cleared).
    pub popup_dismissed: bool,
    /// The person has looked at it in the centre or dismissed it.
    pub seen: bool,
    pub details_open: bool,
    /// For `Level::Attention`: who, where and what.
    pub who: Option<Who>,
    /// How many identical transient notices this one stands for.
    pub count: u32,
}

/// The agent an agent toast is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Who {
    pub agent: String,
    /// The program whose glyph tile the toast carries.
    pub program: String,
    pub workspace: String,
    pub tab: String,
    pub news: News,
}

#[derive(Default)]
pub(super) struct Notices {
    items: VecDeque<Notice>,
    next: u64,
}

impl Notices {
    pub(super) fn push(
        &mut self,
        level: Level,
        text: &str,
        detail: Option<String>,
        now: Instant,
    ) -> u64 {
        if level == Level::Transient {
            // The same feedback again is one notice, counted, kept up for another while.
            if let Some(last) = self.items.back_mut()
                && last.level == Level::Transient
                && last.text == text
            {
                last.count += 1;
                last.at = now;
                last.popup_dismissed = false;
                return last.id;
            }
            // Feedback that has faded is gone for good.
            self.items.retain(|n| {
                n.level != Level::Transient
                    || now.saturating_duration_since(n.at) < Duration::from_secs(CONFIRMATION_SECS)
            });
        }
        self.next += 1;
        let id = self.next;
        self.items.push_back(Notice {
            id,
            level,
            text: text.to_owned(),
            detail,
            at: now,
            popup_dismissed: false,
            // Feedback is never news for the badge.
            seen: level == Level::Transient,
            details_open: false,
            who: None,
            count: 1,
        });
        while self.items.len() > KEEP {
            self.items.pop_front();
        }
        id
    }

    /// A toast for an agent (`who.news` says why). One toast per agent: a newer report replaces
    /// the older one.
    pub(super) fn push_attention(&mut self, who: Who, text: &str, now: Instant) -> u64 {
        self.items.retain(|n| {
            !(n.level == Level::Attention && n.who.as_ref().map(|w| &w.agent) == Some(&who.agent))
        });
        let id = self.push(Level::Attention, text, None, now);
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id) {
            n.who = Some(who);
            // Seen once the person looks at it; it never counts as a notice of its own.
            n.seen = true;
        }
        id
    }

    /// Drops the waiting toasts of agents that no longer wait (`waiting` names those that do).
    /// News that an agent finished or failed does not depend on what it does next.
    pub(super) fn settle_attention(&mut self, waiting: &[String]) {
        self.items.retain(|n| match (&n.level, &n.who) {
            // A list read just before the news may not know it yet: a young toast stays.
            (Level::Attention, Some(who)) if who.news == News::Request => {
                waiting.contains(&who.agent) || n.at.elapsed() < SETTLE_GRACE
            }
            _ => true,
        });
    }

    /// How long a notice stays up, or `None` when it stays until dismissed.
    fn lifetime(n: &Notice) -> Option<Duration> {
        match (n.level, n.who.as_ref().map(|w| w.news)) {
            (Level::Transient, _) => Some(Duration::from_secs(CONFIRMATION_SECS)),
            (Level::Attention, Some(News::Finished)) => Some(Duration::from_secs(FINISHED_SECS)),
            _ => None,
        }
    }

    /// Whether `ui.toasts = mode` shows this notice at all.
    fn shown_in(n: &Notice, mode: Mode) -> bool {
        match mode {
            Mode::Off => false,
            Mode::All => true,
            Mode::Important => !matches!(n.who.as_ref().map(|w| w.news), Some(News::Finished)),
        }
    }

    /// Pop-ups to draw now, oldest first. Off shows none. Errors, waiting and failed agents show
    /// for `important` and `all`; feedback does too and fades; news of a finish shows for `all`.
    pub(super) fn popups(&self, mode: Mode, now: Instant) -> Vec<&Notice> {
        let mut shown: Vec<&Notice> = self
            .items
            .iter()
            .filter(|n| !n.popup_dismissed)
            .filter(|n| Self::shown_in(n, mode))
            .filter(|n| {
                Self::lifetime(n).is_none_or(|life| now.saturating_duration_since(n.at) < life)
            })
            .collect();
        let skip = shown.len().saturating_sub(MAX_POPUPS);
        shown.drain(..skip);
        shown
    }

    /// Errors still listed in the centre: they need a person until cleared, so they count on the
    /// badge and in the centre's header alike (confirmations never do).
    pub(super) fn open_errors(&self) -> usize {
        self.recent()
            .take(CENTRE_ROWS)
            .filter(|n| n.level == Level::Error)
            .count()
    }

    /// Whether a pop-up that `popups` shows is younger than `span`: it is still arriving.
    pub(super) fn arriving(&self, mode: Mode, now: Instant, span: Duration) -> bool {
        self.popups(mode, now)
            .iter()
            .any(|n| now.saturating_duration_since(n.at) < span)
    }

    /// When the next timed notice fades, so the window redraws then and not before.
    pub(super) fn next_fade(&self, mode: Mode, now: Instant) -> Option<Instant> {
        self.items
            .iter()
            .filter(|n| !n.popup_dismissed && Self::shown_in(n, mode))
            .filter_map(|n| Self::lifetime(n).map(|life| n.at + life))
            .filter(|at| *at > now)
            .min()
    }

    pub(super) fn dismiss_popup(&mut self, id: u64) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id) {
            n.popup_dismissed = true;
            n.seen = true;
        }
    }

    /// The agent an agent toast is about.
    pub(super) fn agent_of(&self, id: u64) -> Option<&str> {
        self.items
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.who.as_ref())
            .map(|w| w.agent.as_str())
    }

    pub(super) fn toggle_details(&mut self, id: u64) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id) {
            n.details_open = !n.details_open;
        }
    }

    pub(super) fn mark_all_seen(&mut self) {
        for n in &mut self.items {
            n.seen = true;
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn len(&self) -> usize {
        self.recent().count()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn unseen(&self) -> usize {
        self.recent().filter(|n| !n.seen).count()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn clear_all(&mut self) {
        self.items.clear();
    }

    pub(super) fn clear(&mut self, id: u64) {
        self.items.retain(|n| n.id != id);
    }

    /// Newest first, for the centre: what a person may want to read again. Agent news and
    /// action feedback are not in it.
    pub(super) fn recent(&self) -> impl Iterator<Item = &Notice> {
        self.items.iter().rev().filter(|n| n.level == Level::Error)
    }

    /// The newest notice of any level, for tests that look at feedback.
    #[cfg(test)]
    pub(super) fn latest(&self) -> Option<&Notice> {
        self.items.back()
    }
}

/// A failed call as plain words plus technical detail. The words are Core's own message; the
/// action name and code go in the detail, never in the headline.
pub(super) fn failure(action: &str, code: &str, message: &str) -> (String, Option<String>) {
    // A pack refusal carries its machine-readable detail at the end of the message: the person
    // reads the words, the detail goes behind the disclosure.
    let (message, pack) = split_pack_refusal(code, message.trim());
    let message = message.trim();
    let mut text = crate::app::text_safe::clean(message);
    if let Some(first) = text.get(..1) {
        let upper = first.to_uppercase();
        text.replace_range(..1, &upper);
    }
    if text.is_empty() {
        text = "That did not work.".into();
    }
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    let mut detail = if action.is_empty() {
        format!("Error code: {code}")
    } else {
        format!("{action} failed with code {code}")
    };
    if let Some(pack) = pack {
        detail.push_str(&format!(" (pack {pack}, off)"));
    }
    (text, Some(detail))
}

/// Core's refusal of an action whose pack is off ends its message with one JSON object
/// (`{"pack":..,"reason":"pack_off",..}`, the wire format Core documents for `disabled`). Returns
/// the words before it and the pack id; any other message comes back unchanged.
pub(super) fn split_pack_refusal<'a>(code: &str, message: &'a str) -> (&'a str, Option<String>) {
    if code != "disabled" {
        return (message, None);
    }
    let Some(at) = message.rfind(" {") else {
        return (message, None);
    };
    let detail: Option<serde_json::Value> = serde_json::from_str(&message[at + 1..]).ok();
    match detail {
        Some(d) if d["reason"] == "pack_off" => (
            &message[..at],
            Some(d["pack"].as_str().unwrap_or("").to_owned()),
        ),
        _ => (message, None),
    }
}

pub(super) type Rect = [f32; 4];

/// One pop-up as drawn: where it is and what is in it.
pub(super) struct Popup {
    pub id: u64,
    pub rect: Rect,
    pub kind: ToastKind,
    /// The toast is about an agent: it offers Jump and Later.
    pub attention: bool,
    pub title: String,
    /// The program whose glyph tile the toast carries (empty: the neutral tile).
    pub program: String,
    /// `workspace › tab · message`, as one string (the kit wraps it into `rows`).
    pub body: String,
    pub rows: Vec<String>,
    /// Later for an agent toast, Dismiss for the others.
    pub dismiss: Rect,
    /// The small close mark at the top right.
    pub close: Rect,
    /// Only when the notice has technical detail to disclose.
    pub details: Option<Rect>,
    /// Only an agent toast: goes to that agent.
    pub jump: Option<Rect>,
    pub layout: kit::ToastLayout,
    /// When the notice was raised, for its entry motion.
    pub at: Instant,
}

/// How many notices the centre lists.
pub(super) const CENTRE_ROWS: usize = 12;

/// The chord that jumps to the agent that needs the person, shaped for the Jump cap.
pub(super) fn jump_chord() -> String {
    kit::format_chord(if kit::MAC { "cmd+j" } else { "ctrl+shift+j" }, kit::MAC)
}

fn title_of(n: &Notice) -> &'static str {
    match (n.level, n.who.as_ref().map(|w| w.news)) {
        (Level::Attention, Some(News::Finished)) => "Agent finished",
        (Level::Attention, Some(News::Failed)) => "Agent failed",
        (Level::Attention, _) => "Agent needs input",
        (Level::Error, _) => "Something went wrong",
        (Level::Transient, _) => "Notice",
    }
}

fn kind_of(n: &Notice) -> ToastKind {
    match (n.level, n.who.as_ref().map(|w| w.news)) {
        (Level::Attention, Some(News::Finished)) => ToastKind::Finished,
        (Level::Attention, Some(News::Failed)) => ToastKind::Failed,
        (Level::Attention, _) => ToastKind::Attention,
        (Level::Error, _) => ToastKind::Problem,
        (Level::Transient, _) => ToastKind::Info,
    }
}

/// Stacks `popups` (given oldest first, returned newest first) up from the bottom right of `workspace`, `clearance` higher
/// than usual (to sit above something at the bottom). Bodies are escaped ASCII laid out by the
/// kit at the toast's width, so nothing is cut.
pub(super) fn layout_popups(workspace: Rect, clearance: f32, popups: &[&Notice]) -> Vec<Popup> {
    let chord = jump_chord();
    let bodies: Vec<String> = popups
        .iter()
        .map(|n| {
            let message = match (&n.detail, n.details_open) {
                (Some(d), true) => format!("{} ({d})", n.text),
                _ if n.count > 1 => format!("{} \u{d7}{}", n.text, n.count),
                _ => n.text.clone(),
            };
            match &n.who {
                Some(who) if n.level == Level::Attention => {
                    kit::toast_body(&who.workspace, &who.tab, &message)
                }
                _ => message,
            }
        })
        .collect();
    let specs: Vec<kit::ToastSpec<'_>> = popups
        .iter()
        .zip(&bodies)
        .map(|(n, body)| kit::ToastSpec {
            kind: kind_of(n),
            program: n.who.as_ref().map_or("", |w| w.program.as_str()),
            title: title_of(n),
            body,
            has_details: n.detail.is_some(),
            jump_chord: Some(chord.as_str()),
        })
        .collect();
    let laid = kit::toast_layout(workspace, clearance, &specs);
    popups
        .iter()
        .zip(bodies)
        .zip(laid)
        .map(|((n, body), layout)| {
            let kind = kind_of(n);
            let agent = kind.is_agent();
            Popup {
                id: n.id,
                rect: layout.rect,
                kind,
                attention: agent,
                title: title_of(n).to_owned(),
                program: n
                    .who
                    .as_ref()
                    .map(|w| w.program.clone())
                    .unwrap_or_default(),
                body,
                rows: layout.body.iter().map(|(_, line)| line.clone()).collect(),
                dismiss: if agent {
                    layout.second.unwrap_or(layout.first)
                } else {
                    layout.first
                },
                close: layout.close,
                details: if agent { None } else { layout.second },
                jump: agent.then_some(layout.first),
                layout,
                at: n.at,
            }
        })
        .rev()
        .collect()
}

/// What a press on a pop-up control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PopupHit {
    Dismiss(u64),
    Details(u64),
    Jump(u64),
}

fn inside(r: Rect, point: [f32; 2]) -> bool {
    point[0] >= r[0] && point[0] < r[0] + r[2] && point[1] >= r[1] && point[1] < r[1] + r[3]
}

/// A pop-up control under a point.
pub(super) fn popup_hit(popups: &[Popup], point: [f32; 2]) -> Option<PopupHit> {
    popups.iter().find_map(|p| {
        if inside(p.dismiss, point) || inside(p.close, point) {
            Some(PopupHit::Dismiss(p.id))
        } else if p.jump.is_some_and(|r| inside(r, point)) {
            Some(PopupHit::Jump(p.id))
        } else if p.details.is_some_and(|r| inside(r, point)) {
            Some(PopupHit::Details(p.id))
        } else {
            None
        }
    })
}

/// The hover state of a pop-up's controls under `point`, for drawing.
pub(super) fn popup_hot(p: &Popup, point: [f32; 2]) -> kit::ToastHot {
    let hot = |r: Option<Rect>| kit::ButtonState {
        hot: r.is_some_and(|r| inside(r, point)),
        ..kit::ButtonState::default()
    };
    kit::ToastHot {
        close: inside(p.close, point),
        first: hot(Some(p.layout.first)),
        second: hot(p.layout.second),
    }
}

/// A press inside any pop-up (so it is not also a click on what is under it).
pub(super) fn popup_contains(popups: &[Popup], point: [f32; 2]) -> bool {
    popups.iter().any(|p| inside(p.rect, point))
}

/// Keeps the pop-ups that do not touch `avoid` (something that must stay readable, such as the
/// pane-close strip), newest first so the lowest ones stay.
pub(super) fn clear_of(popups: Vec<Popup>, avoid: Option<Rect>) -> Vec<Popup> {
    let Some(a) = avoid else { return popups };
    let touches = |r: Rect| {
        r[0] < a[0] + a[2] && a[0] < r[0] + r[2] && r[1] < a[1] + a[3] && a[1] < r[1] + r[3]
    };
    popups.into_iter().filter(|p| !touches(p.rect)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Instant {
        Instant::now()
    }

    #[test]
    fn a_pack_refusal_shows_its_words_and_keeps_the_machine_detail_behind_the_disclosure() {
        let message = "the Remote pack is off; a person can turn it on (setting packs.remote) {\"pack\":\"remote\",\"reason\":\"pack_off\",\"can_enable_by\":\"person\"}";
        let (text, detail) = failure("host.add", "disabled", message);
        assert_eq!(
            text,
            "The Remote pack is off; a person can turn it on (setting packs.remote)."
        );
        assert_eq!(
            detail.as_deref(),
            Some("host.add failed with code disabled (pack remote, off)")
        );
        // Another `disabled` (no pack detail) and other codes keep their message as it is.
        let (text, _) = failure("x", "disabled", "agent mode is off {not json}");
        assert_eq!(text, "Agent mode is off {not json}.");
        let (text, _) = failure("x", "denied", "no {\"reason\":\"pack_off\"}");
        assert!(text.contains('{'));
    }

    #[test]
    fn the_mode_defaults_to_important() {
        assert_eq!(Mode::parse(None), Mode::Important);
        assert_eq!(Mode::parse(Some("loud")), Mode::Important);
        assert_eq!(Mode::parse(Some("all")), Mode::All);
        assert_eq!(Mode::parse(Some("off")), Mode::Off);
    }

    fn who(agent: &str, news: News) -> Who {
        Who {
            agent: agent.into(),
            program: "claude".into(),
            workspace: "api".into(),
            tab: "build".into(),
            news,
        }
    }

    #[test]
    fn feedback_shows_under_important_and_all_fades_and_never_reaches_the_centre() {
        let t = now();
        let mut n = Notices::default();
        n.push(Level::Transient, "No agent is waiting for you", None, t);
        let e = n.push(Level::Error, "Could not save.", None, t);
        assert_eq!(
            n.popups(Mode::Important, t).len(),
            2,
            "shows when important"
        );
        assert_eq!(n.popups(Mode::All, t).len(), 2);
        assert!(n.popups(Mode::Off, t).is_empty());
        // Feedback fades; errors stay until dismissed.
        let later = t + Duration::from_secs(60);
        assert_eq!(n.popups(Mode::Important, later).len(), 1);
        assert_eq!(n.popups(Mode::Important, later)[0].id, e);
        // Only the error is in the centre; feedback is neither listed nor unseen.
        assert_eq!(n.recent().count(), 1);
        n.dismiss_popup(e);
        assert!(n.popups(Mode::Important, later).is_empty());
    }

    #[test]
    fn identical_feedback_in_a_row_is_one_notice_counted() {
        let t = now();
        let mut n = Notices::default();
        let first = n.push(Level::Transient, "Nobody waits", None, t);
        let again = n.push(Level::Transient, "Nobody waits", None, t);
        n.push(Level::Transient, "Nobody waits", None, t);
        assert_eq!(first, again);
        assert_eq!(n.popups(Mode::Important, t).len(), 1);
        let laid = layout_popups(
            [0.0, 0.0, 1000.0, 700.0],
            0.0,
            &n.popups(Mode::Important, t),
        );
        assert!(laid[0].body.ends_with("\u{d7}3"), "{}", laid[0].body);
        // A different one is its own.
        n.push(Level::Transient, "Copied", None, t);
        assert_eq!(n.popups(Mode::Important, t).len(), 2);
        // Dismissed feedback comes back up when it happens again.
        n.dismiss_popup(first);
        n.push(Level::Transient, "Copied", None, t);
        n.push(Level::Transient, "Nobody waits", None, t);
        assert_eq!(n.popups(Mode::Important, t).len(), 2);
    }

    #[test]
    fn agent_news_shows_by_kind_and_a_finish_needs_all() {
        let t = now();
        let mut n = Notices::default();
        n.push_attention(who("a", News::Request), "approve", t);
        n.push_attention(who("b", News::Failed), "Failed", t);
        n.push_attention(who("c", News::Finished), "Finished", t);
        let ids = |mode| -> Vec<String> {
            n.popups(mode, t)
                .iter()
                .map(|x| x.who.as_ref().unwrap().agent.clone())
                .collect()
        };
        assert_eq!(ids(Mode::Important), ["a", "b"]);
        assert_eq!(ids(Mode::All), ["a", "b", "c"]);
        assert!(ids(Mode::Off).is_empty());
        // Only a finish fades; a request and a failure stay.
        let later = t + Duration::from_secs(FINISHED_SECS + 1);
        assert_eq!(n.popups(Mode::All, later).len(), 2);
        assert_eq!(
            n.next_fade(Mode::All, t),
            Some(t + Duration::from_secs(FINISHED_SECS))
        );
        assert_eq!(n.next_fade(Mode::Important, t), None);
        // One toast per agent: news replaces older news about the same agent.
        n.push_attention(who("a", News::Failed), "Failed", t);
        assert_eq!(n.popups(Mode::All, t).len(), 3);
        // News of a finish does not go when the agent stops waiting; a request does.
        let old = t - Duration::from_secs(60);
        let mut m = Notices::default();
        m.push_attention(who("a", News::Request), "x", old);
        m.push_attention(who("b", News::Finished), "x", old);
        m.settle_attention(&[]);
        assert_eq!(m.popups(Mode::All, old).len(), 1);
        // None of it is a notice of the centre.
        assert_eq!(n.recent().count(), 0);
    }

    #[test]
    fn off_shows_no_popup_but_errors_are_counted_and_kept() {
        let t = now();
        let mut n = Notices::default();
        n.push(Level::Transient, "Saved", None, t);
        n.push(Level::Error, "Could not save.", None, t);
        assert!(n.popups(Mode::Off, t).is_empty());
        assert_eq!(n.open_errors(), 1, "only the error needs a person");
        assert_eq!(n.recent().count(), 1);
        n.dismiss_popup(2);
        assert_eq!(
            n.open_errors(),
            1,
            "a dismissed pop-up is still in the centre"
        );
        assert_eq!(n.next_fade(Mode::Off, t), None);
    }

    #[test]
    fn at_most_three_popups_and_the_centre_is_bounded() {
        let t = now();
        let mut n = Notices::default();
        for i in 0..80 {
            n.push(Level::Error, &format!("e{i}"), None, t);
        }
        assert_eq!(n.popups(Mode::Important, t).len(), MAX_POPUPS);
        assert_eq!(n.popups(Mode::Important, t).last().unwrap().text, "e79");
        assert_eq!(n.recent().count(), KEEP);
    }

    #[test]
    fn popups_stack_up_inside_the_workspace_and_their_buttons_hit() {
        let t = now();
        let mut n = Notices::default();
        n.push(
            Level::Error,
            &"long ".repeat(40),
            Some("pane.close failed with code x".into()),
            t,
        );
        n.push(Level::Error, "Second", None, t);
        let shown = n.popups(Mode::Important, t);
        let laid = layout_popups([0.0, 0.0, 1000.0, 700.0], 0.0, &shown);
        assert_eq!(laid.len(), 2);
        assert_eq!(laid[0].id, 2, "newest at the bottom");
        assert!(laid[1].rect[1] + laid[1].rect[3] <= laid[0].rect[1]);
        assert!(laid[1].rows.len() > 1, "a long headline wraps");
        for p in &laid {
            assert!(p.rect[0] >= 0.0 && p.rect[0] + p.rect[2] <= 1000.0 && p.rect[1] >= 0.0);
            assert_eq!(p.rect[2], 330.0);
        }
        let d = laid[1].dismiss;
        assert_eq!(
            popup_hit(&laid, [d[0] + 2.0, d[1] + 2.0]),
            Some(PopupHit::Dismiss(1))
        );
        let det = laid[1].details.unwrap();
        assert_eq!(
            popup_hit(&laid, [det[0] + 2.0, det[1] + 2.0]),
            Some(PopupHit::Details(1))
        );
        assert!(laid[0].details.is_none());
        assert!(popup_contains(
            &laid,
            [laid[0].rect[0] + 1.0, laid[0].rect[1] + 1.0]
        ));
    }

    #[test]
    fn an_agent_toast_reads_workspace_tab_and_message_and_jump_leads_with_its_chord() {
        let t = now();
        let mut n = Notices::default();
        n.push_attention(who("a", News::Request), "Run npm test?", t);
        let laid = layout_popups(
            [0.0, 0.0, 1000.0, 700.0],
            0.0,
            &n.popups(Mode::Important, t),
        );
        let p = &laid[0];
        assert_eq!(p.body, "api \u{203a} build \u{b7} Run npm test?");
        assert!(p.attention && p.jump.is_some());
        assert_eq!(p.layout.second, Some(p.dismiss), "Later follows Jump");
        assert_eq!(n.agent_of(p.id), Some("a"));
        assert!(jump_chord().contains('J'));
    }

    #[test]
    fn a_failure_headline_is_words_and_the_code_is_detail() {
        let (text, detail) = failure("pane.close", "not_found", "no such pane");
        assert_eq!(text, "No such pane.");
        assert!(!text.contains("not_found") && !text.contains("pane.close"));
        assert!(detail.unwrap().contains("not_found"));
        assert_eq!(failure("a", "b", "").0, "That did not work.");
    }
}
