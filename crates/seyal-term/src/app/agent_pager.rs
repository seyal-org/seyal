//! The arrows and "2 of 5" in the header of the agent shown beside its lead.
//!
//! The agents of one request share a tab: the lead on the left, one agent on the right. The
//! others run on without a pane. Picking one here, in the Agents list or with the needs-you
//! jump asks Core's `agent.show` for it; Core decides who is shown, so the command line and
//! agents see the same result.

use super::chrome::ChromeColors;
use super::gpu::{UiScene, UiText};
use super::scene::{PANE_CONTROL_SIZE, Rect, contains, pane_control_count};
use super::*;
use serde_json::json;

/// The pager needs this much header; a narrower one keeps only its words.
const MIN_WIDTH: f32 = 300.0;
const ARROW: f32 = 18.0;
const SIZE: f32 = 12.0;

pub(super) struct Pager {
    pub index: usize,
    pub total: usize,
    pub previous: String,
    pub next: String,
}

pub(super) enum PagerHit {
    Previous(String),
    Next(String),
}

impl Pager {
    fn label(&self) -> String {
        format!("{} of {}", self.index, self.total)
    }

    /// The previous arrow, the words and the next arrow, just left of the pane controls.
    pub(super) fn rects(&self, [x, y, w, _]: Rect) -> [Rect; 3] {
        let words = kit::text_width(&self.label(), SIZE).ceil() + 8.0;
        let controls = pane_control_count(w) as f32 * PANE_CONTROL_SIZE;
        let right = x + w - 8.0 - controls - 6.0;
        let top = y + (scene::HEADER_HEIGHT - ARROW) * 0.5;
        let next = [right - ARROW, top, ARROW, ARROW];
        let label = [next[0] - words, top, words, ARROW];
        let previous = [label[0] - ARROW, top, ARROW, ARROW];
        [previous, label, next]
    }

    /// How far left of the header's right edge the pager reaches.
    pub(super) fn left(&self, bounds: Rect) -> f32 {
        self.rects(bounds)[0][0]
    }
}

impl App {
    /// The pager of `pane`, when it is the agent beside its lead in a two-pane tab.
    pub(super) fn agent_pager(&self, pane: &str, header: Rect) -> Option<Pager> {
        if header[2] < MIN_WIDTH || self.views.len() != 2 {
            return None;
        }
        let agents = &self.panels.activity.agents;
        let me = agents
            .iter()
            .find(|a| a.place.as_ref().is_some_and(|place| place.pane == pane))?;
        let lead = agents
            .iter()
            .find(|a| Some(&a.name) == me.parent.as_ref())?;
        let beside = self.views.iter().find(|view| view.pane != pane)?;
        if lead.place.as_ref()?.pane != beside.pane {
            return None;
        }
        let siblings: Vec<_> = agents
            .iter()
            .filter(|a| a.parent.as_ref() == me.parent.as_ref())
            .collect();
        let at = siblings.iter().position(|a| a.name == me.name)?;
        let n = siblings.len();
        (n > 1).then(|| Pager {
            index: at + 1,
            total: n,
            previous: siblings[(at + n - 1) % n].name.clone(),
            next: siblings[(at + 1) % n].name.clone(),
        })
    }

    /// Tells Core how many cells the tab really has, once each time that changes. Core's
    /// placement guard used to guess it from terminal resizes. Idle windows send nothing.
    pub(super) fn report_tab_grid(&mut self, geometry: &scene::Geometry) {
        let [_, _, w, h] = geometry.workspace;
        let columns = (w * self.scale / self.cell.0).floor();
        // Each pane has its own header; count one of them off so no pane is overrated.
        let rows = ((h - scene::HEADER_HEIGHT) * self.scale / self.cell.1).floor();
        if self.tab.is_empty()
            || !(1.0..=1024.0).contains(&columns)
            || !(1.0..=1024.0).contains(&rows)
        {
            return;
        }
        let grid = (self.tab.clone(), columns as u16, rows as u16);
        if grid == self.reported_grid {
            return;
        }
        // An older Core without the action simply keeps inferring it.
        let _ = self.rt.call(
            "layout.report_grid",
            json!({"tab": grid.0, "columns": grid.1, "rows": grid.2}),
        );
        self.reported_grid = grid;
    }

    pub(super) fn pager_hit(&self, pane: &str, header: Rect, point: [f32; 2]) -> Option<PagerHit> {
        let pager = self.agent_pager(pane, header)?;
        let [previous, _, next] = pager.rects(header);
        if contains(previous, point) {
            Some(PagerHit::Previous(pager.previous))
        } else if contains(next, point) {
            Some(PagerHit::Next(pager.next))
        } else {
            None
        }
    }

    pub(super) fn page_agent(&mut self, hit: PagerHit) {
        let (PagerHit::Previous(name) | PagerHit::Next(name)) = hit;
        self.show_agent_beside_lead(&name);
    }

    /// Asks Core to show `agent` beside its lead and takes the new layout. True when it changed.
    pub(super) fn show_agent_beside_lead(&mut self, agent: &str) -> bool {
        let run = self
            .panels
            .activity
            .agents
            .iter()
            .find(|a| a.name == agent)
            .and_then(|a| a.run_id.clone());
        let mut params = json!({"agent": agent});
        if let Some(run) = run {
            params["run"] = json!(run);
        }
        let shown = matches!(
            self.rt.call("agent.show", params),
            Ok(ref reply) if reply["changed"] == true
        );
        if shown {
            self.refresh_layout();
            self.panels.refreshed = None;
            self.refresh_panels();
            self.force_dirty = true;
        }
        shown
    }
}

pub(super) fn draw(
    scene: &mut UiScene,
    app: &App,
    pager: &Pager,
    header: Rect,
    colors: ChromeColors,
    pointer: [f32; 2],
) {
    let [previous, label, next] = pager.rects(header);
    let quiet = tokens::text_tertiary(colors.dark);
    for (rect, glyph) in [(previous, "\u{2039}"), (next, "\u{203a}")] {
        let hot = app.overlay == Overlay::None && contains(rect, pointer);
        scene.text(UiText {
            rect: [rect[0], rect[1] - 2.0, rect[2], rect[3]],
            text: glyph.into(),
            color: if hot { colors.text } else { quiet },
            size: 18.0,
            align_center: true,
            ..UiText::default()
        });
    }
    scene.text(UiText {
        rect: label,
        text: pager.label(),
        color: tokens::text_secondary(colors.dark),
        size: SIZE,
        align_center: true,
        ..UiText::default()
    });
}
