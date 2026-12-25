//! The Automation pack: jobs, schedules, scripts, tapes, captures, background work, flows,
//! isolation, tools and job secrets. With the pack on, its actions behave as they did before packs
//! existed.
//!
//! Owns the job table (allocated on the first job action, or at boot when job logs from an earlier
//! run are on disk). The scheduler has no thread: while the pack is on, its tick (the supervisor's
//! 100 ms) sweeps finished jobs and, every 500 ms, runs the scheduler driver, which does work only
//! when a schedule or a subscription exists. Schedules, subscriptions and saved tools live in the
//! pack's `more/` file (`automation.json`), opened at start with the other `more/` files; the flow
//! roots are core's (they authorize paths for every pack). Tape recordings and captures are in
//! `session_records`.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use super::ctx::{PackCtx, PackRunCtx};
use serde_json::{Value, json};

use super::{
    Owner, PackState, hooks::PackHooks, owner_of, session_records::SessionRecords,
    store_files::AutomationData,
};
use crate::{
    jobs::{Jobs, command_line},
    runtime::{CallResult, Runtime, err, more_store::Pack},
    sync::LockExt,
};

/// The scheduler driver runs on every this-many supervisor ticks (100 ms each).
const DRIVER_EVERY: u32 = 5;

pub(crate) struct AutomationPack {
    jobs: OnceLock<Mutex<Jobs>>,
    /// Where job logs are spooled (noted at boot), so a privacy delete reaches logs left on disk
    /// even while the pack never started or is off.
    spool: OnceLock<PathBuf>,
    ticks: AtomicU32,
    /// `more/automation.json`.
    file: Arc<Pack<AutomationData>>,
    /// Schedules and subscriptions with a firing on the worker pool right now.
    pub(super) inflight: Mutex<HashSet<String>>,
    /// Tape recordings and captures of live sessions.
    records: SessionRecords,
}

impl AutomationPack {
    pub(crate) fn new(file: Arc<Pack<AutomationData>>) -> Self {
        AutomationPack {
            jobs: OnceLock::new(),
            spool: OnceLock::new(),
            ticks: AtomicU32::new(0),
            file,
            inflight: Mutex::default(),
            records: SessionRecords::default(),
        }
    }

    /// Marks schedule or subscription `id` as firing; false when it already is.
    pub(crate) fn mark_inflight(&self, id: &str) -> bool {
        self.inflight.locked().insert(id.to_string())
    }

    pub(crate) fn clear_inflight(&self, id: &str) {
        self.inflight.locked().remove(id);
    }

    /// The job table, restoring spooled logs from an earlier run on first use.
    fn jobs(&self, ctx: &PackCtx) -> &Mutex<Jobs> {
        self.jobs.get_or_init(|| {
            let jobs = Mutex::new(Jobs::default());
            if let Some(d) = ctx.state_dir() {
                Runtime::restore_jobs(&jobs, d.join("jobs"));
            }
            jobs
        })
    }
}

impl Runtime {
    /// Automation's `more/` file (schedules, subscriptions, saved tools).
    pub(crate) fn automation_file(&self) -> &Pack<AutomationData> {
        &self.packs.automation().file
    }

    /// The tape recordings and captures of live sessions.
    pub(crate) fn session_records(&self) -> &SessionRecords {
        &self.packs.automation().records
    }
}

impl PackHooks for AutomationPack {
    fn id(&self) -> &'static str {
        "automation"
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn boot(&self, ctx: &PackRunCtx) {
        let Some(d) = ctx.state_dir() else { return };
        let dir = d.join("jobs");
        // Standing work: job logs an earlier run left are restored (and expire) while the pack is
        // on, as before. With none, nothing is allocated until the first job action.
        let left = std::fs::read_dir(&dir).is_ok_and(|mut r| r.next().is_some());
        let _ = self.spool.set(dir);
        if left && ctx.pack_state("automation") == PackState::On {
            self.jobs(ctx);
        }
    }

    fn handles(&self, action: &str) -> bool {
        owner_of(action) == Some(Owner::Pack("automation"))
    }

    fn call(&self, ctx: &PackRunCtx, action: &str, params: Value) -> CallResult {
        let rt = ctx.as_runtime_arc();
        if crate::runtime::families::handles(action) {
            // schedule.*, script.*, job.match, background.*, flow.*, tool.*, isolation.*, secret.job
            rt.more_call(action, params)
        } else if action.starts_with("tape.") || action.starts_with("capture.") {
            rt.script_call(action, params)
        } else if action.starts_with("job.") {
            rt.job_call(self.jobs(ctx), action, params)
        } else {
            Err(err("unknown_method", format!("no action {action}")))
        }
    }

    fn on_session_input(&self, ctx: &PackCtx, session: &str, bytes: &[u8], typed: bool) {
        self.records
            .note_input(session, bytes, typed, || ctx.session(session));
    }

    fn on_session_forget(&self, _ctx: &PackCtx, session: &str) {
        self.records.forget(session);
    }

    fn tick_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(100))
    }

    fn tick(&self, ctx: &PackRunCtx) {
        if let Some(jobs) = self.jobs.get() {
            Runtime::sweep_jobs(jobs);
        }
        if self
            .ticks
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(DRIVER_EVERY)
        {
            crate::events::sched::drive(ctx.as_runtime_arc());
        }
    }

    fn health(&self) -> Option<Value> {
        let bad = !self.write_failures().is_empty() || !self.locks(false).is_empty();
        Some(json!({"status": if bad { "degraded" } else { "ok" }}))
    }

    /// The job table is repaired through `locks`, whose names core reports first.
    fn repair(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        crate::unpoison!(out, "more_inflight" => self.inflight);
        out.extend(self.records.repair());
        out
    }

    fn standing_work(&self) -> bool {
        let g = self.file.d.locked();
        !g.sched.schedules.is_empty() || !g.sched.subs.is_empty()
    }

    fn locks(&self, repair: bool) -> Vec<&'static str> {
        match self.jobs.get() {
            Some(j) if j.is_poisoned() => {
                if repair {
                    j.clear_poison();
                }
                vec!["jobs"]
            }
            _ => Vec::new(),
        }
    }

    fn write_failures(&self) -> Vec<Value> {
        let Some(j) = self.jobs.get() else {
            return Vec::new();
        };
        let failed = j
            .locked()
            .map
            .values()
            // A job busy with a slow rewrite is skipped, not waited for.
            .filter(|j| j.0.try_lock().is_ok_and(|g| g.spool_failed))
            .count();
        if failed > 0 {
            vec![json!({"store": "job_log", "error": "WriteFailed", "jobs": failed})]
        } else {
            Vec::new()
        }
    }

    fn privacy_export(&self, kind: &str) -> Option<Value> {
        if kind != "jobs" {
            return None;
        }
        let jobs: Vec<Value> = self.jobs.get().map_or_else(Vec::new, |j| {
            j.locked()
                .map
                .iter()
                .map(|(k, j)| {
                    let g = j.0.locked();
                    json!({"job": k, "command": command_line(&g.argv), "exit": g.exit, "signal": g.signal})
                })
                .collect()
        });
        Some(json!(jobs))
    }

    fn privacy_delete(&self, kind: &str) -> Option<Vec<String>> {
        if kind != "jobs" {
            return None;
        }
        let Some(jobs) = self.jobs.get() else {
            // Never started: only logs on disk can be left.
            return Some(
                self.spool
                    .get()
                    .map(|d| crate::job_spool::purge(d, &Default::default()))
                    .unwrap_or_default(),
            );
        };
        let mut problems = Vec::new();
        let mut j = jobs.locked();
        j.map.retain(|_, v| v.0.locked().finished.is_none());
        // The on-disk logs go with the jobs (F09): deleting is not just forgetting. Every spool
        // file but a running job's, including files set aside as corrupt (they may hold output
        // from before masking).
        if let Some(d) = j.spool_dir.clone() {
            let running: std::collections::HashSet<String> = j.map.keys().cloned().collect();
            problems.extend(crate::job_spool::purge(&d, &running));
        }
        Some(problems)
    }

    fn live_objects(&self) -> Vec<Value> {
        // Not started: nothing to report, and nothing allocated by asking.
        let Some(j) = self.jobs.get() else {
            return Vec::new();
        };
        j.locked()
            .map
            .iter()
            .filter_map(|(k, j)| {
                let g = j.0.locked();
                g.finished
                    .is_none()
                    .then(|| json!({"kind": "job", "id": k, "pid": g.pid}))
            })
            .collect()
    }

    fn stop_work(&self, grace: Duration) -> usize {
        self.jobs.get().map_or(0, |j| Runtime::stop_jobs(j, grace))
    }

    fn shutdown(&self) {
        // The pack turned off (or the service ending): stop running jobs with the same grace.
        self.stop_work(STOP_GRACE);
    }
}

/// How long a job gets to end after TERM when a person turns the pack off.
const STOP_GRACE: Duration = Duration::from_millis(300);

#[cfg(test)]
impl AutomationPack {
    /// The job table, for a test that poisons its lock.
    pub(crate) fn jobs_for_test(&self) -> Option<&Mutex<Jobs>> {
        self.jobs.get()
    }
}
