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
/// Core's default for the smallest readable pane (`agents.min_pane_columns`).
const MIN_PANE_COLUMNS: u32 = 50;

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
    /// The pager of `pane`: on the agent beside its lead in a two-pane tab, or, in a window too
    /// narrow for two readable panes, on the one pane of a request, which pages through the lead
    /// and its agents.
    pub(super) fn agent_pager(&self, pane: &str, header: Rect) -> Option<Pager> {
        if header[2] < MIN_WIDTH {
            return None;
        }
        let agents = &self.panels.activity.agents;
        // An agent with a tab of its own is not paged to here: Core shows it where it is.
        let here = |a: &&panels::AgentNode| {
            a.place
                .as_ref()
                .is_none_or(|place| place.tab.is_empty() || place.tab == self.tab)
        };
        let me = agents
            .iter()
            .find(|a| a.place.as_ref().is_some_and(|place| place.pane == pane))?;
        let members: Vec<_> = match self.views.len() {
            2 => {
                let lead = agents
                    .iter()
                    .find(|a| Some(&a.name) == me.parent.as_ref())?;
                let beside = self.views.iter().find(|view| view.pane != pane)?;
                if lead.place.as_ref()?.pane != beside.pane {
                    return None;
                }
                agents
                    .iter()
                    .filter(|a| a.parent == me.parent)
                    .filter(here)
                    .collect()
            }
            1 if self.tab_is_narrow() => {
                let lead = match &me.parent {
                    Some(parent) => agents.iter().find(|a| &a.name == parent)?,
                    None => me,
                };
                std::iter::once(lead)
                    .chain(
                        agents
                            .iter()
                            .filter(|a| a.parent.as_ref() == Some(&lead.name))
                            .filter(here),
                    )
                    .collect()
            }
            _ => return None,
        };
        let at = members.iter().position(|a| a.name == me.name)?;
        let n = members.len();
        (n > 1).then(|| Pager {
            index: at + 1,
            total: n,
            previous: members[(at + n - 1) % n].name.clone(),
            next: members[(at + 1) % n].name.clone(),
        })
    }

    /// Whether the tab has too few columns for two panes of the smallest readable width.
    pub(super) fn tab_is_narrow(&self) -> bool {
        (1..2 * MIN_PANE_COLUMNS + 1).contains(&u32::from(self.reported_grid.1))
    }

    /// The agent the next or previous arrow of the pager in front of the person goes to.
    pub(super) fn step_agent_in(&mut self, pane: &str, forward: bool) -> bool {
        let header = [0.0, 0.0, MIN_WIDTH, scene::HEADER_HEIGHT];
        let Some(pager) = self.agent_pager(pane, header) else {
            return false;
        };
        let name = if forward { pager.next } else { pager.previous };
        self.show_agent_beside_lead(&name)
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

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    fn start(rt: &Arc<Runtime>, name: &str, extra: Value) -> Value {
        let mut p = json!({"name":name,"kind":"standin","argv":["/bin/cat"]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        rt.call("agent.start", p).unwrap()
    }

    /// A lead with one agent beside it and two without a pane, in a window on the service.
    fn request() -> (Arc<Runtime>, App, Vec<String>) {
        let rt = Runtime::new();
        let ws = rt
            .call("workspace.create", json!({"name":"request"}))
            .unwrap();
        let lead = start(
            &rt,
            "lead",
            json!({"workspace":ws["workspace"],"placement":"tab"}),
        );
        start(
            &rt,
            "w1",
            json!({"parent":"lead","placement":"split","anchor":lead["pane"],"focus":false}),
        );
        for name in ["w2", "w3"] {
            let hidden = start(&rt, name, json!({"parent":"lead"}));
            if let Some(pane) = hidden["pane"].as_str() {
                rt.call("pane.detach", json!({"pane":pane})).unwrap();
            }
        }
        let sessions = ["lead", "w1", "w2", "w3"]
            .map(|n| {
                rt.call("agent.describe", json!({"agent":n})).unwrap()["session"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .to_vec();
        let tab = rt.call("agent.list", json!({})).unwrap()[0]["tab"]["id"].clone();
        rt.call("tab.activate", json!({"tab":tab})).unwrap();
        rt.call("pane.focus", json!({"pane":lead["pane"]})).unwrap();
        let mut app = App::with_runtime(None, rt.clone());
        app.viewport_size = (1280, 760);
        app.cell = (8.0, 16.0);
        app.refresh_layout();
        app.refresh_panels();
        (rt, app, sessions)
    }

    fn point_at(app: &mut App, rect: Rect) {
        app.cursor_moved(PhysicalPosition::new(
            f64::from((rect[0] + rect[2] * 0.5) * app.scale),
            f64::from((rect[1] + rect[3] * 0.5) * app.scale),
        ));
    }

    fn shown_sessions(rt: &Arc<Runtime>) -> Vec<String> {
        rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["session"].as_str().unwrap().to_owned())
            .collect()
    }

    fn text_of(rt: &Arc<Runtime>, session: &str) -> String {
        rt.call("session.read", json!({"session":session})).unwrap()["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn wait_for(rt: &Arc<Runtime>, session: &str, text: &str) {
        let got = rt
            .call(
                "session.wait",
                json!({"session":session,"contains":text,"timeout_ms":20000}),
            )
            .unwrap();
        assert_eq!(got["matched"], true, "{text} never reached {session}");
    }

    #[test]
    fn typed_letters_reach_only_the_focused_pane_while_agents_ask_and_the_jump_shows_the_hidden_one()
     {
        let (rt, mut app, s) = request();
        // One agent that is shown asks, and one that is hidden asks.
        for agent in ["w1", "w2"] {
            rt.call("agent.report", json!({"agent":agent,"state":"blocked"}))
                .unwrap();
        }
        let lead_pane = app.focused.clone();
        app.ime_commit("kept".into());
        wait_for(&rt, &s[0], "kept");
        assert!(!text_of(&rt, &s[1]).contains("kept"));
        assert!(!text_of(&rt, &s[2]).contains("kept"));
        assert_eq!(app.focused, lead_pane, "your panes did not move");
        assert_eq!(shown_sessions(&rt).len(), 2);
        // The jump brings the hidden one that needs you to the right pane.
        rt.call("agent.report", json!({"agent":"w1","state":"working"}))
            .unwrap();
        app.run_command(crate::app::keys::Command::JumpToAttention);
        assert_eq!(shown_sessions(&rt), vec![s[0].clone(), s[2].clone()]);
        app.ime_commit("asked".into());
        wait_for(&rt, &s[2], "asked");
        assert!(!text_of(&rt, &s[0]).contains("asked"));
    }

    #[test]
    fn clicking_the_arrows_pages_the_agents_and_each_arrow_is_an_accessible_button() {
        let (rt, mut app, s) = request();
        let right = app
            .views
            .iter()
            .find(|v| v.session == s[1])
            .unwrap()
            .pane
            .clone();
        let header = app
            .geometry()
            .view(app.views.iter().find(|v| v.pane == right).unwrap())
            .header;
        let pager = app
            .agent_pager(&right, header)
            .expect("a pager beside the controls");
        assert_eq!((pager.index, pager.total), (1, 3));
        let [previous, label, next] = pager.rects(header);
        assert!(
            label[0] > previous[0] && next[0] > label[0],
            "arrows frame the words"
        );
        point_at(&mut app, next);
        app.left_press();
        app.left_release();
        assert_eq!(shown_sessions(&rt), vec![s[0].clone(), s[2].clone()]);
        app.refresh_layout();
        app.refresh_panels();
        let right = app
            .views
            .iter()
            .find(|v| v.session == s[2])
            .unwrap()
            .pane
            .clone();
        let header = app
            .geometry()
            .view(app.views.iter().find(|v| v.pane == right).unwrap())
            .header;
        let [previous, ..] = app.agent_pager(&right, header).unwrap().rects(header);
        point_at(&mut app, previous);
        app.left_press();
        app.left_release();
        assert_eq!(shown_sessions(&rt), vec![s[0].clone(), s[1].clone()]);
        // The keyboard way: the same step through the palette's action, and the window's
        // accessibility nodes for both arrows.
        rt.call("agent.show", json!({"step":"next"})).unwrap();
        assert_eq!(shown_sessions(&rt)[1], s[2]);
        app.refresh_layout();
        app.refresh_panels();
        let right = app
            .views
            .iter()
            .find(|v| v.session == s[2])
            .unwrap()
            .pane
            .clone();
        assert!(app.step_agent_in(&right, false));
        assert_eq!(shown_sessions(&rt)[1], s[1]);
    }

    #[test]
    fn a_narrow_tab_shows_one_pane_and_the_pager_pages_through_the_lead_and_its_agents() {
        let (rt, mut app, s) = request();
        let tab = rt.call("agent.list", json!({})).unwrap()[0]["tab"]["id"].clone();
        rt.call(
            "layout.report_grid",
            json!({"tab":tab,"columns":76,"rows":40}),
        )
        .unwrap();
        app.reported_grid = (tab.as_str().unwrap().to_owned(), 76, 40);
        assert!(app.tab_is_narrow());
        rt.call("agent.show", json!({"agent":"w2"})).unwrap();
        app.refresh_layout();
        app.refresh_panels();
        assert_eq!(app.views.len(), 1);
        let pane = app.views[0].pane.clone();
        let header = app.geometry().view(&app.views[0]).header;
        let pager = app
            .agent_pager(&pane, header)
            .expect("one pane with the pager");
        assert_eq!((pager.index, pager.total), (3, 4));
        assert_eq!(pager.previous, "w1");
        assert_eq!(pager.next, "w3");
        assert!(app.step_agent_in(&pane, false));
        assert_eq!(shown_sessions(&rt), vec![s[1].clone()]);
    }

    #[test]
    fn the_header_counts_inside_its_own_request_and_the_jump_goes_to_another_request() {
        let (rt, mut app, s) = request();
        let first = rt.call("agent.list", json!({})).unwrap()[0].clone();
        // A second request in its own tab, with one asking agent.
        let other_ws = rt
            .call("workspace.create", json!({"name":"other"}))
            .unwrap();
        let other = start(
            &rt,
            "lead-b",
            json!({"workspace":other_ws["workspace"],"placement":"tab"}),
        );
        start(
            &rt,
            "b1",
            json!({"parent":"lead-b","placement":"split","anchor":other["pane"],"focus":false}),
        );
        rt.call("agent.report", json!({"agent":"b1","state":"blocked"}))
            .unwrap();
        // Back in the first request: its header says 1 of 3, whatever the other holds.
        rt.call(
            "workspace.activate",
            json!({"workspace":first["workspace"]}),
        )
        .unwrap();
        rt.call("tab.activate", json!({"tab":first["tab"]["id"]}))
            .unwrap();
        rt.call("pane.focus", json!({"pane":first["pane"]}))
            .unwrap();
        app.refresh_layout();
        app.refresh_panels();
        let right = app
            .views
            .iter()
            .find(|v| v.session == s[1])
            .unwrap()
            .pane
            .clone();
        let header = app
            .geometry()
            .view(app.views.iter().find(|v| v.pane == right).unwrap())
            .header;
        let pager = app.agent_pager(&right, header).unwrap();
        assert_eq!((pager.index, pager.total), (1, 3));
        // The one that needs you is in the other request: the jump goes there.
        app.run_command(crate::app::keys::Command::JumpToAttention);
        app.refresh_layout();
        let now = rt.call("agent.list", json!({})).unwrap();
        let b1 = now
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["agent"] == "b1")
            .unwrap();
        assert_eq!(app.focused, b1["pane"].as_str().unwrap());
    }

    #[test]
    fn the_pager_leaves_out_an_agent_with_a_tab_of_its_own() {
        let (rt, mut app, s) = request();
        // w4 has a tab of its own, as an agent shown to the person when its lead's tab was full.
        let tab = rt.call("agent.list", json!({})).unwrap()[0]["tab"].clone();
        let lead_pane = app.focused.clone();
        start(
            &rt,
            "w4",
            json!({"parent":"lead","placement":"tab","workspace":rt.call("agent.list", json!({})).unwrap()[0]["workspace"]}),
        );
        rt.call("tab.activate", json!({"tab":tab["id"]})).unwrap();
        rt.call("pane.focus", json!({"pane":lead_pane})).unwrap();
        app.refresh_layout();
        app.refresh_panels();
        let right = app
            .views
            .iter()
            .find(|v| v.session == s[1])
            .unwrap()
            .pane
            .clone();
        let header = app
            .geometry()
            .view(app.views.iter().find(|v| v.pane == right).unwrap())
            .header;
        let pager = app.agent_pager(&right, header).unwrap();
        assert_eq!((pager.index, pager.total), (1, 3), "w4 is not counted");
        assert_ne!(pager.previous, "w4");
        assert_ne!(pager.next, "w4");
    }

    #[test]
    fn the_jump_goes_on_to_the_next_asking_agent_when_the_lead_tab_has_the_persons_own_pane() {
        let (rt, mut app, s) = request();
        // The person's own pane in the lead's tab: a hidden agent cannot go beside the lead.
        let lead_pane = app.focused.clone();
        rt.call(
            "pane.split",
            json!({"pane":lead_pane,"dir":"down","argv":["/bin/cat"]}),
        )
        .unwrap();
        app.refresh_layout();
        for agent in ["w2", "w3"] {
            rt.call("agent.report", json!({"agent":agent,"state":"blocked"}))
                .unwrap();
        }
        let before = shown_sessions(&rt).len();
        app.input_transition.pending = false;
        app.run_command(crate::app::keys::Command::JumpToAttention);
        assert_eq!(app.active_session().unwrap(), s[2], "the first is in front");
        assert_eq!(shown_sessions(&rt).len(), before + 1, "in a tab of its own");
        app.input_transition.pending = false;
        app.run_command(crate::app::keys::Command::JumpToAttention);
        assert_eq!(
            app.active_session().unwrap(),
            s[3],
            "then the next, not the same"
        );
    }

    /// A permission request of an agent that is hidden: it carries the id held for the agent.
    fn hidden_request(rt: &Arc<Runtime>, s: &[String]) -> (String, Value) {
        rt.call("agent.show", json!({"agent":"w2"})).unwrap();
        // Not in the layout: `pane` is null, the id held for it is `held_pane`.
        let got = rt.call("agent.get", json!({"agent":"w1"})).unwrap();
        assert!(got["pane"].is_null(), "{got}");
        let pane = got["held_pane"].as_str().unwrap().to_owned();
        assert!(!shown_sessions(rt).contains(&s[1]), "w1 is hidden");
        // A real request, asked by the hidden agent: it carries the id held for it.
        let request = rt
            .call(
                "request.create",
                json!({"kind":"approve","title":"w1 is asking for permission","detail":"Proceed?",
                       "agent":"w1","pane":pane}),
            )
            .unwrap();
        (pane, request)
    }

    #[test]
    fn the_jump_and_show_reach_a_hidden_agent_that_asks_for_permission() {
        for by_jump in [true, false] {
            let (rt, mut app, s) = request();
            let (pane, _request) = hidden_request(&rt, &s);
            app.refresh_pending();
            app.input_transition.pending = false;
            if by_jump {
                app.run_command(crate::app::keys::Command::JumpToAttention);
            } else {
                app.reveal_pane(pane.clone());
            }
            assert!(
                shown_sessions(&rt).contains(&s[1]),
                "by_jump={by_jump}: shown"
            );
            assert_eq!(app.focused, pane, "by_jump={by_jump}");
            // What is typed reaches that agent, not another.
            app.ime_commit("yes\n".into());
            wait_for(&rt, &s[1], "yes");
            assert!(!text_of(&rt, &s[0]).contains("yes"));
        }
    }
}
