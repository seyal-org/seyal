//! Steps that run in the person's own pane, like typed commands. The shell's authenticated
//! command reports (id, command text, exit status) say how a step ended, never the screen.
//! A shell that does not report gets all steps as one line the shell itself stops.
use super::{
    execute::{Work, allowed_in_pane},
    fill::{self, Shell},
    model::Workflow,
    target::Target,
};
use crate::{
    access,
    proto::ErrorBody,
    runtime::{Runtime, err, lifecycle::Lifecycle},
    sync::LockExt,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(40);
/// How long a run waits for a busy pane before it stops by itself.
const PROMPT_WAIT: Duration = Duration::from_secs(300);
/// How long after the submit the shell may take to report the step as started.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long Stop waits for the interrupted command to give the prompt back.
const INTERRUPT_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Child,
    Pane,
    Joined,
}

impl Mode {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Child => "child",
            Self::Pane => "pane",
            Self::Joined => "joined",
        }
    }
}

/// How a start with this target runs. Without a pane, or with a pane that is not a local login
/// shell, it is today's private child. Otherwise the pane must be free at a prompt.
pub(super) fn choose(
    rt: &Runtime,
    target: &Target,
    workflow: &Workflow,
    answers: &BTreeMap<String, fill::Answer>,
    shell: Shell,
) -> Result<Mode, ErrorBody> {
    let Some(id) = &target.session else {
        return Ok(Mode::Child);
    };
    let session = rt.get(id)?;
    if !session.is_login_shell() {
        return Ok(Mode::Child);
    }
    refuse_second_run(rt, target, None)?;
    let state = session.workflow_pane_state();
    if state.ended() {
        return Err(err("not_found", "the pane's shell has ended"));
    }
    if !state.free() {
        return Err(err(
            "unavailable",
            "wait for an empty shell prompt before running a workflow in this pane",
        ));
    }
    if session.workflow_reports_commands(matches!(shell, Shell::Zsh)) {
        return Ok(Mode::Pane);
    }
    // A secret is never typed: without the shell's reports such a run keeps the private child.
    if workflow
        .prompts()
        .iter()
        .any(|p| p.kind == super::model::PromptKind::Secret)
    {
        return Ok(Mode::Child);
    }
    joined_line(workflow, answers, shell)?;
    Ok(Mode::Joined)
}

/// One run at a time in a pane: a second would type into the first one's prompt.
pub(super) fn refuse_second_run(
    rt: &Runtime,
    target: &Target,
    this: Option<&str>,
) -> Result<(), ErrorBody> {
    let Some(pane) = &target.session else {
        return Ok(());
    };
    let busy = rt.workflows.runs.locked().entries.iter().any(|entry| {
        entry.active
            && this != Some(entry.record.step_run.run_id.as_str())
            && entry.record.step_run.mode != "child"
            && entry.record.target.session.as_ref() == Some(pane)
    });
    if busy {
        return Err(err(
            "unavailable",
            "another workflow is running in this pane",
        ));
    }
    Ok(())
}

/// Whether an interactive shell would read this step differently from the private child that
/// runs it otherwise: an unquoted `#` (a comment in one, a word in the other), a history
/// expansion with `!` outside single quotes, or a line that is not one plain line.
pub(super) fn differs_in_a_pane(command: &str) -> bool {
    let chars: Vec<char> = command.chars().collect();
    let (mut single, mut double, mut i) = (false, false, 0);
    while i < chars.len() {
        let c = chars[i];
        let prev = if i == 0 { None } else { Some(chars[i - 1]) };
        match c {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '\\' if !single => i += 1,
            '#' if !single && !double && !matches!(prev, Some('$' | '{')) => return true,
            '!' if !single => {
                let next = chars.get(i + 1).copied();
                if next.is_some_and(|n| !n.is_whitespace() && !matches!(n, '=' | '(')) {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// All steps as one line in which the shell stops at the first failure: `{ a; } && { b; }`.
/// A step that cannot be grouped safely is refused with the reason.
pub(super) fn joined_line(
    workflow: &Workflow,
    answers: &BTreeMap<String, fill::Answer>,
    shell: Shell,
) -> Result<String, ErrorBody> {
    let mut parts = Vec::new();
    for index in 0..workflow.steps().len() {
        let step = fill::prepare_with_id(workflow, index, answers, shell, "JOINED")
            .map_err(super::actions::failure)?;
        let n = index + 1;
        let refuse = |why: &str| {
            err(
                "unavailable",
                format!("step {n} cannot be joined safely for this shell: {why}"),
            )
        };
        if !step.environment.is_empty() {
            return Err(refuse(
                "it uses a secret, which needs a shell that reports its commands",
            ));
        }
        let command = step.command.trim();
        if command.is_empty() || command.chars().any(char::is_control) {
            return Err(refuse("it has several lines"));
        }
        if command.starts_with('#') || command.contains(" #") || command.contains("\t#") {
            return Err(refuse("a comment would swallow the steps after it"));
        }
        if differs_in_a_pane(command) {
            return Err(refuse(
                "an interactive shell would read a `#` or a `!` in it differently",
            ));
        }
        if command.contains("<<") {
            return Err(refuse("it has a here-document"));
        }
        parts.push(match shell {
            Shell::Fish => format!("begin; {command}; end"),
            _ => format!("{{ {command}; }}"),
        });
    }
    Ok(parts.join(" && "))
}

fn closed(life: &Lifecycle) -> &'static str {
    if life.stopping() {
        "Seyal restarted during this step"
    } else {
        "The pane was closed"
    }
}

fn stopped(rt: &Runtime, id: &str) -> bool {
    rt.workflows
        .runs
        .locked()
        .find(id)
        .is_ok_and(|entry| entry.record.step_run.stopped)
}

fn note(rt: &Runtime, id: &str, change: impl FnOnce(&mut super::run::Run)) {
    let mut runs = rt.workflows.runs.locked();
    if let Ok(entry) = runs.find(id) {
        change(&mut entry.run);
        entry.record.step_run = entry.run.record().clone();
    }
    drop(runs);
    rt.emit("workflow.changed", json!({}));
}

fn end(rt: &Runtime, id: &str, why: &str) -> ErrorBody {
    note(rt, id, |run| {
        run.set_waiting(false);
        run.set_ended(why);
    });
    err("unavailable", why)
}

fn pane_id<'a>(work: &Work, target: &'a Target) -> &'a str {
    let _ = work;
    target.session.as_deref().unwrap_or_default()
}

/// Wait until the pane shows an empty prompt; the person's own typing always wins.
/// `Ok(false)` means Stop was pressed meanwhile.
pub(super) fn await_free(
    rt: &Runtime,
    id: &str,
    work: &Work,
    target: &Target,
    life: &Lifecycle,
) -> Result<bool, ErrorBody> {
    let sid = pane_id(work, target);
    let deadline = Instant::now() + PROMPT_WAIT;
    let mut waiting = false;
    loop {
        if stopped(rt, id) {
            return Ok(false);
        }
        if life.stopping() || !allowed_in_pane(rt, work, target) {
            return Err(err("denied", "workflow execution is no longer authorized"));
        }
        let state = match rt.get(sid) {
            Ok(session) => session.workflow_pane_state(),
            Err(_) => return Err(end(rt, id, closed(life))),
        };
        if state.ended() {
            // A closed pane leaves the table while its shell is still being reaped.
            std::thread::sleep(POLL);
            if rt.get(sid).is_err() {
                return Err(end(rt, id, closed(life)));
            }
        }
        if state.free() {
            if waiting {
                note(rt, id, |run| run.set_waiting(false));
            }
            return Ok(true);
        }
        if state.ended() {
            return Err(end(rt, id, "The shell in the pane ended"));
        }
        if Instant::now() >= deadline {
            return Err(end(rt, id, "Stopped waiting for the prompt"));
        }
        if !waiting {
            waiting = true;
            note(rt, id, |run| run.set_waiting(true));
        }
        life.sleep(POLL);
    }
}

fn submit(rt: &Runtime, work: &Work, target: &Target, text: &str) -> Result<(), ErrorBody> {
    let sid = pane_id(work, target);
    let caller = access::current();
    let effect = || {
        rt.refuse_blocked_input(&caller, "session.type_text", &json!({"session":sid}))?;
        rt.guard_session_input(sid)?;
        // An error in reading the protection is not "unchanged".
        if target.protection(rt, &work.stored.workflow, Some(&work.safe_answers))? != work.protected
        {
            return Err(err(
                "conflict",
                "the protected workflow target changed before input",
            ));
        }
        rt.get(sid)?.submit_workflow_step(text.to_owned())
    };
    match caller.grant() {
        Some(grant) => rt
            .with_grant_effect(grant, effect)
            .ok_or_else(|| err("denied", "the workflow caller's grant has ended"))?,
        None => effect(),
    }
}

/// Send the step and wait for the shell to report it. `None` is an outcome nobody can vouch for.
pub(super) fn step(
    rt: &Runtime,
    id: &str,
    work: &Work,
    target: &Target,
    life: &Lifecycle,
    command: &str,
) -> (Option<bool>, Option<u64>) {
    let sid = pane_id(work, target);
    let Ok(session) = rt.get(sid) else {
        note(rt, id, |run| run.set_ended(closed(life)));
        return (None, None);
    };
    // Each attempt reads the newest result just before it, and is checked again where the
    // bytes are written; a person's typing, a program or another prompt sends it back to wait.
    let deadline = Instant::now() + PROMPT_WAIT;
    let first_refusal = Instant::now();
    let mut waiting = false;
    let baseline = loop {
        if stopped(rt, id) || life.stopping() {
            return (None, None);
        }
        if !allowed_in_pane(rt, work, target) {
            note(rt, id, |run| {
                run.set_ended("Workflow execution is no longer authorized")
            });
            return (None, None);
        }
        let Some(mark) = session.workflow_result_mark() else {
            life.sleep(POLL);
            continue;
        };
        match submit(rt, work, target, command) {
            Ok(()) => break mark,
            Err(e) if matches!(e.code.as_str(), "not_ready" | "busy" | "human_active") => {
                if Instant::now() >= deadline {
                    note(rt, id, |run| {
                        run.set_ended("Stopped waiting for the prompt")
                    });
                    return (None, None);
                }
                if !waiting && first_refusal.elapsed() > Duration::from_millis(300) {
                    waiting = true;
                    note(rt, id, |run| run.set_waiting(true));
                }
                life.sleep(POLL);
            }
            Err(_) => return (None, None),
        }
    };
    if waiting {
        note(rt, id, |run| run.set_waiting(false));
    }
    let started = Instant::now();
    let mut seen_group: Option<i32> = None;
    let mut interrupted = false;
    let mut last_interrupt = started;
    let mut interrupting_since = started;
    loop {
        let elapsed = || Some(started.elapsed().as_millis() as u64);
        if let Some(done) = session.workflow_result_after(baseline, command) {
            return if done.ours && !interrupted {
                (Some(done.exit == 0), Some(done.elapsed_ms))
            } else {
                (None, elapsed())
            };
        }
        let state = session.workflow_pane_state();
        if state.ended() || rt.get(sid).is_err() {
            std::thread::sleep(POLL);
            let why = if rt.get(sid).is_err() {
                closed(life)
            } else {
                "The shell in the pane ended"
            };
            note(rt, id, |run| run.set_ended(why));
            return (None, elapsed());
        }
        if seen_group.is_none() {
            seen_group = session.workflow_running_group();
        }
        let must_stop = stopped(rt, id)
            || life.stopping()
            || !allowed_in_pane(rt, work, target)
            || !life.sleep(Duration::ZERO);
        if must_stop && !interrupted {
            interrupted = true;
            interrupting_since = Instant::now();
        }
        if interrupted {
            // Ctrl-C reaches only the group this step started, and is sent again until the
            // shell takes it. The shell itself stays.
            if state.free() {
                return (None, elapsed());
            }
            if let Some(group) = seen_group
                && last_interrupt.elapsed() >= Duration::from_millis(250)
                && session.interrupt_workflow_step(group)
            {
                last_interrupt = Instant::now();
            }
            if interrupting_since.elapsed() > INTERRUPT_WAIT {
                note(rt, id, |run| {
                    run.set_ended("Stop was sent, but the step is still running in the pane")
                });
                return (None, elapsed());
            }
        } else if started.elapsed() > START_WAIT
            && state.free()
            && !session.workflow_command_running()
        {
            // The shell is back at its prompt and never reported our command.
            return (None, elapsed());
        }
        life.sleep(POLL);
    }
}

/// The joined line: one submit, then done. The shell stops at the first failure by itself.
pub(super) fn send_joined(
    rt: &Runtime,
    id: &str,
    work: &Work,
    target: &Target,
    life: &Lifecycle,
) -> Result<(), ErrorBody> {
    if !await_free(rt, id, work, target, life)? {
        return Ok(());
    }
    if !allowed_in_pane(rt, work, target) {
        return Err(err("denied", "workflow execution is no longer authorized"));
    }
    let line = {
        let mut runs = rt.workflows.runs.locked();
        let entry = runs.find(id)?;
        let answers = entry
            .run
            .answers()
            .ok_or_else(|| err("invalid_state", "values must be supplied"))?;
        joined_line(&work.stored.workflow, answers, work.invocation.shell)?
    };
    let deadline = Instant::now() + PROMPT_WAIT;
    let mut last = err("busy", "the pane did not take the line");
    while Instant::now() < deadline && !stopped(rt, id) && !life.stopping() {
        match submit(rt, work, target, &line) {
            Ok(()) => {
                let mut runs = rt.workflows.runs.locked();
                let entry = runs.find(id)?;
                entry.run.sent_joined().map_err(super::actions::failure)?;
                entry.record.step_run = entry.run.record().clone();
                return Ok(());
            }
            Err(e) if matches!(e.code.as_str(), "not_ready" | "busy" | "human_active") => {
                last = e;
                life.sleep(POLL);
            }
            Err(e) => return Err(e),
        }
    }
    Err(last)
}
