//! Resolve live targets and require a fresh decision for protected environments.
use super::{
    actions::{Stored, failure, person},
    fill::{self, Shell},
    model::{PromptKind, Workflow},
};
use crate::{
    access::{self, Caller},
    proto::ErrorBody,
    runtime::{Runtime, err},
    sync::LockExt,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) session: Option<String>,
    pub(super) shell: Option<String>,
    cwd: Option<PathBuf>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Protected {
    target: String,
    environment: Value,
}

impl Shell {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        match name {
            "bash" => Some(Self::Bash),
            "zsh" => Some(Self::Zsh),
            "fish" => Some(Self::Fish),
            _ => None,
        }
    }
}

pub(super) struct Invocation {
    pub(super) program: PathBuf,
    pub(super) shell: Shell,
    pub(super) cwd: PathBuf,
    pub(super) directory: std::fs::File,
    pub(super) identity: (u64, u64),
}

impl Target {
    fn program(&self, rt: &Runtime) -> Result<PathBuf, ErrorBody> {
        if let Some(session) = &self.session {
            if self.shell.is_some() || self.cwd.is_some() {
                return Err(err(
                    "invalid_params",
                    "the pane supplies its own shell and working directory",
                ));
            }
            let pane = rt.get(session)?;
            if rt
                .st
                .meta
                .locked()
                .get(session)
                .is_some_and(|m| m.off_this_machine())
                || rt.workflow_ssh_destination(session).is_some()
            {
                return Err(err(
                    "unavailable",
                    "this Core cannot start a workflow child on the pane's remote machine",
                ));
            }
            let pid = pane
                .pids()
                .0
                .ok_or_else(|| err("unavailable", "the pane has no live child"))?;
            let exact = crate::platform::process::executable_path(pid);
            if pane.is_login_shell() {
                return exact.ok_or_else(|| err("unavailable", "could not verify the pane shell"));
            }
            // A local pane started directly with a program uses a fresh login-shell child.
        }
        let path = self.shell.clone().unwrap_or_else(crate::pty::login_shell);
        if Path::new(&path).is_absolute() {
            Ok(PathBuf::from(path))
        } else {
            let program = crate::platform::find_on_path(&path)
                .ok_or_else(|| err("unavailable", "workflow shell was not found on PATH"))?;
            std::path::absolute(program).map_err(|error| err("io", error.to_string()))
        }
    }

    pub(super) fn shell(&self, rt: &Runtime) -> Result<Shell, ErrorBody> {
        let program = self.program(rt)?;
        shell_kind(&program)
    }

    pub(super) fn resolve(
        &self,
        rt: &Runtime,
        project: Option<&Path>,
    ) -> Result<Invocation, ErrorBody> {
        let program = self.program(rt)?;
        let shell = shell_kind(&program)?;
        let cwd = if let Some(session) = &self.session {
            let pane = rt.get(session)?;
            crate::runtime::state::verified_cwd(&pane)
                .map(PathBuf::from)
                .ok_or_else(|| err("unavailable", "could not verify the pane working directory"))?
        } else {
            self.cwd
                .clone()
                .or_else(|| project.map(Path::to_path_buf))
                .map_or_else(std::env::current_dir, Ok)
                .map_err(|e| err("io", e.to_string()))?
        };
        let cwd = std::fs::canonicalize(cwd).map_err(|e| err("io", e.to_string()))?;
        if rt.authorize_repo(&cwd)? != cwd {
            return Err(err(
                "denied",
                "workflow working directory changed during authorization",
            ));
        }
        rt.refuse_state(&cwd)?;
        let directory = std::fs::File::from(
            crate::roots::open_absolute_dir(&cwd).map_err(|error| err("io", error.to_string()))?,
        );
        use std::os::unix::fs::MetadataExt;
        let metadata = directory
            .metadata()
            .map_err(|error| err("io", error.to_string()))?;
        let identity = (metadata.dev(), metadata.ino());
        Ok(Invocation {
            program,
            shell,
            cwd,
            directory,
            identity,
        })
    }

    pub(super) fn protection(
        &self,
        rt: &Runtime,
        workflow: &Workflow,
        answers: Option<&BTreeMap<String, String>>,
    ) -> Result<Vec<Protected>, ErrorBody> {
        let mut protected = Vec::new();
        if let Some(session) = &self.session {
            rt.get(session)?;
            rt.refuse_protected_sessions(
                &access::current(),
                "workflow.run",
                std::slice::from_ref(session),
            )?;
            if let Some(environment) = rt.session_protection(session) {
                // The lock is given back before the next lookup, which takes it again.
                let labelled = rt.st.meta.locked().get(session).and_then(|m| {
                    m.pane_origin
                        .as_ref()
                        .map(|origin| origin.label.clone())
                        .or_else(|| m.host.clone())
                });
                let target = labelled
                    .or_else(|| rt.workflow_ssh_destination(session))
                    .unwrap_or_else(|| session.clone());
                protected.push(Protected {
                    target,
                    environment,
                });
            }
        }
        for field in workflow.prompts() {
            let Some(answer) = answers.and_then(|values| values.get(&field.name)) else {
                continue;
            };
            let environment = match field.kind {
                PromptKind::Server => rt.workflow_destination_environment(answer),
                PromptKind::Cluster => rt.workflow_context_environment(answer),
                _ => None,
            };
            if let Some(environment) = environment {
                add_named(rt, &mut protected, answer.clone(), environment);
            }
        }
        for step in workflow.steps() {
            for (target, environment) in rt.workflow_step_targets(&step.command) {
                add_named(rt, &mut protected, target, environment);
            }
        }
        Ok(protected)
    }
}

fn add_named(rt: &Runtime, protected: &mut Vec<Protected>, target: String, environment: String) {
    if rt.label_protected(&environment) {
        let target = Protected {
            target,
            environment: json!({"name":environment}),
        };
        if !protected.contains(&target) {
            protected.push(target);
        }
    }
}

fn shell_kind(program: &Path) -> Result<Shell, ErrorBody> {
    program
        .file_name()
        .and_then(|part| part.to_str())
        .and_then(Shell::from_name)
        .ok_or_else(|| err("unavailable", "select a bash, zsh or fish workflow shell"))
}

#[derive(Default)]
pub(super) struct Confirmations(BTreeMap<String, (String, Instant)>);

fn confirmation_binding(
    stored: &Stored,
    target: &Target,
    protected: &[Protected],
    answers: Option<&BTreeMap<String, String>>,
    operation: &str,
) -> String {
    let mut visible = BTreeMap::new();
    if let Some(values) = answers {
        for prompt in stored.workflow.prompts() {
            if prompt.kind != PromptKind::Secret
                && let Some(value) = values.get(&prompt.name)
            {
                visible.insert(&prompt.name, value);
            }
        }
    }
    crate::runtime::families::digest(
        "workflow.protected",
        &json!([stored.revision(), target, protected, visible, operation,]),
    )
}

fn issue_confirmation(
    rt: &Runtime,
    stored: &Stored,
    target: &Target,
    protected: &[Protected],
    answers: Option<&BTreeMap<String, String>>,
    operation: &str,
) -> Result<String, ErrorBody> {
    let id = fill::random_id().map_err(failure)?;
    let mut confirmations = rt.workflows.confirmations.locked();
    let now = Instant::now();
    confirmations.0.retain(|_, (_, expiry)| *expiry > now);
    if confirmations.0.len() >= 64 {
        return Err(err("busy", "too many workflow confirmations are pending"));
    }
    confirmations.0.insert(
        id.clone(),
        (
            confirmation_binding(stored, target, protected, answers, operation),
            now + Duration::from_secs(300),
        ),
    );
    Ok(id)
}

pub(super) struct Review<'a> {
    pub(super) stored: &'a Stored,
    pub(super) target: &'a Target,
    pub(super) protected: &'a [Protected],
    pub(super) answers: Option<&'a BTreeMap<String, String>>,
    pub(super) operation: &'a str,
}

impl Review<'_> {
    pub(super) fn require(
        &self,
        rt: &Runtime,
        caller: &Caller,
        provided: Option<&str>,
    ) -> Result<Option<Value>, ErrorBody> {
        if self.protected.is_empty() {
            return Ok(None);
        }
        if !person(rt, caller) {
            return Err(err(
                "approval_required",
                "a person must confirm this protected workflow target",
            ));
        }
        if let Some(provided) = provided {
            let entry = rt.workflows.confirmations.locked().0.remove(provided);
            if entry.is_some_and(|(bound, expiry)| {
                expiry > Instant::now()
                    && bound
                        == confirmation_binding(
                            self.stored,
                            self.target,
                            self.protected,
                            self.answers,
                            self.operation,
                        )
            }) {
                return Ok(None);
            }
        }
        let token = issue_confirmation(
            rt,
            self.stored,
            self.target,
            self.protected,
            self.answers,
            self.operation,
        )?;
        let mut card = super::actions::view(&self.stored.workflow, false);
        card["review"] = json!("ask_production");
        card["protected_targets"] = json!(self.protected);
        card["confirm_target"] = json!(token);
        Ok(Some(card))
    }
}
