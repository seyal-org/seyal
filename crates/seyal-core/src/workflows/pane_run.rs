//! A run in a pane of its own. The steps are one program: the person's shell, started like a tab
//! (login, interactive, so its start files apply), running a script that Core wrote. Nothing is
//! typed into any shell. What a step printed is never read: the script reports where it is and
//! how each step ended through files in a private directory that only Core and the script know.
use super::{
    execute::{Work, allowed},
    fill::Shell,
    lexer::quoted,
    run::StepStatus,
};
use crate::{proto::ErrorBody, runtime::Runtime, runtime::err, sync::LockExt};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};

const POLL: Duration = Duration::from_millis(40);
/// One step of the script: its place, what to show in the header and the shell text to run.
pub(super) struct ScriptStep<'a> {
    pub number: usize,
    pub total: usize,
    pub command: &'a str,
}

fn header(command: &str) -> String {
    let line = command.lines().next().unwrap_or("");
    let mut text: String = line.chars().filter(|c| !c.is_control()).take(100).collect();
    if line.chars().count() > 100 || command.lines().nth(1).is_some() {
        text.push_str(" ...");
    }
    text
}

/// The script for the shell. `dir` is the working directory, `results` the private directory.
/// Every value is a single-quoted word; each step runs through `eval` of one such word, in a
/// subshell where the shell has one, so a syntax error or an `exit` fails that step only.
pub(super) fn script(shell: Shell, dir: &Path, results: &Path, steps: &[ScriptStep<'_>]) -> String {
    let q = |text: &str| quoted(text, shell);
    let (d, r) = (q(&dir.to_string_lossy()), q(&results.to_string_lossy()));
    let mut out = String::new();
    let fish = matches!(shell, Shell::Fish);
    if fish {
        out.push_str(&format!("set R {r}\nset D {d}\n"));
        out.push_str(
            "builtin cd -- $D 2>/dev/null; or begin; printf 'Cannot enter %s\\n' $D; exit 1; end\n",
        );
        out.push_str("printf '' > $R/ready\n");
    } else {
        out.push_str(&format!("R={r}\nD={d}\n"));
        out.push_str(
            "cd -- \"$D\" 2>/dev/null || { printf 'Cannot enter %s\\n' \"$D\"; exit 1; }\n",
        );
        out.push_str(": >| \"$R/ready\"\n");
    }
    for step in steps {
        let n = step.number;
        let title = q(&header(step.command));
        let body = q(step.command);
        if fish {
            out.push_str(&format!(
                "printf '\\nStep %s of %s  %s\\n' {n} {} {title}\n\
                 printf '' > $R/{n}.begin\n\
                 begin; eval {body}; end\n\
                 set s $status\n\
                 builtin cd -- $D\n\
                 printf '%s\\n' $s > $R/{n}.end\n\
                 set w 0\n\
                 while not test -e $R/{n}.ack; and test $w -lt 600; command sleep 0.05; set w (math $w + 1); end\n\
                 test $s -eq 0; or exit $s\n",
                step.total
            ));
        } else {
            // `&& s=0 || s=$?` keeps a start file's `set -e` from ending the script here.
            out.push_str(&format!(
                "printf '\\nStep %s of %s  %s\\n' {n} {} {title}\n\
                 : >| \"$R/{n}.begin\"\n\
                 ( unset R D; eval {body} ) && s=0 || s=$?\n\
                 printf '%s\\n' \"$s\" >| \"$R/{n}.end\"\n\
                 w=0; while [ ! -e \"$R/{n}.ack\" ] && [ \"$w\" -lt 600 ]; do command sleep 0.05; w=$((w+1)); done\n\
                 [ \"$s\" -eq 0 ] || exit \"$s\"\n",
                step.total
            ));
        }
    }
    out.push_str("exit 0\n");
    out
}

/// The arguments that start the person's shell as a login, interactive shell running `script`.
pub(super) fn argv(program: &Path, script: String) -> Vec<String> {
    vec![
        program.to_string_lossy().into_owned(),
        "-l".into(),
        "-i".into(),
        "-c".into(),
        script,
    ]
}

/// A private directory for the script's reports; removed with the run.
struct Results(PathBuf);
impl Results {
    fn create() -> Result<Self, ErrorBody> {
        let io = |e: std::io::Error| err("io", e.to_string());
        let path = std::env::temp_dir().join(format!(
            "sy-run-{}",
            crate::private::random_hex(12).map_err(io)?
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(io)?;
        Ok(Self(path))
    }
    fn has(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }
    /// The exit status of a step, only from a whole line of 1 to 3 digits.
    fn end(&self, number: usize) -> Option<u32> {
        let text = fs::read_to_string(self.0.join(format!("{number}.end"))).ok()?;
        let digits = text.strip_suffix('\n')?;
        (!digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    }
    fn ack(&self, number: usize) {
        let _ = fs::write(self.0.join(format!("{number}.ack")), b"");
    }
}
impl Drop for Results {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Ends every process that belongs to the pane's terminal session, except the shell itself
/// unless `leader` is set. A program that started its own session escapes this.
fn end_session(sid: i32, leader: bool) {
    use rustix::process::Signal;
    let sys = &crate::platform::sys::signal;
    let mut seen = false;
    if let Some(all) = crate::platform::process::pids() {
        for pid in all {
            if (pid != sid || leader) && crate::platform::process::session_of(pid) == Some(sid) {
                let _ = sys(pid, Signal::KILL);
                seen = true;
            }
        }
    }
    if !seen && leader && crate::platform::process::session_of(sid) == Some(sid) {
        let _ = crate::platform::sys::signal_group(sid, Signal::KILL);
        let _ = sys(sid, Signal::KILL);
    }
}

fn pane_env(plan: &[super::run::Dispatch]) -> Result<BTreeMap<String, String>, ErrorBody> {
    let mut env = BTreeMap::new();
    for step in plan {
        for (name, secret) in &step.prepared.environment {
            env.insert(name.clone(), secret.expose_for_environment().to_owned());
        }
    }
    if env.len() > 32 {
        return Err(err("invalid_params", "a pane run takes at most 32 secrets"));
    }
    Ok(env)
}

/// Opens the run's pane beside the focused pane, or as a tab when there is no room.
fn open(
    rt: &std::sync::Arc<Runtime>,
    argv: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    title: &str,
) -> Result<(String, String), ErrorBody> {
    let (workspace, focus) = {
        let m = rt.model.locked();
        let ws = m.workspaces.get(m.active_workspace);
        (
            ws.map(|w| w.id.clone()),
            ws.and_then(|w| w.tabs.get(w.active_tab))
                .and_then(|t| t.focus.clone()),
        )
    };
    let workspace = match workspace {
        Some(w) => w,
        None => rt.call("workspace.create", json!({"name": "main"}))?["workspace"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    let base = |mut v: Value| {
        v["argv"] = json!(argv);
        v["cwd"] = json!(cwd);
        v["env"] = json!(env);
        v
    };
    let split =
        focus.map(|pane| rt.call("pane.split", base(json!({"pane": pane, "dir": "right"}))));
    let made = match split {
        Some(Ok(made)) if !crate::agents::lifecycle::placement_refused(&made) => made,
        _ => rt.call("tab.create", base(json!({"workspace": workspace})))?,
    };
    if crate::agents::lifecycle::placement_refused(&made) {
        return Err(err("busy", "there is no room for the run's pane"));
    }
    let pane = made["pane"].as_str().unwrap_or_default().to_owned();
    let session = made["session"].as_str().unwrap_or_default().to_owned();
    crate::access::as_embedding(|| {
        let _ = rt.call("pane.title", json!({"pane": pane, "title": title}));
        let _ = rt.call("pane.focus", json!({"pane": pane}));
    });
    Ok((pane, session))
}

/// Runs what is left of the run in one pane and follows it until it ends.
pub(super) fn drive(
    rt: &std::sync::Arc<Runtime>,
    id: &str,
    work: &Work,
    life: &crate::runtime::lifecycle::Lifecycle,
    target: &super::target::Target,
) -> Result<(), ErrorBody> {
    let plan = {
        let mut runs = rt.workflows.runs.locked();
        let entry = runs.find(id)?;
        if entry.record.step_run.stopped {
            return Ok(());
        }
        let plan = entry
            .run
            .remaining_prepared(
                &work.stored.workflow,
                &work.stored.identity,
                work.invocation.shell,
            )
            .map_err(super::actions::failure)?;
        entry.record.step_run = entry.run.record().clone();
        runs.persist(rt)?;
        plan
    };
    let Some(first) = plan.first().map(|d| d.index) else {
        return Ok(());
    };
    let total = work.stored.workflow.steps().len();
    let results = Results::create()?;
    let text = script(
        work.invocation.shell,
        &work.invocation.cwd,
        &results.0,
        &plan
            .iter()
            .map(|d| ScriptStep {
                number: d.index + 1,
                total,
                command: &d.prepared.command,
            })
            .collect::<Vec<_>>(),
    );
    let fail = |rt: &Runtime, message: &'static str| {
        let mut runs = rt.workflows.runs.locked();
        if let Ok(entry) = runs.find(id)
            && entry
                .run
                .finish(first, &plan[0].attempt_id, Some(false))
                .is_ok()
        {
            entry.record.step_run = entry.run.record().clone();
        }
        let _ = runs.persist(rt);
        err("spawn_failed", message)
    };
    let launched = {
        let env = match pane_env(&plan) {
            Ok(env) => env,
            Err(error) => {
                fail(rt, "the run's secrets cannot be passed to a pane");
                return Err(error);
            }
        };
        open(
            rt,
            &argv(&work.invocation.program, text),
            &work.invocation.cwd,
            &env,
            work.stored.workflow.name(),
        )
    };
    let (pane, session) = match launched {
        Ok(ids) => ids,
        Err(_) => return Err(fail(rt, "the run's pane could not be opened")),
    };
    rt.workflows
        .panes
        .locked()
        .insert(id.to_owned(), session.clone());
    let result = follow(rt, id, work, life, target, &plan, &results, &pane, &session);
    rt.workflows.panes.locked().remove(id);
    result
}

#[allow(
    clippy::too_many_arguments,
    reason = "one run's handles, read together"
)]
fn follow(
    rt: &Runtime,
    id: &str,
    work: &Work,
    life: &crate::runtime::lifecycle::Lifecycle,
    target: &super::target::Target,
    plan: &[super::run::Dispatch],
    results: &Results,
    pane: &str,
    session: &str,
) -> Result<(), ErrorBody> {
    {
        let mut runs = rt.workflows.runs.locked();
        if let Ok(entry) = runs.find(id) {
            entry.record.pane = Some(pane.to_owned());
        }
        let _ = runs.persist(rt);
    }
    rt.emit("workflow.changed", json!({}));
    let sid = rt
        .session(session)
        .and_then(|s| s.pids().0)
        .and_then(|pid| i32::try_from(pid).ok());
    let leave = |leader: bool| {
        if let Some(sid) = sid {
            end_session(sid, leader);
        }
    };
    let mut at = 0; // index in `plan` of the step the script is in
    loop {
        // Read before the reports, so a step that ends just before the pane does is counted.
        let gone = rt.session(session).is_none_or(|s| s.snapshot().exited);
        // What the script reported, oldest first. A step that ended is final; the next begins.
        while let Some(step) = plan.get(at) {
            let number = step.index + 1;
            if at > 0 && results.has(&format!("{number}.begin")) {
                let mut runs = rt.workflows.runs.locked();
                let entry = runs.find(id)?;
                if entry.record.step_run.steps[step.index] == StepStatus::NotStarted {
                    entry
                        .run
                        .begin(step.index, &step.attempt_id)
                        .map_err(super::actions::failure)?;
                    entry.record.step_run = entry.run.record().clone();
                    runs.persist(rt)?;
                    drop(runs);
                    rt.emit("workflow.changed", json!({}));
                }
            }
            let Some(code) = results.end(number) else {
                break;
            };
            // Anything the step left behind ends before the next one starts.
            leave(false);
            results.ack(number);
            let mut runs = rt.workflows.runs.locked();
            let entry = runs.find(id)?;
            if entry.record.step_run.stopped {
                return Ok(());
            }
            entry
                .run
                .finish(step.index, &step.attempt_id, Some(code == 0))
                .map_err(super::actions::failure)?;
            entry.record.step_run = entry.run.record().clone();
            runs.persist(rt)?;
            drop(runs);
            rt.emit("workflow.changed", json!({}));
            if code != 0 {
                return Ok(());
            }
            at += 1;
        }
        if at == plan.len() {
            return Ok(());
        }
        let cancelled = life.stopping()
            || (rt.st.dir.is_some() && !rt.owns_state_dir())
            || work.caller.grant().is_some_and(|g| !rt.grant_alive(g))
            || !allowed(rt, work, target);
        let stopped = rt
            .workflows
            .runs
            .locked()
            .find(id)
            .is_ok_and(|e| e.record.step_run.stopped);
        if stopped || cancelled || gone {
            leave(true);
            let mut runs = rt.workflows.runs.locked();
            let entry = runs.find(id)?;
            if entry.record.step_run.stopped {
                return Ok(());
            }
            // The step in progress has no report: not started at all (a start file took the
            // shell over or ended it) is a failure the person can run again; anything else is
            // unknown.
            let step = &plan[at];
            let never_started = at == 0 && !results.has("ready");
            if entry.record.step_run.steps[step.index] == StepStatus::Running {
                entry
                    .run
                    .finish(step.index, &step.attempt_id, never_started.then_some(false))
                    .map_err(super::actions::failure)?;
            }
            entry.record.step_run = entry.run.record().clone();
            runs.persist(rt)?;
            return if cancelled && !gone {
                Err(err("denied", "workflow execution is no longer authorized"))
            } else {
                Ok(())
            };
        }
        life.sleep(POLL);
    }
}
