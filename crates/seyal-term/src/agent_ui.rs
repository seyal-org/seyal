//! The window side of the agent lifecycle. It presents what Core's `agent.*` actions return and
//! forwards what a person chooses; it holds no lifecycle rules of its own, so everything here can
//! also be done from `seyalctl`, MCP or a tool inside an agent pane.
//!
//! - A state dot in the header of a pane that runs an agent.
//! - Handover cards: who -> whom, the task and how far it got.

use serde_json::{Value, json};

use super::{
    chrome::{ChromeColors, label},
    gpu::UiScene,
    scene::Rect,
};

/// `notes` entered in the handover form belong under `context`.
pub(super) fn shape_params(action: &str, mut params: Value) -> Value {
    if action == "agent.handover"
        && let Some(notes) = params.as_object_mut().and_then(|o| o.remove("notes"))
    {
        params["context"] = json!({"notes": notes});
    }
    params
}

/// Why an agent waits, as Core's `wait` object says it. A kind this client does not know, or a
/// `wait` that is missing (an older Core), gives no `Wait`; the plain state still shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WaitKind {
    Approval,
    Input,
    Background,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Wait {
    pub kind: WaitKind,
    /// Tasks still running (background only), when Core says.
    pub background: Option<u32>,
    pub detail: Option<String>,
    /// When the wait began, in seconds since the epoch, when Core says how long ago.
    pub since_unix: Option<u64>,
}

impl Wait {
    pub(super) fn parse(value: &Value) -> Option<Wait> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Self::parse_at(value, now)
    }

    pub(super) fn parse_at(value: &Value, now_unix: u64) -> Option<Wait> {
        let kind = match value["kind"].as_str()? {
            "approval" => WaitKind::Approval,
            "input" => WaitKind::Input,
            "background" => WaitKind::Background,
            _ => return None,
        };
        Some(Wait {
            kind,
            background: value["background"]["count"]
                .as_u64()
                .map(|n| n.min(u64::from(u32::MAX)) as u32),
            detail: value["detail"]
                .as_str()
                .map(|d| super::panels::plain(d, 120))
                .filter(|d| !d.is_empty()),
            since_unix: value["since_ms"]
                .as_u64()
                .map(|ms| now_unix.saturating_sub(ms / 1000)),
        })
    }

    /// The status a waiting pane shows, with the background count.
    pub(super) fn status(&self) -> super::appearance::Status {
        use super::appearance::Status;
        match self.kind {
            WaitKind::Approval => Status::Approval,
            WaitKind::Input => Status::AwaitingInput,
            WaitKind::Background => Status::Background(self.background),
        }
    }

    /// "Approval (Bash)": what a notification says.
    pub(super) fn headline(&self) -> String {
        let mut text = self.status().label();
        if let Some(detail) = self
            .detail
            .as_deref()
            .filter(|_| self.kind == WaitKind::Approval)
        {
            text.push_str(&format!(" ({detail})"));
        }
        text
    }
}

/// `hh:mm UTC` of a Unix time. UTC because the local zone needs the C library (unsafe), which
/// this client does not allow; the zone is named so the time is never misread.
pub(super) fn clock_text(unix: u64) -> String {
    let minutes = unix / 60 % (24 * 60);
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

/// How an agent shows in one small dot, the same everywhere (tab, pane header, sidebar):
/// hollow = idle, filled grey = working, amber = needs the person (`!` approval, `?` input),
/// half filled = finished but not looked at yet, a dotted ring = idle with background work,
/// a cross = failed (not a need for the person: it ranks below it), faint = unknown. A state
/// this window does not know is `Unknown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dot {
    Unknown,
    Idle,
    Background,
    Working,
    Unseen,
    Failed,
    /// A question or dialog, or a blocked agent that did not say why.
    Blocked,
    Approval,
}

impl Dot {
    #[cfg(test)]
    pub(crate) fn of(state: &str, unseen: bool) -> Dot {
        Self::with_wait(state, unseen, None)
    }

    /// The dot for `state`, refined by why the agent waits when Core said.
    pub(crate) fn with_wait(state: &str, unseen: bool, wait: Option<&Wait>) -> Dot {
        match (state, wait.map(|w| w.kind)) {
            ("blocked", Some(WaitKind::Approval)) => Dot::Approval,
            ("blocked", _) => Dot::Blocked,
            ("idle", Some(WaitKind::Background)) => Dot::Background,
            ("failed", _) => Dot::Failed,
            ("working", _) => Dot::Working,
            ("idle" | "done", _) if unseen => Dot::Unseen,
            ("idle" | "done", _) => Dot::Idle,
            _ => Dot::Unknown,
        }
    }

    /// An approval or a question: the person has to act. Background work does not count.
    pub(crate) fn needs_you(self) -> bool {
        matches!(self, Dot::Blocked | Dot::Approval)
    }
}

impl PartialOrd for Dot {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Dot {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let rank = |d: &Dot| match d {
            Dot::Unknown => 0,
            Dot::Idle => 1,
            Dot::Background => 2,
            Dot::Working => 3,
            Dot::Unseen => 4,
            Dot::Failed => 5,
            Dot::Blocked => 6,
            Dot::Approval => 7,
        };
        rank(self).cmp(&rank(other))
    }
}

/// What the state label of an agent says.
pub(super) fn state_text(state: &str) -> &'static str {
    // One vocabulary: the words of `Status`, so no surface names a state differently.
    super::appearance::Status::parse(state).map_or("Unknown", super::appearance::Status::word)
}

/// One handover as the window shows it.
#[derive(Debug, PartialEq)]
pub(super) struct Card {
    pub title: String,
    pub detail: String,
    attention: Option<String>,
}

impl Card {
    fn visible_detail(&self) -> &str {
        self.attention.as_deref().unwrap_or(&self.detail)
    }
}

fn status_text(status: &str, delivery: &str) -> &'static str {
    match (status, delivery) {
        ("queued", _) => "waiting for the agent to be idle",
        ("running", _) => "delivered · working",
        ("result_ready", _) => "result received",
        ("undelivered", "agent_gone") => "not delivered · agent closed",
        ("undelivered", _) => "not delivered",
        ("closed", _) | ("parent_closed", _) => "ended",
        _ => "",
    }
}

fn handover_detail(handover: &Value) -> &'static str {
    let status = handover["status"].as_str().unwrap_or("");
    if status == "child_finished_without_result" {
        if handover["inferred"]["source"]
            .as_str()
            .is_some_and(|source| source != "unavailable")
        {
            "turn ended · reply inferred"
        } else {
            "turn ended · no report"
        }
    } else if status == "running" && handover["needs_attention"]["kind"] == "input_pending" {
        "prompt still in the agent's input"
    } else {
        status_text(status, handover["delivery"].as_str().unwrap_or(""))
    }
}

fn handover_attention(handover: &Value) -> Option<String> {
    let status = handover["status"].as_str().unwrap_or("");
    let attention = &handover["needs_attention"];
    if matches!(status, "queued" | "running")
        && matches!(
            attention["kind"].as_str(),
            Some("approval" | "rate_limited")
        )
        && let Some(reason) = attention["reason"].as_str()
    {
        return Some(format!("needs attention · {reason}"));
    }
    None
}

/// Cards for handovers still in flight, and for finished ones for a short while.
pub(super) fn cards(handovers: &Value) -> Vec<Card> {
    let mut out: Vec<Card> = handovers
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| match h["status"].as_str() {
            Some("queued" | "running") => true,
            Some(_) => {
                h["outcome_age_ms"]
                    .as_u64()
                    .or_else(|| h["age_ms"].as_u64())
                    .unwrap_or(u64::MAX)
                    < 30_000
            }
            None => false,
        })
        .map(|h| Card {
            attention: handover_attention(h),
            title: format!(
                "{} → {}  ·  {}",
                h["from"].as_str().unwrap_or("?"),
                h["to"].as_str().unwrap_or("?"),
                h["summary"].as_str().unwrap_or("")
            ),
            detail: handover_detail(h).to_owned(),
        })
        .collect();
    out.truncate(3);
    out
}

/// Draws the cards in the bottom right of the workspace.
pub(super) fn draw_cards(
    scene: &mut UiScene,
    workspace: Rect,
    colors: ChromeColors,
    cards: &[Card],
) {
    let w = (workspace[2] - 16.0).min(380.0);
    let x = workspace[0] + workspace[2] - w - 8.0;
    // Bottom right: the top right holds each pane's own controls.
    let mut y = workspace[1] + workspace[3] - 8.0 - 46.0 * cards.len() as f32 + 6.0;
    for card in cards {
        super::kit::popover_surface(
            scene,
            [x, y, w, 40.0],
            super::kit::Radius::HoverCard,
            colors,
        );
        label(
            scene,
            [x + 12.0, y + 3.0, w - 24.0, 18.0],
            &card.title,
            12.0,
            colors.text,
            true,
        );
        label(
            scene,
            [x + 12.0, y + 21.0, w - 24.0, 15.0],
            card.visible_detail(),
            11.0,
            super::tokens::text_secondary(colors.dark),
            false,
        );
        y += 46.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handover_cards_show_the_reason_a_person_is_needed() {
        let handovers = json!([
            {"status": "queued", "needs_attention": {"kind": "approval", "reason": "Trust this folder?"}},
            {"status": "running", "delivery": "delivered", "needs_attention": {
                "kind": "rate_limited", "reason": "You’ve hit your usage limit. Try again at 9:30 PM."
            }},
        ]);
        let cards = cards(&handovers);
        assert_eq!(
            cards[0].visible_detail(),
            "needs attention · Trust this folder?"
        );
        assert_eq!(
            cards[1].visible_detail(),
            "needs attention · You’ve hit your usage limit. Try again at 9:30 PM."
        );
    }

    #[test]
    fn a_handover_is_sent_by_the_agent_in_front() {
        let p = shape_params(
            "agent.handover",
            json!({"to": "b", "task": "t", "notes": "n"}),
        );
        assert_eq!(p["context"]["notes"], "n");
        assert!(p.get("notes").is_none());
    }

    #[test]
    fn cards_show_flight_and_fade_when_old() {
        let h = json!([
            {"from": "a", "to": "b", "summary": "review", "status": "running", "delivery": "delivered", "age_ms": 999999},
            {"from": "a", "to": "c", "summary": "old", "status": "result_ready", "delivery": "delivered", "age_ms": 999999},
            {"from": "a", "to": "d", "summary": "fresh", "status": "result_ready", "delivery": "delivered", "age_ms": 10},
        ]);
        let c = cards(&h);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].title, "a → b  ·  review");
        assert_eq!(c[0].detail, "delivered · working");
        assert_eq!(c[1].detail, "result received");
    }

    #[test]
    fn a_recent_handover_outcome_names_the_reply_without_using_its_task_age() {
        let handovers = json!([
            {"status":"child_finished_without_result", "age_ms":65_000, "outcome_age_ms":500,
                "inferred":{"source":"hook"}},
            {"status":"child_finished_without_result", "age_ms":66_000, "outcome_age_ms":600,
                "inferred":{"source":"unavailable"}},
            {"status":"child_finished_without_result", "age_ms":70_000, "outcome_age_ms":31_000},
            {"status":"running", "age_ms":70_000, "delivery":"delivered"},
        ]);
        let cards = cards(&handovers);
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].detail, "turn ended · reply inferred");
        assert_eq!(cards[1].detail, "turn ended · no report");
        assert_eq!(cards[2].detail, "delivered · working");
    }

    #[test]
    fn a_delivered_prompt_left_in_the_input_is_not_shown_as_working() {
        let handovers = json!([{
            "from": "lead", "to": "worker", "status": "running", "delivery": "delivered",
            "needs_attention": {"kind": "input_pending"}
        }]);
        assert_eq!(
            cards(&handovers)[0].detail,
            "prompt still in the agent's input"
        );
    }

    #[test]
    fn wait_parses_known_kinds_and_ignores_the_rest() {
        let w = Wait::parse_at(
            &json!({"kind":"background","source":"reported","background":{"count":3,"types":["bash"]},
                "since_ms":120_000}),
            1_000_000,
        )
        .unwrap();
        assert_eq!(w.kind, WaitKind::Background);
        assert_eq!(w.background, Some(3));
        assert_eq!(w.since_unix, Some(1_000_000 - 120));
        assert_eq!(w.status().label(), "Waiting on background (3)");
        let ask = Wait::parse_at(&json!({"kind":"approval","detail":"Bash"}), 0).unwrap();
        assert_eq!(ask.headline(), "Approval (Bash)");
        // Unknown kinds, a missing object (older Core) and a non-object give nothing.
        assert_eq!(Wait::parse_at(&json!({"kind":"later"}), 0), None);
        assert_eq!(Wait::parse_at(&Value::Null, 0), None);
        assert_eq!(Wait::parse_at(&json!("approval"), 0), None);
    }

    #[test]
    fn the_dot_follows_the_wait_and_only_approval_and_input_need_you() {
        let wait = |kind| Wait::parse_at(&json!({"kind": kind}), 0);
        assert_eq!(
            Dot::with_wait("blocked", false, wait("approval").as_ref()),
            Dot::Approval
        );
        assert_eq!(
            Dot::with_wait("blocked", false, wait("input").as_ref()),
            Dot::Blocked
        );
        // No wait (older Core): the plain state decides.
        assert_eq!(Dot::with_wait("blocked", false, None), Dot::Blocked);
        assert_eq!(
            Dot::with_wait("idle", true, wait("background").as_ref()),
            Dot::Background
        );
        // A wait that does not fit the state is ignored.
        assert_eq!(
            Dot::with_wait("working", false, wait("background").as_ref()),
            Dot::Working
        );
        assert!(Dot::Approval.needs_you() && Dot::Blocked.needs_you());
        assert!(!Dot::Background.needs_you() && !Dot::Working.needs_you());
        assert!(Dot::Approval > Dot::Blocked && Dot::Blocked > Dot::Background);
    }

    #[test]
    fn the_clock_is_hh_mm_utc() {
        assert_eq!(clock_text(0), "00:00 UTC");
        assert_eq!(clock_text(1_700_000_000), "22:13 UTC");
    }
}
