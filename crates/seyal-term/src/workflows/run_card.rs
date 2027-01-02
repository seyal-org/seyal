//! What a run shows in its own pane: the steps, which passed, which failed and which did not
//! start, with Stop while it runs and Run Again From Step N once it stopped. Core owns every run
//! (`workflow.runs`); the window reads them when Core says one changed (`workflow.changed`), not
//! on a clock. The output is the pane's own text: nothing of it, and no secret, is held here.

use super::{list::RUNS_OWNER, *};
use crate::app::{
    appearance::{ChromeColors, Status},
    gpu::{UiColor, UiRect, UiScene, UiText},
    kit, scene, tokens,
};
use std::collections::{BTreeMap, BTreeSet};

const HEAD: f32 = 44.0;
const ROW: f32 = 28.0;
const BUTTONS: f32 = 54.0;
const NOTE: f32 = 24.0;
const SIDE: f32 = 16.0;
const EDGE: f32 = 8.0;
/// Most steps one card lists; the rest are counted.
const SHOWN: usize = 6;
const MIN_WIDTH: f32 = 300.0;
const WIDE: f32 = 620.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepState {
    NotStarted,
    Running,
    Passed,
    Failed,
    Unknown,
}

impl StepState {
    fn read(name: &str) -> Self {
        match name {
            "Running" => Self::Running,
            "Passed" => Self::Passed,
            "Failed" => Self::Failed,
            "Unknown" => Self::Unknown,
            _ => Self::NotStarted,
        }
    }
}

/// One run as `workflow.runs` describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Run {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) steps: Vec<StepState>,
    pub(super) active: bool,
    pub(super) stopped: bool,
    /// Its values are gone (Core restarted): it can only be started again from the list.
    pub(super) needs_answers: bool,
    /// The pane it runs in.
    pub(super) pane: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Run,
    Good,
    Bad,
}

impl Run {
    pub(super) fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: value["run_id"].as_str()?.to_owned(),
            name: text_safe::clean(value["name"].as_str().unwrap_or("Workflow")),
            steps: value["steps"]
                .as_array()?
                .iter()
                .map(|s| StepState::read(s.as_str().unwrap_or("")))
                .collect(),
            active: value["active"] == true,
            stopped: value["stopped"] == true,
            needs_answers: value["needs_answers"] == true,
            pane: value["pane"].as_str().map(str::to_owned),
        })
    }

    /// The step that failed or whose end is not known, counting from one.
    pub(super) fn problem_at(&self) -> Option<usize> {
        self.steps
            .iter()
            .position(|s| matches!(s, StepState::Failed | StepState::Unknown))
            .map(|at| at + 1)
    }

    #[cfg(test)]
    pub(super) fn done_for_test(&self) -> bool {
        self.done()
    }

    fn done(&self) -> bool {
        !self.steps.is_empty() && self.steps.iter().all(|s| *s == StepState::Passed)
    }

    /// The step the run is in, counting from one.
    fn current(&self) -> usize {
        self.steps
            .iter()
            .position(|s| !matches!(s, StepState::Passed))
            .map_or(self.steps.len(), |at| at + 1)
    }

    /// The words at the top right of the card.
    pub(super) fn verdict(&self) -> (String, Tone) {
        let total = self.steps.len();
        if self.active {
            return (
                format!("Running step {} of {total}", self.current()),
                Tone::Run,
            );
        }
        if self.done() {
            return ("Done".to_owned(), Tone::Good);
        }
        let at = self.problem_at().unwrap_or_else(|| self.current());
        let words = match self.steps.get(at - 1) {
            Some(StepState::Unknown) => "Ended at step",
            _ => "Stopped at step",
        };
        (format!("{words} {at}"), Tone::Bad)
    }

    /// Whether the card shows: it runs, or it stopped short. A run that passed leaves its line in
    /// Activity and the pane's own text.
    fn wanted(&self) -> bool {
        self.pane.is_some() && (self.active || !self.done())
    }
}

/// What the window knows of the runs.
#[derive(Default)]
pub(in crate::app) struct Runs {
    pub(super) rows: Vec<Run>,
    /// Runs whose card the person put away.
    hidden: BTreeSet<String>,
    /// The commands each run was started with, as the person saw them (no secret is in them).
    commands: BTreeMap<String, Vec<String>>,
    /// Requests for the commands of a run that started from the list: request, run.
    asked: Vec<(u64, String)>,
    /// A line under a card: Core's refusal of Stop or Run Again.
    note: Option<(String, String)>,
}

impl Runs {
    #[cfg(test)]
    pub(super) fn commands_known(&self, run_id: &str) -> bool {
        self.commands.contains_key(run_id)
    }

    pub(super) fn remember(&mut self, run_id: &str, commands: Vec<String>) {
        self.commands.insert(run_id.to_owned(), commands);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Stop(String),
    Again(String),
    Agent(String),
    Hide(String),
    Inside,
}

pub(super) struct Card {
    pub(super) run: usize,
    pub(super) rect: UiRect,
    pub(super) shown: usize,
    pub(super) buttons: Vec<(UiRect, Hit)>,
}

impl App {
    /// `workflow.changed` from Core: read the runs again.
    pub(in crate::app) fn workflows_event(&mut self, event: &Value) {
        // A run that Core never answered is said to be unknown, not kept for ever.
        self.workflows_check_lost();
        if event["kind"] == "workflow.changed" {
            self.workflows_runs_read();
        }
    }

    /// The runs Core keeps: for the cards, and for the dates in the list.
    pub(super) fn workflows_runs_read(&mut self) {
        let id = cx::requests::next();
        self.launch_asked(
            "workflow.runs".into(),
            json!({}),
            cx::requests::tag(RUNS_OWNER, id),
        );
    }

    pub(super) fn workflows_runs_store(&mut self, body: &Value) {
        let rows: Vec<Run> = body
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Run::read)
            .collect();
        // A run that starts again brings its card back.
        self.workflows
            .runs
            .hidden
            .retain(|id| rows.iter().any(|r| r.id == *id && !r.active));
        self.workflows.runs.rows = rows;
        self.force_dirty = true;
    }

    /// Asks for the commands of a run that started from the list, for its card.
    pub(super) fn workflows_want_commands(&mut self, run_id: &str, item: &model::Item) {
        let id = cx::requests::next();
        self.workflows.runs.asked.push((id, run_id.to_owned()));
        self.launch_asked(
            "workflow.get".into(),
            item.selector(),
            cx::requests::tag(super::list::STARTED_OWNER, id),
        );
    }

    pub(super) fn workflows_commands_answered(&mut self, reply: &Value) {
        let n = cx::requests::asked(reply)["n"].as_u64();
        let runs = &mut self.workflows.runs;
        let Some(at) = runs.asked.iter().position(|(id, _)| Some(*id) == n) else {
            return;
        };
        let (_, run) = runs.asked.remove(at);
        let body = cx::requests::body(reply);
        if body["error"].is_null() {
            runs.remember(&run, super::list::commands_of(body));
            self.force_dirty = true;
        }
    }

    /// Where each wanted card goes, at the bottom of its pane.
    pub(super) fn workflows_cards(&self) -> Vec<Card> {
        let geometry = self.geometry();
        let mut cards = Vec::new();
        for (index, run) in self.workflows.runs.rows.iter().enumerate() {
            let Some(pane) = run.pane.as_ref().filter(|_| run.wanted()) else {
                continue;
            };
            if self.workflows.runs.hidden.contains(&run.id) {
                continue;
            }
            let Some(view) = self.views.iter().find(|v| v.pane == *pane) else {
                continue;
            };
            let content = geometry.view(view).content;
            if content[2] < MIN_WIDTH {
                continue;
            }
            let shown = run.steps.len().min(SHOWN);
            let note = self
                .workflows
                .runs
                .note
                .as_ref()
                .is_some_and(|(id, _)| *id == run.id);
            let more = if run.steps.len() > shown { ROW } else { 0.0 };
            let h = HEAD + shown as f32 * ROW + more + if note { NOTE } else { 0.0 } + BUTTONS;
            if content[3] < h + 2.0 * EDGE {
                continue;
            }
            let w = (content[2] - 2.0 * EDGE).min(WIDE);
            let rect = [
                content[0] + (content[2] - w) * 0.5,
                content[1] + content[3] - h - EDGE,
                w,
                h,
            ];
            let mut buttons = Vec::new();
            let y = rect[1] + rect[3] - BUTTONS + (BUTTONS - kit::BUTTON_HEIGHT) * 0.5;
            let mut x = rect[0] + SIDE;
            let mut add = |label: &str, hit: Hit, chord: bool| {
                let wide = kit::button_width(label, chord.then_some("\u{21a9}"), false);
                buttons.push(([x, y, wide, kit::BUTTON_HEIGHT], hit));
                x += wide + 10.0;
            };
            if run.active {
                add("Stop", Hit::Stop(run.id.clone()), false);
            } else if let Some(at) = run.problem_at().or(run.stopped.then_some(run.current())) {
                let label = if run.needs_answers {
                    "Run Again\u{2026}".to_owned()
                } else {
                    format!("Run Again From Step {at}")
                };
                add(&label, Hit::Again(run.id.clone()), false);
            }
            add("Give to Agent\u{2026}", Hit::Agent(run.id.clone()), false);
            let hide = kit::button_width("Hide", None, false);
            buttons.push((
                [rect[0] + rect[2] - SIDE - hide, y, hide, kit::BUTTON_HEIGHT],
                Hit::Hide(run.id.clone()),
            ));
            cards.push(Card {
                run: index,
                rect,
                shown,
                buttons,
            });
        }
        cards
    }

    fn workflows_run_hit(&self, point: [f32; 2]) -> Option<Hit> {
        for card in self.workflows_cards() {
            if let Some((_, hit)) = card
                .buttons
                .iter()
                .find(|(rect, _)| scene::contains(*rect, point))
            {
                return Some(hit.clone());
            }
            if scene::contains(card.rect, point) {
                return Some(Hit::Inside);
            }
        }
        None
    }

    /// A press on a run card. True when it was used (a press on its face too: it is not the
    /// pane's).
    pub(in crate::app) fn workflows_run_press(&mut self) -> bool {
        if self.overlay != Overlay::None || self.cx_open() {
            return false;
        }
        let Some(hit) = self.workflows_run_hit(self.logical_pointer()) else {
            return false;
        };
        self.workflows_run_act(hit);
        true
    }

    /// What a button of a card does.
    pub(super) fn workflows_run_act(&mut self, hit: Hit) {
        self.workflows.runs.note = None;
        match hit {
            Hit::Stop(id) => self.workflows_run_call("workflow.stop", &id),
            Hit::Again(id) => {
                let run = self
                    .workflows
                    .runs
                    .rows
                    .iter()
                    .find(|r| r.id == id)
                    .cloned();
                if run.as_ref().is_some_and(|r| r.needs_answers) {
                    // Its values are gone: the list asks for them again.
                    let name = run.map(|r| r.name).unwrap_or_default();
                    self.open_workflows(None);
                    let state = &mut self.workflows;
                    state.edit.insert(&mut state.query, &name, 256);
                    self.workflows_list();
                } else {
                    self.workflows_run_call("workflow.resume", &id);
                }
            }
            Hit::Agent(id) => self.workflows_run_give(&id),
            Hit::Hide(id) => {
                self.workflows.runs.hidden.insert(id);
            }
            Hit::Inside => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    fn workflows_run_call(&mut self, action: &str, run_id: &str) {
        let id = cx::requests::next();
        self.launch_asked(
            action.into(),
            json!({"run_id": run_id}),
            cx::requests::tag(super::list::RUN_ACT_OWNER, id),
        );
    }

    /// Core answered Stop or Run Again: a refusal shows under the card; a card that asks again
    /// (a protected place) is for the list.
    pub(super) fn workflows_run_act_answered(&mut self, reply: &Value) {
        let body = cx::requests::body(reply);
        if let Some(error) = body["error"]["message"].as_str() {
            let run = self
                .workflows
                .runs
                .rows
                .iter()
                .find(|r| r.pane.is_some() && !r.done())
                .map(|r| r.id.clone())
                .unwrap_or_default();
            self.workflows.runs.note = Some((run, text_safe::clean(error)));
        } else if body["review"].is_string() {
            let run = self
                .workflows
                .runs
                .rows
                .iter()
                .find(|r| r.pane.is_some() && !r.done())
                .map(|r| r.id.clone())
                .unwrap_or_default();
            self.workflows.runs.note = Some((
                run,
                "This one asks again on a protected place: run it from the list.".to_owned(),
            ));
        }
        self.workflows_runs_read();
        self.force_dirty = true;
    }

    /// Give to Agent: what the run's pane shows, as text, to the agent chosen there.
    fn workflows_run_give(&mut self, run_id: &str) {
        let Some(pane) = self
            .workflows
            .runs
            .rows
            .iter()
            .find(|r| r.id == run_id)
            .and_then(|r| r.pane.clone())
        else {
            return;
        };
        let Some(session) = self
            .views
            .iter()
            .find(|v| v.pane == pane)
            .map(|v| v.session.clone())
        else {
            return;
        };
        let text = self.call("session.read", json!({"session": session}))["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        self.give_run_text(&text);
    }

    pub(in crate::app) fn workflows_run_draw(&self, scene: &mut UiScene, colors: ChromeColors) {
        if self.overlay != Overlay::None || self.cx_open() {
            return;
        }
        for card in self.workflows_cards() {
            let run = &self.workflows.runs.rows[card.run];
            draw_card(self, scene, colors, &card, run);
        }
    }
}

fn words(
    scene: &mut UiScene,
    rect: UiRect,
    text: &str,
    color: UiColor,
    size: f32,
    strong: bool,
    mono: bool,
) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        scene.text(UiText {
            rect,
            text: text_safe::clean(text),
            color,
            size,
            weight: strong,
            mono,
            must_fit: true,
            ..Default::default()
        });
    }
}

fn draw_card(app: &App, scene: &mut UiScene, colors: ChromeColors, card: &Card, run: &Run) {
    let [x, y, w, _] = card.rect;
    scene.start_popover();
    kit::popover_surface(scene, card.rect, kit::Radius::Popover, colors);
    let muted = tokens::text_secondary(colors.dark);
    kit::glyph_tile(
        scene,
        [x + SIDE, y + 7.0],
        30.0,
        process_tile::TileKind::Workflow,
        None,
        kit::surface_fill(colors),
        colors,
    );
    let (verdict, tone) = run.verdict();
    let ink = match tone {
        Tone::Run => muted,
        Tone::Good => colors.status_color(Status::Succeeded),
        Tone::Bad => colors.danger,
    };
    let verdict_w = kit::text_width(&verdict, 13.0) + 8.0;
    words(
        scene,
        [
            x + SIDE + 42.0,
            y + 7.0,
            w - 2.0 * SIDE - 42.0 - verdict_w,
            30.0,
        ],
        &run.name,
        colors.text,
        14.0,
        true,
        false,
    );
    words(
        scene,
        [x + w - SIDE - verdict_w, y + 7.0, verdict_w, 30.0],
        &verdict,
        ink,
        13.0,
        true,
        false,
    );
    let commands = app.workflows.runs.commands.get(&run.id);
    for i in 0..card.shown {
        let top = y + HEAD + i as f32 * ROW;
        let (mark, color, word) = match run.steps[i] {
            StepState::Passed => ("\u{2713}", colors.status_color(Status::Succeeded), ""),
            StepState::Failed => ("\u{2715}", colors.danger, "Failed"),
            StepState::Unknown => ("?", colors.danger, "Not known"),
            StepState::Running => ("\u{25b6}", colors.accent, "Running"),
            StepState::NotStarted => ("\u{b7}", muted, "Not started"),
        };
        words(
            scene,
            [x + SIDE, top, 20.0, ROW],
            mark,
            color,
            13.0,
            true,
            false,
        );
        let text = commands
            .and_then(|c| c.get(i))
            .map_or_else(|| format!("Step {}", i + 1), |c| c.clone());
        let word_w = if word.is_empty() {
            0.0
        } else {
            kit::text_width(word, 12.0) + 8.0
        };
        let body = if run.steps[i] == StepState::NotStarted {
            muted
        } else {
            colors.text
        };
        words(
            scene,
            [x + SIDE + 26.0, top, w - 2.0 * SIDE - 26.0 - word_w, ROW],
            &text,
            body,
            13.0,
            false,
            commands.is_some(),
        );
        words(
            scene,
            [x + w - SIDE - word_w, top, word_w, ROW],
            word,
            if run.steps[i] == StepState::NotStarted {
                muted
            } else {
                color
            },
            12.0,
            false,
            false,
        );
    }
    if run.steps.len() > card.shown {
        let top = y + HEAD + card.shown as f32 * ROW;
        words(
            scene,
            [x + SIDE + 26.0, top, w - 2.0 * SIDE - 26.0, ROW],
            &format!("\u{2026} and {} more", run.steps.len() - card.shown),
            muted,
            12.0,
            false,
            false,
        );
    }
    if let Some((id, note)) = &app.workflows.runs.note
        && *id == run.id
    {
        let top = card.rect[1] + card.rect[3] - BUTTONS - NOTE;
        words(
            scene,
            [x + SIDE, top, w - 2.0 * SIDE, NOTE],
            note,
            colors.danger,
            12.0,
            false,
            false,
        );
    }
    for (rect, hit) in &card.buttons {
        let (label, kind) = match hit {
            Hit::Stop(_) => ("Stop".to_owned(), kit::ButtonKind::Secondary),
            Hit::Again(_) => (
                if run.needs_answers {
                    "Run Again\u{2026}".to_owned()
                } else {
                    format!(
                        "Run Again From Step {}",
                        run.problem_at().unwrap_or_else(|| run.current())
                    )
                },
                kit::ButtonKind::Primary,
            ),
            Hit::Agent(_) => (
                "Give to Agent\u{2026}".to_owned(),
                kit::ButtonKind::Secondary,
            ),
            Hit::Hide(_) => ("Hide".to_owned(), kit::ButtonKind::Secondary),
            Hit::Inside => continue,
        };
        kit::pill_button(
            scene,
            *rect,
            &label,
            kind,
            kit::ButtonState::default(),
            None,
            colors,
        );
    }
}
