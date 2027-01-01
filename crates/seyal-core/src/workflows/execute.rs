//! A run belongs to Core, independently of the window and of the requesting connection.
use super::{
    actions::{Selector, Stored, failure, person},
    child,
    fill::{self, Answer, Secret, Shell},
    model::{PromptKind, Workflow},
    pane::{self, Mode},
    records::{self, Entry, RECORD_LIMIT, Record, Runs, run_view},
    run::{Run, StepStatus},
    target::{Invocation, Protected, Review, Target},
};
use crate::{
    access::{self, Caller},
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const ACTIVE_LIMIT: usize = 8;
const POLL: Duration = Duration::from_millis(25);

#[derive(Deserialize)]
pub(super) struct Start {
    #[serde(flatten)]
    selector: Selector,
    #[serde(flatten)]
    target: Target,
    #[serde(default)]
    answers: BTreeMap<String, String>,
    #[serde(default)]
    secrets: BTreeMap<String, String>,
    revision: Option<String>,
    review_revision: Option<String>,
    confirm_target: Option<String>,
    #[serde(default)]
    type_only: bool,
}

#[derive(Deserialize)]
pub(super) struct RunId {
    run_id: String,
}

#[derive(Deserialize)]
pub(super) struct Resume {
    run_id: String,
    answers: Option<BTreeMap<String, String>>,
    secrets: Option<BTreeMap<String, String>>,
    confirm_target: Option<String>,
}

fn values(
    workflow: &Workflow,
    mut plain: BTreeMap<String, String>,
    mut secrets: BTreeMap<String, String>,
) -> Result<BTreeMap<String, Answer>, ErrorBody> {
    let mut answers = BTreeMap::new();
    for field in workflow.prompts() {
        let answer = if field.kind == PromptKind::Secret {
            secrets
                .remove(&field.name)
                .map(Secret::new)
                .transpose()
                .map_err(failure)?
                .map(Answer::Secret)
        } else {
            plain.remove(&field.name).map(Answer::Plain)
        };
        let answer = answer.ok_or_else(|| {
            err(
                "invalid_params",
                "provide each prompt value in its matching input object",
            )
        })?;
        answers.insert(field.name.clone(), answer);
    }
    if !plain.is_empty() || !secrets.is_empty() {
        return Err(err(
            "invalid_params",
            "an answer does not match a workflow prompt and its value type",
        ));
    }
    fill::check_answers(workflow, &answers).map_err(failure)?;
    Ok(answers)
}

pub(super) fn preview(
    workflow: &Workflow,
    supplied: Option<BTreeMap<String, String>>,
    shell: Shell,
) -> CallResult {
    let supplied = supplied.unwrap_or_default();
    let mut secrets = BTreeMap::new();
    let mut missing = Vec::new();
    for p in workflow.prompts() {
        if p.kind == PromptKind::Secret {
            // Check never needs a secret, even for a complete preview.
            if supplied.contains_key(&p.name) {
                return Err(err(
                    "invalid_params",
                    "workflow.check takes only non-secret answers",
                ));
            }
            secrets.insert(p.name.clone(), String::new());
        } else if !supplied.contains_key(&p.name) {
            missing.push(p.name.as_str());
        }
    }
    if !missing.is_empty() {
        return Ok(json!({"missing":missing,"commands":null}));
    }
    let answers = values(workflow, supplied, secrets)?;
    let mut commands = Vec::new();
    let mut notes = Vec::new();
    let mut bytes = 0;
    for index in 0..workflow.steps().len() {
        let step =
            fill::prepare_with_id(workflow, index, &answers, shell, "PREVIEW").map_err(failure)?;
        bytes += step.command.len();
        if bytes > 96 * 1024 {
            return Err(err(
                "too_large",
                "rendered workflow preview exceeds the inline limit",
            ));
        }
        commands.push(step.command);
        notes.push(step.notes);
    }
    Ok(json!({"missing":[],"commands":commands,"notes":notes}))
}

fn can_run(
    rt: &Arc<Runtime>,
    caller: &Caller,
    target: &Target,
    type_only: bool,
) -> Result<(), ErrorBody> {
    if rt.automated_edit_call() || caller.approved_for.is_some() {
        return Err(err("denied", "workflows need an explicit run request"));
    }
    if caller.grant().is_some_and(|id| !rt.grant_alive(id)) {
        return Err(err("denied", "the workflow caller's grant has ended"));
    }
    if let Some(session) = &target.session {
        // Authorization to send ordinary input is separate from authorization to create a child.
        rt.gate(caller, "session.type_text", &json!({"session":session}))?;
    }
    if !type_only {
        // A private child is a local process. Session-only, host-only and kube-only grants
        // cannot turn their target permission into permission to launch local programs.
        rt.gate(caller, "job.start", &json!({}))?;
        if !person(rt, caller) {
            rt.pack_gate("job.start")?;
        }
        rt.prune_workflow_grant_work();
    }
    Ok(())
}

pub(super) fn start(rt: &Arc<Runtime>, args: Start) -> CallResult {
    let caller = access::current();
    let owner = if args.type_only {
        None
    } else {
        records::owner(rt, &caller)?
    };
    can_run(rt, &caller, &args.target, args.type_only)?;
    let stored = {
        let mut defs = rt.workflows.definitions.locked();
        defs.load_trust(rt)?;
        defs.get(rt, &args.selector)?
    };
    let revision = stored.revision();
    if args
        .revision
        .as_ref()
        .is_some_and(|expected| *expected != revision)
        || ((!args.answers.is_empty() || !args.secrets.is_empty()) && args.revision.is_none())
    {
        return Err(err(
            "conflict",
            "check the current workflow revision before supplying prompt values",
        ));
    }
    let needs_review = stored.needs_review(&rt.workflows.definitions.locked());
    if needs_review
        && (!person(rt, &caller) || args.review_revision.as_deref() != Some(revision.as_str()))
    {
        let mut reply = super::actions::view(&stored.workflow, false);
        reply["review"] = json!("show_commands");
        reply["revision"] = json!(stored.revision());
        return Ok(reply);
    }
    let protected = args
        .target
        .protection(rt, &stored.workflow, Some(&args.answers))?;
    let review = Review {
        stored: &stored,
        target: &args.target,
        protected: &protected,
        answers: Some(&args.answers),
        operation: if args.type_only { "type" } else { "run" },
    };
    if let Some(card) = review.require(rt, &caller, args.confirm_target.as_deref())? {
        return Ok(card);
    }
    let mut selector = args.selector;
    selector.project.clone_from(&stored.project);
    let invocation = args.target.resolve(rt, selector.project.as_deref())?;
    if !stored.has_current_project_root() {
        return Err(err(
            "conflict",
            "the reviewed project directory changed before execution",
        ));
    }
    let answers = values(&stored.workflow, args.answers, args.secrets)?;
    preflight(&stored.workflow, &answers, invocation.shell)?;
    let mode = if args.type_only {
        Mode::Child
    } else {
        pane::choose(
            rt,
            &args.target,
            &stored.workflow,
            &answers,
            invocation.shell,
        )?
    };
    if args.type_only {
        let mut defs = rt.workflows.definitions.locked();
        defs.accept(rt, &stored)?;
        drop(defs);
        type_at_prompt(
            rt,
            &args.target,
            &stored.workflow,
            &answers,
            invocation.shell,
            &protected,
        )?;
        let mut defs = rt.workflows.definitions.locked();
        if person(rt, &caller) {
            defs.remember(&stored, &answers);
        }
        return Ok(json!({"typed":true}));
    }
    let safe_answers = plain_answers(&answers);
    let mut defs = rt.workflows.definitions.locked();
    defs.accept(rt, &stored)?;
    let mut run = Run::new(stored.revision(), stored.workflow.steps().len()).map_err(failure)?;
    run.set_mode(mode.name());
    if person(rt, &caller) {
        defs.remember(&stored, &answers);
    }
    run.set_answers(answers).map_err(failure)?;
    let record = Record {
        step_run: run.record().clone(),
        selector,
        name: stored.workflow.name().into(),
        target: args.target,
        cwd: invocation.cwd.clone(),
        cwd_identity: invocation.identity,
        shell: invocation.program.clone(),
        owner,
        created_ms: crate::platform::now_ms(),
    };
    let id = record.step_run.run_id.clone();
    let mut runs = rt.workflows.runs.locked();
    runs.load(rt.st.dir.as_deref())?;
    if runs.entries.iter().filter(|entry| entry.active).count() >= ACTIVE_LIMIT {
        return Err(err("busy", "too many active workflows"));
    }
    let worker = fill::random_id().map_err(failure)?;
    let reservation = rt.reserve_workflow_run(&id, &worker)?;
    let evicted = if runs.entries.len() == RECORD_LIMIT {
        let at = runs
            .entries
            .iter()
            .position(|entry| !entry.active)
            .ok_or_else(|| err("busy", "workflow run history is full"))?;
        Some((at, runs.entries.remove(at)))
    } else {
        None
    };
    let entry = Entry {
        record,
        run,
        active: true,
        worker: Some(worker.clone()),
        has_answers: true,
    };
    let result = run_view(&entry);
    runs.entries.push(entry);
    if let Err(error) = runs.persist(rt) {
        runs.entries.pop();
        if let Some((at, entry)) = evicted {
            runs.entries.insert(at, entry);
        }
        return Err(error);
    }
    let work = Work {
        stored,
        invocation,
        caller,
        protected,
        safe_answers,
    };
    launch(rt, id.clone(), work, &mut runs)?;
    reservation.commit();
    Ok(result)
}

fn plain_answers(answers: &BTreeMap<String, Answer>) -> BTreeMap<String, String> {
    answers
        .iter()
        .filter_map(|(name, answer)| match answer {
            Answer::Plain(value) => Some((name.clone(), value.clone())),
            Answer::Secret(_) => None,
        })
        .collect()
}

fn preflight(
    workflow: &Workflow,
    answers: &BTreeMap<String, Answer>,
    shell: Shell,
) -> Result<(), ErrorBody> {
    for i in 0..workflow.steps().len() {
        fill::prepare_with_id(workflow, i, answers, shell, "PREVIEW").map_err(failure)?;
    }
    Ok(())
}

fn type_at_prompt(
    rt: &Arc<Runtime>,
    target: &Target,
    workflow: &Workflow,
    answers: &BTreeMap<String, Answer>,
    shell: Shell,
    reviewed: &[Protected],
) -> Result<(), ErrorBody> {
    let session = target
        .session
        .as_deref()
        .ok_or_else(|| err("invalid_params", "Type It needs a shell pane"))?;
    if workflow.steps().len() != 1
        || workflow
            .prompts()
            .iter()
            .any(|p| p.kind == PromptKind::Secret)
    {
        return Err(err(
            "unavailable",
            "Type It needs one step with no secret prompts",
        ));
    }
    let text = fill::prepare(workflow, 0, answers, shell)
        .map_err(failure)?
        .command;
    if text.chars().any(char::is_control) {
        return Err(err(
            "unavailable",
            "Type It needs a single line without control characters",
        ));
    }
    let caller = access::current();
    let effect = || {
        let destination = json!({"session":session});
        rt.refuse_blocked_input(&caller, "session.type_text", &destination)?;
        rt.guard_session_input(session)?;
        if target.protection(rt, workflow, Some(&plain_answers(answers)))? != reviewed {
            return Err(err(
                "conflict",
                "the protected workflow target changed before input",
            ));
        }
        rt.get(session)?.try_type_workflow(text)
    };
    match caller.grant() {
        Some(grant) => rt
            .with_grant_effect(grant, effect)
            .ok_or_else(|| err("denied", "the workflow caller's grant has ended"))?,
        None => effect(),
    }
}

pub(super) fn list(rt: &Runtime) -> CallResult {
    let mut runs = rt.workflows.runs.locked();
    runs.load(rt.st.dir.as_deref())?;
    Ok(json!(
        runs.entries
            .iter()
            .rev()
            .filter(|entry| entry.visible(rt))
            .map(run_view)
            .collect::<Vec<_>>()
    ))
}

pub(super) fn stop(rt: &Runtime, args: RunId) -> CallResult {
    let mut runs = rt.workflows.runs.locked();
    runs.load(rt.st.dir.as_deref())?;
    let entry = runs.find(&args.run_id)?;
    if !entry.visible(rt) {
        return Err(err("not_found", "no workflow run has that ID"));
    }
    if !entry.active {
        return Err(err("conflict", "the workflow has no active step to stop"));
    }
    entry.run.stop();
    entry.record.step_run = entry.run.record().clone();
    let view = run_view(entry);
    runs.persist(rt)?;
    Ok(view)
}

pub(super) fn resume(rt: &Arc<Runtime>, args: Resume) -> CallResult {
    let caller = access::current();
    let (record, has_answers, safe_answers) = {
        let mut runs = rt.workflows.runs.locked();
        runs.load(rt.st.dir.as_deref())?;
        let entry = runs.find(&args.run_id)?;
        if !entry.visible(rt) || entry.record.owner.as_deref() != caller.grant() {
            return Err(err(
                "not_found",
                "no workflow run has that ID for this caller",
            ));
        }
        if entry.active || !entry.record.step_run.steps.contains(&StepStatus::Failed) {
            return Err(err(
                "conflict",
                "this run has no failed step ready to retry",
            ));
        }
        (
            entry.record.clone(),
            entry.has_answers,
            entry.run.answers().map(plain_answers).unwrap_or_default(),
        )
    };
    let target = &record.target;
    can_run(rt, &caller, target, false)?;
    pane::refuse_second_run(rt, target, Some(&args.run_id))?;
    records::owner(rt, &caller)?;
    let stored = rt
        .workflows
        .definitions
        .locked()
        .get(rt, &record.selector)?;
    if stored.revision() != record.step_run.workflow_identity {
        return Err(err(
            "conflict",
            "the workflow changed since this run started",
        ));
    }
    let invocation = target.resolve(rt, stored.project.as_deref())?;
    // A run in the person's pane follows the person's own `cd`.
    let in_pane = record.step_run.mode == "pane";
    if (!in_pane && (invocation.cwd != record.cwd || invocation.identity != record.cwd_identity))
        || invocation.program != record.shell
    {
        return Err(err(
            "conflict",
            "the workflow's shell or working directory changed",
        ));
    }
    let supplied = if has_answers {
        if args.answers.is_some() || args.secrets.is_some() {
            return Err(err(
                "invalid_params",
                "the run already has its original answers",
            ));
        }
        None
    } else {
        Some(args.answers.unwrap_or_default())
    };
    let protected = target.protection(
        rt,
        &stored.workflow,
        Some(supplied.as_ref().unwrap_or(&safe_answers)),
    )?;
    let failed = record
        .step_run
        .steps
        .iter()
        .position(|status| *status == StepStatus::Failed)
        .ok_or_else(|| err("conflict", "the failed step changed"))?;
    let attempt = record.step_run.attempts[failed]
        .as_deref()
        .ok_or_else(|| err("conflict", "the failed attempt changed"))?;
    let operation = format!("resume:{}:{attempt}", args.run_id);
    let review = Review {
        stored: &stored,
        target,
        protected: &protected,
        answers: Some(supplied.as_ref().unwrap_or(&safe_answers)),
        operation: &operation,
    };
    if let Some(card) = review.require(rt, &caller, args.confirm_target.as_deref())? {
        return Ok(card);
    }
    let (replacement, safe_answers) = if let Some(supplied) = supplied {
        let answers = values(&stored.workflow, supplied, args.secrets.unwrap_or_default())?;
        preflight(&stored.workflow, &answers, invocation.shell)?;
        let plain = plain_answers(&answers);
        (Some(answers), plain)
    } else {
        (None, safe_answers)
    };
    let mut runs = rt.workflows.runs.locked();
    if runs.entries.iter().filter(|entry| entry.active).count() >= ACTIVE_LIMIT {
        return Err(err("busy", "too many active workflows"));
    }
    let entry = runs.find(&args.run_id)?;
    if entry.active
        || entry.has_answers != has_answers
        || entry.record.step_run.steps != record.step_run.steps
        || entry.record.step_run.attempts != record.step_run.attempts
    {
        return Err(err(
            "conflict",
            "the failed workflow attempt changed; refresh before retrying",
        ));
    }
    let worker = fill::random_id().map_err(failure)?;
    let reservation = rt.reserve_workflow_run(&args.run_id, &worker)?;
    let old = entry.record.step_run.clone();
    entry.run.retry_failed().map_err(failure)?;
    if let Some(values) = replacement {
        entry.run.set_answers(values).map_err(failure)?;
        entry.has_answers = true;
    }
    entry.record.step_run = entry.run.record().clone();
    entry.active = true;
    entry.worker = Some(worker.clone());
    let response = run_view(entry);
    if let Err(error) = runs.persist(rt) {
        let entry = runs.find(&args.run_id)?;
        entry.run.restore_failed_step(old.clone());
        if !has_answers {
            entry.run.clear_answers();
            entry.has_answers = false;
        }
        entry.record.step_run = old;
        entry.active = false;
        return Err(error);
    }
    launch(
        rt,
        args.run_id.clone(),
        Work {
            stored,
            invocation,
            caller,
            protected,
            safe_answers,
        },
        &mut runs,
    )?;
    reservation.commit();
    Ok(response)
}

pub(super) struct Work {
    pub(super) stored: Stored,
    pub(super) invocation: Invocation,
    pub(super) caller: Caller,
    pub(super) protected: Vec<Protected>,
    pub(super) safe_answers: BTreeMap<String, String>,
}

fn launch(rt: &Arc<Runtime>, id: String, work: Work, runs: &mut Runs) -> Result<(), ErrorBody> {
    let worker = Arc::clone(rt);
    let run_id = id.clone();
    let life_admission = rt.life.admit();
    let spawned = life_admission.is_ok_and(|admission| {
        rt.life.try_spawn("workflow-run", move |life| {
            let _admission = admission;
            access::with_caller(Some(work.caller.clone()), || {
                execute(&worker, &run_id, work, &life);
            });
        })
    });
    if !spawned {
        let entry = runs.find(&id)?;
        entry.active = false;
        entry.run.stop();
        entry.record.step_run = entry.run.record().clone();
        runs.persist(rt)?;
        return Err(err("busy", "could not start the workflow worker"));
    }
    Ok(())
}

fn execute(rt: &Runtime, id: &str, work: Work, life: &crate::runtime::lifecycle::Lifecycle) {
    let (target, mode) = {
        let mut runs = rt.workflows.runs.locked();
        let Ok(entry) = runs.find(id) else { return };
        let mode = match entry.record.step_run.mode.as_str() {
            "pane" => Mode::Pane,
            "joined" => Mode::Joined,
            _ => Mode::Child,
        };
        (entry.record.target.clone(), mode)
    };
    let result = (|| -> Result<(), ErrorBody> {
        if mode == Mode::Joined {
            return pane::send_joined(rt, id, &work, &target, life);
        }
        loop {
            if mode == Mode::Pane && !pane::await_free(rt, id, &work, &target, life)? {
                return Ok(());
            }
            let permitted = if mode == Mode::Pane {
                allowed_in_pane(rt, &work, &target)
            } else {
                allowed(rt, &work, &target)
            };
            if life.stopping() || !permitted {
                return Err(err("denied", "workflow execution is no longer authorized"));
            }
            let mut runs = rt.workflows.runs.locked();
            let entry = runs.find(id)?;
            if entry.record.step_run.stopped {
                return Ok(());
            }
            let Some(dispatch) = entry
                .run
                .next_prepared(
                    &work.stored.workflow,
                    &work.stored.identity,
                    work.invocation.shell,
                )
                .map_err(failure)?
            else {
                return Ok(());
            };
            entry.record.step_run = entry.run.record().clone();
            runs.persist(rt)?;
            drop(runs);
            let begun = std::time::Instant::now();
            let (outcome, took) = if mode == Mode::Pane
                && dispatch.prepared.environment.is_empty()
                && !pane::differs_in_a_pane(&dispatch.prepared.command)
            {
                pane::step(rt, id, &work, &target, life, &dispatch.prepared.command)
            } else {
                if mode == Mode::Pane {
                    // A secret is never typed, and a step an interactive shell would read
                    // differently keeps its private child.
                    rt.workflows
                        .runs
                        .locked()
                        .find(id)?
                        .run
                        .set_outside(dispatch.index);
                }
                (child_step(rt, id, &work, life, &dispatch), None)
            };
            let took = took.unwrap_or_else(|| begun.elapsed().as_millis() as u64);
            let mut runs = rt.workflows.runs.locked();
            let entry = runs.find(id)?;
            if entry.record.step_run.stopped {
                return Ok(());
            }
            entry.run.set_duration(dispatch.index, took);
            entry
                .run
                .finish(dispatch.index, &dispatch.attempt_id, outcome)
                .map_err(failure)?;
            entry.record.step_run = entry.run.record().clone();
            if outcome != Some(true) {
                return Ok(());
            }
            runs.persist(rt)?;
        }
    })();
    let mut runs = rt.workflows.runs.locked();
    if let Ok(entry) = runs.find(id) {
        if let Err(error) = &result {
            if entry.record.step_run.ended.is_none() {
                entry.run.set_ended(&if life.stopping() {
                    "Seyal restarted during this step".to_owned()
                } else {
                    error.message.clone()
                });
            }
            entry.run.stop();
            entry.record.step_run = entry.run.record().clone();
        }
        if life.stopping()
            && entry.record.step_run.ended.is_none()
            && entry.record.step_run.steps.contains(&StepStatus::Unknown)
        {
            entry.run.set_ended("Seyal restarted during this step");
            entry.record.step_run = entry.run.record().clone();
        }
        entry.active = false;
        if !entry.record.step_run.steps.contains(&StepStatus::Failed)
            || entry.record.step_run.stopped
        {
            entry.run.clear_answers();
            entry.has_answers = false;
        }
    }
    let persisted = runs.persist(rt).is_ok();
    drop(runs);
    rt.emit("workflow.changed", json!({"persisted":persisted}));
}

fn child_step(
    rt: &Runtime,
    id: &str,
    work: &Work,
    life: &crate::runtime::lifecycle::Lifecycle,
    dispatch: &super::run::Dispatch,
) -> Option<bool> {
    match child::spawn(rt, &work.invocation, dispatch) {
        Ok(mut child) => {
            let released = {
                let mut runs = rt.workflows.runs.locked();
                let pending = runs
                    .find(id)
                    .is_ok_and(|entry| !entry.record.step_run.stopped);
                if pending && !life.stopping() {
                    rt.while_granted(work.caller.grant(), || child::release(&mut child))
                } else {
                    None
                }
            };
            rt.emit("workflow.changed", json!({}));
            match released {
                Some(Ok(())) => wait(rt, id, work, life, child),
                cancelled => {
                    crate::childenv::kill_group(&mut child);
                    rt.workflows.children.locked().remove(&(child.id() as i32));
                    cancelled.map(|_| false)
                }
            }
        }
        Err(_) => Some(false),
    }
}

pub(super) fn allowed(rt: &Runtime, work: &Work, target: &Target) -> bool {
    permitted(rt, work, target, true)
}

/// As `allowed`, for a run in the person's pane: the person's own `cd` moves the directory the
/// run started in, so only the program, the grant and the protection must be the same.
pub(super) fn allowed_in_pane(rt: &Runtime, work: &Work, target: &Target) -> bool {
    permitted(rt, work, target, false)
}

fn permitted(rt: &Runtime, work: &Work, target: &Target, same_directory: bool) -> bool {
    (rt.st.dir.is_none() || rt.owns_state_dir())
        && work.stored.has_current_project_root()
        && (person(rt, &work.caller) || rt.pack_gate("job.start").is_ok())
        && work.caller.grant().is_none_or(|id| rt.grant_alive(id))
        && target
            .protection(rt, &work.stored.workflow, Some(&work.safe_answers))
            .is_ok_and(|now| now == work.protected)
        && target
            .resolve(rt, work.stored.project.as_deref())
            .is_ok_and(|now| {
                now.program == work.invocation.program
                    && (!same_directory
                        || (now.cwd == work.invocation.cwd
                            && now.identity == work.invocation.identity))
            })
}

fn wait(
    rt: &Runtime,
    id: &str,
    work: &Work,
    life: &crate::runtime::lifecycle::Lifecycle,
    mut child: std::process::Child,
) -> Option<bool> {
    use rustix::process::{Pid, WaitId, WaitIdOptions as Options, waitid};
    let child_pid = Pid::from_child(&child);
    let pid = child_pid.as_raw_nonzero().get();
    let outcome = loop {
        let stopped = rt
            .workflows
            .runs
            .locked()
            .find(id)
            .is_ok_and(|entry| entry.record.step_run.stopped);
        if stopped
            || life.stopping()
            || (rt.st.dir.is_some() && !rt.owns_state_dir())
            || work.caller.grant().is_some_and(|id| !rt.grant_alive(id))
        {
            crate::childenv::kill_group(&mut child);
            break None;
        }
        match waitid(
            WaitId::Pid(child_pid),
            Options::EXITED | Options::NOHANG | Options::NOWAIT,
        ) {
            Ok(Some(status)) => {
                // The unreaped leader still reserves the group ID. Terminate any processes
                // the workflow left in its group before removing it from peer classification.
                crate::childenv::kill_group(&mut child);
                break Some(status.exit_status() == Some(0));
            }
            Ok(None) => {
                life.sleep(POLL);
            }
            Err(_) => {
                crate::childenv::kill_group(&mut child);
                break None;
            }
        }
    };
    rt.workflows.children.locked().remove(&pid);
    outcome
}

impl Runtime {
    pub(crate) fn workflow_is_active(&self, id: &str, worker: Option<&str>) -> bool {
        self.workflows
            .runs
            .locked()
            .find(id)
            .is_ok_and(|entry| entry.active && entry.worker.as_deref() == worker)
    }
}
