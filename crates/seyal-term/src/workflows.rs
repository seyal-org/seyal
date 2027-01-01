//! The workflows list (Shift-Cmd-R, or the play button in the title bar): what this Mac and the
//! project keep, found by name or by command, run in this pane or in a new one. Every step is a
//! typed `workflow.*` action; this window decides nothing a workflow may do. A workflow that asks
//! for values, or that someone has to look at first, gets a card that asks for them and shows the
//! exact commands; what ran is a second card, and one line in Activity.

use super::*;

#[path = "workflows/card.rs"]
mod card;
#[path = "workflows/ask.rs"]
mod ask;
#[path = "workflows/ask_draw.rs"]
mod ask_draw;
#[path = "workflows/ask_input.rs"]
mod ask_input;
#[path = "workflows/input.rs"]
mod input;
#[path = "workflows/model.rs"]
mod model;
#[path = "workflows/run_draw.rs"]
mod run_draw;
#[path = "workflows/runs.rs"]
mod runs;
#[cfg(test)]
#[path = "workflows/tests.rs"]
mod tests;
#[cfg(test)]
#[path = "workflows/tests_ask.rs"]
mod tests_ask;

use model::Item;

/// The owner tag on every request of this card (`cx::requests`).
pub(super) const OWNER: &str = "workflows";
const QUERY_LIMIT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) enum Phase {
    #[default]
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Op {
    List,
    /// Is a program running in the pane? Then the workflow gets a new pane.
    Probe(usize),
    Split(usize),
    Run(usize),
    /// What `workflow.check` says of the commands for what the form holds.
    Check,
    /// Is a program running in the pane the form's workflow would run in?
    FormProbe,
    FormSplit,
    FormRun,
    /// The commands of one, for its card or for Copy.
    Read(usize, Purpose),
    Pin,
    Delete(String),
    Undo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Purpose {
    Card,
    Copy,
    Pin,
    /// The commands of a run that just started, for its card.
    Started,
}

/// What the row's own menu offers, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Run,
    Pin,
    Key,
    Copy,
    Delete,
}

pub(super) struct Menu {
    pub(super) item: usize,
    pub(super) selected: usize,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) query: String,
    pub(super) edit: text_edit::TextEditState,
    pub(super) phase: Phase,
    pub(super) items: Vec<Item>,
    /// Files the library could not read, as Core words them.
    pub(super) problems: Vec<String>,
    pub(super) selected: usize,
    pub(super) first: usize,
    pub(super) menu: Option<Menu>,
    /// The card that asks for values and shows the commands.
    pub(super) form: Option<ask::Form>,
    pub(super) runs: runs::Runs,
    pub(super) message: Option<String>,
    /// The revision that brings back the workflow just deleted.
    pub(super) undo: Option<(u64, String)>,
    pub(super) pending: Option<(u64, Op)>,
    /// The folder the list was asked for, and whether that ask was refused.
    project: Option<String>,
    pane: String,
    /// A workflow chosen in the palette: run as soon as the list has it.
    pub(super) then_run: Option<(String, Option<String>)>,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, op)| !matches!(op, Op::List))
    }

    pub(super) fn line<'a>(&'a self, preedit: &'a str) -> field_editor::Line<'a> {
        field_editor::Line {
            text: &self.query,
            edit: &self.edit,
            preedit: (self.form.is_none() && self.runs.shown.is_none()).then_some(preedit),
        }
    }

    pub(super) fn choices(&self, item: &Item) -> Vec<(Choice, &'static str)> {
        let _ = item;
        vec![
            (Choice::Run, "Run"),
            (Choice::Pin, if item.pinned { "Unpin" } else { "Pin" }),
            (Choice::Key, "Give It a Key\u{2026}"),
            (Choice::Copy, "Copy Commands"),
            (Choice::Delete, "Delete"),
        ]
    }

    pub(super) fn current(&self) -> Option<&Item> {
        self.items.get(self.selected)
    }
}

impl App {
    /// The shortcut, the button and the palette command: open the list, or close it.
    pub(super) fn open_workflows(&mut self) {
        self.open_workflows_then(None);
    }

    fn open_workflows_then(&mut self, then_run: Option<(String, Option<String>)>) {
        if self.overlay == Overlay::Workflows {
            self.close_workflows();
            return;
        }
        let project = self.form_context().cwd;
        // What ran stays known while the window is closed.
        let runs = std::mem::take(&mut self.workflows.runs);
        self.workflows = State {
            project,
            pane: self.focused.clone(),
            then_run,
            runs,
            ..State::default()
        };
        // A run that is still going is what the person wants to see first.
        self.workflows.runs.shown = None;
        self.workflows.runs.auto = true;
        self.workflows_runs_refresh();
        self.set_overlay(Overlay::Workflows);
        self.workflows_list();
        self.force_dirty = true;
    }

    pub(super) fn close_workflows(&mut self) {
        if self.overlay == Overlay::Workflows {
            self.set_overlay(Overlay::None);
        }
        self.workflows.pending = None;
        // What was typed, a secret included, goes with the card.
        self.workflows.form = None;
        self.workflows.runs.shown = None;
        self.force_dirty = true;
    }

    fn workflows_send(&mut self, action: &str, op: Op, params: Value) {
        let id = cx::requests::next();
        self.workflows.pending = Some((id, op));
        self.force_dirty = true;
        self.launch_asked(action.into(), params, cx::requests::tag(OWNER, id));
    }

    /// Asks for the list that fits what is typed.
    pub(in crate::app) fn workflows_list(&mut self) {
        self.workflows.phase = Phase::Loading;
        let mut params = json!({"query": self.workflows.query.trim(), "limit": QUERY_LIMIT});
        if let Some(project) = &self.workflows.project {
            params["project"] = json!(project);
        }
        self.workflows_send("workflow.list", Op::List, params);
    }

    /// Return or a click on a row.
    pub(in crate::app) fn workflows_activate(&mut self, index: usize) {
        let Some(item) = self.workflows.items.get(index) else {
            return;
        };
        if self.workflows.busy() {
            return;
        }
        self.workflows.message = None;
        self.workflows.undo = None;
        if !item.runs_at_once() {
            return self.workflows_read(index, Purpose::Card);
        }
        self.workflows_probe(index);
    }

    fn workflows_probe(&mut self, index: usize) {
        if self.workflows.pane.is_empty() || self.active_session().is_none() {
            self.workflows.message = Some("Open a terminal tab first.".into());
            return;
        }
        let pane = self.workflows.pane.clone();
        self.workflows_send("session.running", Op::Probe(index), json!({"pane": pane}));
    }

    fn workflows_run_in(&mut self, index: usize, session: &str) {
        let Some(item) = self.workflows.items.get(index) else {
            return;
        };
        let mut params = item.selector();
        params["session"] = json!(session);
        self.workflows_send("workflow.run", Op::Run(index), params);
    }

    pub(in crate::app) fn workflows_read(&mut self, index: usize, purpose: Purpose) {
        if let Some(item) = self.workflows.items.get(index) {
            let params = item.selector();
            self.workflows_send("workflow.get", Op::Read(index, purpose), params);
        }
    }

    pub(in crate::app) fn workflows_choose(&mut self, index: usize, choice: Choice) {
        let Some(item) = self.workflows.items.get(index).cloned() else {
            return;
        };
        self.workflows.menu = None;
        match choice {
            Choice::Run => self.workflows_activate(index),
            Choice::Pin => self.workflows_read(index, Purpose::Pin),
            Choice::Copy => self.workflows_read(index, Purpose::Copy),
            Choice::Key => self.workflows_give_key(&item),
            Choice::Delete => {
                let mut params = item.selector();
                params["revision"] = json!(item.revision);
                self.workflows_send("workflow.delete", Op::Delete(item.name.clone()), params);
            }
        }
    }

    /// The existing shortcut form, with the command already chosen: the person only gives the key.
    fn workflows_give_key(&mut self, item: &Item) {
        let row = json!({
            "name": "keys.bind",
            "title": format!("Give \u{201c}{}\u{201d} a Key", text_safe::clean(&item.name)),
            "form": "run",
            "args": [{"name": "chord", "required": true, "type": "string"}],
            "require": ["chord"],
            "preset": {"action": "workflow.run", "params": item.selector()},
        });
        let mut form = form_build::generic(&row, &self.form_context());
        form.can_back = false;
        self.close_workflows();
        self.overlay = Overlay::None;
        self.popover_transition = None;
        self.set_overlay(Overlay::Palette);
        self.form = Some(form);
        self.force_dirty = true;
    }

    pub(in crate::app) fn workflows_undo(&mut self) {
        if let Some((revision, _)) = self.workflows.undo.take()
            && !self.workflows.busy()
        {
            self.workflows_send(
                "edit.undo",
                Op::Undo,
                json!({"expected_revision": revision}),
            );
        }
    }

    /// Core's answer to one of this card's requests. True: it was this card's.
    pub(in crate::app) fn workflows_answered(&mut self, name: &str, reply: &Value) -> bool {
        match cx::requests::asked(reply)["owner"].as_str() {
            Some(OWNER) => {}
            Some(runs::RUNS_OWNER) => return self.workflows_runs_answered(reply),
            _ => return false,
        }
        let pending = self
            .workflows
            .pending
            .clone()
            .filter(|(id, _)| cx::requests::answers(reply, OWNER, *id));
        let (Some((_, op)), true) = (pending, self.overlay == Overlay::Workflows) else {
            return true;
        };
        self.workflows.pending = None;
        self.force_dirty = true;
        let body = cx::requests::body(reply);
        if let Some(error) = body["error"]["message"].as_str() {
            let error = text_safe::clean(error);
            match op {
                Op::List if self.workflows.project.take().is_some() => {
                    // A folder the list could not read must not hide the workflows of this Mac.
                    self.workflows_list();
                }
                Op::List => self.workflows.phase = Phase::Failed(error),
                Op::Check => self.workflows_form_failed(error, true),
                Op::FormProbe | Op::FormSplit | Op::FormRun => {
                    self.workflows_form_failed(error, false);
                }
                _ => self.workflows.message = Some(error),
            }
            return true;
        }
        match op {
            Op::List => self.workflows_listed(body),
            Op::Probe(index) => {
                let busy = body["items"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty());
                let pane = self.workflows.pane.clone();
                if busy {
                    self.workflows_send(
                        "pane.split",
                        Op::Split(index),
                        json!({"pane": pane, "dir": "right"}),
                    );
                } else if let Some(session) = self.active_session().map(str::to_owned) {
                    self.workflows_run_in(index, &session);
                }
            }
            Op::Split(index) => match body["session"].as_str() {
                Some(session) => self.workflows_run_in(index, session),
                None => self.workflows.message = Some("Seyal could not open a new pane.".into()),
            },
            Op::Run(index) => self.workflows_ran(index, body),
            Op::Check => self.workflows_checked(body),
            Op::FormProbe => {
                let busy = body["items"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty());
                let pane = self.workflows.pane.clone();
                if busy {
                    self.workflows_send(
                        "pane.split",
                        Op::FormSplit,
                        json!({"pane": pane, "dir": "right"}),
                    );
                } else if let Some(session) = self.active_session().map(str::to_owned) {
                    if let Some(form) = &mut self.workflows.form {
                        form.session = Some(session.clone());
                    }
                    self.workflows_form_send(&session, false);
                }
            }
            Op::FormSplit => match body["session"].as_str() {
                Some(session) => {
                    if let Some(form) = &mut self.workflows.form {
                        form.session = Some(session.to_owned());
                    }
                    self.workflows_form_send(session, false);
                }
                None => self.workflows_form_failed("Seyal could not open a new pane.".into(), false),
            },
            Op::FormRun => self.workflows_form_ran(body),
            Op::Read(index, purpose) => self.workflows_read_done(index, purpose, body),
            Op::Pin => self.workflows_list(),
            Op::Delete(name) => {
                self.workflows.undo = body["undo_revision"]
                    .as_u64()
                    .map(|revision| (revision, name.clone()));
                self.workflows.message = Some(format!(
                    "Deleted \u{201c}{}\u{201d}.",
                    text_safe::clean(&name)
                ));
                self.workflows_list();
            }
            Op::Undo => {
                self.workflows.message = Some("Brought it back.".into());
                self.workflows_list();
            }
        }
        let _ = name;
        true
    }

    fn workflows_listed(&mut self, body: &Value) {
        let kept = self
            .workflows
            .current()
            .map(|item| (item.id.clone(), item.project.clone()));
        self.workflows.items = body["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Item::read)
            .collect();
        self.workflows.problems = body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["message"].as_str())
            .map(text_safe::clean)
            .collect();
        self.workflows.selected = kept
            .and_then(|(id, project)| {
                self.workflows
                    .items
                    .iter()
                    .position(|item| item.id == id && item.project == project)
            })
            .unwrap_or(0);
        self.workflows.first = 0;
        self.workflows.phase = Phase::Ready;
        if let Some((id, project)) = self.workflows.then_run.take()
            && let Some(at) = self
                .workflows
                .items
                .iter()
                .position(|item| item.id == id && item.project == project)
        {
            self.workflows.selected = at;
            self.workflows_activate(at);
        }
    }

    /// A workflow that asks nothing was sent to Core: it started, or Core wants it looked at.
    fn workflows_ran(&mut self, index: usize, body: &Value) {
        if body["review"].is_string() {
            // Project commands to read, or a protected place to agree on: the card does both.
            return self.workflows_read(index, Purpose::Card);
        }
        self.workflows_run_started(body);
        self.workflows_read(index, Purpose::Started);
    }

    fn workflows_read_done(&mut self, index: usize, purpose: Purpose, body: &Value) {
        let Some(item) = self.workflows.items.get(index).cloned() else {
            return;
        };
        match purpose {
            Purpose::Card => self.workflows_open_form(&item, body),
            Purpose::Started => {
                let Some(id) = self.workflows.runs.shown.clone() else {
                    return;
                };
                let place = self.workflows.place_label();
                let runs = &mut self.workflows.runs;
                runs.started.retain(|s| s.run_id != id);
                runs.started.push(runs::Started {
                    run_id: id,
                    commands: ask::commands_of(body),
                    values: String::new(),
                    place,
                });
            }
            Purpose::Copy => {
                let text = ask::commands_of(body).join("\n");
                if !text.is_empty() && self.put_clipboard(&text) {
                    self.workflows.message = Some("Copied the commands.".into());
                } else {
                    self.workflows.message = Some("Seyal could not copy them.".into());
                }
            }
            Purpose::Pin => {
                let (Some(source), Some(revision)) =
                    (body["source"].as_str(), body["revision"].as_str())
                else {
                    self.workflows.message = Some("Seyal could not read this workflow.".into());
                    return;
                };
                let mut params = item.selector();
                params["source"] = json!(model::with_pin(source, !item.pinned));
                params["revision"] = json!(revision);
                self.workflows_send("workflow.save", Op::Pin, params);
            }
        }
    }
}

impl App {
    pub(in crate::app) fn workflows_draw(&self, scene: &mut UiScene, width: f32, height: f32) {
        card::draw(self, scene, width, height);
    }

    pub(in crate::app) fn workflows_accessible(&self) -> panels::AccessiblePanel {
        card::accessible(self)
    }
}

/// A chord such as `cmd+shift+r` as words a screen reader says.
fn spoken_chord(chord: &str) -> String {
    chord
        .split('+')
        .map(|part| match part {
            "cmd" | "super" | "meta" => "Command".to_owned(),
            "ctrl" | "control" => "Control".to_owned(),
            "alt" | "option" => if cfg!(target_os = "macos") {
                "Option"
            } else {
                "Alt"
            }
            .to_owned(),
            "shift" => "Shift".to_owned(),
            other => other.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl App {
    /// The title-bar button's name, with its key.
    pub(in crate::app) fn workflows_button_name(&self) -> String {
        match self.effective_command_key(keys::Command::RunWorkflow, kit::MAC) {
            Some(chord) => format!("Run a workflow, {}", spoken_chord(&chord)),
            None => "Run a workflow".to_owned(),
        }
    }
}

#[cfg(test)]
impl App {
    /// Answers the first row's pending run with `body`, as Core would.
    pub(super) fn workflows_run_reply_for_test(&mut self, body: Value) {
        let id = cx::requests::next();
        self.workflows.pending = Some((id, Op::Run(0)));
        let mut reply = body;
        cx::requests::attach(&mut reply, &cx::requests::tag(OWNER, id));
        assert!(self.workflows_answered("workflow.run", &reply));
    }
}

/// The palette's worker asks for the workflows that fit what is typed, beside the commands.
pub(super) fn palette_read(
    worker: &mut dispatch::ServiceWorker,
    query: &str,
    project: Option<&str>,
) -> Value {
    if query.is_empty() {
        return Value::Null;
    }
    let mut params = json!({"query": query, "limit": 6});
    if let Some(project) = project {
        params["project"] = json!(project);
    }
    worker.call("workflow.list", params).unwrap_or(Value::Null)
}

/// Palette rows for what `palette_read` found: a workflow is a row of its own kind, run by
/// the same list it comes from.
pub(super) fn palette_rows(reply: &Value) -> Vec<Value> {
    reply["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Item::read)
        .map(|item| {
            json!({
                "kind": "workflow", "key": format!("workflow:{}:{}", item.project.as_deref().unwrap_or(""), item.id),
                "title": item.name, "name": item.name, "group": "Workflows", "section": "Workflows",
                "description": item.summary(), "icon": "run", "available": true,
                "workflow": item.selector(), "run_now": item.runs_at_once(),
            })
        })
        .collect()
}

impl App {
    /// A workflow chosen in the palette: the list opens on it and acts as Return does there.
    pub(in crate::app) fn open_workflow_row(&mut self, row: &Value) {
        let id = row["workflow"]["id"].as_str().unwrap_or("").to_owned();
        let project = row["workflow"]["project"].as_str().map(str::to_owned);
        self.open_workflows_then(Some((id, project)));
    }
}
