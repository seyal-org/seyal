//! Managed background jobs: run without a terminal, keep a bounded output tail, report a concise
//! summary, and cancel the whole process group.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    os::unix::process::CommandExt,
    process::Stdio,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{ActionSpec, CallResult, Runtime, err, params};

/// Output kept per job (the tail), as timestamped chunks.
pub(crate) const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_JOBS: usize = 256;
const MAX_ENV: usize = 64;
const DEFAULT_GRACE_MS: u64 = 3000;
const MAX_GRACE_MS: u64 = 30_000;
/// A finished job lingers this long for its output pipes to drain before it is reported done.
const DRAIN_MS: u64 = 500;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "job.log",
        description: "Timestamped output chunks of a job (running, or finished and still retained); resume with after_seq",
        scope: "read",
        params: "{job, after_seq?, limit?}",
    },
    ActionSpec {
        name: "job.purge",
        description: "Delete a finished job and its log now instead of waiting for its retention",
        scope: "task",
        params: "{job}",
    },
];

/// Serialized bytes of chunks in one `job.log` reply: inside a control frame with room for the
/// envelope (a chunk is at most 8 KiB of output).
const LOG_REPLY_BYTES: usize = 48 * 1024;
/// Largest `job.output` tail (escaped as JSON it stays inside one screen-class reply).
pub(crate) const MAX_TAIL_BYTES: usize = 512 * 1024;

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct Chunk {
    pub seq: u64,
    pub ts_ms: u64,
    pub stream: &'static str,
    pub data: Vec<u8>,
}

/// What cancelling did to the job's process tree.
#[derive(Clone, Default)]
pub struct Cancel {
    pub requested_ms: u64,
    /// `term`, `kill`, then `done`.
    pub phase: &'static str,
    pub grace_ms: u64,
    pub survivors: Vec<i32>,
    /// The final state could not be confirmed (the process listing failed or a process stayed).
    pub uncertain: bool,
}

#[derive(Default)]
pub struct Job {
    /// The value of `SEYAL_JOB` in the job's environment: `<id>.<runtime instance>`. Unique to
    /// this runtime, so cancelling one runtime's `j1` never signals another runtime's `j1`.
    pub marker: String,
    pub argv: Vec<String>,
    pub env_names: Vec<String>,
    pub started: Option<Instant>,
    pub finished: Option<Instant>,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    pub retain_secs: u64,
    pub pid: i32,
    pub exit: Option<i32>,
    pub signal: Option<i32>,
    pub cancelled: bool,
    pub cancel: Option<Cancel>,
    pub chunks: VecDeque<Chunk>,
    pub kept: usize,
    pub next_seq: u64,
    pub dropped: u64,
    /// Who started it: the connection's client and origin (no token).
    pub started_by: Option<serde_json::Value>,
    /// Loaded from the spool after a daemon restart.
    pub restored: bool,
    /// The daemon went away while this job ran; its process state is unknown.
    pub interrupted: bool,
    pub spool: Option<crate::job_spool::Writer>,
    /// The log file could not be created or a write to it failed: the log on disk is incomplete,
    /// or its durability could not be confirmed (the result in memory is not affected).
    /// Shown in `core.health.write_failures`.
    pub spool_failed: bool,
}

impl Job {
    fn text(&self) -> String {
        let mut all = Vec::with_capacity(self.kept);
        for c in &self.chunks {
            all.extend_from_slice(&c.data);
        }
        String::from_utf8_lossy(&all).into_owned()
    }
    fn tail(&self, n: usize) -> String {
        let mut parts: Vec<&[u8]> = vec![];
        let mut have = 0;
        for c in self.chunks.iter().rev() {
            parts.push(&c.data);
            have += c.data.len();
            if have >= n {
                break;
            }
        }
        let mut all: Vec<u8> = parts.into_iter().rev().flatten().copied().collect();
        let cut = all.len().saturating_sub(n);
        all.drain(..cut);
        String::from_utf8_lossy(&all).into_owned()
    }
    pub(crate) fn finish_spool(&mut self) {
        if let Some(mut writer) = self.spool.take()
            && writer.finish(self).is_err()
        {
            self.spool_failed = true;
        }
    }

    pub(crate) fn push(&mut self, stream: &'static str, data: &[u8]) {
        self.next_seq = self.next_seq.saturating_add(1);
        let chunk = Chunk {
            seq: self.next_seq,
            ts_ms: unix_ms(),
            stream,
            data: data.to_vec(),
        };
        self.chunks.push_back(chunk);
        self.kept += data.len();
        while self.kept > MAX_OUTPUT {
            let Some(c) = self.chunks.pop_front() else {
                break;
            };
            self.kept -= c.data.len();
            self.dropped = self.dropped.saturating_add(c.data.len() as u64);
        }
        if let Some(mut w) = self.spool.take() {
            if let Some(c) = self.chunks.back()
                && !w.append(self, c)
            {
                self.spool_failed = true;
            }
            self.spool = Some(w);
        }
    }
}

#[derive(Default)]
pub struct Jobs {
    /// Random per runtime; part of every job's environment marker.
    pub instance: String,
    pub map: HashMap<String, Arc<(Mutex<Job>, Condvar)>>,
    pub next: u64,
    /// Where logs are spooled so they survive a restart (None: in-memory runtime).
    pub spool_dir: Option<std::path::PathBuf>,
}

#[derive(Deserialize)]
struct Start {
    argv: Vec<String>,
    cwd: Option<String>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    retain_secs: Option<u64>,
}
#[derive(Deserialize)]
struct Id {
    job: String,
}
#[derive(Deserialize)]
struct Cancelling {
    job: String,
    grace_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Wait {
    job: String,
    contains: Option<String>,
    timeout_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Output {
    job: String,
    tail_bytes: Option<usize>,
}
#[derive(Deserialize)]
struct Log {
    job: String,
    after_seq: Option<u64>,
    limit: Option<usize>,
}

fn signal_name(n: i32) -> String {
    match n {
        libc::SIGHUP => "SIGHUP".into(),
        libc::SIGINT => "SIGINT".into(),
        libc::SIGQUIT => "SIGQUIT".into(),
        libc::SIGABRT => "SIGABRT".into(),
        libc::SIGKILL => "SIGKILL".into(),
        libc::SIGSEGV => "SIGSEGV".into(),
        libc::SIGPIPE => "SIGPIPE".into(),
        libc::SIGTERM => "SIGTERM".into(),
        other => format!("SIG{other}"),
    }
}

/// The command as shown to clients and logs: `--token abc`, `password=abc` and credential-shaped
/// words are masked; the job itself still runs the real argv.
pub(crate) fn command_line(argv: &[String]) -> String {
    let masked = crate::work::redact(&json!(argv));
    let line: Vec<&str> = masked
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str())
        .collect();
    crate::redact::scrub(&line.join(" "), &[])
}

fn summary(id: &str, j: &Job) -> Value {
    let state = match (j.exit, j.signal, j.finished) {
        (_, _, None) => "running",
        _ if j.interrupted => "interrupted",
        _ if j.cancelled => "cancelled",
        (Some(0), ..) => "succeeded",
        _ => "failed",
    };
    let end = j.finished.unwrap_or_else(Instant::now);
    let expires = j.finished.map(|f| {
        Duration::from_secs(j.retain_secs)
            .saturating_sub(f.elapsed())
            .as_secs()
    });
    json!({"job": id, "state": state, "exit": j.exit, "signal": j.signal,
        "signal_name": j.signal.map(signal_name),
        "elapsed_ms": end.duration_since(j.started.unwrap_or(end)).as_millis() as u64,
        "started_at_ms": j.started_ms, "finished_at_ms": j.finished_ms,
        "started_by": j.started_by, "command": command_line(&j.argv), "env": j.env_names, "output_bytes": j.kept, "output_dropped": j.dropped,
        "retain_secs": j.retain_secs, "expires_in_secs": expires, "restored": j.restored,
        "cancel": j.cancel.as_ref().map(|c| json!({"requested_at_ms": c.requested_ms, "phase": c.phase,
            "grace_ms": c.grace_ms, "survivors": c.survivors, "uncertain": c.uncertain}))})
}

/// Name of the variable every job's processes carry, so descendants that were reparented to init
/// or left the group can still be found. A program that scrubs its environment escapes it.
pub const MARKER: &str = "SEYAL_JOB";

struct Proc {
    pid: i32,
    ppid: i32,
    pgid: i32,
    /// Session id (Linux) or session handle (macOS): only compared for equality.
    sess: String,
}

struct ProcessScan<T> {
    processes: Vec<T>,
    complete: bool,
}

struct ProcessTree {
    pids: Vec<i32>,
    complete: bool,
}

/// Every process, from `ps`; None when it cannot be listed.
fn process_table() -> Option<ProcessScan<Proc>> {
    let sess = if cfg!(target_os = "macos") {
        "sess="
    } else {
        "sid="
    };
    let mut c = crate::childenv::command("ps");
    c.args(["-A", "-o", &format!("pid=,ppid=,pgid=,{sess}")]);
    let out = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 16 << 20).ok()?;
    let processes = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let p = Proc {
                pid: f.next()?.parse().ok()?,
                ppid: f.next()?.parse().ok()?,
                pgid: f.next()?.parse().ok()?,
                sess: f.next()?.to_string(),
            };
            (p.pid > 0 && p.ppid >= 0 && p.pgid > 0).then_some(p)
        })
        .collect();
    Some(ProcessScan {
        processes,
        complete: out.success() && out.complete,
    })
}

/// Processes of ours whose environment carries `SEYAL_JOB=<marker>`. Linux reads /proc/<pid>/environ;
/// elsewhere `ps -E` appends the environment (own processes only). Unreadable entries are skipped.
fn marked(marker: &str, table: &[Proc]) -> ProcessScan<i32> {
    if marker.is_empty() {
        return ProcessScan {
            processes: vec![],
            complete: true,
        }; // a restored record has no process of its own
    }
    let want = format!("{MARKER}={marker}");
    if cfg!(target_os = "linux") {
        return ProcessScan {
            processes: table
                .iter()
                .filter(|p| {
                    std::fs::read(format!("/proc/{}/environ", p.pid))
                        .is_ok_and(|e| e.split(|b| *b == 0).any(|kv| kv == want.as_bytes()))
                })
                .map(|p| p.pid)
                .collect(),
            complete: true,
        };
    }
    let mut c = crate::childenv::command("ps");
    c.args(["-A", "-E", "-ww", "-o", "pid=,command="]);
    let Ok(out) = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 64 << 20) else {
        return ProcessScan {
            processes: vec![],
            complete: false,
        };
    };
    let processes = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, rest) = l.split_once(' ')?;
            rest.split(' ')
                .any(|t| t == want)
                .then(|| pid.parse().ok())?
        })
        .collect();
    ProcessScan {
        processes,
        complete: out.success() && out.complete,
    }
}

/// The job's process tree: its group and session, descendants that moved to another group or
/// session, and (by environment marker) processes reparented away from the tree altogether.
fn tree(root: i32, marker: &str) -> Option<ProcessTree> {
    let scan = process_table()?;
    if !scan.complete {
        // The group signal remains safe; never derive individual signals from a partial ps table.
        return Some(ProcessTree {
            pids: vec![],
            complete: false,
        });
    }
    let t = scan.processes;
    let me = t
        .iter()
        .find(|p| p.pid == std::process::id() as i32)
        .map(|p| p.sess.clone());
    let leader = t.iter().find(|p| p.pid == root).map(|p| p.sess.clone());
    // The job's own session only counts when the job leads one that is not the daemon's.
    let own_session = leader.filter(|s| Some(s) != me.as_ref());
    let mut set: Vec<i32> = t
        .iter()
        .filter(|p| {
            p.pgid == root || p.pid == root || own_session.as_ref().is_some_and(|s| *s == p.sess)
        })
        .map(|p| p.pid)
        .collect();
    let marked = marked(marker, &t);
    let complete = marked.complete;
    // If the marker scan was incomplete, retain only tree members derived from the complete
    // process table. Partial ps environment rows are never used for a signal.
    for m in marked.processes.into_iter().filter(|_| complete) {
        if m != std::process::id() as i32 && !set.contains(&m) {
            set.push(m);
        }
    }
    loop {
        let more: Vec<i32> = t
            .iter()
            .filter(|p| set.contains(&p.ppid) && !set.contains(&p.pid))
            .map(|p| p.pid)
            .collect();
        if more.is_empty() {
            return Some(ProcessTree {
                pids: set,
                complete,
            });
        }
        set.extend(more);
    }
}

fn alive(pid: i32) -> bool {
    crate::platform::sys::exists(pid)
}

/// Those of `pids` that still run. A process that ended but that its parent (often init, in its own
/// time) has not reaped yet still answers signal 0; it is gone. When `ps` cannot say, a pid that
/// exists counts as running.
fn still_running(pids: impl Iterator<Item = i32>) -> Vec<i32> {
    let existing: Vec<i32> = pids.filter(|pid| alive(*pid)).collect();
    if existing.is_empty() {
        return existing;
    }
    let mut c = crate::childenv::command("ps");
    c.args(["-A", "-o", "pid=,stat="]);
    let Ok(out) = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 16 << 20) else {
        return existing;
    };
    let table = String::from_utf8_lossy(&out.stdout);
    let ended: Vec<i32> = table
        .lines()
        .filter_map(|l| {
            let (pid, stat) = l.trim().split_once(' ')?;
            // `Zl`: only the main thread has ended, and other threads still run.
            let stat = stat.trim_start();
            (stat.starts_with('Z') && !stat.contains('l')).then(|| pid.parse().ok())?
        })
        .collect();
    existing
        .into_iter()
        .filter(|pid| !ended.contains(pid) && alive(*pid))
        .collect()
}

/// TERM the tree, wait `grace`, KILL what remains, then report who is still there.
fn terminate_tree(
    slot: Arc<(Mutex<Job>, Condvar)>,
    pid: i32,
    marker: &str,
    grace: Duration,
) -> Cancel {
    crate::lockrank::assert_none_held("waiting for a job's process tree to end");
    let mut c = Cancel {
        requested_ms: unix_ms(),
        phase: "term",
        grace_ms: grace.as_millis() as u64,
        ..Default::default()
    };
    let members = tree(pid, marker);
    let signal_all = |sig: rustix::process::Signal, members: &Option<ProcessTree>| {
        // The process group we created and pids from our own listing; a stale id fails with
        // ESRCH. (The waiter may have reaped the leader by now, but the group id stays reserved
        // while any member lives, and once none does the signal finds no group unless the id was
        // reused: a negligible window, accepted.)
        let _ = crate::platform::sys::signal_group(pid, sig);
        for m in members
            .iter()
            .flat_map(|tree| &tree.pids)
            .filter(|m| **m != pid)
        {
            // As above: a listed pid that exited and was reused could be signalled by mistake, a
            // race the group-wide signal above already accepts.
            let _ = crate::platform::sys::signal(*m, sig);
        }
    };
    signal_all(rustix::process::Signal::TERM, &members);
    let end = Instant::now() + grace;
    let gone = |members: &Option<ProcessTree>| {
        let group = crate::platform::sys::group_exists(pid);
        !group
            && !members
                .iter()
                .flat_map(|tree| &tree.pids)
                .any(|m| alive(*m))
    };
    while Instant::now() < end && !gone(&members) {
        std::thread::sleep(Duration::from_millis(25));
    }
    if !gone(&members) {
        c.phase = "kill";
        signal_all(rustix::process::Signal::KILL, &members);
        let settle = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < settle && !gone(&members) {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    c.phase = "done";
    let leader_done = slot.0.locked().finished.is_some();
    c.survivors = still_running(
        members
            .iter()
            .flat_map(|tree| &tree.pids)
            .copied()
            .filter(|m| !(*m == pid && leader_done)),
    );
    c.uncertain = members.as_ref().is_none_or(|tree| !tree.complete) || !c.survivors.is_empty();
    c
}

impl Runtime {
    fn job(
        js: &Mutex<Jobs>,
        id: &str,
    ) -> Result<Arc<(Mutex<Job>, Condvar)>, crate::proto::ErrorBody> {
        js.locked()
            .map
            .get(id)
            .cloned()
            .ok_or_else(|| err("not_found", format!("no job {id}")))
    }

    /// Shutdown: stops every running job's process tree (TERM, then KILL after `grace`) and
    /// returns once they are gone or `grace` plus the settle time has passed. Returns how many
    /// jobs were stopped. Jobs already cancelled or finished are left alone. No lock is held while
    /// waiting on the processes.
    pub(crate) fn stop_jobs(js: &Mutex<Jobs>, grace: Duration) -> usize {
        let running: Vec<_> = js
            .locked()
            .map
            .values()
            .filter_map(|j| {
                let mut g = j.0.locked();
                if g.finished.is_some() || g.cancel.is_some() || g.pid <= 0 {
                    return None;
                }
                g.cancelled = true;
                g.cancel = Some(Cancel {
                    requested_ms: unix_ms(),
                    phase: "term",
                    grace_ms: grace.as_millis() as u64,
                    ..Default::default()
                });
                Some((j.clone(), g.pid, g.marker.clone()))
            })
            .collect();
        let count = running.len();
        let handles: Vec<_> = running
            .into_iter()
            .map(|(j, pid, marker)| {
                std::thread::spawn(move || {
                    let report = terminate_tree(j.clone(), pid, &marker, grace);
                    let mut g = j.0.locked();
                    g.cancel = Some(report);
                    j.1.notify_all();
                })
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
        count
    }

    /// Drops finished jobs whose retention has passed.
    pub(crate) fn sweep_jobs(js: &Mutex<Jobs>) {
        // The map lock is not held while a job's own lock is waited for: a job busy rewriting its
        // log (or any other long hold) is skipped and looked at again on the next sweep.
        let (slots, dir) = {
            let js = js.locked();
            (
                js.map
                    .iter()
                    .map(|(id, j)| (id.clone(), j.clone()))
                    .collect::<Vec<_>>(),
                js.spool_dir.clone(),
            )
        };
        let expired: Vec<String> = slots
            .into_iter()
            .filter(|(_, j)| {
                // A poisoned job lock still guards the job's fields: look at them (a job whose
                // lock a panic poisoned must still expire). Only a busy one is skipped.
                let g = match j.0.try_lock() {
                    Ok(g) => g,
                    Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => return false,
                };
                g.finished
                    .is_some_and(|f| f.elapsed() >= Duration::from_secs(g.retain_secs))
            })
            .map(|(id, _)| id)
            .collect();
        let mut js = js.locked();
        for id in expired {
            js.map.remove(&id);
            if let Some(d) = &dir {
                crate::job_spool::remove(d, &id);
            }
        }
    }

    /// Loads spooled logs from before a restart (STATE-015) and keeps spooling new ones.
    pub(crate) fn restore_jobs(js: &Mutex<Jobs>, dir: std::path::PathBuf) {
        let mut js = js.locked();
        for (id, mut job) in crate::job_spool::load(&dir, unix_ms()) {
            if let Some(n) = id.strip_prefix('j').and_then(|n| n.parse::<u64>().ok()) {
                // A counter from a file is not trusted to be small: `j<u64::MAX>` would make the
                // next id overflow and wrap onto a restored job.
                if n <= 1 << 48 {
                    js.next = js.next.max(n);
                }
            }
            let ago = unix_ms().saturating_sub(job.finished_ms.unwrap_or(0));
            job.finished = Some(crate::job_spool::instant_ago(ago));
            js.map
                .insert(id, Arc::new((Mutex::new(job), Condvar::new())));
        }
        js.spool_dir = Some(dir);
    }

    pub(crate) fn job_call(
        self: &Arc<Self>,
        jobs: &Mutex<Jobs>,
        method: &str,
        p: Value,
    ) -> CallResult {
        match method {
            "job.start" => {
                // A grant's work is bounded and tracked (F09): refuse before starting anything.
                self.grant_work_admit()?;
                let a: Start = params(p)?;
                if a.argv.is_empty() {
                    return Err(err("invalid_params", "argv must not be empty"));
                }
                if a.env.len() > MAX_ENV
                    || a.env.iter().any(|(k, v)| {
                        k.is_empty()
                            || k.contains(['=', '\0'])
                            || v.contains('\0')
                            || v.len() > 4096
                    })
                {
                    return Err(err(
                        "invalid_params",
                        "env: up to 64 NAME=value pairs; names without '=' or NUL, values under 4096 bytes",
                    ));
                }
                let retain = a.retain_secs.map(|r| r.min(604_800)).unwrap_or_else(|| {
                    self.settings
                        .locked()
                        .get("jobs.retention_secs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(3600)
                });
                let (id, slot) = {
                    let mut js = jobs.locked();
                    if js.map.len() >= MAX_JOBS {
                        let done: Vec<String> = js
                            .map
                            .iter()
                            .filter(|(_, j)| j.0.locked().finished.is_some())
                            .map(|(k, _)| k.clone())
                            .collect();
                        if done.is_empty() {
                            return Err(err("busy", "too many running jobs"));
                        }
                        for k in done.into_iter().take(MAX_JOBS / 4) {
                            js.map.remove(&k);
                        }
                    }
                    js.next += 1;
                    let id = format!("j{}", js.next);
                    if js.instance.is_empty() {
                        js.instance = crate::private::random_hex(6)
                            .unwrap_or_else(|_| std::process::id().to_string());
                    }
                    let marker = format!("{id}.{}", js.instance);
                    let spool_dir = js.spool_dir.clone();
                    let slot = Arc::new((
                        Mutex::new(Job {
                            argv: a.argv.clone(),
                            env_names: a.env.keys().cloned().collect(),
                            started: Some(Instant::now()),
                            started_ms: unix_ms(),
                            retain_secs: retain,
                            started_by: crate::runtime::state::actor_ctx(),
                            marker: marker.clone(),
                            ..Default::default()
                        }),
                        Condvar::new(),
                    ));
                    {
                        let mut g = slot.0.locked();
                        let wanted = spool_dir.is_some();
                        g.spool = spool_dir.and_then(|d| {
                            crate::job_spool::Writer::create(
                                &d,
                                &id,
                                self.redact_value(&crate::job_spool::header(&id, &g)),
                                self.redactions(),
                            )
                        });
                        g.spool_failed = wanted && g.spool.is_none();
                    }
                    js.map.insert(id.clone(), slot.clone());
                    (id, slot)
                };
                let mut c = crate::childenv::command(&a.argv[0]);
                c.args(&a.argv[1..])
                    .envs(&a.env)
                    .env(MARKER, &slot.0.locked().marker)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .process_group(0);
                if let Some(d) = &a.cwd {
                    c.current_dir(d);
                }
                crate::childenv::clean(&mut c);
                // Until its pid is stored, a connection from the job waits (`pane_peer::Starting`).
                let starting = self.starting.begin();
                let mut child = match c.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        jobs.locked().map.remove(&id);
                        return Err(err("spawn_failed", format!("{}: {e}", a.argv[0])));
                    }
                };
                slot.0.locked().pid = child.id() as i32;
                drop(starting);
                let readers: Vec<_> = [
                    (
                        "stdout",
                        child
                            .stdout
                            .take()
                            .map(|s| Box::new(s) as Box<dyn Read + Send>),
                    ),
                    (
                        "stderr",
                        child
                            .stderr
                            .take()
                            .map(|s| Box::new(s) as Box<dyn Read + Send>),
                    ),
                ]
                .into_iter()
                .filter_map(|(name, r)| r.map(|r| (name, r)))
                .map(|(name, mut r)| {
                    let slot = slot.clone();
                    crate::runtime::lifecycle::spawn_tracked_in(&self.life, move || {
                        let mut buf = [0u8; 8192];
                        while let Ok(n) = r.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            let mut j = slot.0.locked();
                            j.push(name, &buf[..n]);
                            slot.1.notify_all();
                        }
                    })
                })
                .collect();
                let rt = self.clone();
                let jid = id.clone();
                crate::runtime::lifecycle::spawn_tracked_in(&self.life, move || {
                    let status = child.wait();
                    // Output pipes can stay open in grandchildren; do not wait for them forever.
                    let end = Instant::now() + Duration::from_millis(DRAIN_MS);
                    while Instant::now() < end && readers.iter().any(|r| !r.is_finished()) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    {
                        use std::os::unix::process::ExitStatusExt;
                        let mut j = slot.0.locked();
                        j.finished = Some(Instant::now());
                        j.finished_ms = Some(unix_ms());
                        if let Ok(s) = status {
                            j.exit = s.code();
                            j.signal = s.signal();
                        }
                        j.finish_spool();
                        slot.1.notify_all();
                    }
                    let sum = summary(&jid, &slot.0.locked());
                    crate::runtime::state::contain(&rt, "job finish", || {
                        rt.emit("job.finished", sum)
                    });
                });
                self.emit("job.started", json!({"job": id}));
                self.note_owned("job", &id, None);
                Ok(json!({"job": id, "mode": "argv", "shell": false, "started": true}))
            }
            "job.list" => {
                // Slots are copied out so the map lock is not held while a (possibly busy) job's own
                // lock is waited for: one job rewriting its log cannot stall `job.start` or the sweep.
                let slots: Vec<_> = jobs
                    .locked()
                    .map
                    .iter()
                    .map(|(k, j)| (k.clone(), j.clone()))
                    .collect();
                let mut v: Vec<_> = slots
                    .iter()
                    .map(|(k, j)| summary(k, &j.0.locked()))
                    .collect();
                v.sort_by_key(|x| x["job"].as_str().and_then(|s| s[1..].parse::<u64>().ok()));
                // A command line is a record, not live output: configured secrets never show in it.
                Ok(self.redact_value(&json!(v)))
            }
            "job.get" => {
                let a: Id = params(p)?;
                let j = Self::job(jobs, &a.job)?;
                let v = summary(&a.job, &j.0.locked());
                Ok(self.redact_value(&v))
            }
            "job.output" => {
                let a: Output = params(p)?;
                let j = Self::job(jobs, &a.job)?;
                let g = j.0.locked();
                // At most 512 KiB: escaped as JSON that stays inside one screen-class reply.
                let asked = a.tail_bytes.unwrap_or(16 * 1024);
                let n = asked.min(MAX_TAIL_BYTES);
                // Says what it did: a caller that asked for more is told the tail it got.
                Ok(
                    json!({"text": g.tail(n), "dropped": g.dropped, "tail_bytes": n,
                    "truncated": asked > n}),
                )
            }
            "job.log" => {
                let a: Log = params(p)?;
                let j = Self::job(jobs, &a.job)?;
                let g = j.0.locked();
                let after = a.after_seq.unwrap_or(0);
                let limit = a.limit.unwrap_or(200).clamp(1, 1000);
                // At most `limit` chunks and `LOG_REPLY_BYTES` serialized per reply (always the
                // first); the caller resumes from the last `seq` it received.
                let mut chunks: Vec<Value> = vec![];
                let mut bytes = 0usize;
                for c in g.chunks.iter().filter(|c| c.seq > after).take(limit) {
                    let item = json!({"seq": c.seq, "ts_ms": c.ts_ms, "stream": c.stream,
                        "text": String::from_utf8_lossy(&c.data)});
                    bytes += item.to_string().len();
                    if bytes > LOG_REPLY_BYTES && !chunks.is_empty() {
                        break;
                    }
                    chunks.push(item);
                }
                // More to read after the last chunk returned: resume with `after_seq` set to it.
                let more = chunks
                    .last()
                    .and_then(|c| c["seq"].as_u64())
                    .is_some_and(|last| g.chunks.back().is_some_and(|b| b.seq > last));
                let first = g.chunks.front().map(|c| c.seq);
                Ok(
                    json!({"job": a.job, "chunks": chunks, "last_seq": g.next_seq,
                    "first_retained_seq": first, "dropped": g.dropped, "more": more,
                    "gap": first.is_some_and(|f| after + 1 < f) && g.dropped > 0,
                    "finished": g.finished.is_some()}),
                )
            }
            "job.purge" => {
                let a: Id = params(p)?;
                let mut js = jobs.locked();
                let done = js
                    .map
                    .get(&a.job)
                    .ok_or_else(|| err("not_found", format!("no job {}", a.job)))?
                    .0
                    .locked()
                    .finished
                    .is_some();
                if !done {
                    return Err(err("busy", "job is still running; cancel it first"));
                }
                js.map.remove(&a.job);
                if let Some(d) = &js.spool_dir {
                    crate::job_spool::remove(d, &a.job);
                }
                Ok(json!({"purged": a.job}))
            }
            "job.wait" => {
                let a: Wait = params(p)?;
                let j = Self::job(jobs, &a.job)?;
                let end = Instant::now() + crate::pool::wait(a.timeout_ms, 60_000);
                let mut g = j.0.locked();
                let mut gone = false;
                loop {
                    let hit = a
                        .contains
                        .as_ref()
                        .is_some_and(|t| g.text().contains(t.as_str()));
                    let left = end.saturating_duration_since(Instant::now());
                    if hit || g.finished.is_some() || left.is_zero() || gone {
                        let mut v = summary(&a.job, &g);
                        v["matched"] = json!(hit);
                        // A timeout only ends this wait: the job keeps running, and is not failed.
                        v["timed_out"] = json!(!hit && g.finished.is_none());
                        return Ok(self.redact_value(&v));
                    }
                    g =
                        j.1.wait_timeout(g, left.min(crate::runtime::lifecycle::WAIT_SLICE))
                            .unwrap_or_else(crate::sync::recover)
                            .0;
                    // Looked at with the lock released: the check reads a socket and the token store.
                    drop(g);
                    gone = crate::runtime::lifecycle::cancelled();
                    g = j.0.locked();
                }
            }
            "job.cancel" => {
                let a: Cancelling = params(p)?;
                let j = Self::job(jobs, &a.job)?;
                let grace =
                    Duration::from_millis(a.grace_ms.unwrap_or(DEFAULT_GRACE_MS).min(MAX_GRACE_MS));
                let pid = {
                    let mut g = j.0.locked();
                    if g.finished.is_some() {
                        return Ok(json!({"cancelled": false, "reason": "already finished"}));
                    }
                    if g.cancel.is_some() {
                        return Ok(json!({"cancelled": true, "already": true}));
                    }
                    g.cancelled = true;
                    g.cancel = Some(Cancel {
                        requested_ms: unix_ms(),
                        phase: "term",
                        grace_ms: grace.as_millis() as u64,
                        ..Default::default()
                    });
                    g.pid
                };
                let marker = j.0.locked().marker.clone();
                let (rt, id) = (self.clone(), a.job.clone());
                crate::runtime::lifecycle::spawn_tracked_in(&self.life, move || {
                    let report = terminate_tree(j.clone(), pid, &marker, grace);
                    let mut g = j.0.locked();
                    g.cancel = Some(report);
                    j.1.notify_all();
                    let sum = summary(&id, &g);
                    drop(g);
                    crate::runtime::state::contain(&rt, "job cancel", || {
                        rt.emit("job.cancel_report", sum)
                    });
                });
                Ok(json!({"cancelled": true, "grace_ms": grace.as_millis() as u64}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_ended_but_is_not_reaped_is_not_running() {
        let mut ended = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let mut live = std::process::Command::new("sleep")
            .arg("120")
            .spawn()
            .unwrap();
        let (gone, runs) = (ended.id() as i32, live.id() as i32);
        // Not waited for: it stays a zombie, which still answers signal 0.
        let end = Instant::now() + Duration::from_secs(20);
        while still_running([gone, runs].into_iter()) != [runs] {
            assert!(Instant::now() < end, "an ended process counts as running");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(alive(gone), "the check above must have seen a zombie");
        live.kill().unwrap();
        live.wait().unwrap();
        ended.wait().unwrap();
    }
}
