//! The window side of the agent lifecycle. It presents what Core's `agent.*` actions return and
//! forwards what a person chooses; it holds no lifecycle rules of its own, so everything here can
//! also be done from `seyalctl`, MCP or a tool inside an agent pane.
//!
//! - Palette entries: "Start agent…" (new tab / split / auto grid) and "Hand over to…". They are
//!   the registry's `agent.start` and `agent.handover` with the choice already made.
//! - A state dot in the header of a pane that runs an agent.
//! - Handover cards: who -> whom, the task and how far it got.

use serde_json::{Map, Value, json};

use super::{
    chrome::{ChromeColors, label, shape},
    gpu::UiScene,
    scene::Rect,
};

const START_TAB: &str = "agent.start_tab";
const START_SPLIT: &str = "agent.start_split";
const START_AUTO: &str = "agent.start_auto";
const HANDOVER_TO: &str = "agent.handover_to";
const KINDS: &str = "claude|codex|gemini|opencode|amp|pi|droid|copilot";

/// Entries added to the palette beside the registry's own actions.
pub(super) fn palette_entries() -> Vec<Value> {
    let start = format!("{{kind:{KINDS}, name?, prompt?}}");
    vec![
        json!({"name": START_TAB, "scope": "control", "params": start,
            "description": "Start agent… in a new tab named after it"}),
        json!({"name": START_AUTO, "scope": "control", "params": start,
            "description": "Start agent… beside this pane, filling the tab as a grid"}),
        json!({"name": START_SPLIT, "scope": "control", "params": start,
            "description": "Start agent… splitting this pane to the right"}),
        json!({"name": HANDOVER_TO, "scope": "control", "params": "{to, task, notes?}",
            "description": "Hand over to… another agent with a task and context"}),
    ]
}

/// A palette choice made concrete: the real action and the values already decided.
pub(super) struct Resolved {
    pub action: String,
    pub preset: Map<String, Value>,
}

/// Maps a palette entry to its action. `focused_pane` anchors a placement; `focused_agent` is the
/// sender of a handover (the agent in the pane in front).
pub(super) fn resolve(name: &str, focused_pane: &str, focused_agent: Option<&str>) -> Resolved {
    let mut preset = Map::new();
    let action = match name {
        START_TAB | START_SPLIT | START_AUTO => {
            let placement = match name {
                START_TAB => "tab",
                START_SPLIT => "split",
                _ => "auto",
            };
            preset.insert("placement".into(), json!(placement));
            if !focused_pane.is_empty() {
                preset.insert("anchor".into(), json!(focused_pane));
            }
            "agent.start"
        }
        HANDOVER_TO => {
            if let Some(from) = focused_agent {
                preset.insert("from".into(), json!(from));
            }
            "agent.handover"
        }
        other => other,
    };
    Resolved {
        action: action.to_owned(),
        preset,
    }
}

/// `notes` entered in the handover form belong under `context`.
pub(super) fn shape_params(action: &str, mut params: Value) -> Value {
    if action == "agent.handover"
        && let Some(notes) = params.as_object_mut().and_then(|o| o.remove("notes"))
    {
        params["context"] = json!({"notes": notes});
    }
    params
}

/// How an agent shows in one small dot, the same everywhere (tab, pane header, sidebar):
/// hollow = idle, filled grey = working, filled red = needs the person, half filled = finished
/// but not looked at yet, faint = unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dot {
    Unknown,
    Idle,
    Working,
    Unseen,
    Blocked,
}

impl Dot {
    pub(crate) fn of(state: &str, unseen: bool) -> Dot {
        match state {
            "blocked" => Dot::Blocked,
            "working" => Dot::Working,
            "idle" | "done" if unseen => Dot::Unseen,
            "idle" | "done" => Dot::Idle,
            _ => Dot::Unknown,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Dot::Blocked => "needs you",
            Dot::Unseen => "finished",
            Dot::Working => "working",
            Dot::Idle => "idle",
            Dot::Unknown => "unknown",
        }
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
            Dot::Working => 2,
            Dot::Unseen => 3,
            Dot::Blocked => 4,
        };
        rank(self).cmp(&rank(other))
    }
}

/// The pane-header status an agent dot stands for, so the Agents card and the pane headers
/// share one vocabulary. An unknown state has none.
pub(super) fn dot_status(dot: Dot) -> Option<super::appearance::Status> {
    use super::appearance::Status;
    match dot {
        Dot::Blocked => Some(Status::AwaitingInput),
        Dot::Working => Some(Status::Working),
        Dot::Unseen => Some(Status::Completed),
        Dot::Idle => Some(Status::Idle),
        Dot::Unknown => None,
    }
}

/// Draws the agent's state mark in `rect` (a square): the same ring and glyph as a pane header.
pub(super) fn draw_dot(scene: &mut UiScene, rect: Rect, dot: Dot, colors: ChromeColors) {
    match dot_status(dot) {
        Some(status) => super::chrome::status_mark(scene, rect, status, colors),
        None => {
            let [x, y, w, h] = rect;
            shape(
                scene,
                [x + w * 0.35, y + h * 0.35, w * 0.3, h * 0.3],
                w * 0.15,
                colors.border,
                [0; 4],
            );
        }
    }
}

/// One handover as the window shows it.
#[derive(Debug, PartialEq)]
pub(super) struct Card {
    pub title: String,
    pub detail: String,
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

/// Cards for handovers still in flight, and for finished ones for a short while.
pub(super) fn cards(handovers: &Value) -> Vec<Card> {
    let mut out: Vec<Card> = handovers
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| match h["status"].as_str() {
            Some("queued" | "running") => true,
            Some(_) => h["age_ms"].as_u64().unwrap_or(u64::MAX) < 30_000,
            None => false,
        })
        .map(|h| Card {
            title: format!(
                "{} → {}  ·  {}",
                h["from"].as_str().unwrap_or("?"),
                h["to"].as_str().unwrap_or("?"),
                h["summary"].as_str().unwrap_or("")
            ),
            detail: status_text(
                h["status"].as_str().unwrap_or(""),
                h["delivery"].as_str().unwrap_or(""),
            )
            .to_owned(),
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
        shape(scene, [x, y, w, 40.0], 8.0, colors.surface, colors.border);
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
            &card.detail,
            11.0,
            colors.muted,
            false,
        );
        y += 46.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_entries_choose_placement_and_anchor() {
        let r = resolve(START_AUTO, "p3", None);
        assert_eq!(r.action, "agent.start");
        assert_eq!(r.preset["placement"], "auto");
        assert_eq!(r.preset["anchor"], "p3");
        assert_eq!(resolve(START_TAB, "", None).preset.get("anchor"), None);
        assert_eq!(resolve("pane.close", "p1", None).action, "pane.close");
    }

    #[test]
    fn a_handover_is_sent_by_the_agent_in_front() {
        let r = resolve(HANDOVER_TO, "p1", Some("lead"));
        assert_eq!(r.action, "agent.handover");
        assert_eq!(r.preset["from"], "lead");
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
    fn the_palette_entries_name_real_parameters() {
        for e in palette_entries() {
            assert!(e["params"].as_str().unwrap().starts_with('{'));
            assert!(e["name"].as_str().unwrap().starts_with("agent."));
        }
    }

    #[test]
    fn agent_rows_share_the_pane_header_status_marks_and_never_rely_on_colour() {
        use crate::app::appearance::Appearance;
        let colors = Appearance::default().colors(true, false);
        let draw = |dot| {
            let mut scene = UiScene::default();
            draw_dot(&mut scene, [0.0, 0.0, 13.0, 13.0], dot, colors);
            scene
        };
        let glyph = |dot| draw(dot).texts().first().map(|t| t.text.clone());
        assert_eq!(glyph(Dot::Blocked).as_deref(), Some("!"));
        assert_eq!(glyph(Dot::Unseen).as_deref(), Some("\u{2713}"));
        assert_eq!(glyph(Dot::Idle).as_deref(), Some("\u{2013}"));
        // Working is a ring with a dot, drawn rather than typed.
        let working = draw(Dot::Working);
        assert!(working.texts().is_empty());
        assert_eq!(working.shapes().len(), 2);
        assert_eq!(dot_status(Dot::Unknown), None);
        // Same colour and glyph as the pane header's chip for the same status.
        let mut chip = UiScene::default();
        crate::app::chrome::status_mark(
            &mut chip,
            [0.0, 0.0, 13.0, 13.0],
            crate::app::appearance::Status::AwaitingInput,
            colors,
        );
        assert!(chip.texts()[0] == draw(Dot::Blocked).texts()[0]);
    }
}
