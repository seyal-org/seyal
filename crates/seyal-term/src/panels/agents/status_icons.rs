//! Semantic status glyphs and the motion budget for visible agent rows.

use super::{AgentNode, ChromeColors, Dot, NONE, PanelsState, Point, Rect, Status, UiScene, shape};
use crate::app::gpu::{Motion, UiShape};
use std::time::Instant;

pub(in crate::app::panels) const STATUS_ICON_SIZE: f32 = 22.0;

/// Motion for the currently drawn agent rows. The pane signal budget is kept separate.
#[derive(Default)]
pub(in crate::app) struct AgentIconMotion {
    now: Option<Instant>,
    remaining: u8,
    pub active: bool,
    pub next_settle: Option<Instant>,
}

impl AgentIconMotion {
    pub(in crate::app) fn new(now: Option<Instant>) -> Self {
        Self {
            now,
            remaining: 8,
            ..Self::default()
        }
    }

    /// Motion for a tab row's icon, which has only the tab's most urgent status: working and
    /// background work sweep, a wait for the person pulses.
    pub(in crate::app::panels) fn for_status(&mut self, status: Status) -> Motion {
        if self.now.is_none() || self.remaining == 0 {
            return Motion::None;
        }
        let motion = match status {
            Status::Working | Status::Running | Status::Background(_) => Motion::Sweep,
            Status::Approval | Status::AwaitingInput => Motion::Pulse,
            _ => return Motion::None,
        };
        self.remaining -= 1;
        self.active = true;
        motion
    }

    pub(super) fn for_agent(&mut self, agent: &AgentNode) -> Motion {
        let Some(now) = self.now.filter(|_| self.remaining > 0) else {
            return Motion::None;
        };
        let motion = match agent.dot {
            Dot::Working | Dot::Background => Motion::Sweep,
            // An agent waiting for the person keeps pulsing until it is answered.
            Dot::Approval | Dot::Blocked => Motion::Pulse,
            _ => {
                let Some(end) = agent.icon_until.filter(|end| *end > now) else {
                    return Motion::None;
                };
                self.next_settle = Some(self.next_settle.map_or(end, |next| next.min(end)));
                Motion::Pulse
            }
        };
        self.remaining -= 1;
        self.active = true;
        motion
    }
}

/// The icon a tab row's status word stands for. An agent whose state is not known has the
/// word `UNKNOWN_WORD` with a neutral status.
pub(in crate::app::panels) fn dot_for(status: Status, word: &str) -> Dot {
    if word == super::UNKNOWN_WORD {
        return Dot::Unknown;
    }
    match status {
        Status::Working | Status::Running => Dot::Working,
        Status::AwaitingInput => Dot::Blocked,
        Status::Approval => Dot::Approval,
        Status::Background(_) => Dot::Background,
        Status::Succeeded | Status::Completed => Dot::Unseen,
        Status::Failed => Dot::Failed,
        Status::Idle | Status::Exited => Dot::Idle,
        Status::Stale => Dot::Unknown,
    }
}

/// State glyphs use distinct silhouettes and the shared status colours. At least one detail
/// carries the GPU motion while the rest of the glyph stays legible through the cycle.
pub(in crate::app::panels) fn draw_status_icon(
    scene: &mut UiScene,
    [x, y]: Point,
    dot: Dot,
    motion: Motion,
    colors: ChromeColors,
) {
    let status = PanelsState::dot_status(dot).unwrap_or(Status::Idle);
    let ink = colors.status_ink(status);
    let mut tint = colors.status_color(status);
    tint[3] = if colors.dark { 40 } else { 36 };
    shape(
        scene,
        [x, y, STATUS_ICON_SIZE, STATUS_ICON_SIZE],
        7.0,
        tint,
        NONE,
    );
    let at = |dx, dy| {
        [
            x + STATUS_ICON_SIZE / 2.0 + dx,
            y + STATUS_ICON_SIZE / 2.0 + dy,
        ]
    };
    let stroke = |scene: &mut UiScene, (ax, ay), (bx, by)| {
        scene.shape(UiShape::stroke(at(ax, ay), at(bx, by), 1.55, ink));
    };
    let mark = |scene: &mut UiScene, [dx, dy, w, h]: Rect, radius, border, motion| {
        let [x, y] = at(dx, dy);
        scene.shape(UiShape {
            rect: [x, y, w, h],
            fill: if border { NONE } else { ink },
            border: if border { ink } else { NONE },
            radii: [radius; 4],
            motion,
            ..UiShape::default()
        });
    };
    match dot {
        Dot::Working => {
            for (x, h) in [(-5.0, 5.0), (-1.0, 11.0), (3.0, 7.0)] {
                mark(scene, [x, -h / 2.0, 2.0, h], 1.0, false, motion);
            }
        }
        Dot::Background => {
            mark(scene, [-6.5, -6.5, 13.0, 13.0], 6.5, true, motion);
            stroke(scene, (0.0, -3.5), (0.0, 0.0));
            stroke(scene, (0.0, 0.0), (3.0, 1.5));
        }
        Dot::Approval => {
            mark(scene, [-6.5, -6.5, 13.0, 13.0], 6.5, true, motion);
            stroke(scene, (0.0, -3.5), (0.0, 0.5));
            mark(scene, [-0.9, 2.2, 1.8, 1.8], 0.9, false, Motion::None);
        }
        Dot::Blocked => {
            mark(scene, [-6.5, -5.0, 13.0, 9.5], 2.5, true, Motion::None);
            stroke(scene, (-3.5, 4.0), (-4.5, 6.0));
            for x in [-3.8, -0.8, 2.2] {
                mark(scene, [x, -1.0, 1.6, 1.6], 0.8, false, motion);
            }
        }
        Dot::Failed | Dot::Unseen => {
            mark(scene, [-6.5, -6.5, 13.0, 13.0], 6.5, true, motion);
            if dot == Dot::Failed {
                stroke(scene, (-2.5, -2.5), (2.5, 2.5));
                stroke(scene, (-2.5, 2.5), (2.5, -2.5));
            } else {
                stroke(scene, (-3.5, 0.0), (-1.0, 2.5));
                stroke(scene, (-1.0, 2.5), (3.5, -2.5));
            }
        }
        Dot::Idle => {
            for x in [-3.5, 1.5] {
                mark(scene, [x, -4.5, 2.0, 9.0], 0.8, false, motion);
            }
        }
        Dot::Unknown => {
            stroke(scene, (-2.8, -3.0), (-1.5, -5.0));
            stroke(scene, (-1.5, -5.0), (1.8, -5.0));
            stroke(scene, (1.8, -5.0), (3.0, -2.2));
            stroke(scene, (3.0, -2.2), (0.0, 0.0));
            stroke(scene, (0.0, 0.0), (0.0, 1.7));
            mark(scene, [-1.0, 3.5, 2.0, 2.0], 1.0, false, motion);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Activity, parse_activity};
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn agent_icon_motion_tracks_state_changes_and_settles_for_idle_rows() {
        let now = Instant::now();
        let report = |state: &str| {
            parse_activity(&json!({
                "activity": {"agents": [{"agent": "builder", "state": state}]}
            }))
        };
        let mut activity = report("working");
        activity.track_icon_changes(&Activity::default(), now);
        let later = now + Duration::from_secs(8);
        let mut motion = AgentIconMotion::new(Some(later));
        assert_eq!(motion.for_agent(&activity.agents[0]), Motion::Sweep);
        assert!(motion.next_settle.is_none());

        let mut idle = report("idle");
        idle.track_icon_changes(&activity, later);
        let mut motion = AgentIconMotion::new(Some(later));
        assert_eq!(motion.for_agent(&idle.agents[0]), Motion::Pulse);
        let end = motion.next_settle.unwrap();
        let mut same = report("idle");
        same.track_icon_changes(&idle, end);
        assert_eq!(same.agents[0].icon_until, Some(end));
        let mut quiet = AgentIconMotion::new(Some(end));
        assert_eq!(quiet.for_agent(&same.agents[0]), Motion::None);
        assert!(!quiet.active);
        let waiting = report("blocked");
        let mut motion = AgentIconMotion::new(Some(later));
        assert_eq!(motion.for_agent(&waiting.agents[0]), Motion::Pulse);
        assert!(motion.active && motion.next_settle.is_none());
        assert_eq!(
            AgentIconMotion::new(None).for_agent(&activity.agents[0]),
            Motion::None
        );
    }

    #[test]
    fn a_title_mark_stands_in_for_a_state_nothing_reports_and_never_overrides_one() {
        use crate::app::panels::{TitleMark, pane_rows};
        let rows = |mark: Option<TitleMark>| {
            let word = match mark {
                Some(TitleMark::Working) => json!("working"),
                Some(TitleMark::Idle) => json!("idle"),
                None => json!(null),
            };
            pane_rows(&json!({"rows": [{"pane": "p1", "title": "x", "title_mark": word}]}))
        };
        let agents = |state: &str| {
            parse_activity(&json!({"activity": {"agents": [
                {"agent": "claude", "state": state, "pane": "p1", "tab": "t1", "workspace": "w1"}
            ]}}))
        };
        let mut unknown = agents("unknown");
        unknown.infer_from_titles(&rows(Some(TitleMark::Working)));
        assert_eq!(unknown.agents[0].dot, Dot::Working);
        assert!(unknown.agents[0].inferred);
        let mut resting = agents("unknown");
        resting.infer_from_titles(&rows(Some(TitleMark::Idle)));
        assert_eq!(resting.agents[0].dot, Dot::Idle);
        let mut none = agents("unknown");
        none.infer_from_titles(&rows(None));
        assert_eq!(none.agents[0].dot, Dot::Unknown);
        assert!(!none.agents[0].inferred);
        // A reported state is never replaced by the title.
        let mut reported = agents("blocked");
        reported.infer_from_titles(&rows(Some(TitleMark::Working)));
        assert_eq!(reported.agents[0].dot, Dot::Blocked);
        assert!(!reported.agents[0].inferred);
    }
}
