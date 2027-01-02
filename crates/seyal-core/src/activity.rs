//! What is running around the panes: agents with their subagents, and background work (managed
//! jobs, the program in front of a shell, and processes a terminal or an agent left running). One read action, `activity.state`,
//! feeds the sidebar, the CLI and MCP alike. Agents and jobs are the runtime's own records;
//! processes are read from the process table; subagents are claims made through
//! `pane.subagent`. Nothing here names a program: noise is hidden with the `activity.ignore`
//! setting. Reading is pure: only `activity.seen` (a window showing the pane) clears "unseen".

use crate::sync::LockExt;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{ActionSpec, CallResult, Runtime, err, params};

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "activity.state",
        description: "Everything running: agents (subagents nested; their state is observed or claimed) and running work (managed jobs; the program in front of a terminal's shell, foreground:true, once it has held the terminal for activity.min_age_secs; and processes of a terminal that lead their own process group without being its foreground). Agent rows carry stable run and lineage IDs and, when Core has an unambiguous current managed assignment, its task link and reported attention. An agent row's parent comes from recorded delegation or pane creation. Agents are ranked by shared state before activity.max_items is applied; counts cover the full list. Rows come those with an owning agent first, jobs before processes in each part, and activity.max_items cuts from the end (a job names no agent: Core has no identity for one). A pure read. processes:false skips the process-table read; processes_available is false when the process table could not be read",
        scope: "read",
        params: "{processes?}",
    },
    ActionSpec {
        name: "activity.seen",
        description: "A window shows the agent on this pane: its finished-but-unseen mark clears (activity.state itself never clears it)",
        scope: "control",
        params: "{pane}",
    },
    ActionSpec {
        name: "pane.subagent",
        description: "The agent in a pane reports one of its own subagents starting or stopping (a claim bound to the pane's current session; `seyalctl agent subagent start|stop` does it from an agent hook); a pane token may call it for its own pane. A stop with no matching claim changes nothing",
        scope: "input",
        params: "{pane, event:start|stop, id, kind?}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// Subagents one agent may have registered at a time.
pub(crate) const MAX_SUBAGENTS: usize = 64;
pub(crate) const MAX_LABEL: usize = 160;
const DEFAULT_MAX_ITEMS: u64 = 100;
/// The longest place the activity rows carry; the whole path is in `agent.get`.
const MAX_PLACE: usize = 64;
/// What the places of all rows may add to one `activity.state` reply.
const MAX_PLACE_BYTES: usize = 8 << 10;

/// A path cut to its last characters behind an ellipsis, on a character boundary.
fn cut_path(path: &str, max: usize) -> String {
    let count = path.chars().count();
    if count <= max {
        return path.to_owned();
    }
    let tail: String = path.chars().skip(count - (max - 1)).collect();
    format!("\u{2026}{tail}")
}

/// The home with each long string cut to its tail; a short home is sent as it is.
fn bound_home(home: &Value) -> Value {
    let mut home = home.clone();
    for (path, max) in [
        (["path"].as_slice(), MAX_PLACE),
        (["repo"].as_slice(), MAX_PLACE),
        (["branch"].as_slice(), 64),
        (["worktree", "name"].as_slice(), 64),
        (["worktree", "branch"].as_slice(), 64),
    ] {
        let mut at = Some(&mut home);
        for key in path {
            at = at.and_then(|v| v.get_mut(*key));
        }
        let Some(at) = at else { continue };
        if let Some(text) = at.as_str().filter(|t| t.chars().count() > max) {
            *at = json!(cut_path(text, max));
        }
    }
    home
}

/// Places are sent in rank order until their share of the reply is used up. A row past that
/// says so (`place_omitted`); its full place is in `agent.get`.
fn bound_places(items: &mut [Value]) {
    let mut place_bytes = 0;
    for row in items {
        let size: usize = PLACE_KEYS
            .iter()
            .map(|key| row[*key].to_string().len())
            .sum();
        if place_bytes + size > MAX_PLACE_BYTES {
            for key in PLACE_KEYS {
                row[key] = Value::Null;
            }
            row["place_omitted"] = json!(true);
        } else {
            place_bytes += size;
        }
    }
}

const PLACE_KEYS: [&str; 3] = ["home", "current_dir", "last_other_repo"];

#[cfg(test)]
mod place_tests {
    use super::*;

    /// A `cd` in the agent's shell shows in the activity rows on the next read; the row then
    /// carries the new folder and the home it started in.
    #[test]
    fn a_cd_in_the_agents_shell_shows_as_current_dir_with_the_home_kept() {
        let root = crate::test_support::unique_dir("activity-away")
            .canonicalize()
            .unwrap();
        let (home, away) = (root.join("home"), root.join("away"));
        for dir in [&home, &away] {
            std::fs::create_dir_all(dir).unwrap();
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(["init", "-q"])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let rt = crate::runtime::Runtime::new();
        rt.call(
            "agent.start",
            json!({"name":"mover","kind":"worker","placement":"tab","cwd":home,
            "argv":["/bin/sh","-c",format!("sleep 1; cd {}; exec sleep 60", away.display())]}),
        )
        .unwrap();
        let row = |rt: &std::sync::Arc<crate::runtime::Runtime>| {
            rt.call("activity.state", json!({})).unwrap()["agents"]
                .as_array()
                .and_then(|a| a.iter().find(|x| x["agent"] == "mover").cloned())
                .unwrap()
        };
        assert_eq!(
            row(&rt)["current_dir"],
            home.to_str().unwrap(),
            "still at home"
        );
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let moved = loop {
            let now = row(&rt);
            if now["current_dir"] != home.to_str().unwrap() || std::time::Instant::now() > end {
                break now;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        assert_eq!(moved["current_dir"], away.to_str().unwrap(), "{moved}");
        assert_eq!(moved["home"]["path"], home.to_str().unwrap(), "{moved}");
        rt.shutdown(std::time::Duration::from_secs(5));
    }

    #[test]
    fn places_of_many_rows_stay_within_their_share_and_the_first_rows_keep_theirs() {
        let long = "x".repeat(MAX_PLACE);
        let mut rows: Vec<Value> = (0..400)
            .map(|_| {
                json!({"home": {"path": long, "repo": long, "worktree": {"branch": "b"}},
                "current_dir": long, "last_other_repo": long})
            })
            .collect();
        bound_places(&mut rows);
        let kept = rows
            .iter()
            .take_while(|r| r["place_omitted"] != true)
            .count();
        assert!(kept > 20 && kept < 400, "{kept}");
        assert!(
            rows[kept..]
                .iter()
                .all(|r| r["place_omitted"] == true && r["home"].is_null())
        );
        let bytes: usize = rows[..kept]
            .iter()
            .map(|r| {
                PLACE_KEYS
                    .iter()
                    .map(|k| r[*k].to_string().len())
                    .sum::<usize>()
            })
            .sum();
        assert!(bytes <= MAX_PLACE_BYTES, "{bytes}");
        assert_eq!(cut_path(&"é".repeat(200), 10).chars().count(), 10);
        assert_eq!(cut_path("/short", 10), "/short");
    }
}
/// Background processes read per terminal before ranking and the item cap.
/// A program in front of the shell is listed once it has run this long (`activity.min_age_secs`),
/// so instant commands never flicker in and out.
const DEFAULT_MIN_AGE_SECS: u64 = 2;
const SCAN_CAP: usize = 1000;
/// Process table rows kept from one read.
const MAX_ROWS: usize = 50_000;
/// How long one process-table read is shared by every caller.
const SNAPSHOT_TTL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub(crate) struct Sub {
    pub kind: Option<String>,
    pub since: Instant,
}

/// Subagent claims per session id (a name can be reused by another session), ordered by claim id.
pub(crate) type Subs = HashMap<String, BTreeMap<String, Sub>>;

/// What the supervisor tick last sampled of one agent; it samples again only when this changes.
#[derive(Clone, PartialEq)]
pub(crate) struct Obs {
    pub session: String,
    pub generation: u64,
    pub report_at: Option<Instant>,
    pub report_expired: bool,
    /// The active approval and whether its screen evidence can now be considered.
    approval: Option<(u64, bool)>,
    pub exited: bool,
    /// The screen has stood still for the settle window, so an unrecognised screen now reads
    /// idle: crossing it is a change worth one more look (a finished agent goes quiet).
    pub settled: bool,
}

/// A row of the process table.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    pub stat: String,
    pub args: String,
    /// Seconds since the process started.
    pub secs: u64,
}

/// The process table, or None when `ps` is missing or fails (not an empty table).
pub(crate) fn process_rows() -> Option<Vec<Row>> {
    let o = crate::childenv::run_bounded(
        &["ps", "-A", "-o", "pid=,ppid=,pgid=,stat=,etime=,args="],
        None,
        PS_TIMEOUT,
        32 << 20,
    )
    .filter(|o| !o.timed_out && o.code == Some(0))?;
    let mut rows = parse_rows(&o.out);
    rows.truncate(MAX_ROWS);
    Some(rows)
}

/// `ps` is a bounded helper: a stalled one yields "no table", never a stalled caller.
const PS_TIMEOUT: Duration = Duration::from_secs(5);

type Snapshot = Option<(Instant, Option<Arc<Vec<Row>>>)>;
static SNAPSHOT: Mutex<Snapshot> = Mutex::new(None);
/// Held by the one caller currently running `ps`; others use the last snapshot meanwhile.
static REFRESH: Mutex<()> = Mutex::new(());

/// The process table, read at most once per `SNAPSHOT_TTL` however many callers ask (a failed
/// read is shared too, so a missing `ps` is not retried on every refresh). `ps` runs outside the
/// snapshot lock: a slow one never blocks readers of the cached table. While another caller is
/// refreshing, a caller gets the previous table, or `None` if there has been none yet.
pub(crate) fn process_snapshot() -> Option<Arc<Vec<Row>>> {
    snapshot_with(&SNAPSHOT, &REFRESH, process_rows)
}

fn snapshot_with(
    snap: &Mutex<Snapshot>,
    refresh: &Mutex<()>,
    read: impl FnOnce() -> Option<Vec<Row>>,
) -> Option<Arc<Vec<Row>>> {
    let cached = |fresh_only: bool| {
        let g = snap.locked();
        g.as_ref()
            .filter(|(at, _)| !fresh_only || at.elapsed() < SNAPSHOT_TTL)
            .map(|(_, rows)| rows.clone())
    };
    if let Some(rows) = cached(true) {
        return rows;
    }
    // A refresher that panicked poisoned this lock; it protects nothing, so treat it as taken.
    let _refresh = match refresh.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return cached(false).flatten(),
    };
    if let Some(rows) = cached(true) {
        return rows;
    }
    let rows = read().map(Arc::new);
    *snap.locked() = Some((Instant::now(), rows.clone()));
    rows
}

pub(crate) fn parse_rows(text: &str) -> Vec<Row> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let (pid, ppid, pgid) = (
                it.next()?.parse().ok()?,
                it.next()?.parse().ok()?,
                it.next()?.parse().ok()?,
            );
            let stat = it.next()?.to_string();
            let secs = elapsed(it.next()?);
            let args = it.collect::<Vec<_>>().join(" ");
            Some(Row {
                pid,
                ppid,
                pgid,
                stat,
                args,
                secs,
            })
        })
        .collect()
}

/// `ps` elapsed time `[[dd-]hh:]mm:ss` in seconds (0 when unreadable).
fn elapsed(t: &str) -> u64 {
    let (days, rest) = t
        .split_once('-')
        .map_or((0, t), |(d, r)| (d.parse().unwrap_or(0), r));
    let n: Vec<u64> = rest.split(':').map(|p| p.parse().unwrap_or(0)).collect();
    let secs = n.iter().fold(0, |acc, v| acc * 60 + v);
    days * 86_400 + secs
}

/// Program name of a command line: the base name of its first word.
pub(crate) fn program(args: &str) -> &str {
    let first = args.split_whitespace().next().unwrap_or("");
    first
        .trim_start_matches('-')
        .rsplit('/')
        .next()
        .unwrap_or(first)
}

/// Controls and invisible formatting characters (bidi overrides, isolates, zero-width marks):
/// what a process printed may not reorder or hide text in a label.
pub(crate) fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// Printable, bounded text.
pub(crate) fn plain(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if is_unsafe_char(c) { ' ' } else { c })
        .take(max)
        .collect()
}

const MASK: &str = "***";
/// Option names whose next word is a secret.
const SECRET_FLAGS: &[&str] = &[
    "--token",
    "--password",
    "--passwd",
    "--secret",
    "--api-key",
    "--apikey",
    "--access-token",
    "--auth-token",
];
/// A name containing one of these has a secret value (`token=`, `--db-password=`, `api_key=`).
const SECRET_NAMES: &[&str] = &["token", "password", "passwd", "secret", "key"];

/// The command line with credentials masked: values after secret options, `name=value` pairs
/// whose name says secret, and the password in `scheme://user:pass@host`.
pub(crate) fn redact(args: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut mask_next = false;
    for w in args.split_whitespace() {
        if mask_next {
            mask_next = false;
            out.push(MASK.into());
            continue;
        }
        let lower = w.to_ascii_lowercase();
        if SECRET_FLAGS.contains(&lower.as_str()) {
            mask_next = true;
            out.push(w.into());
            continue;
        }
        if let Some((name, _)) = w.split_once('=') {
            let n = name.trim_start_matches('-').to_ascii_lowercase();
            if SECRET_NAMES.iter().any(|s| n.contains(s)) {
                out.push(format!("{name}={MASK}"));
                continue;
            }
        }
        // A URL keeps its user name; anything else that carries a password is masked.
        let url = mask_url_password(w);
        out.push(match url == w {
            true => crate::redact::mask_user_info(w),
            false => url,
        });
    }
    out.join(" ")
}

/// `scheme://user:pass@host/..` with the password masked.
fn mask_url_password(w: &str) -> String {
    let Some(i) = w.find("://") else {
        return w.into();
    };
    let (scheme, rest) = w.split_at(i + 3);
    let end = rest.find('/').unwrap_or(rest.len());
    let (auth, tail) = rest.split_at(end);
    match auth.rsplit_once('@') {
        Some((user, host)) => match user.split_once(':') {
            Some((name, _)) => format!("{scheme}{name}:{MASK}@{host}{tail}"),
            None => w.into(),
        },
        None => w.into(),
    }
}

/// The text a background process shows: its program, or with `show` its redacted command line.
pub(crate) fn process_label(args: &str, show: bool) -> String {
    if show {
        plain(&redact(args), MAX_LABEL)
    } else {
        plain(program(args), MAX_LABEL)
    }
}

/// Process table indexed by parent once, shared by every terminal looked at.
pub(crate) struct Tree<'a> {
    kids: HashMap<i32, Vec<&'a Row>>,
}

impl<'a> Tree<'a> {
    pub(crate) fn new(table: &'a [Row]) -> Tree<'a> {
        let mut kids: HashMap<i32, Vec<&Row>> = HashMap::new();
        for r in table {
            kids.entry(r.ppid).or_default().push(r);
        }
        Tree { kids }
    }

    /// Live descendants in process-table order, bounded for callers that inspect OS metadata.
    pub(crate) fn descendants(&self, root: i32, limit: usize) -> Vec<Row> {
        let (mut seen, mut stack, mut out) = (HashSet::from([root]), vec![root], Vec::new());
        while let Some(pid) = stack.pop() {
            for row in self.kids.get(&pid).into_iter().flatten() {
                if !seen.insert(row.pid) {
                    continue;
                }
                stack.push(row.pid);
                if !row.stat.starts_with('Z') && out.len() < limit {
                    out.push((*row).clone());
                }
            }
        }
        out
    }

    /// The program holding the terminal in front of `shell`: the leader of the foreground process
    /// group when it is a live descendant that is neither the shell nor ignored. None at a
    /// prompt, or when the group's leader is not in the table.
    pub(crate) fn foreground(
        &self,
        shell: i32,
        fg_pgid: Option<i32>,
        ignore: &HashSet<String>,
    ) -> Option<Row> {
        let fg = fg_pgid.filter(|g| *g != shell)?;
        let (mut seen, mut stack) = (HashSet::from([shell]), vec![shell]);
        while let Some(pid) = stack.pop() {
            for r in self.kids.get(&pid).into_iter().flatten() {
                if !seen.insert(r.pid) {
                    continue;
                }
                stack.push(r.pid);
                if r.pid == fg
                    && !r.stat.starts_with('Z')
                    && !ignore.contains(program(&r.args))
                    && !interactive_shell(&r.args)
                {
                    return Some((*r).clone());
                }
            }
        }
        None
    }

    /// The program a shell wrapper (command line `args`, judged by `wrapper`, as `sh -c "cmd"`)
    /// is running: its oldest live child, followed while that is itself a wrapper, at most four
    /// levels deep. None when `args` is not a wrapper or it has no live child (it replaced itself
    /// with the command, or the command finished). A wrapper without job control keeps its
    /// children in its own process group, so with `sh -c "server & make"` the older child
    /// (`server`) is named: the table cannot tell which one is in front.
    pub(crate) fn running_under(
        &self,
        pid: i32,
        args: &str,
        wrapper: impl Fn(&str) -> bool,
    ) -> Option<Row> {
        let (mut at, mut args, mut found): (i32, &str, Option<&Row>) = (pid, args, None);
        for _ in 0..4 {
            if !wrapper(args) {
                break;
            }
            // Oldest first by start time (pids wrap around), then by pid.
            let Some(next) = self
                .kids
                .get(&at)
                .into_iter()
                .flatten()
                .filter(|r| !r.stat.starts_with('Z'))
                .min_by_key(|r| (std::cmp::Reverse(r.secs), r.pid))
            else {
                break;
            };
            (at, args, found) = (next.pid, next.args.as_str(), Some(*next));
        }
        found.cloned()
    }

    /// Live descendants of `shell` that lead their own process group and are not the foreground
    /// group: work left running behind the prompt (a `cmd &`, a server an agent started).
    /// Zombies and ignored programs are left out; the list is bounded.
    pub(crate) fn background(
        &self,
        shell: i32,
        fg_pgid: Option<i32>,
        ignore: &HashSet<String>,
        max: usize,
    ) -> Vec<Row> {
        let (mut out, mut seen, mut stack) = (vec![], HashSet::from([shell]), vec![shell]);
        while let Some(pid) = stack.pop() {
            for r in self.kids.get(&pid).into_iter().flatten() {
                if !seen.insert(r.pid) {
                    continue;
                }
                stack.push(r.pid);
                let leader = r.pid == r.pgid;
                if leader
                    && Some(r.pgid) != fg_pgid
                    && !r.stat.starts_with('Z')
                    && !ignore.contains(program(&r.args))
                {
                    out.push((*r).clone());
                }
            }
        }
        out.sort_by_key(|r| r.pid);
        out.truncate(max);
        out
    }
}

pub(crate) fn list_setting(rt: &Runtime, key: &str) -> HashSet<String> {
    let raw = rt
        .settings
        .locked()
        .get(key)
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    match serde_json::from_str::<Vec<String>>(&raw) {
        Ok(v) => v.into_iter().collect(),
        Err(_) => raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
    }
}

#[derive(Deserialize, Default)]
struct StateArgs {
    processes: Option<bool>,
}

#[derive(Deserialize)]
struct SeenArgs {
    pane: String,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Event {
    Start,
    Stop,
}

#[derive(Deserialize)]
struct SubArgs {
    pane: String,
    event: Event,
    id: String,
    kind: Option<String>,
}

impl Runtime {
    pub(crate) fn activity_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "activity.state" => self.activity_state(params(p).unwrap_or_default()),
            "activity.seen" => self.activity_seen(params(p)?),
            "pane.subagent" => self.pane_subagent(params(p)?),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    /// One look per changed agent: reports waiting in files and in-band are applied, then each
    /// agent whose screen, report age, approval grace or exit changed is sampled, so a turn
    /// that ends is noticed even if nobody asked in that moment. Claims of sessions that no
    /// longer exist are dropped.
    pub(crate) fn track_agent_states(self: &Arc<Self>) {
        self.poll_reports();
        let lim = self.report_limits();
        let observed_at = Instant::now();
        let settle = self.settle_window();
        let live: Vec<_> = self
            .agents
            .locked()
            .values()
            .map(|a| {
                (
                    a.name.clone(),
                    a.session.clone(),
                    a.report
                        .as_ref()
                        .map(|r| (r.at, !r.is_fresh(observed_at, lim))),
                    a.approval_guard.map(|guard| {
                        (
                            guard.report_id,
                            observed_at.saturating_duration_since(guard.at)
                                >= crate::agent::WAIT_GRACE,
                        )
                    }),
                )
            })
            .collect();
        for (name, session, report, approval) in &live {
            let Ok(s) = self.get(session) else {
                self.publish_acp_state(name, session);
                continue;
            };
            let now = Obs {
                session: session.clone(),
                generation: s.generation(),
                report_at: report.map(|r| r.0),
                report_expired: report.is_some_and(|r| r.1),
                approval: *approval,
                exited: s.has_exited(),
                settled: s.quiet_for().is_none_or(|q| q >= settle),
            };
            let changed = self
                .x_inner(|i| i.observed.insert(name.clone(), now.clone()).as_ref() != Some(&now));
            if changed {
                let _ = self.x_state(name);
            }
        }
        let sessions: HashSet<String> = self.sessions.locked().keys().cloned().collect();
        let names: HashSet<&str> = live.iter().map(|l| l.0.as_str()).collect();
        self.x_inner(|i| {
            i.subagents.retain(|k, _| sessions.contains(k));
            i.observed.retain(|k, _| names.contains(k.as_str()));
        });
    }

    /// The agent of a session, if one is registered.
    pub(crate) fn agent_of_session(&self, session: &str) -> Option<String> {
        self.agents
            .locked()
            .values()
            .find(|x| x.session == session)
            .map(|x| x.name.clone())
    }

    pub(crate) fn pane_session(&self, pane: &str) -> Option<String> {
        self.model
            .locked()
            .panes
            .iter()
            .find(|x| x.id == pane)
            .map(|x| x.session.clone())
    }

    fn pane_subagent(self: &Arc<Self>, a: SubArgs) -> CallResult {
        if a.id.is_empty() || a.id.len() > 128 || a.id.chars().any(is_unsafe_char) {
            return Err(err("invalid_params", "id: 1-128 printable characters"));
        }
        let kind = a.kind.map(|k| plain(&k, 48)).filter(|k| !k.is_empty());
        let session = self
            .pane_session(&a.pane)
            .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
        // A caller limited to sessions may only claim in one of them: the pane may have been
        // given a new session since the gate looked at it.
        if crate::access::current()
            .sessions
            .is_some_and(|l| !l.contains(&session))
        {
            return Err(err(
                "denied",
                "the pane's session is outside the caller's grant",
            ));
        }
        if a.event == Event::Stop {
            // Nothing to stop without an agent: no record is made for it.
            let Some(agent) = self.agent_of_session(&session) else {
                return Ok(json!({"agent": null, "subagents": 0, "applied": false}));
            };
            let (applied, count) = self.x_inner(|i| {
                let subs = i.subagents.entry(session.clone()).or_default();
                let applied = subs.remove(&a.id).is_some();
                let n = subs.len();
                if n == 0 {
                    i.subagents.remove(&session);
                }
                (applied, n)
            });
            if applied {
                self.run_subagent(&agent, &session, &a.id, kind.as_deref(), false);
            }
            return Ok(json!({"agent": agent, "subagents": count, "applied": applied}));
        }
        let agent = match self.agent_of_session(&session) {
            Some(n) => n,
            None => self.register_pane_agent(&a.pane, &session),
        };
        let (applied, count) = self.x_inner(|i| {
            let subs = i.subagents.entry(session.clone()).or_default();
            let room = subs.len() < MAX_SUBAGENTS || subs.contains_key(&a.id);
            if room {
                subs.insert(
                    a.id.clone(),
                    Sub {
                        kind: kind.clone(),
                        since: Instant::now(),
                    },
                );
            }
            (room, subs.len())
        });
        // The pane may have been given another session meanwhile: the claim does not follow it.
        if self.pane_session(&a.pane).as_deref() != Some(session.as_str()) {
            self.x_inner(|i| {
                if let Some(s) = i.subagents.get_mut(&session) {
                    s.remove(&a.id);
                }
            });
            return Err(err("conflict", "the pane's session changed; claim dropped"));
        }
        if applied {
            self.run_subagent(&agent, &session, &a.id, kind.as_deref(), true);
        }
        Ok(json!({"agent": agent, "subagents": count, "applied": applied}))
    }

    /// The window shows this pane: the agent on it has been seen.
    fn activity_seen(self: &Arc<Self>, a: SeenArgs) -> CallResult {
        let found = self
            .agents
            .locked()
            .values()
            .find(|x| x.pane.as_deref() == Some(a.pane.as_str()))
            .map(|x| (x.name.clone(), x.session.clone()));
        let Some((name, sid)) = found else {
            return Ok(json!({"pane": a.pane, "agent": null, "cleared": false}));
        };
        let cleared = self.x_inner(|i| {
            i.per
                .get_mut(&name)
                .filter(|p| p.session == sid)
                .is_some_and(|p| std::mem::replace(&mut p.unread, false))
        });
        if cleared {
            self.emit("agent.seen", json!({"agent": name, "by": "window"}));
        }
        Ok(json!({"pane": a.pane, "agent": name, "cleared": cleared}))
    }

    fn activity_state(self: &Arc<Self>, a: StateArgs) -> CallResult {
        let agents = self
            .call("agent.list", json!({}))?
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(self.activity_view(&agents, a.processes.unwrap_or(true)))
    }

    /// The activity read over an already listed set of agents (`agent.list` output). Never
    /// changes agent state.
    pub(crate) fn activity_view(self: &Arc<Self>, agents: &[Value], processes: bool) -> Value {
        let snapshot = processes.then(process_snapshot);
        self.activity_view_with_table(
            agents,
            snapshot.as_ref().map(|s| s.as_deref().map(Vec::as_slice)),
        )
    }

    /// The existing activity view may share one table with foreground pane inspection.
    pub(crate) fn activity_view_with_table(
        self: &Arc<Self>,
        agents: &[Value],
        table: Option<Option<&[Row]>>,
    ) -> Value {
        let max = self.setting_u64("activity.max_items", DEFAULT_MAX_ITEMS) as usize;
        let (active_ws, active_tab) = {
            let m = self.model.locked();
            let ws = m.workspaces.get(m.active_workspace);
            let tab = ws.and_then(|w| w.tabs.get(w.active_tab));
            (ws.map(|w| w.id.clone()), tab.map(|t| t.id.clone()))
        };
        let visible_occupants: HashMap<_, _> = {
            let records = self.agents.locked();
            agents
                .iter()
                .filter(|agent| agent["process"]["exited"] != true)
                .filter_map(|agent| {
                    let name = agent["agent"].as_str()?;
                    let session = agent["session"].as_str()?;
                    let record = records
                        .get(name)
                        .filter(|record| record.session == session)?;
                    Some(((session, record.created), name))
                })
                .collect()
        };
        // Use the creator pinned when a generic pane opened, if that occupant is still
        // present in this snapshot. The Agent record and its delegation parent stay intact.
        let pane_parents: HashMap<_, _> = {
            let tree = self.pane_tree.locked();
            agents
                .iter()
                .filter(|agent| {
                    agent["parent"].is_null() && crate::agent::view_pane(agent).is_some()
                })
                .filter_map(|agent| {
                    let session = agent["session"].as_str()?;
                    let (creator, created) = tree.activity_creator(session)?;
                    let parent = visible_occupants
                        .get(&(creator.as_str(), *created))
                        .copied()?;
                    Some((session, parent))
                })
                .collect()
        };
        // The name a kind gives itself in its profile ("display"), for the row's second line.
        let kind_labels: HashMap<String, String> = self.x_inner(|i| {
            i.manifest
                .active
                .manifest
                .kinds
                .iter()
                .filter_map(|(kind, entry)| {
                    Some((kind.clone(), entry.profile.as_ref()?.display.clone()?))
                })
                .collect()
        });
        let mut items: Vec<Value> = agents
            .iter()
            .map(|x| {
                let name = x["agent"].as_str().unwrap_or("");
                let sid = x["session"].as_str().unwrap_or("");
                let (unseen, sub) = self.x_inner(|i| {
                    let unseen = i
                        .per
                        .get(name)
                        .filter(|p| p.session == sid)
                        .is_some_and(|p| p.unread);
                    let sub: Vec<Value> = i
                        .subagents
                        .get(sid)
                        .into_iter()
                        .flatten()
                        .map(|(id, s)| {
                            json!({"id": id, "kind": s.kind, "secs": s.since.elapsed().as_secs(),
                                "source": "claimed"})
                        })
                        .collect();
                    (unseen, sub)
                });
                let parent = x["parent"]
                    .as_str()
                    .or_else(|| pane_parents.get(sid).copied());
                // The window's row needs a short place, not every path: full paths come from
                // `agent.get`. The home is cut to its tail; every string of it is bounded.
                let home = bound_home(&x["home"]);
                let current_dir = x["current_dir"]
                    .as_str()
                    .map(|dir| cut_path(dir, MAX_PLACE));
                let last_other_repo = x["repos"]
                    .as_array()
                    .and_then(|repos| repos.iter().rev().find(|repo| **repo != x["home"]["repo"]))
                    .and_then(Value::as_str)
                    .map(|repo| cut_path(repo, MAX_PLACE));
                let mut row = json!({"agent": name, "kind": x["kind"], "state": x["state"],
                    "state_id": x["state_id"], "state_word": x["state_word"],
                    "state_priority": x["state_priority"],
                    "source": x["source"], "pane": x["pane"], "session": x["session"],
                    "workspace": x["workspace"], "tab": x["tab"]["id"], "parent": parent,
                    "message": x["reported_message"], "wait": x["wait"], "unseen": unseen,
                    "run_id": x["run_id"], "parent_run_id": x["parent_run_id"],
                    "root_run_id": x["root_run_id"], "driver": x["driver"],
                    "current_task": x["current_task"],
                    "state_secs": x["state_secs"], "state_since_ms": x["state_since_ms"], "subagents": sub,
                    "home": home, "last_other_repo": last_other_repo,
                    "current_dir": current_dir, "exited": x["process"]["exited"],
                    "repo_count": x["repos"].as_array().map_or(0, Vec::len) as u64
                        + x["repos_more"].as_u64().unwrap_or(0)});
                // Additive: the role the agent was started with and its kind's own name.
                if let Some(role) = x["role"].as_str().map(|r| plain(r, 48)).filter(|r| !r.is_empty()) {
                    row["role"] = json!(role);
                }
                if let Some(label) = x["kind"]
                    .as_str()
                    .and_then(|k| kind_labels.get(k))
                    .map(|l| plain(l, 48))
                    .filter(|l| !l.is_empty())
                {
                    row["kind_label"] = json!(label);
                }
                // Not in the layout: `pane` is null as in 1.0.0, the id held for it is additive.
                if let Some(held) = x["held_pane"].as_str() {
                    row["held_pane"] = json!(held);
                }
                row
            })
            .collect();
        // Rank before the cap so an unseen completion cannot hide a higher-priority state.
        items.sort_by_key(|row| {
            (
                std::cmp::Reverse(row["state_priority"].as_u64()),
                row["unseen"] != true,
            )
        });
        let count = |f: &dyn Fn(&Value) -> bool| items.iter().filter(|x| f(x)).count();
        let agent_total = items.len();
        let blocked = count(&|x| {
            x["state_id"] == "needs_you"
                || x["state"] == "blocked"
                || x["current_task"]["needs_attention"].is_object()
        });
        let unseen = count(&|x| x["unseen"] == true);
        let subagent_total: usize = items
            .iter()
            .map(|x| x["subagents"].as_array().map_or(0, Vec::len))
            .sum();
        items.truncate(max);
        bound_places(&mut items);

        let mut bg: Vec<Value> = vec![];
        let jobs = self
            .call("job.list", json!({}))
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        for j in jobs.iter().filter(|j| j["state"] == "running") {
            bg.push(json!({"kind": "job", "id": j["job"],
                "label": plain(&redact(j["command"].as_str().unwrap_or("")), MAX_LABEL),
                "secs": j["elapsed_ms"].as_u64().unwrap_or(0) / 1000, "started_by": j["started_by"]}));
        }
        if let Ok(runs) = self.call("workflow.runs", json!({}))
            && let Some(runs) = runs.as_array()
        {
            bg.extend(runs.iter().map(|run| json!({
                "kind":"workflow","id":run["run_id"],"label":plain(&redact(run["name"].as_str().unwrap_or_default()), MAX_LABEL),
                "steps":run["steps"],"stopped":run["stopped"],"active":run["active"],
            })));
        }
        if let Some(Some(table)) = table {
            self.background_processes(agents, table, &mut bg);
        }
        let bg_total = bg.len();
        // The cap never lets a tab's own programs push out what an agent started: rows with an
        // owning agent come first, jobs before processes in each part (the order within is
        // kept), and the cap cuts from the end. Jobs name no agent (a pane credential cannot
        // start one, and a grant that can carries no pane), so they sit in the second part.
        bg.sort_by_key(|b| (b["agent"].is_null(), b["kind"] != "job"));
        bg.truncate(max);
        json!({"agents": items, "background": bg,
            "processes_available": table.map(|table| table.is_some()),
            "active": {"workspace": active_ws, "tab": active_tab},
            "counts": {"agents": agent_total, "subagents": subagent_total, "background": bg_total,
                "blocked": blocked, "unseen": unseen},
            "shown": {"agents": items.len(), "background": bg.len()}})
    }

    /// Appends the background processes of every terminal to `bg`.
    fn background_processes(&self, agents: &[Value], table: &[Row], bg: &mut Vec<Value>) {
        let ignore = list_setting(self, "activity.ignore");
        let show_args = self
            .settings
            .locked()
            .get("activity.show_args")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let min_age = self.setting_u64("activity.min_age_secs", DEFAULT_MIN_AGE_SECS);
        let tree = Tree::new(table);
        let mut sessions: Vec<(String, Arc<crate::session::Session>)> = self
            .sessions
            .locked()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        sessions.sort_by(|a, b| a.0.cmp(&b.0));
        let owner_of = |sid: &str| {
            agents
                .iter()
                .find(|x| x["session"] == sid)
                .and_then(|x| x["agent"].as_str().map(String::from))
        };
        for (sid, s) in sessions {
            let (Some(shell), fg) = s.pids() else {
                continue;
            };
            let pane = self
                .model
                .locked()
                .panes
                .iter()
                .find(|x| x.session == sid)
                .map(|x| x.id.clone());
            let place = pane.as_deref().and_then(|p| self.tab_of_pane_id(p));
            let owner = owner_of(&sid);
            let row = |r: &Row, foreground: bool| {
                json!({"kind": "process", "id": r.pid, "label": process_label(&r.args, show_args),
                    "program": plain(program(&r.args), MAX_LABEL), "secs": r.secs,
                    "foreground": foreground, "session": sid, "pane": pane, "agent": owner,
                    "workspace": place.as_ref().map(|p| p.0.clone()), "tab": place.as_ref().map(|p| p.1.clone())})
            };
            // What holds the terminal now: a program in front of the shell, or the pane's own
            // command when it was started without a shell. An agent's pane is listed as the agent.
            let foreground = if owner.is_some() {
                None
            } else {
                let found = tree.foreground(shell as i32, fg, &ignore);
                let own = (found.is_none() && fg == Some(shell as i32) && !s.is_login_shell())
                    .then(|| table.iter().find(|r| r.pid == shell as i32))
                    .flatten()
                    .filter(|r| {
                        !r.stat.starts_with('Z')
                            && !ignore.contains(program(&r.args))
                            && !interactive_shell(&r.args)
                    })
                    .cloned();
                found.or(own).filter(|r| r.secs >= min_age)
            };
            if let Some(r) = &foreground {
                bg.push(row(r, true));
            }
            for r in tree.background(shell as i32, fg, &ignore, SCAN_CAP) {
                bg.push(row(&r, false));
            }
        }
    }
}

/// How a state is shown without colour: a word and a shape. A client may animate `working`
/// when `animated` is true (animations on and reduced motion off).
pub(crate) fn indicator(rt: &Runtime, state: &str) -> Value {
    indicator_with_wait(rt, state, None)
}

/// `indicator` plus, when the agent waits for a known reason, `wait` and its own `wait_shape` /
/// `wait_text`: an approval, a question and background work each get a word and a shape that
/// differ from one another and from the plain state (`shape` and `text` keep their old values
/// for clients that predate waits).
pub(crate) fn indicator_with_wait(rt: &Runtime, state: &str, wait: Option<&str>) -> Value {
    let (shape, label) = match state {
        "working" => ("dots", "working"),
        "blocked" => ("diamond", "needs you"),
        "done" => ("check", "done"),
        "failed" => ("cross", "failed"),
        "idle" => ("ring", "idle"),
        _ => ("dash", "unknown"),
    };
    let on = |k: &str| {
        rt.settings
            .locked()
            .get(k)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    let mut v = json!({"text": label, "shape": shape,
        "animated": state == "working" && on("term.animations") && !on("term.reduced_motion")});
    let by_wait = match (state, wait) {
        ("blocked", Some("approval")) => Some(("diamond-fill", "needs approval")),
        ("blocked", Some("input")) => Some(("diamond-hollow", "waiting for input")),
        ("idle", Some("background")) => Some(("ring-dots", "idle, background work")),
        _ => None,
    };
    if let (Some((shape, text)), Some(kind)) = (by_wait, wait) {
        v["wait"] = json!(kind);
        v["wait_shape"] = json!(shape);
        v["wait_text"] = json!(text);
    }
    v
}

/// Whether a command name is a shell: any entry of the system's list of login shells, or the
/// user's own login shell (discovered, not a list of ours).
pub(crate) fn is_shell(name: &str) -> bool {
    let base = |p: &str| p.rsplit('/').next().unwrap_or(p).to_owned();
    if base(&crate::pty::login_shell()) == name {
        return true;
    }
    std::fs::read_to_string("/etc/shells").is_ok_and(|t| {
        t.lines()
            .map(str::trim)
            .filter(|l| l.starts_with('/'))
            .any(|l| base(l) == name)
    })
}

/// Whether a command line is an interactive shell: a shell with no command to run (`-c`) and no
/// script operand, or with `-i`. A shell started with a command (`sh -c "a; b"`) or a script is
/// the program the pane runs, not an idle prompt.
pub(crate) fn interactive_shell(args: &str) -> bool {
    interactive_shell_by(args, is_shell)
}

/// [`interactive_shell`] with the test for a shell name given.
pub(crate) fn interactive_shell_by(args: &str, known: impl Fn(&str) -> bool) -> bool {
    shell_flags(args, known)
        .is_some_and(|(command, interactive, operand)| !command && (interactive || !operand))
}

/// Whether a command line is a shell given a command to run (`sh -c "cmd"`) and not asked to be
/// interactive: a wrapper whose own children are what it runs. A script (`bash build.sh`) is the
/// program itself and is not followed.
pub(crate) fn shell_wrapper(args: &str) -> bool {
    shell_wrapper_by(args, is_shell)
}

/// [`shell_wrapper`] with the test for a shell name given.
pub(crate) fn shell_wrapper_by(args: &str, known: impl Fn(&str) -> bool) -> bool {
    shell_flags(args, known).is_some_and(|(command, interactive, _)| command && !interactive)
}

/// (has `-c`, has `-i`, has an operand) of a shell's command line; None when it is not a shell.
fn shell_flags(args: &str, known: impl Fn(&str) -> bool) -> Option<(bool, bool, bool)> {
    let mut words = args.split_whitespace();
    let name = words
        .next()
        .map(|w| w.trim_start_matches('-').rsplit('/').next().unwrap_or(w))
        .unwrap_or("");
    if !known(name) {
        return None;
    }
    let (mut command, mut interactive, mut operand) = (false, false, false);
    for w in words {
        if let Some(flags) = w.strip_prefix('-').filter(|f| !f.starts_with('-')) {
            command |= flags.contains('c');
            interactive |= flags.contains('i');
        } else if !w.starts_with("--") {
            operand = true;
        }
    }
    Some((command, interactive, operand))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ARCH-F19-14: a slow `ps` runs outside the snapshot lock, and a second caller during it
    /// gets the previous table at once instead of waiting. Deadlines make a regression a failure,
    /// not a hang.
    #[test]
    fn a_slow_refresh_does_not_block_other_callers() {
        use std::sync::mpsc::{channel, sync_channel};
        let snap: Mutex<Snapshot> = Mutex::new(None);
        let refresh = Mutex::new(());
        let old = Instant::now() - SNAPSHOT_TTL * 2;
        *snap.locked() = Some((old, Some(Arc::new(parse_rows(TABLE)))));
        let (started_tx, started_rx) = sync_channel::<()>(1);
        let (release_tx, release_rx) = channel::<()>();
        let (got_tx, got_rx) = channel();
        std::thread::scope(|sc| {
            let (snap_r, refresh_r) = (&snap, &refresh);
            let slow = sc.spawn(move || {
                snapshot_with(snap_r, refresh_r, || {
                    let _ = started_tx.send(());
                    let _ = release_rx.recv_timeout(Duration::from_secs(10));
                    Some(vec![])
                })
            });
            started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            sc.spawn(move || {
                let got = snapshot_with(snap_r, refresh_r, || panic!("must not run a second ps"));
                let _ = got_tx.send(got.map(|r| r.len()));
            });
            let got = got_rx.recv_timeout(Duration::from_secs(3));
            let _ = release_tx.send(());
            assert_eq!(
                got.expect("a caller waited for the refresh in progress"),
                Some(parse_rows(TABLE).len())
            );
            assert_eq!(slow.join().unwrap().map(|r| r.len()), Some(0));
        });
    }

    /// A refresher that panics must not stop all later refreshes.
    #[test]
    fn a_panic_in_ps_does_not_stop_later_refreshes() {
        let snap: Mutex<Snapshot> = Mutex::new(None);
        let refresh = Mutex::new(());
        let r = std::thread::scope(|sc| {
            sc.spawn(|| snapshot_with(&snap, &refresh, || panic!("ps blew up")))
                .join()
        });
        assert!(r.is_err());
        assert!(refresh.is_poisoned());
        let got = snapshot_with(&snap, &refresh, || Some(parse_rows(TABLE)));
        assert_eq!(got.map(|r| r.len()), Some(parse_rows(TABLE).len()));
    }

    const TABLE: &str = "\
100 1 100 Ss 05:00 -zsh
200 100 200 S+ 04:59 claude --resume
210 200 200 S 04:58 node mcp-server.js
300 100 300 S 01:02:03 npm run dev
310 300 300 S 01:02:03 node server.js
320 300 320 S 2-00:00:05 sleep 60
400 100 400 Z 00:10 (defunct)
500 100 500 S 00:09 ignored-helper --x
";

    #[test]
    fn a_shell_wrapper_names_the_program_it_runs() {
        let rows = parse_rows(
            "\
600 1 600 Ss 00:09 /bin/sh -c sleep 30
605 600 600 Z 00:08 (defunct)
610 600 600 S 00:08 bash -c make
620 610 600 S 00:07 make
630 610 600 S 00:03 cc a.c
700 1 700 Ss 00:05 vim notes
710 700 700 S 00:05 sh -c ls
800 1 800 Ss 00:05 sh -c read x
900 1 900 Ss 00:05 bash build.sh
910 900 900 S 00:01 sed s/a/b/
950 1 950 Ss 00:05 sh -c cd x && zsh
960 950 950 S 00:05 zsh
970 960 970 S 00:04 helper
20 1 20 Ss 00:05 sh -c server & make
30 20 20 S 00:01 make
99999 20 20 S 00:04 server
",
        );
        let tree = Tree::new(&rows);
        // A shell with a command (`-c`), not a script or an interactive shell.
        let wrapper = |a: &str| {
            let mut w = a.split_whitespace();
            matches!(program(a), "sh" | "bash") && w.any(|x| x == "-c")
        };
        let under = |pid, args| tree.running_under(pid, args, wrapper).map(|r| r.pid);
        // Through nested wrappers, past zombies, to the oldest live program.
        assert_eq!(under(600, "/bin/sh -c sleep 30"), Some(620));
        // A program that is not a wrapper is itself what runs; a wrapper with no child is too.
        assert_eq!(under(700, "vim notes"), None);
        assert_eq!(under(800, "sh -c read x"), None);
        // A script is the program the pane runs, whatever it runs for a moment.
        assert_eq!(under(900, "bash build.sh"), None);
        // An interactive shell under a wrapper is named, not its own children.
        assert_eq!(under(950, "sh -c cd x && zsh"), Some(960));
        // Oldest by start time, not by pid (pids wrap); `&` work started first is named.
        assert_eq!(under(20, "sh -c server & make"), Some(99999));
    }

    #[test]
    fn lists_only_group_leaders_outside_the_foreground() {
        let rows = parse_rows(TABLE);
        let got = Tree::new(&rows).background(
            100,
            Some(200),
            &HashSet::from(["ignored-helper".into()]),
            10,
        );
        let pids: Vec<i32> = got.iter().map(|r| r.pid).collect();
        assert_eq!(
            pids,
            [300, 320],
            "fg group, members, zombies, ignored are left out"
        );
    }

    #[test]
    fn the_foreground_program_is_found_unless_shell_zombie_or_ignored() {
        let rows = parse_rows(TABLE);
        let tree = Tree::new(&rows);
        let none = HashSet::new();
        assert_eq!(
            tree.foreground(100, Some(200), &none).map(|r| r.pid),
            Some(200)
        );
        assert!(
            tree.foreground(100, Some(100), &none).is_none(),
            "the shell is not a program"
        );
        assert!(tree.foreground(100, None, &none).is_none());
        assert!(tree.foreground(100, Some(400), &none).is_none(), "zombie");
        assert!(
            tree.foreground(100, Some(999), &none).is_none(),
            "leader not in the table"
        );
        let ignore =
            HashSet::from([program(&rows.iter().find(|r| r.pid == 200).unwrap().args).to_string()]);
        assert!(tree.foreground(100, Some(200), &ignore).is_none());
    }

    #[test]
    fn bounded_and_control_free() {
        let rows = parse_rows(TABLE);
        assert_eq!(
            Tree::new(&rows)
                .background(100, None, &HashSet::new(), 1)
                .len(),
            1
        );
        assert_eq!(plain("a\x1b[31mb", 20), "a [31mb");
        assert_eq!(plain("a\u{202E}b\u{200B}c\u{85}d\u{FEFF}", 20), "a b c d ");
        assert_eq!(program("/usr/bin/node x.js"), "node");
        assert_eq!(
            (elapsed("00:09"), elapsed("01:02:03"), elapsed("2-00:00:05")),
            (9, 3723, 172_805)
        );
    }

    #[test]
    fn descendants_are_bounded_and_skip_zombies() {
        let rows = parse_rows(TABLE);
        let got = Tree::new(&rows).descendants(100, 8);
        let pids = got.iter().map(|r| r.pid).collect::<Vec<_>>();
        assert!(pids.contains(&200));
        assert!(!pids.contains(&400));
        assert!(Tree::new(&rows).descendants(100, 1).len() <= 1);
    }

    #[test]
    fn credentials_are_masked_before_truncation() {
        let r = redact("srv --token abc123 --db-password=hunter2 api_key=zzz --name ok");
        assert_eq!(r, "srv --token *** --db-password=*** api_key=*** --name ok");
        assert_eq!(
            redact("fetch https://bob:s3cret@host.example/path?x=1 --secret=q"),
            "fetch https://bob:***@host.example/path?x=1 --secret=***"
        );
        assert_eq!(redact("run --password"), "run --password");
        // A secret past the cut would otherwise survive in the visible part.
        let long = format!("tool {} --token abcdef", "x".repeat(100));
        assert!(!process_label(&long, true).contains("abcdef"));
        assert_eq!(process_label("/usr/bin/tool --token abc", false), "tool");
    }

    #[test]
    fn elapsed_and_snapshot_are_shared() {
        let a = process_snapshot();
        let b = process_snapshot();
        assert_eq!(a.is_some(), b.is_some());
        if let (Some(a), Some(b)) = (a, b) {
            assert!(Arc::ptr_eq(&a, &b), "one read serves both callers");
        }
    }

    #[test]
    fn activity_applies_projected_rank_before_its_cap() {
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key":"activity.max_items","value":2}),
        )
        .unwrap();
        rt.x_per("finished", "s1", |per| per.unread = true);
        let view = rt.activity_view(
            &[
                json!({"agent":"finished","session":"s1","state":"done","state_priority":1}),
                json!({"agent":"broken","session":"s2","state":"failed","state_priority":5}),
                json!({"agent":"asking","session":"s3","state":"unknown","state_priority":6}),
            ],
            false,
        );
        assert_eq!(view["agents"].as_array().unwrap().len(), 2);
        assert_eq!(view["agents"][0]["agent"], "asking");
        assert_eq!(view["agents"][1]["agent"], "broken");
    }

    #[test]
    fn a_stale_read_never_resets_a_replacement_agents_control_state() {
        let rt = Runtime::new();
        rt.call(
            "agent.start",
            json!({"kind":"worker","name":"w","placement":"tab","argv":["/bin/sh","-c","sleep 331"]}),
        )
        .unwrap();
        let sid = rt.agents.locked().get("w").unwrap().session.clone();
        rt.x_per("w", &sid, |p| p.holder = Some("someone".into()));
        // A listing taken before the name changed hands names the previous session.
        let stale = vec![json!({"agent":"w","session":"s-previous","state":"idle"})];
        let v = rt.activity_view(&stale, false);
        assert_eq!(v["agents"][0]["unseen"], false);
        let held = rt.x_inner(|i| {
            let p = i.per.get("w").unwrap();
            (p.session.clone(), p.holder.clone())
        });
        assert_eq!(held, (sid, Some("someone".into())));
        let _ = rt.call("agent.close", json!({"agent":"w","confirm":true}));
    }
}
