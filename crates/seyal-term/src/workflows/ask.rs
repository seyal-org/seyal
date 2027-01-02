//! The card that asks for a workflow's values before anything runs: one field for each prompt,
//! filled with the last answer (never for a secret), the exact commands as Core renders them
//! for what is typed now, and what is wrong named beside its field. Every rendering, refusal
//! and question comes from Core (`workflow.get`, `workflow.check`, `workflow.run`); this file
//! only holds what is typed and sends it.

use super::{
    list::{Op, commands_of},
    model::Item,
    *,
};
use crate::app::text_edit::TextEditState;

/// The longest value a field takes, in bytes (Core refuses more).
pub(super) const VALUE_MAX: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    List,
    YesNo,
    File,
    Folder,
    Server,
    Cluster,
    Pod,
    Secret,
}

impl Kind {
    fn read(name: &str) -> Self {
        match name {
            "list" => Kind::List,
            "yes_no" => Kind::YesNo,
            "file" => Kind::File,
            "folder" => Kind::Folder,
            "server" => Kind::Server,
            "cluster" => Kind::Cluster,
            "pod" => Kind::Pod,
            "secret" => Kind::Secret,
            _ => Kind::Text,
        }
    }

    /// A pick from a few, not typed.
    pub(super) fn chosen(self) -> bool {
        matches!(self, Kind::List | Kind::YesNo)
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Kind::File => "A file",
            Kind::Folder => "A folder",
            Kind::Server => "A server",
            Kind::Cluster => "A cluster",
            Kind::Pod => "A pod",
            Kind::Secret => "Typed hidden",
            _ => "A value",
        }
    }
}

pub(super) struct Field {
    pub(super) name: String,
    pub(super) kind: Kind,
    /// What `workflow.get` lists for a list; yes and no for a yes or no.
    pub(super) choices: Vec<String>,
    pub(super) value: String,
    pub(super) edit: TextEditState,
    /// The last answer, shown beside the name.
    pub(super) last: Option<String>,
}

impl Field {
    /// What is shown in the box: a secret is never shown, not even as its length in words.
    pub(super) fn shown(&self) -> String {
        if self.kind == Kind::Secret {
            "\u{2022}".repeat(self.value.chars().count())
        } else {
            self.value.clone()
        }
    }

    pub(super) fn picked(&self) -> usize {
        self.choices
            .iter()
            .position(|c| *c == self.value)
            .unwrap_or(0)
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        if self.kind == Kind::Secret {
            wipe(&mut self.value);
        }
    }
}

/// Overwrites a typed secret before its memory is let go.
fn wipe(value: &mut String) {
    let mut bytes = std::mem::take(value).into_bytes();
    bytes.fill(0);
}

pub(in crate::app) struct Form {
    pub(super) name: String,
    pub(super) selector: Value,
    pub(super) revision: String,
    pub(super) needs_review: bool,
    pub(super) fields: Vec<Field>,
    pub(super) focus: usize,
    /// The first field shown (a form with many fields scrolls).
    pub(super) first: usize,
    /// The commands as written, shown until Core can render them.
    pub(super) template: Vec<String>,
    /// The commands as Core renders them for what is typed now.
    pub(super) commands: Option<Vec<String>>,
    /// Why Core cannot render them (for example no supported shell).
    pub(super) unavailable: Option<String>,
    /// What is wrong, and beside which field (None: with the whole form).
    pub(super) wrong: Option<(Option<usize>, String)>,
    /// The protected places the commands would run on, as Core names them.
    pub(super) protected: Vec<String>,
    /// What Core needs before it runs it on a protected place.
    pub(super) token: Option<String>,
    /// A workflow of a project runs in that project; one of this Mac, where the list was opened.
    pub(super) in_project: bool,
    /// Where it will run, in words: "in a new pane, from ~/shop".
    pub(super) place: String,
    pub(super) can_type: bool,
    /// The reply of the last `workflow.check` is for what is typed now.
    pub(super) fresh: bool,
}

impl Form {
    pub(super) fn read(selector: Value, in_project: bool, place: String, body: &Value) -> Self {
        let last = &body["last_answers"];
        let fields = body["prompts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let name = p["name"].as_str()?.to_owned();
                let kind = Kind::read(p["kind"].as_str()?);
                let mut choices: Vec<String> = p["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect();
                if kind == Kind::YesNo {
                    choices = vec!["yes".into(), "no".into()];
                }
                // A secret is never filled in, and never remembered.
                let last = last[&name]
                    .as_str()
                    .filter(|_| kind != Kind::Secret)
                    .map(str::to_owned);
                let value = match (&last, kind.chosen()) {
                    (Some(last), true) if choices.contains(last) => last.clone(),
                    (_, true) if kind == Kind::YesNo => "no".to_owned(),
                    (_, true) => choices.first().cloned().unwrap_or_default(),
                    (Some(last), false) => last.clone(),
                    _ => String::new(),
                };
                Some(Field {
                    name,
                    kind,
                    choices,
                    value,
                    edit: TextEditState::default(),
                    last,
                })
            })
            .collect();
        let template: Vec<String> = commands_of(body);
        let fields: Vec<Field> = fields;
        let can_type = template.len() == 1 && fields.iter().all(|f| f.kind != Kind::Secret);
        Self {
            name: text_safe::clean(body["name"].as_str().unwrap_or("Workflow")),
            selector,
            revision: body["revision"].as_str().unwrap_or_default().to_owned(),
            needs_review: body["needs_review"] == true,
            fields,
            focus: 0,
            first: 0,
            template,
            commands: None,
            unavailable: None,
            wrong: None,
            protected: Vec::new(),
            token: None,
            in_project,
            place,
            can_type,
            fresh: false,
        }
    }

    /// Every answer but a secret, as `workflow.check` and `workflow.run` take them.
    pub(super) fn answers(&self) -> Value {
        let mut map = serde_json::Map::new();
        for field in self.fields.iter().filter(|f| f.kind != Kind::Secret) {
            map.insert(field.name.clone(), json!(field.value));
        }
        Value::Object(map)
    }

    fn secrets(&self) -> Value {
        let mut map = serde_json::Map::new();
        for field in self.fields.iter().filter(|f| f.kind == Kind::Secret) {
            map.insert(field.name.clone(), json!(field.value));
        }
        Value::Object(map)
    }

    /// The first field nobody has filled in.
    pub(super) fn first_empty(&self) -> Option<usize> {
        self.fields
            .iter()
            .position(|f| !f.kind.chosen() && f.value.is_empty())
    }

    /// What `workflow.run` is sent: a run in a pane of its own (Core opens it), or, for Type It,
    /// the one line for the shell prompt of `session`.
    pub(super) fn run_params(&self, cwd: Option<&str>, session: Option<&str>) -> Value {
        let mut params = self.selector.clone();
        params["revision"] = json!(self.revision);
        if !self.fields.is_empty() {
            params["answers"] = self.answers();
            params["secrets"] = self.secrets();
        }
        // The commands are on this card: pressing Run is looking at them.
        if self.needs_review {
            params["review_revision"] = json!(self.revision);
        }
        if let Some(token) = &self.token {
            params["confirm_target"] = json!(token);
        }
        match session {
            Some(session) => {
                params["session"] = json!(session);
                params["type_only"] = json!(true);
            }
            None => {
                params["own_pane"] = json!(true);
                if !self.in_project
                    && let Some(cwd) = cwd
                {
                    params["cwd"] = json!(cwd);
                }
            }
        }
        params
    }

    /// What is typed changed: the commands shown and any question asked are out of date.
    pub(super) fn edited(&mut self) {
        self.fresh = false;
        self.token = None;
        self.wrong = None;
    }

    /// What the button that runs it says will happen.
    pub(super) fn run_label(&self) -> String {
        match (
            self.protected.first(),
            self.token.is_some(),
            self.needs_review,
        ) {
            (Some(place), true, _) => format!("Yes, Run on {place}"),
            (Some(place), false, _) => format!("Run on {place}"),
            (None, _, true) => "Run After Reading".to_owned(),
            _ => "Run".to_owned(),
        }
    }

    /// The sentence under the commands, when there is one to say.
    pub(super) fn sentence(&self) -> Option<(String, bool)> {
        if let Some(place) = self.protected.first() {
            let named = self.protected.join(", ");
            return Some(if self.token.is_some() {
                (
                    format!("{place} is a protected place. Run these commands on it?"),
                    true,
                )
            } else {
                (
                    format!("This runs on {named}, a protected place. Seyal asks before it runs."),
                    true,
                )
            });
        }
        if !self.needs_review
            && let Some(at) = self.template.iter().position(|c| is_only_cd(c))
        {
            return Some((
                format!(
                    "Step {} is only a cd. Each step runs in its own process from the start folder, so it changes nothing for the steps after it.",
                    at + 1
                ),
                false,
            ));
        }
        self.needs_review.then(|| {
            (
                "This workflow came from a project file that is new or has changed. Read the commands; Run After Reading accepts them."
                    .to_owned(),
                false,
            )
        })
    }
}

/// A step that is a `cd` and nothing else.
fn is_only_cd(command: &str) -> bool {
    let command = command.trim();
    command.starts_with("cd")
        && command[2..].starts_with(|c: char| c.is_whitespace())
        && !command.contains(['&', ';', '|', '\n', '`', '$', '('])
}

impl App {
    /// The card for a workflow that asks, or that someone has to read first.
    pub(super) fn workflows_open_form(&mut self, item: &Item, body: &Value) {
        let place = self.workflows.place_label(
            item.in_project
                .then_some(&item.project)
                .and_then(Option::as_ref),
        );
        let form = Form::read(item.selector(), item.in_project, place, body);
        self.workflows.form = Some(form);
        self.workflows.message = None;
        self.workflows_check();
    }

    /// Asks Core what the commands are for what is typed now.
    pub(in crate::app) fn workflows_check(&mut self) {
        let Some(form) = &self.workflows.form else {
            return;
        };
        let mut params = form.selector.clone();
        params["answers"] = form.answers();
        if let Some(cwd) = self.workflows.cwd.as_ref().filter(|_| !form.in_project) {
            params["cwd"] = json!(cwd);
        }
        self.workflows_send("workflow.check", Op::Check, params);
    }

    pub(super) fn workflows_checked(&mut self, body: &Value) {
        let Some(form) = &mut self.workflows.form else {
            return;
        };
        let preview = &body["preview"];
        form.commands = preview["commands"].as_array().map(|all| {
            all.iter()
                .filter_map(|c| c.as_str().map(text_safe::clean))
                .collect()
        });
        form.unavailable = preview["unavailable"].as_str().map(text_safe::clean);
        form.protected = body["protected_targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["target"].as_str().or_else(|| t.as_str()))
            .map(text_safe::clean)
            .collect();
        form.needs_review = body["needs_review"] == true;
        if let Some(revision) = body["revision"].as_str() {
            form.revision = revision.to_owned();
        }
        form.fresh = true;
    }

    /// Return on the card, or its Run button; `type_only` is Type It, Do Not Run.
    pub(in crate::app) fn workflows_form_run(&mut self, type_only: bool) {
        if self.workflows.busy() {
            return;
        }
        let session = self.workflows.session.clone();
        let cwd = self.workflows.cwd.clone();
        let Some(form) = &mut self.workflows.form else {
            return;
        };
        if type_only && !form.can_type {
            return;
        }
        if let Some(at) = form.first_empty() {
            form.focus = at;
            form.wrong = Some((Some(at), "Needs a value".into()));
            self.force_dirty = true;
            return;
        }
        if !form.fresh {
            // What is shown is not what would run: look again first.
            self.workflows_check();
            return;
        }
        let params = if type_only {
            let Some(session) = session else {
                form.wrong = Some((None, "Open a terminal tab first.".into()));
                return;
            };
            form.run_params(None, Some(&session))
        } else {
            form.run_params(cwd.as_deref(), None)
        };
        self.workflows_send("workflow.run", Op::FormRun, params);
    }

    /// Core answered the run: it started, or it asks first.
    pub(super) fn workflows_form_ran(&mut self, body: &Value) {
        if body["typed"] == true {
            return self.close_workflows();
        }
        let Some(form) = &mut self.workflows.form else {
            return;
        };
        match body["review"].as_str() {
            Some("ask_production") => {
                form.protected = body["protected_targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t["target"].as_str().or_else(|| t.as_str()))
                    .map(text_safe::clean)
                    .collect();
                form.token = body["confirm_target"].as_str().map(str::to_owned);
            }
            Some(_) => {
                form.needs_review = true;
                form.wrong = Some((None, "Read the commands first, then run again.".into()));
            }
            None => {
                // Core opened the pane and runs it there; the card has done its work.
                self.workflows.form = None;
                self.close_workflows();
            }
        }
    }

    /// Core's refusal, in its own words: beside the field being typed in when the values are what
    /// it refused, else with the whole card.
    pub(super) fn workflows_form_failed(&mut self, error: String, about_value: bool) {
        if let Some(form) = &mut self.workflows.form {
            let beside = form
                .fields
                .get(form.focus)
                .filter(|f| about_value && !f.kind.chosen())
                .map(|_| form.focus);
            form.wrong = Some((beside, error));
        }
    }
}
