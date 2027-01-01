//! What ran, what failed and what did not start. Core owns every run (`workflow.runs`); the
//! window reads them when Core says one changed (`workflow.changed`), not on a clock, shows the
//! one the person looks at, and sends Stop and Run Again From Here. Neither a run's output nor a
//! secret is ever held here: Core does not give them, and the typed secret is dropped when a
//! run starts.

use super::*;
use crate::app::panels::{ActRow, ChipTone};

/// The owner tag of the requests about runs: they outlive the list that was open.
pub(super) const RUNS_OWNER: &str = "workflow_runs";
/// How many runs' rendered commands the window keeps, newest last.
const KEPT: usize = 16;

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
    /// Its values are gone (the window or Core restarted): it can only be started again.
    pub(super) needs_answers: bool,
    pub(super) created_ms: u64,
    /// Milliseconds each step took, once it ended.
    pub(super) took: Vec<Option<u64>>,
    /// The run waits for the pane's prompt, because a person is typing or a program runs there.
    pub(super) waiting: bool,
    /// All steps went as one line: the shell stops itself, Seyal cannot see the single steps.
    pub(super) joined: bool,
    /// Steps that ran outside the pane (they use a secret).
    pub(super) outside: Vec<bool>,
    /// Why the run ended, when it was not a failed step.
    pub(super) ended: Option<String>,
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
            created_ms: value["created_ms"].as_u64().unwrap_or(0),
            took: value["durations_ms"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Value::as_u64)
                .collect(),
            waiting: value["waiting"] == true,
            joined: value["mode"] == "joined",
            outside: value["outside"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| *v == true)
                .collect(),
            ended: value["ended"].as_str().map(text_safe::clean),
        })
    }

    /// The step that failed (or whose end is not known), counting from one.
    pub(super) fn failed_at(&self) -> Option<usize> {
        if self.joined {
            return None;
        }
        self.steps
            .iter()
            .position(|s| matches!(s, StepState::Failed | StepState::Unknown))
            .map(|at| at + 1)
    }

    pub(super) fn running_at(&self) -> Option<usize> {
        self.steps
            .iter()
            .position(|s| *s == StepState::Running)
            .map(|at| at + 1)
    }

    pub(super) fn done(&self) -> bool {
        !self.steps.is_empty() && self.steps.iter().all(|s| *s == StepState::Passed)
    }

    /// The words at the card's top right.
    pub(super) fn verdict(&self) -> (String, Tone) {
        let total = self.steps.len();
        if self.active {
            if self.waiting {
                return ("Waiting for the prompt".into(), Tone::Run);
            }
            let at = self.running_at().unwrap_or(1);
            return (format!("Running step {at} of {total}"), Tone::Run);
        }
        if self.joined {
            return ("Sent as one line".into(), Tone::Quiet);
        }
        // The pane closed or the shell ended: not a step that failed, and not run again here.
        if self.ended.is_some() && !self.stopped {
            let at = self
                .failed_at()
                .or_else(|| {
                    self.steps
                        .iter()
                        .position(|s| *s != StepState::Passed)
                        .map(|at| at + 1)
                })
                .unwrap_or(total);
            return (format!("Ended at step {at}"), Tone::Bad);
        }
        if let Some(at) = self.failed_at() {
            return (
                if self.stopped {
                    format!("Stopped at step {at}")
                } else {
                    format!("Stopped at step {at}, it failed")
                },
                Tone::Bad,
            );
        }
        if self.done() {
            return ("Done".into(), Tone::Good);
        }
        let at = self
            .steps
            .iter()
            .position(|s| *s == StepState::NotStarted)
            .map_or(total, |at| at + 1);
        (format!("Stopped before step {at}"), Tone::Quiet)
    }

    /// What the card says below the steps, when the run has something plain to tell.
    pub(super) fn remark(&self) -> Option<String> {
        if let Some(why) = &self.ended {
            return Some(format!("{why}. Nothing was run again."));
        }
        if self.joined {
            return Some(
                "Seyal cannot see the single steps, but the shell stops at the first failure."
                    .into(),
            );
        }
        let at = self.outside.iter().position(|o| *o)?;
        Some(format!(
            "Step {} ran outside the pane, because it uses a secret. Only its result is shown.",
            at + 1
        ))
    }

    /// The Activity line: the name and how far it got; never output, never a value.
    fn sub(&self, now_ms: u64) -> String {
        let passed = self
            .steps
            .iter()
            .filter(|s| **s == StepState::Passed)
            .count();
        let total = self.steps.len();
        let how = if self.active {
            format!(
                "Step {} of {total}",
                self.running_at().unwrap_or(passed + 1)
            )
        } else if let Some(at) = self.failed_at() {
            format!("Stopped at step {at} of {total}")
        } else if self.done() {
            format!("{total} of {total} steps")
        } else {
            format!("{passed} of {total} steps")
        };
        match ago(now_ms, self.created_ms) {
            Some(ago) => format!("{how} \u{b7} {ago}"),
            None => how,
        }
    }

    pub(super) fn row(&self, now_ms: u64) -> ActRow {
        let (chip, tone) = match self.verdict() {
            (_, Tone::Run) => ("Running".to_owned(), ChipTone::Run),
            (_, Tone::Bad) => ("Failed".to_owned(), ChipTone::Bad),
            (_, Tone::Good) => ("Done".to_owned(), ChipTone::Done),
            (_, Tone::Quiet) => ("Stopped".to_owned(), ChipTone::Quiet),
        };
        ActRow {
            key: Some(format!("workflow:{}", self.id)),
            run_id: None,
            name: self.name.clone(),
            tile: Some("command".into()),
            chip: Some((chip, tone)),
            age: None,
            sub: self.sub(now_ms),
            place: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Run,
    Good,
    Bad,
    Quiet,
}

/// "2 min ago" for a moment in Unix milliseconds, or nothing when it is not known.
pub(super) fn ago(now_ms: u64, then_ms: u64) -> Option<String> {
    if then_ms == 0 {
        return None;
    }
    let secs = now_ms.saturating_sub(then_ms) / 1000;
    Some(match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86400),
    })
}

/// What a run was started with, as the window saw it: the commands Core rendered and the plain
/// values (a secret is not among them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Started {
    pub(super) run_id: String,
    pub(super) commands: Vec<String>,
    pub(super) values: String,
    pub(super) place: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RunOp {
    List,
    Stop,
    Resume,
}

#[derive(Default)]
pub(in crate::app) struct Runs {
    pub(super) rows: Vec<Run>,
    pub(super) loaded: bool,
    pub(super) started: Vec<Started>,
    /// The run the card shows.
    pub(super) shown: Option<String>,
    pub(super) pending: Option<(u64, RunOp)>,
    /// What Core asks before it runs again on a protected place.
    pub(super) token: Option<String>,
    pub(super) protected: Vec<String>,
    pub(super) message: Option<String>,
    /// The person opened the one line of a pane that had no room: the whole card shows.
    pub(super) expanded: bool,
    /// Another list was wanted while one was on its way.
    again: bool,
    /// The window was just opened: a run still going is shown once the list is back.
    pub(super) auto: bool,
}

impl Runs {
    pub(super) fn find(&self, id: &str) -> Option<&Run> {
        self.rows.iter().find(|r| r.id == id)
    }

    pub(super) fn shown_run(&self) -> Option<&Run> {
        self.shown.as_deref().and_then(|id| self.find(id))
    }

    pub(super) fn started(&self, id: &str) -> Option<&Started> {
        self.started.iter().find(|s| s.run_id == id)
    }

    /// The last run of the workflow of this name, for "Last run 2 min ago".
    pub(super) fn last_of(&self, name: &str) -> Option<&Run> {
        self.rows.iter().find(|r| r.name == name)
    }

    fn remember(&mut self, started: Started) {
        self.started.retain(|s| s.run_id != started.run_id);
        self.started.push(started);
        let extra = self.started.len().saturating_sub(KEPT);
        self.started.drain(..extra);
    }
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl App {
    fn runs_send(&mut self, action: &str, op: RunOp, params: Value) {
        let id = cx::requests::next();
        self.workflows.runs.pending = Some((id, op));
        self.launch_asked(action.into(), params, cx::requests::tag(RUNS_OWNER, id));
    }

    /// Asks Core for every run. A second ask while one is on its way is made once it is back.
    pub(in crate::app) fn workflows_runs_refresh(&mut self) {
        if self.workflows.runs.pending.is_some() {
            self.workflows.runs.again = true;
            return;
        }
        self.runs_send("workflow.runs", RunOp::List, json!({}));
    }

    /// Core's events: a run started, moved on or ended. Nothing asks while nothing changes.
    pub(in crate::app) fn workflows_event(&mut self, event: &Value) {
        if event["kind"] == "workflow.changed" {
            self.workflows_runs_refresh();
        }
    }

    /// The first time the window looks: what ran before is in Activity from the start.
    pub(in crate::app) fn workflows_runs_seed(&mut self) {
        if !self.workflows.runs.loaded {
            self.workflows_runs_refresh();
        }
    }

    /// A run Core just started: the card shows it.
    pub(super) fn workflows_run_started(&mut self, body: &Value) {
        let Some(run) = Run::read(body) else {
            self.workflows.message = Some("Seyal started it, but could not read its state.".into());
            return;
        };
        let runs = &mut self.workflows.runs;
        runs.shown = Some(run.id.clone());
        runs.message = None;
        runs.token = None;
        runs.protected.clear();
        runs.expanded = false;
        match runs.rows.iter_mut().find(|r| r.id == run.id) {
            Some(row) => *row = run,
            None => runs.rows.insert(0, run),
        }
        self.workflows_runs_publish();
        self.force_dirty = true;
    }

    /// The run to show, from Activity or from the list's own line.
    pub(in crate::app) fn open_workflow_run(&mut self, id: &str) {
        if self.overlay != Overlay::Workflows {
            self.open_workflows();
        }
        if self.overlay == Overlay::Workflows {
            let runs = &mut self.workflows.runs;
            runs.shown = Some(id.to_owned());
            runs.message = None;
            runs.token = None;
            self.workflows.form = None;
            self.workflows_runs_refresh();
            self.force_dirty = true;
        }
    }

    pub(super) fn workflows_run_stop(&mut self) {
        let Some(run) = self.workflows.runs.shown_run().filter(|r| r.active) else {
            return;
        };
        let params = json!({"run_id": run.id});
        self.runs_send("workflow.stop", RunOp::Stop, params);
    }

    /// Run Again From Here: the failed step and the ones after it, with the same values.
    pub(super) fn workflows_run_again(&mut self) {
        let Some(run) = self.workflows.runs.shown_run().filter(|r| {
            !r.active && !r.needs_answers && r.ended.is_none() && r.failed_at().is_some()
        }) else {
            return;
        };
        let mut params = json!({"run_id": run.id});
        if let Some(token) = &self.workflows.runs.token {
            params["confirm_target"] = json!(token);
        }
        self.runs_send("workflow.resume", RunOp::Resume, params);
    }

    /// The reply to a request about runs.
    pub(in crate::app) fn workflows_runs_answered(&mut self, reply: &Value) -> bool {
        let asked = cx::requests::asked(reply);
        let op = match self.workflows.runs.pending.clone() {
            Some((id, op)) if asked["n"] == id => op,
            _ => return true,
        };
        self.workflows.runs.pending = None;
        let body = cx::requests::body(reply);
        if let Some(error) = body["error"]["message"].as_str() {
            if op != RunOp::List {
                self.workflows.runs.message = Some(text_safe::clean(error));
            }
            self.force_dirty = true;
            return true;
        }
        match op {
            RunOp::List => {
                let rows: Vec<Run> = body
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Run::read)
                    .collect();
                let runs = &mut self.workflows.runs;
                runs.rows = rows;
                runs.loaded = true;
                if std::mem::take(&mut runs.auto)
                    && self.overlay == Overlay::Workflows
                    && self.workflows.form.is_none()
                    && self.workflows.query.is_empty()
                    && let Some(active) = self.workflows.runs.rows.iter().find(|r| r.active)
                {
                    self.workflows.runs.shown = Some(active.id.clone());
                }
            }
            RunOp::Stop | RunOp::Resume => {
                if let Some(question) = body["review"].as_str() {
                    let runs = &mut self.workflows.runs;
                    if question == "ask_production" {
                        runs.token = body["confirm_target"].as_str().map(str::to_owned);
                        runs.protected = body["protected_targets"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|t| t["target"].as_str().or_else(|| t.as_str()))
                            .map(text_safe::clean)
                            .collect();
                    }
                } else if let Some(run) = Run::read(body) {
                    let runs = &mut self.workflows.runs;
                    runs.token = None;
                    runs.message = None;
                    match runs.rows.iter_mut().find(|r| r.id == run.id) {
                        Some(row) => *row = run,
                        None => runs.rows.insert(0, run),
                    }
                }
            }
        }
        self.workflows_runs_publish();
        if std::mem::take(&mut self.workflows.runs.again) {
            self.workflows_runs_refresh();
        }
        self.force_dirty = true;
        true
    }

    /// One line per run in Activity, newest first: the name and how far it got.
    fn workflows_runs_publish(&mut self) {
        let now = now_ms();
        self.panels.workflow_rows = self
            .workflows
            .runs
            .rows
            .iter()
            .map(|run| run.row(now))
            .collect();
    }

    /// What the window knows of a run it started, for the card.
    pub(super) fn workflows_remember_started(&mut self, body: &Value) {
        let (Some(run_id), Some(form)) = (body["run_id"].as_str(), &self.workflows.form) else {
            return;
        };
        let values: Vec<String> = form
            .fields
            .iter()
            .filter(|f| f.kind != ask::Kind::Secret)
            .map(|f| text_safe::clean(&f.value))
            .collect();
        let started = Started {
            run_id: run_id.to_owned(),
            commands: form
                .commands
                .clone()
                .unwrap_or_else(|| form.template.clone()),
            values: values.join(", "),
            place: self.workflows.place_label(),
        };
        self.workflows.runs.remember(started);
    }
}

impl State {
    /// "in this pane, ~/shop".
    pub(super) fn place_label(&self) -> String {
        match &self.project {
            Some(path) => format!("in this pane, {}", short_path(path)),
            None => "in this pane".to_owned(),
        }
    }
}

/// A folder as the person knows it: the home folder written as `~`, and a long one cut in the
/// middle (never at its end, where the name is) to `~/.../last/two`.
pub(super) fn short_path(path: &str) -> String {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
    let homes = home.iter().flat_map(|h| {
        let real = std::fs::canonicalize(h)
            .ok()
            .and_then(|p| p.to_str().map(str::to_owned));
        [Some(h.clone()), real].into_iter().flatten()
    });
    let mut shown = path.to_owned();
    for home in homes {
        let home = home.trim_end_matches('/');
        if let Some(rest) = path.strip_prefix(home)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            shown = format!("~{rest}");
            break;
        }
    }
    let parts: Vec<&str> = shown.split('/').filter(|p| !p.is_empty()).collect();
    if shown.chars().count() > 36 && parts.len() > 3 {
        let lead = if shown.starts_with('~') { "~" } else { "" };
        return format!(
            "{lead}/\u{2026}/{}/{}",
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        );
    }
    shown
}
