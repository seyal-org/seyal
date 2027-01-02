//! The list's state and what it asks Core: the list, the last runs, a run, a pin, a delete.

use super::{ask, model::Item, row_menu::Choice, *};
use std::collections::BTreeMap;

/// The owner tag on every request of the list (`cx::requests`).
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
    Run(usize),
    /// What `workflow.check` says of the commands for what the card holds.
    Check,
    FormRun,
    /// The commands of one, to copy or to pin.
    Read(usize, Purpose),
    Pin,
    Delete(String),
    Undo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Purpose {
    /// The card that asks for values, or shows commands to read first.
    Card,
    Copy,
    Pin,
}

/// The row menu that is open.
pub(super) struct Menu {
    pub(super) item: usize,
    pub(super) selected: usize,
}

#[derive(Default)]
pub(in crate::app) struct State {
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
    pub(super) message: Option<String>,
    /// The revision that brings back the workflow just deleted.
    pub(super) undo: Option<(u64, String)>,
    pub(super) pending: Option<(u64, Op)>,
    /// When each workflow last ran, by name, in milliseconds.
    pub(super) last_runs: BTreeMap<String, u64>,
    /// The folder the list was asked for, and whether that ask was refused.
    pub(super) project: Option<String>,
    /// The folder of the pane the list was opened from: where a workflow of this Mac runs.
    pub(super) cwd: Option<String>,
    /// The pane the list was opened from: where Type It puts a line.
    pub(super) session: Option<String>,
    /// Where the button that opened the list is; the card opens under it. Without one, in the
    /// middle.
    pub(super) anchor: Option<[f32; 4]>,
}

impl State {
    /// A run is on its way to Core: nothing else is sent, edits wait, and its answer is kept.
    pub(super) fn starting(&self) -> bool {
        matches!(self.pending, Some((_, Op::Run(_) | Op::FormRun)))
    }

    pub(super) fn busy(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, op)| !matches!(op, Op::List))
    }

    pub(super) fn line<'a>(&'a self, preedit: &'a str) -> field_editor::Line<'a> {
        field_editor::Line {
            text: &self.query,
            edit: &self.edit,
            preedit: Some(preedit),
        }
    }

    /// The heading of a section; the project's section names the project.
    pub(super) fn section_title(&self, section: super::model::Section) -> String {
        use super::model::{Section, project_name};
        if section != Section::Project {
            return section.title().to_owned();
        }
        let folder = self.project.clone().or_else(|| {
            self.items
                .iter()
                .find(|item| item.in_project)
                .and_then(|item| item.project.clone())
        });
        match folder
            .map(|path| project_name(&path))
            .filter(|n| !n.is_empty())
        {
            Some(name) => format!("{}, {name}", section.title()),
            None => section.title().to_owned(),
        }
    }

    /// Where a run will go, in words: a new pane, and the folder it starts in.
    pub(super) fn place_label(&self, project: Option<&String>) -> String {
        let folder = project.or(self.cwd.as_ref());
        match folder {
            Some(path) => format!("in a new pane, from {}", home_short(path)),
            None => "in a new pane".to_owned(),
        }
    }

    pub(super) fn current(&self) -> Option<&Item> {
        self.items.get(self.selected)
    }
}

impl App {
    /// Opens the list, or closes it when it is up. `anchor` is the button it opens under.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the button and the key come with the last stage")
    )]
    pub(in crate::app) fn open_workflows(&mut self, anchor: Option<[f32; 4]>) {
        let fading = matches!(self.popover_transition, Some((_, false)));
        if self.overlay == Overlay::Workflows && !fading {
            self.close_workflows();
            return;
        }
        if fading {
            // A list that is still leaving is gone, and the press that asks for it opens it again.
            self.overlay = Overlay::None;
            self.popover_transition = None;
        }
        let context = self.form_context();
        self.workflows = State {
            project: context.cwd.clone(),
            cwd: context.cwd,
            session: self.active_session().map(str::to_owned),
            anchor,
            ..State::default()
        };
        self.set_overlay(Overlay::Workflows);
        self.workflows_runs_read();
        self.workflows_list();
        self.force_dirty = true;
    }

    pub(in crate::app) fn close_workflows(&mut self) {
        if self.overlay == Overlay::Workflows {
            self.set_overlay(Overlay::None);
        }
        // A run on its way keeps its request: its answer says, in a notice, that it started.
        if !self.workflows.starting() {
            self.workflows.pending = None;
        }
        self.workflows.menu = None;
        self.force_dirty = true;
    }

    /// The overlay is being left, by whatever way: what was typed, a secret included, goes with
    /// the card, so no way of closing has to remember to drop it.
    pub(in crate::app) fn workflows_left(&mut self) {
        self.workflows.form = None;
    }

    pub(super) fn workflows_send(&mut self, action: &str, op: Op, params: Value) {
        // A run on its way is the one request that stays; nothing replaces it.
        if self.workflows.starting() {
            return;
        }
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

    /// The runs Core keeps, for the date on each row. Asked once; the list does not wait for it.
    fn workflows_runs_read(&mut self) {
        let id = cx::requests::next();
        self.launch_asked(
            "workflow.runs".into(),
            json!({}),
            cx::requests::tag(RUNS_OWNER, id),
        );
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
        let mut params = item.selector();
        params["own_pane"] = json!(true);
        // A workflow of this Mac runs where the pane you are in is; a project one, in its project.
        if !item.in_project
            && let Some(cwd) = &self.workflows.cwd
        {
            params["cwd"] = json!(cwd);
        }
        self.workflows_send("workflow.run", Op::Run(index), params);
    }

    pub(super) fn workflows_read(&mut self, index: usize, purpose: Purpose) {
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
        let mut preset = item.selector();
        preset["own_pane"] = json!(true);
        let row = json!({
            "name": "keys.bind",
            "title": format!("Give \u{201c}{}\u{201d} a Key", text_safe::clean(&item.name)),
            "form": "run",
            "args": [{"name": "chord", "required": true, "type": "string"}],
            "require": ["chord"],
            "preset": {"action": "workflow.run", "params": preset},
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

    /// Core's answer to one of the list's requests. True: it was the list's.
    pub(in crate::app) fn workflows_answered(&mut self, name: &str, reply: &Value) -> bool {
        match cx::requests::asked(reply)["owner"].as_str() {
            Some(OWNER) => {}
            Some(RUNS_OWNER) => {
                self.workflows_runs_answered(reply);
                return true;
            }
            _ => return false,
        }
        let pending = self
            .workflows
            .pending
            .clone()
            .filter(|(id, _)| cx::requests::answers(reply, OWNER, *id));
        let Some((_, op)) = pending else {
            return true;
        };
        // A list that is fading out is gone: what it waited for is told in a notice.
        let live = self.overlay == Overlay::Workflows
            && !matches!(self.popover_transition, Some((_, false)));
        let body = cx::requests::body(reply);
        // The card was put away while the run was on its way: a notice says how it went.
        let unseen = matches!(op, Op::Run(_)) && !live
            || matches!(op, Op::FormRun) && (!live || self.workflows.form.is_none());
        if unseen {
            self.workflows.pending = None;
            self.workflows_run_unseen(body);
            return true;
        }
        if !live {
            return true;
        }
        self.workflows.pending = None;
        self.force_dirty = true;
        if let Some(error) = body["error"]["message"].as_str() {
            let error = text_safe::clean(error);
            match op {
                Op::List if self.workflows.project.take().is_some() => {
                    // A folder the list could not read must not hide the workflows of this Mac.
                    self.workflows_list();
                }
                Op::List => self.workflows.phase = Phase::Failed(error),
                Op::Check => self.workflows_form_failed(error, true),
                Op::FormRun => self.workflows_form_failed(error, false),
                _ => self.workflows.message = Some(error),
            }
            return true;
        }
        match op {
            Op::List => self.workflows_listed(body),
            Op::Run(index) => self.workflows_ran(index, body),
            Op::Check => self.workflows_checked(body),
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

    /// A run that was sent and whose card or list is gone: started, or why not.
    fn workflows_run_unseen(&mut self, body: &Value) {
        use crate::app::notices::Level;
        let (level, text) = if let Some(error) = body["error"]["message"].as_str() {
            (
                Level::Error,
                format!("The workflow did not start: {}", text_safe::clean(error)),
            )
        } else if body["review"].is_string() {
            (
                Level::Error,
                "The workflow did not start: it asks first. Open Run a Workflow to go on."
                    .to_owned(),
            )
        } else if body["typed"] == true {
            (
                Level::Transient,
                "The line is at the prompt. Nothing ran.".to_owned(),
            )
        } else {
            (
                Level::Transient,
                "The workflow started in a pane of its own.".to_owned(),
            )
        };
        self.notices.push(level, &text, None, Instant::now());
        self.force_dirty = true;
    }

    fn workflows_runs_answered(&mut self, reply: &Value) {
        let body = cx::requests::body(reply);
        self.workflows.last_runs.clear();
        for run in body.as_array().into_iter().flatten() {
            if let (Some(name), Some(at)) = (run["name"].as_str(), run["created_ms"].as_u64()) {
                let last = self.workflows.last_runs.entry(name.to_owned()).or_default();
                *last = (*last).max(at);
            }
        }
        self.force_dirty = true;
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
    }

    /// A workflow that asks nothing was sent to Core: it started, or Core wants it looked at.
    fn workflows_ran(&mut self, index: usize, body: &Value) {
        if body["review"].is_string() {
            // Project commands to read, or a protected place to agree on: the card does both.
            return self.workflows_read(index, Purpose::Card);
        }
        // The pane is Core's and shows the run; the list has done its work.
        self.close_workflows();
    }

    fn workflows_read_done(&mut self, index: usize, purpose: Purpose, body: &Value) {
        let Some(item) = self.workflows.items.get(index).cloned() else {
            return;
        };
        match purpose {
            Purpose::Card => self.workflows_open_form(&item, body),
            Purpose::Copy => {
                let text = commands_of(body).join("\n");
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
                params["source"] = json!(super::model::with_pin(source, !item.pinned));
                params["revision"] = json!(revision);
                self.workflows_send("workflow.save", Op::Pin, params);
            }
        }
    }
}

/// The owner tag on the list's read of the runs.
pub(super) const RUNS_OWNER: &str = "workflow_runs";

/// The commands of a workflow as `workflow.get` gives them, one line each.
pub(super) fn commands_of(body: &Value) -> Vec<String> {
    body["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|step| step["command"].as_str().map(str::to_owned))
        .collect()
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A folder as a person writes it: the home folder as `~`.
fn home_short(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path == home => "~".to_owned(),
        Ok(home) if !home.is_empty() && path.starts_with(&format!("{home}/")) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}
