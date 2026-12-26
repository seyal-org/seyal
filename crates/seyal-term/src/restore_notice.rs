//! The "restored" strip of a pane (#147): after a restart the layout is back but the programs are
//! not, and the pane says so in words and an icon until the person types or dismisses it. The
//! strip is window chrome drawn over the pane's bottom edge; nothing is written into the pane's
//! own stream (terminal output is untrusted, and a restored shell must not be made to look as if
//! it had printed this). Facts come from `session.list` `continuity`, over the versioned client.
//!
//! Pure model and text; the window draws what this returns.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{
    chrome::{self, Icon},
    gpu::UiScene,
    kit,
    scene::{Point, Rect},
    tokens,
};

/// How far up from the bottom of its area the banner line reaches (`chrome::banner`).
const BANNER_BAND: f32 = 42.0;
/// The banner keeps 12 points under it; half of that is enough above a strip.
const BANNER_GAP: f32 = 6.0;
/// Strip height and the gap to the pane's edges, in logical pixels.
pub(crate) const HEIGHT: f32 = 26.0;
const MARGIN: f32 = 8.0;
/// Narrower panes show no strip: the words would not fit and the terminal matters more.
const MIN_WIDTH: f32 = 220.0;
/// Panes shorter than this keep their rows.
const MIN_PANE_HEIGHT: f32 = HEIGHT * 4.0;
/// Width of the Dismiss target at the strip's right end.
pub(crate) const DISMISS_WIDTH: f32 = 64.0;
pub(crate) const DISMISS_LABEL: &str = "Dismiss";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The layout came back; the shell is new and the original program ended.
    RestoredLayout,
    /// The pane used to be an SSH connection. The new shell is local; connecting again is a new
    /// session, never a continuation.
    RestoredRemote,
    /// A new process now runs where the original ended (a fresh shell, or a program started on
    /// request); it is not the original.
    RestartedShell,
    /// A program that could be resumed is not running; resuming is the person's choice.
    AgentUnavailable,
    /// A selected program failed to recover. The pane has a usable fresh shell.
    RecoveryFailed,
}

impl Kind {
    fn parse(continuity: &str, previous_host: bool) -> Option<Self> {
        match continuity {
            "restored_layout" | "agent_unavailable" if previous_host => Some(Self::RestoredRemote),
            "restored_layout" => Some(Self::RestoredLayout),
            "restarted_shell" => Some(Self::RestartedShell),
            "agent_unavailable" => Some(Self::AgentUnavailable),
            // `live`, and anything a newer service adds: nothing to say, nothing invented.
            _ => None,
        }
    }

    /// Plain words, never colour alone. None of them says anything is running again.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::RestoredLayout => "Restored layout · the original program ended · fresh shell",
            Self::RestoredRemote => {
                "Restored layout · the SSH connection ended · this is a local shell · connecting again starts a new session"
            }
            Self::RestartedShell => "Restarted here · a new process, not the original one",
            Self::AgentUnavailable => {
                "Restored layout · the agent is not running · resuming is your choice"
            }
            Self::RecoveryFailed => "Saved program could not start · fresh shell",
        }
    }
}

#[derive(Default)]
pub(crate) struct Notices {
    by_session: HashMap<String, Kind>,
    /// Sessions whose strip was dismissed or whose first input arrived. Interior mutability so
    /// the input path, which only borrows the window, can clear it.
    dismissed: RefCell<HashSet<String>>,
}

impl Notices {
    /// Takes a `session.list` reply. True when what is shown may have changed.
    pub(crate) fn update(&mut self, sessions: &Value) -> bool {
        let next: HashMap<String, Kind> = sessions
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let kind = if s["recovery_error"].is_string() {
                    Kind::RecoveryFailed
                } else if s["origin"] == "recovered_program" {
                    return None;
                } else {
                    Kind::parse(
                        s["continuity"].as_str()?,
                        s["previous_host"].as_str().is_some(),
                    )?
                };
                Some((s["session"].as_str()?.to_owned(), kind))
            })
            .collect();
        // A session that is gone, or no longer restored, is forgotten, so the set stays bounded.
        self.dismissed.borrow_mut().retain(|s| next.contains_key(s));
        let changed = next != self.by_session;
        self.by_session = next;
        changed
    }

    /// Whether any pane still shows a strip.
    pub(crate) fn any_shown(&self) -> bool {
        let dismissed = self.dismissed.borrow();
        self.by_session.keys().any(|s| !dismissed.contains(s))
    }

    /// The strip to show for `session`, if any.
    pub(crate) fn kind(&self, session: &str) -> Option<Kind> {
        self.by_session
            .get(session)
            .copied()
            .filter(|_| !self.dismissed.borrow().contains(session))
    }

    /// The person typed into the pane, or dismissed the strip: it does not come back.
    pub(crate) fn clear(&self, session: &str) -> bool {
        self.by_session.contains_key(session) && self.dismissed.borrow_mut().insert(session.into())
    }
}

/// Where the strip goes in a pane's content area, or None when the pane is too small for it.
pub(crate) fn strip_rect(content: Rect) -> Option<Rect> {
    let [x, y, w, h] = content;
    (w >= MIN_WIDTH && h >= MIN_PANE_HEIGHT).then_some([
        x + MARGIN,
        y + h - HEIGHT - MARGIN,
        w - 2.0 * MARGIN,
        HEIGHT,
    ])
}

/// `workspace` with its bottom raised so that the banner line drawn there clears every one of
/// `strips` that lies across it.
pub(crate) fn area_above(workspace: Rect, strips: impl Iterator<Item = Rect>) -> Rect {
    let [x, y, w, h] = workspace;
    let bottom = y + h;
    let top = strips
        .filter(|s| s[1] + s[3] > bottom - BANNER_BAND)
        .map(|s| s[1])
        .fold(bottom, f32::min);
    if top < bottom {
        [x, y, w, top + BANNER_GAP - y]
    } else {
        workspace
    }
}

/// The Dismiss target inside a strip.
pub(crate) fn dismiss_rect(strip: Rect) -> Rect {
    [
        strip[0] + strip[2] - DISMISS_WIDTH,
        strip[1],
        DISMISS_WIDTH,
        strip[3],
    ]
}

pub(crate) fn hits(rect: Rect, point: Point) -> bool {
    point[0] >= rect[0]
        && point[0] < rect[0] + rect[2]
        && point[1] >= rect[1]
        && point[1] < rect[1] + rect[3]
}

/// Draws the strip: an icon, the words, and a Dismiss label, on the kit's popover surface.
pub(crate) fn draw(scene: &mut UiScene, strip: Rect, kind: Kind, colors: chrome::ChromeColors) {
    kit::popover_surface(scene, strip, kit::Radius::HoverCard, colors);
    let mid = strip[1] + strip[3] * 0.5;
    chrome::icon(scene, [strip[0] + 14.0, mid], Icon::Restore, colors.text);
    let dismiss = dismiss_rect(strip);
    chrome::label(
        scene,
        [
            strip[0] + 28.0,
            strip[1],
            dismiss[0] - strip[0] - 32.0,
            strip[3],
        ],
        kind.text(),
        12.0,
        colors.text,
        false,
    );
    chrome::label(
        scene,
        dismiss,
        DISMISS_LABEL,
        12.0,
        tokens::text_secondary(colors.dark),
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_banner_moves_above_a_strip_across_it_and_stays_put_otherwise() {
        let ws = [100.0, 50.0, 600.0, 500.0];
        assert_eq!(area_above(ws, std::iter::empty()), ws);
        let low = strip_rect(ws).unwrap();
        // A strip of a pane higher up is out of the way.
        let high = strip_rect([100.0, 50.0, 600.0, 250.0]).unwrap();
        assert_eq!(area_above(ws, [high].into_iter()), ws);
        let area = area_above(ws, [high, low].into_iter());
        let banner_bottom = area[1] + area[3] - BANNER_BAND + 30.0;
        assert!(banner_bottom < low[1], "{area:?} {low:?}");
    }
    use serde_json::json;

    fn list() -> Value {
        json!([
            {"session": "s1", "continuity": "live"},
            {"session": "s2", "continuity": "restored_layout"},
            {"session": "s3", "continuity": "agent_unavailable"},
            {"session": "s4", "continuity": "restarted_shell"},
            {"session": "s5", "continuity": "from-a-newer-service"},
            {"session": "s6"},
            {"session": "s7", "continuity": "restarted_shell", "origin": "recovered_program"},
            {"session": "s8", "continuity": "restored_layout", "recovery_error": "program is unavailable"}
        ])
    }

    #[test]
    fn only_sessions_that_are_not_the_original_process_get_a_strip() {
        let mut n = Notices::default();
        assert!(n.update(&list()));
        assert_eq!(n.kind("s1"), None);
        assert_eq!(n.kind("s2"), Some(Kind::RestoredLayout));
        assert_eq!(n.kind("s3"), Some(Kind::AgentUnavailable));
        assert_eq!(n.kind("s4"), Some(Kind::RestartedShell));
        assert_eq!(n.kind("s5"), None);
        assert_eq!(n.kind("s6"), None);
        assert_eq!(n.kind("s7"), None);
        assert_eq!(n.kind("s8"), Some(Kind::RecoveryFailed));
        assert!(!n.update(&list()), "the same reply changes nothing");
    }

    #[test]
    fn first_input_or_dismiss_clears_it_for_good_and_only_for_that_pane() {
        let mut n = Notices::default();
        n.update(&list());
        assert!(n.clear("s2"));
        assert!(!n.clear("s2"), "already cleared");
        assert!(!n.clear("s1"), "a live pane never had one");
        assert_eq!(n.kind("s2"), None);
        assert_eq!(n.kind("s3"), Some(Kind::AgentUnavailable));
        // A later poll with the same session does not bring it back.
        n.update(&list());
        assert_eq!(n.kind("s2"), None);
    }

    #[test]
    fn a_restored_ssh_pane_says_the_connection_ended_and_is_never_offered_a_resume() {
        let mut n = Notices::default();
        n.update(&json!([
            {"session": "s1", "continuity": "restored_layout", "previous_host": "build box"},
            {"session": "s2", "continuity": "agent_unavailable", "previous_host": "build box"}
        ]));
        for s in ["s1", "s2"] {
            assert_eq!(n.kind(s), Some(Kind::RestoredRemote));
        }
        let t = Kind::RestoredRemote.text();
        assert!(
            t.contains("connection ended")
                && t.contains("local shell")
                && t.contains("new session"),
            "{t}"
        );
        assert!(n.any_shown());
        n.clear("s1");
        n.clear("s2");
        assert!(!n.any_shown());
    }

    #[test]
    fn a_gone_session_is_forgotten() {
        let mut n = Notices::default();
        n.update(&list());
        n.clear("s2");
        n.update(&json!([{"session": "s1", "continuity": "live"}]));
        assert!(n.dismissed.borrow().is_empty());
        assert_eq!(n.kind("s2"), None);
    }

    #[test]
    fn no_text_claims_a_program_is_running() {
        for k in [
            Kind::RestoredLayout,
            Kind::RestartedShell,
            Kind::AgentUnavailable,
            Kind::RestoredRemote,
        ] {
            let t = k.text().to_lowercase();
            assert!(
                !t.contains("running again") && !t.contains("resumed"),
                "{t}"
            );
        }
        assert!(Kind::AgentUnavailable.text().contains("not running"));
        assert!(Kind::RestoredLayout.text().contains("ended"));
    }

    #[test]
    fn small_panes_keep_their_rows_and_the_dismiss_target_is_inside_the_strip() {
        assert_eq!(strip_rect([0.0, 0.0, 120.0, 400.0]), None);
        assert_eq!(strip_rect([0.0, 0.0, 400.0, 60.0]), None);
        let s = strip_rect([10.0, 20.0, 400.0, 300.0]).unwrap();
        assert!(s[1] + s[3] <= 20.0 + 300.0 && s[0] >= 10.0);
        let d = dismiss_rect(s);
        assert!(hits(s, [d[0] + 1.0, d[1] + 1.0]));
        assert!(!hits(d, [s[0] + 1.0, s[1] + 1.0]));
    }
}
