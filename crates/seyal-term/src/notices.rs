//! Notices: what Seyal tells the person outside a card, and where each one goes. `ui.toasts`
//! decides whether anything pops up. Every notice is also kept for the notification centre, so
//! a quiet setting never loses one. Pure logic: the window only draws what this returns.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long a short confirmation stays on screen when toasts are `all`.
pub(super) const CONFIRMATION_SECS: u64 = 4;
/// Notices kept for the centre; the oldest drop first.
const KEEP: usize = 50;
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
    /// A short confirmation or note.
    Info,
    /// Something failed and a person should know.
    Error,
    /// An agent waits for the person. It stays until dismissed or until the agent no longer
    /// waits, and it is not in the inbox (the agent's own row is).
    Attention,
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
    /// For `Level::Attention`: who waits, and where (`workspace > tab`).
    pub who: Option<Who>,
}

/// The agent an attention toast is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Who {
    pub agent: String,
    /// The program whose glyph tile the toast carries.
    pub program: String,
    pub place: String,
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
        self.next += 1;
        let id = self.next;
        self.items.push_back(Notice {
            id,
            level,
            text: text.to_owned(),
            detail,
            at: now,
            popup_dismissed: false,
            seen: false,
            details_open: false,
            who: None,
        });
        while self.items.len() > KEEP {
            self.items.pop_front();
        }
        id
    }

    /// A toast for an agent that waits for the person. One toast per agent: a second report
    /// replaces the first.
    pub(super) fn push_attention(&mut self, who: Who, text: &str, now: Instant) -> u64 {
        self.items
            .retain(|n| !(n.level == Level::Attention && n.who.as_ref() == Some(&who)));
        let id = self.push(Level::Attention, text, None, now);
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id) {
            n.who = Some(who);
            // Seen once the person looks at it; it never counts as a notice of its own.
            n.seen = true;
        }
        id
    }

    /// Drops the toasts of agents that no longer wait (`waiting` names those that do).
    pub(super) fn settle_attention(&mut self, waiting: &[String]) {
        self.items.retain(|n| match (&n.level, &n.who) {
            (Level::Attention, Some(who)) => waiting.contains(&who.agent),
            _ => true,
        });
    }

    /// Pop-ups to draw now, oldest first. Off shows none. An error stays until dismissed; a
    /// confirmation shows only for `all` and fades.
    pub(super) fn popups(&self, mode: Mode, now: Instant) -> Vec<&Notice> {
        if mode == Mode::Off {
            return vec![];
        }
        let mut shown: Vec<&Notice> = self
            .items
            .iter()
            .filter(|n| !n.popup_dismissed)
            .filter(|n| match n.level {
                Level::Error | Level::Attention => true,
                Level::Info => {
                    mode == Mode::All
                        && now.saturating_duration_since(n.at)
                            < Duration::from_secs(CONFIRMATION_SECS)
                }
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

    /// When the next confirmation fades, so the window redraws then and not before.
    pub(super) fn next_fade(&self, mode: Mode, now: Instant) -> Option<Instant> {
        if mode != Mode::All {
            return None;
        }
        self.items
            .iter()
            .filter(|n| n.level == Level::Info && !n.popup_dismissed)
            .map(|n| n.at + Duration::from_secs(CONFIRMATION_SECS))
            .filter(|at| *at > now)
            .min()
    }

    pub(super) fn dismiss_popup(&mut self, id: u64) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id) {
            n.popup_dismissed = true;
            n.seen = true;
        }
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
        self.items.len()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn unseen(&self) -> usize {
        self.items.iter().filter(|n| !n.seen).count()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn clear_all(&mut self) {
        self.items.clear();
    }

    pub(super) fn clear(&mut self, id: u64) {
        self.items.retain(|n| n.id != id);
    }

    /// Newest first, for the centre.
    pub(super) fn recent(&self) -> impl Iterator<Item = &Notice> {
        self.items
            .iter()
            .rev()
            .filter(|n| n.level != Level::Attention)
    }
}

/// A failed call as plain words plus technical detail. The words are Core's own message; the
/// action name and code go in the detail, never in the headline.
pub(super) fn failure(action: &str, code: &str, message: &str) -> (String, Option<String>) {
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
    (
        text,
        Some(if action.is_empty() {
            format!("Error code: {code}")
        } else {
            format!("{action} failed with code {code}")
        }),
    )
}

pub(super) type Rect = [f32; 4];

/// One pop-up as drawn: where it is and what is in it.
pub(super) struct Popup {
    pub id: u64,
    pub rect: Rect,
    pub error: bool,
    /// An agent waits: the toast offers Jump and Later.
    pub attention: bool,
    pub title: String,
    /// The program whose glyph tile the toast carries (empty: the neutral tile).
    pub program: String,
    pub tile: Rect,
    pub rows: Vec<String>,
    pub detail_rows: Vec<String>,
    /// Later for an attention toast, Dismiss for the others.
    pub dismiss: Rect,
    /// The small close mark at the top right.
    pub close: Rect,
    /// Only when the notice has technical detail to disclose.
    pub details: Option<Rect>,
    /// Only an attention toast: goes to the agent that waits.
    pub jump: Option<Rect>,
}

/// How many notices the centre lists.
pub(super) const CENTRE_ROWS: usize = 12;

const POPUP_W: f32 = 360.0;
/// Where the text column starts, inside a pop-up: padding, the 30 pt tile and its gap.
pub(super) const POPUP_TEXT_X: f32 = 14.0 + 30.0 + 11.0;

/// Stacks `popups` (oldest first) up from the bottom right of `workspace`. Rows are escaped
/// ASCII laid out at the approval layout's bound, so nothing is cut.
pub(super) fn layout_popups(workspace: Rect, popups: &[&Notice]) -> Vec<Popup> {
    let w = POPUP_W.min((workspace[2] - 16.0).max(0.0));
    let x = workspace[0] + workspace[2] - w - 8.0;
    let mut bottom = workspace[1] + workspace[3] - 12.0;
    let mut out = Vec::new();
    for n in popups.iter().rev() {
        let attention = n.level == Level::Attention;
        let body = match &n.who {
            Some(who) if attention && !who.place.is_empty() => {
                format!("{} - {}", who.place, n.text)
            }
            _ => n.text.clone(),
        };
        let rows = super::request_card::wrap(&body, w - POPUP_TEXT_X - 36.0, 12.5);
        let detail_rows = match (&n.detail, n.details_open) {
            (Some(d), true) => super::request_card::wrap(d, w - 28.0, 11.0),
            _ => vec![],
        };
        let h = 14.0
            + 20.0
            + rows.len() as f32 * 18.0
            + detail_rows.len() as f32 * 16.0
            + 8.0
            + 28.0
            + 12.0;
        let rect = [x, bottom - h, w, h];
        let buttons_y = rect[1] + h - 12.0 - 28.0;
        let left = x + POPUP_TEXT_X;
        let (jump, dismiss, details) = if attention {
            let jump = [left, buttons_y, 112.0, 28.0];
            let later = [jump[0] + jump[2] + 6.0, buttons_y, 70.0, 28.0];
            (Some(jump), later, None)
        } else {
            let dismiss = [left, buttons_y, 84.0, 28.0];
            let details = n
                .detail
                .as_ref()
                .map(|_| [dismiss[0] + dismiss[2] + 8.0, buttons_y, 84.0, 28.0]);
            (None, dismiss, details)
        };
        out.push(Popup {
            id: n.id,
            rect,
            error: n.level == Level::Error,
            attention,
            title: match (&n.level, &n.who) {
                (Level::Attention, _) => "Agent needs input".to_owned(),
                (Level::Error, _) => "Something went wrong".to_owned(),
                _ => "Notice".to_owned(),
            },
            program: n
                .who
                .as_ref()
                .map(|w| w.program.clone())
                .unwrap_or_default(),
            tile: [x + 14.0, rect[1] + 14.0, 30.0, 30.0],
            rows,
            detail_rows,
            dismiss,
            close: [x + w - 14.0 - 22.0, rect[1] + 10.0, 22.0, 22.0],
            details,
            jump,
        });
        bottom = rect[1] - 8.0;
    }
    out
}

/// What a press on a pop-up control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PopupHit {
    Dismiss(u64),
    Details(u64),
    Jump(u64),
}

/// A pop-up control under a point.
pub(super) fn popup_hit(popups: &[Popup], point: [f32; 2]) -> Option<PopupHit> {
    let inside = |r: Rect| {
        point[0] >= r[0] && point[0] < r[0] + r[2] && point[1] >= r[1] && point[1] < r[1] + r[3]
    };
    popups.iter().find_map(|p| {
        if inside(p.dismiss) || inside(p.close) {
            Some(PopupHit::Dismiss(p.id))
        } else if p.jump.is_some_and(inside) {
            Some(PopupHit::Jump(p.id))
        } else if p.details.is_some_and(inside) {
            Some(PopupHit::Details(p.id))
        } else {
            None
        }
    })
}

/// A press inside any pop-up (so it is not also a click on what is under it).
pub(super) fn popup_contains(popups: &[Popup], point: [f32; 2]) -> bool {
    popups.iter().any(|p| {
        point[0] >= p.rect[0]
            && point[0] < p.rect[0] + p.rect[2]
            && point[1] >= p.rect[1]
            && point[1] < p.rect[1] + p.rect[3]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Instant {
        Instant::now()
    }

    #[test]
    fn the_mode_defaults_to_important() {
        assert_eq!(Mode::parse(None), Mode::Important);
        assert_eq!(Mode::parse(Some("loud")), Mode::Important);
        assert_eq!(Mode::parse(Some("all")), Mode::All);
        assert_eq!(Mode::parse(Some("off")), Mode::Off);
    }

    #[test]
    fn important_pops_up_errors_only_and_all_adds_fading_confirmations() {
        let t = now();
        let mut n = Notices::default();
        n.push(Level::Info, "Saved", None, t);
        let e = n.push(Level::Error, "Could not save.", None, t);
        assert_eq!(n.popups(Mode::Important, t).len(), 1);
        assert_eq!(n.popups(Mode::All, t).len(), 2);
        // Confirmations fade; errors stay until dismissed.
        let later = t + Duration::from_secs(60);
        assert_eq!(n.popups(Mode::All, later).len(), 1);
        assert_eq!(n.popups(Mode::Important, later)[0].id, e);
        n.dismiss_popup(e);
        assert!(n.popups(Mode::Important, later).is_empty());
    }

    #[test]
    fn off_shows_no_popup_but_everything_is_counted_and_kept() {
        let t = now();
        let mut n = Notices::default();
        n.push(Level::Info, "Saved", None, t);
        n.push(Level::Error, "Could not save.", None, t);
        assert!(n.popups(Mode::Off, t).is_empty());
        assert_eq!(n.open_errors(), 1, "only the error needs a person");
        assert_eq!(n.recent().count(), 2);
        n.dismiss_popup(1);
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
        let laid = layout_popups([0.0, 0.0, 1000.0, 700.0], &shown);
        assert_eq!(laid.len(), 2);
        assert_eq!(laid[0].id, 2, "newest at the bottom");
        assert!(laid[1].rect[1] + laid[1].rect[3] <= laid[0].rect[1]);
        assert!(laid[1].rows.len() > 1, "a long headline wraps");
        for p in &laid {
            assert!(p.rect[0] >= 0.0 && p.rect[0] + p.rect[2] <= 1000.0 && p.rect[1] >= 0.0);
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
    fn a_failure_headline_is_words_and_the_code_is_detail() {
        let (text, detail) = failure("pane.close", "not_found", "no such pane");
        assert_eq!(text, "No such pane.");
        assert!(!text.contains("not_found") && !text.contains("pane.close"));
        assert!(detail.unwrap().contains("not_found"));
        assert_eq!(failure("a", "b", "").0, "That did not work.");
    }
}
