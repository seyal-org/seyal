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

/// Folder of the run reports in the state folder.
const RESULTS: &str = "workflow-results";
const POLL: Duration = Duration::from_millis(40);
/// One step of the script: its place, what to show in the header and the shell text to run.
/// `hide` names the secret variables this step does not use; the step does not see them.
pub(super) struct ScriptStep<'a> {
    pub number: usize,
    pub total: usize,
    pub command: &'a str,
    pub hide: &'a [String],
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
///
/// The script goes on to a step only when Core says so: after a step that passed it waits for
/// `N.go`, and no `go` (or a results directory that is gone) ends the script. A failed step ends
/// it at once.
///
/// A start file may have changed the shell under the script, so the script protects its own
/// words: each is called past aliases and functions (`\builtin word`), functions that replace
/// `builtin` are removed first, files are written with `>|` (no-clobber), `&& ok || fail` keeps
/// `set -e` from ending it, and every expansion is quoted (a changed `IFS`). Its variables
/// have long private names.
pub(super) fn script(shell: Shell, dir: &Path, results: &Path, steps: &[ScriptStep<'_>]) -> String {
    let q = |text: &str| quoted(text, shell);
    let (d, r) = (q(&dir.to_string_lossy()), q(&results.to_string_lossy()));
    let mut out = String::new();
    if matches!(shell, Shell::Fish) {
        out.push_str(&format!(
            "set -g __sy_r {r}\nset -g __sy_d {d}\nset -g __sy_cur 0\n"
        ));
        // `exit` inside a step ends the shell. The shell tells this handler the status, and the
        // step that was running gets that status as its result.
        out.push_str(
            "function __sy_exit --on-event fish_exit\n\
             builtin test $__sy_cur -gt 0; and not builtin test -e $__sy_r/$__sy_cur.end; and builtin printf '%s\\n' $argv[1] > $__sy_r/$__sy_cur.end\n\
             end\n\
             function __sy_int --on-signal INT\n\
             end\n\
             builtin cd -- $__sy_d 2>/dev/null; or begin; builtin printf 'Cannot enter %s\\n' $__sy_d; builtin exit 1; end\n\
             builtin printf '' > $__sy_r/ready\n",
        );
        for step in steps {
            let (n, title, body) = (step.number, q(&header(step.command)), q(step.command));
            let hide: String = step
                .hide
                .iter()
                .map(|name| format!("builtin set -lx {name}; "))
                .collect();
            out.push_str(&format!(
                "builtin printf '\\nStep %s of %s  %s\\n' {n} {} {title}\n\
                 builtin printf '' > $__sy_r/{n}.begin; or builtin exit 1\n\
                 set -g __sy_cur {n}\n\
                 begin; {hide}builtin eval {body}; end\n\
                 builtin set __sy_s $status\n\
                 builtin cd -- $__sy_d\n\
                 builtin printf '%s\\n' $__sy_s > $__sy_r/{n}.end\n\
                 builtin test $__sy_s -eq 0; or builtin exit $__sy_s\n",
                step.total
            ));
            if n < step.total {
                out.push_str(&format!(
                    "builtin set __sy_w 0\n\
                     while not builtin test -e $__sy_r/{n}.go\n\
                     builtin test -d $__sy_r; or builtin exit 1\n\
                     builtin test $__sy_w -lt 600; or builtin exit 1\n\
                     command sleep 0.05\n\
                     builtin set __sy_w (builtin math $__sy_w + 1)\n\
                     end\n"
                ));
            }
        }
        out.push_str("builtin exit 0\n");
        return out;
    }
    out.push_str(&format!("__sy_r={r}\n__sy_d={d}\n"));
    out.push_str(
        "\\unset -f builtin unset 2>/dev/null || :\n\
         \\builtin unset -f printf eval exit cd test '[' sleep command 2>/dev/null || :\n\
         \\builtin cd -- \"$__sy_d\" 2>/dev/null || { \\builtin printf 'Cannot enter %s\\n' \"$__sy_d\"; \\builtin exit 1; }\n\
         \\builtin trap : INT\n\
         : >| \"$__sy_r/ready\"\n",
    );
    for step in steps {
        let (n, title, body) = (step.number, q(&header(step.command)), q(step.command));
        let hide: String = step.hide.iter().map(|name| format!(" {name}")).collect();
        out.push_str(&format!(
            "\\builtin printf '\\nStep %s of %s  %s\\n' {n} {} {title}\n\
             : >| \"$__sy_r/{n}.begin\" || \\builtin exit 1\n\
             ( \\builtin unset __sy_r __sy_d{hide}; \\builtin eval {body} ) && __sy_s=0 || __sy_s=$?\n\
             \\builtin printf '%s\\n' \"$__sy_s\" >| \"$__sy_r/{n}.end\"\n\
             \\builtin test \"$__sy_s\" -eq 0 || \\builtin exit \"$__sy_s\"\n",
            step.total
        ));
        if n < step.total {
            out.push_str(&format!(
                "__sy_w=0\n\
                 while \\builtin test ! -e \"$__sy_r/{n}.go\"; do\n\
                 \\builtin test -d \"$__sy_r\" || \\builtin exit 1\n\
                 \\builtin test \"$__sy_w\" -lt 600 || \\builtin exit 1\n\
                 \\builtin command sleep 0.05 || :\n\
                 __sy_w=$((__sy_w+1))\n\
                 done\n"
            ));
        }
    }
    out.push_str("\\builtin exit 0\n");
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

/// A private directory (mode 0700) for the script's reports; removed with the run. It is not a
/// secret from a step of the same user, who can read its path from the shell's command line;
/// what Core reads from it is only small regular files.
struct Results(PathBuf);
impl Results {
    /// In the state folder when there is one (a temporary folder may be emptied by the system
    /// during a long step), else in the temporary folder. Leftovers of runs that are not
    /// active are removed first.
    fn create(rt: &Runtime, id: &str) -> Result<Self, ErrorBody> {
        let io = |e: std::io::Error| err("io", e.to_string());
        let parent = match &rt.st.dir {
            Some(dir) => dir.join(RESULTS),
            None => std::env::temp_dir(),
        };
        if rt.st.dir.is_some() {
            if !parent.exists() {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&parent)
                    .map_err(io)?;
            }
            // The folder is read first and the active runs listed after it: a run that starts
            // in between has a folder this read did not see, so it is never removed here.
            let found: Vec<_> = fs::read_dir(&parent).map_err(io)?.flatten().collect();
            let active: Vec<String> = rt
                .workflows
                .runs
                .locked()
                .entries
                .iter()
                .filter(|e| e.active)
                .map(|e| e.record.step_run.run_id.clone())
                .collect();
            for old in found {
                let name = old.file_name().to_string_lossy().into_owned();
                if !active.iter().any(|run| name.starts_with(run.as_str())) {
                    let _ = fs::remove_dir_all(old.path());
                }
            }
        }
        let path = parent.join(format!(
            "{id}-{}",
            crate::private::random_hex(8).map_err(io)?
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(io)?;
        Ok(Self(path))
    }
    /// Whether a report exists; `None` when that cannot be told (an error other than "no such
    /// file"), which proves nothing either way.
    fn probe(&self, name: &str) -> Option<bool> {
        match fs::symlink_metadata(self.0.join(name)) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }
    fn has(&self, name: &str) -> bool {
        self.probe(name) == Some(true)
    }
    /// The exit status of a step, only from a small regular file with a whole line of 1 to 3
    /// digits. A pipe or link with that name is not read.
    fn end(&self, number: usize) -> Option<u32> {
        use std::io::Read;
        let path = self.0.join(format!("{number}.end"));
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.file_type().is_file() || meta.len() > 8 {
            return None;
        }
        let mut text = String::new();
        fs::File::open(&path)
            .ok()?
            .take(9)
            .read_to_string(&mut text)
            .ok()?;
        let digits = text.strip_suffix('\n')?;
        (!digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    }
    /// Tells the script to start the step after `number`.
    fn go(&self, number: usize) {
        let _ = fs::write(self.0.join(format!("{number}.go")), b"");
    }
}
impl Drop for Results {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Ends every process that belongs to the pane's terminal session, except the shell itself
/// unless `leader` is set (and then also not the script's own wait). A program that started its
/// own session escapes this.
fn end_session(sid: i32, leader: bool) {
    use rustix::process::Signal;
    let sys = &crate::platform::sys::signal;
    let mut seen = false;
    if let Some(all) = crate::platform::process::pids() {
        for pid in all {
            if (pid != sid || leader) && crate::platform::process::session_of(pid) == Some(sid) {
                let waiting = !leader
                    && u32::try_from(pid).is_ok_and(|p| {
                        crate::platform::process::parent(p) == u32::try_from(sid).ok()
                            && crate::platform::process::argv(p).is_some_and(|a| {
                                a.len() == 2 && a[0].ends_with("sleep") && a[1] == "0.05"
                            })
                    });
                if waiting {
                    continue;
                }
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

/// Waits (briefly) until no process of the terminal session `sid` is left; false when some
/// remain or the process table cannot be read.
fn wait_until_gone(sid: i32) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(1500);
    loop {
        let alive = crate::platform::process::pids().map(|all| {
            all.into_iter()
                .any(|pid| crate::platform::process::session_of(pid) == Some(sid) && !zombie(pid))
        });
        match alive {
            Some(false) => return true,
            None => return false,
            Some(true) if std::time::Instant::now() >= end => return false,
            Some(true) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// A process that has ended and waits for its parent (Linux; elsewhere never reported).
fn zombie(pid: i32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit(')')
            .next()
            .unwrap_or("")
            .trim_start()
            .starts_with('Z')
    })
}

/// Ends the pane's processes however the run is left.
struct Cleanup(Option<i32>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(sid) = self.0 {
            end_session(sid, true);
        }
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
    if life.stopping() || !allowed(rt, work, target) {
        return Err(err("denied", "workflow execution is no longer authorized"));
    }
    let results = Results::create(rt, id)?;
    #[cfg(test)]
    rt.workflows
        .test_results
        .locked()
        .insert(id.to_owned(), results.0.clone());
    // Each step sees only the secrets it names.
    let names: std::collections::BTreeSet<&String> = plan
        .iter()
        .flat_map(|d| d.prepared.environment.iter().map(|(name, _)| name))
        .collect();
    let hidden: Vec<Vec<String>> = plan
        .iter()
        .map(|d| {
            names
                .iter()
                .filter(|name| !d.prepared.environment.iter().any(|(own, _)| own == **name))
                .map(|name| (*name).clone())
                .collect()
        })
        .collect();
    let text = script(
        work.invocation.shell,
        &work.invocation.cwd,
        &results.0,
        &plan
            .iter()
            .zip(&hidden)
            .map(|(d, hide)| ScriptStep {
                number: d.index + 1,
                total,
                command: &d.prepared.command,
                hide,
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
    // However this function is left, the pane's programs end with it.
    let _cleanup = Cleanup(sid);
    let leave = |leader: bool| {
        if let Some(sid) = sid {
            end_session(sid, leader);
        }
    };
    let mut at = 0; // index in `plan` of the step the script is in
    // What was once seen stays seen, whatever happens to the folder later.
    let mut ready_seen = false;
    let mut begun = std::collections::BTreeSet::new();
    loop {
        ready_seen = ready_seen || results.probe("ready") == Some(true);
        if results.probe(&format!("{}.begin", plan[at.min(plan.len() - 1)].index + 1)) == Some(true)
        {
            begun.insert(at.min(plan.len() - 1));
        }
        // Read before the reports, so a step that ends just before the pane does is counted. A
        // pane that was closed is gone even while its session is kept for Undo.
        let gone = rt.session(session).is_none_or(|s| s.snapshot().exited)
            || !rt.model.locked().panes.iter().any(|p| p.id == pane);
        #[cfg(test)]
        if rt
            .workflows
            .test_follow_error
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(err("io", "test: the run cannot be followed"));
        }
        // What the script reported, oldest first. A step that ended is final; the next begins.
        while let Some(step) = plan.get(at) {
            let number = step.index + 1;
            if at > 0 && results.has(&format!("{number}.begin")) {
                let mut runs = rt.workflows.runs.locked();
                let entry = runs.find(id)?;
                if entry.record.step_run.steps[step.index] == StepStatus::NotStarted {
                    if entry.record.step_run.stopped {
                        // It began after the go and before the Stop.
                        entry.run.unknown_after_go(step.index, &step.attempt_id);
                        entry.record.step_run = entry.run.record().clone();
                        runs.persist(rt)?;
                        return Ok(());
                    }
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
            let mut runs = rt.workflows.runs.locked();
            let entry = runs.find(id)?;
            if entry.record.step_run.stopped {
                // It began after the go and before the Stop: recorded, with its result unknown.
                entry.run.unknown_after_go(step.index, &step.attempt_id);
                entry.record.step_run = entry.run.record().clone();
                runs.persist(rt)?;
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
            if at < plan.len() {
                // The next step starts only on a clear go: the person still allows it and has
                // not stopped the run. Nothing else lets the script go on.
                if life.stopping() || !allowed(rt, work, target) {
                    return Err(err("denied", "workflow execution is no longer authorized"));
                }
                let mut runs = rt.workflows.runs.locked();
                if runs.find(id)?.record.step_run.stopped {
                    return Ok(());
                }
                results.go(number);
            }
        }
        if at == plan.len() {
            return Ok(());
        }
        let cancelled = life.stopping()
            || (rt.st.dir.is_some() && !rt.owns_state_dir())
            || work.caller.grant().is_some_and(|g| !rt.grant_alive(g))
            // The reports cannot be read any more: the run cannot be followed.
            || fs::read_dir(&results.0).is_err();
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
                // A step that began between the go and the Stop is recorded, not lost.
                if let Some(step) = plan.get(at)
                    && results.has(&format!("{}.begin", step.index + 1))
                {
                    entry.run.unknown_after_go(step.index, &step.attempt_id);
                    entry.record.step_run = entry.run.record().clone();
                    runs.persist(rt)?;
                }
                return Ok(());
            }
            // The step in progress has no report. With nothing of the run alive, a missing
            // `begin` proves it did not run; a `begin`, or a folder that cannot be read or a
            // process that cannot be ended, proves nothing. In doubt the result is unknown.
            let step = &plan[at];
            let nothing_alive = sid.is_some_and(wait_until_gone);
            let readable = fs::read_dir(&results.0).is_ok();
            let proven = nothing_alive && readable;
            let begin_seen = begun.contains(&at)
                || results.probe(&format!("{}.begin", step.index + 1)) != Some(false);
            match entry.run.record().steps[step.index] {
                StepStatus::NotStarted if at > 0 => {
                    if !proven || begin_seen {
                        entry.run.unknown_after_go(step.index, &step.attempt_id);
                    } else if gone {
                        // The shell ended after a step that passed, before the next began.
                        entry
                            .run
                            .begin(step.index, &step.attempt_id)
                            .map_err(super::actions::failure)?;
                        entry
                            .run
                            .finish(step.index, &step.attempt_id, Some(false))
                            .map_err(super::actions::failure)?;
                    }
                }
                StepStatus::Running => {
                    // A start file took the shell over or ended it: nothing ran.
                    let never = at == 0
                        && proven
                        && !ready_seen
                        && !begin_seen
                        && results.probe("ready") == Some(false);
                    entry
                        .run
                        .finish(step.index, &step.attempt_id, never.then_some(false))
                        .map_err(super::actions::failure)?;
                }
                _ => {}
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
