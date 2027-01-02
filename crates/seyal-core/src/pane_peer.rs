//! Where a socket client runs (consent hardening): inside a Seyal pane, inside a managed job, or
//! somewhere else. A program in a pane can unset its pane's token and connect as an unrestricted
//! same-user client, so the connection itself is classified: the peer's process id (from the
//! operating system, see `peer::peer_pid_of`) is walked up its parents, and a process also counts
//! as inside a pane when it holds that pane's terminal as its controlling terminal or leads a
//! process group the pane's shell started. Anything inside is capped at what a pane token may do,
//! whatever token or environment it presents. See `docs/design/consent-hardening.md` for what this
//! does and does not protect (a program that detached itself from the tree and its terminal on purpose, such as with a new session and a double fork, is not recognised).

use std::sync::Arc;

use crate::runtime::Runtime;
use crate::sync::LockExt;

/// Parent links followed from the peer before giving up (a real shell tree is a handful deep).
const MAX_DEPTH: usize = 64;
/// `ps` is a bounded helper (the process table is also read for activity).
const PS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Where the connecting program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Inside the pane (or detached session) whose shell is the tree's root.
    Pane {
        session: String,
        pane: Option<String>,
    },
    /// Inside a managed job's process tree: started by Core on someone's behalf, not typed.
    Job,
    /// Panes or jobs exist and this client could not be placed (it already left, or the
    /// process table cannot be read): treated as a job, read only.
    Unplaced,
}

impl Origin {
    /// The scopes this origin may ever hold: a pane token's own (read and input), a job's only
    /// read. A token can only narrow these further.
    pub(crate) fn scopes(&self) -> Vec<String> {
        match self {
            Origin::Pane { .. } => vec!["read".into(), "input".into()],
            Origin::Job | Origin::Unplaced => vec!["read".into()],
        }
    }
}

struct Row {
    pid: i32,
    ppid: i32,
    pgid: i32,
    tty: String,
}

fn parse(text: &str) -> Vec<Row> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some(Row {
                pid: it.next()?.parse().ok()?,
                ppid: it.next()?.parse().ok()?,
                pgid: it.next()?.parse().ok()?,
                tty: it.next()?.to_owned(),
            })
        })
        .collect()
}

/// What the system says about one process.
enum Probe {
    Row(Row),
    /// No such process (it exited).
    Gone,
    /// The process table could not be read.
    Failed,
}

/// Runs `ps` for one pid and waits for it as soon as it exits (the shared bounded runner polls
/// every 10 ms, ten times the cost of `ps` itself). A `ps` that does not finish in time is killed.
fn run_ps(pid: i32) -> Option<(Option<i32>, String)> {
    use std::process::Stdio;
    let ps = if std::path::Path::new("/bin/ps").exists() {
        "/bin/ps"
    } else {
        "ps"
    };
    let child = crate::childenv::command(ps)
        .args(["-o", "pid=,ppid=,pgid=,tty=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let child_pid = i32::try_from(child.id()).ok()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(PS_TIMEOUT) {
        Ok(Ok(o)) => Some((
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        )),
        Ok(Err(_)) => None,
        Err(_) => {
            if let Some(p) = rustix::process::Pid::from_raw(child_pid) {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
            }
            None
        }
    }
}

/// A fresh read of one process (never a cached one: a program started a moment ago is exactly
/// the one to place). A targeted `ps -p` costs a tenth of reading the whole table.
fn probe(pid: i32) -> Probe {
    let Some((code, out)) = run_ps(pid) else {
        return Probe::Failed;
    };
    match parse(&out).into_iter().find(|r| r.pid == pid) {
        Some(r) => Probe::Row(r),
        None if code == Some(1) => Probe::Gone,
        None => Probe::Failed,
    }
}

/// One root of the walk: a program Core started and what it holds.
struct Root {
    origin: Origin,
    pid: i32,
    tty: Option<String>,
    /// `pid` is the id of a terminal session whose leader has exited: only a process still in
    /// that session matches. The pid itself may be another process's now once the session is
    /// empty, so it never matches as a process or group.
    session_only: bool,
}

/// A process's session and process group. A part is `None` when the system cannot name it in this
/// PID namespace: it matches no pane or job.
type Ids = (Option<i32>, Option<i32>);

impl Root {
    fn holds(&self, pid: i32, (sid, pgid): Ids) -> bool {
        self.pid > 0
            && if self.session_only {
                sid == Some(self.pid)
            } else {
                pid == self.pid || sid == Some(self.pid) || pgid == Some(self.pid)
            }
    }
}

fn same_tty(a: &str, b: &str) -> bool {
    !matches!(a, "?" | "??" | "-") && a == b
}

/// Processes found to be outside every pane and job, with their session and group when seen. A
/// process cannot move into a pane's tree later (its ancestors only change by being reparented
/// away), so a recent "outside" answer saves the walk for the next connection of a long-lived
/// client (the window, a shell). Checked against the system's current session and group of the
/// same pid, so a reused pid is not mistaken for the old one. Bounded.
const OUTSIDE_TTL: std::time::Duration = std::time::Duration::from_secs(10);
const OUTSIDE_MAX: usize = 512;

type Outside = std::sync::Mutex<std::collections::HashMap<i32, (i32, i32, std::time::Instant)>>;

fn outside_cache() -> &'static Outside {
    static C: std::sync::OnceLock<Outside> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// Never true with an unknown id: the cache tells a reused pid from the old one by both.
fn known_outside(pid: i32, ids: Ids) -> bool {
    let (Some(sid), Some(pgid)) = ids else {
        return false;
    };
    outside_cache()
        .locked()
        .get(&pid)
        .is_some_and(|(s, g, at)| *s == sid && *g == pgid && at.elapsed() < OUTSIDE_TTL)
}

fn remember_outside(pids: &[i32]) {
    let mut c = outside_cache().locked();
    if c.len() + pids.len() > OUTSIDE_MAX {
        c.clear();
    }
    for pid in pids {
        if let Some((Some(s), Some(g))) = session_and_group(*pid) {
            c.insert(*pid, (s, g, std::time::Instant::now()));
        }
    }
}

/// The session and process group of `pid`, from the system (no process started).
/// None when the process is gone.
fn session_and_group(pid: i32) -> Option<Ids> {
    use crate::platform::process::{group_id, session_id};
    Some((session_id(pid).ok()?, group_id(pid).ok()?))
}

/// Programs Core is starting whose process is not yet a root: a pane shell runs from the moment
/// it is forked, before its session is recorded, and a job before its pid is stored. A start
/// holds a [`Starting::begin`] guard from just before the fork until the process is recorded.
/// When [`Runtime::classify_socket_peer`] would answer "outside", it first waits for the starts handed out before it
/// looked and places the peer again, so a program that connects in its first moments is placed
/// like any other. Without it, such a program would be taken for an outside client (fail open).
#[derive(Default)]
pub(crate) struct Starting {
    st: std::sync::Mutex<Tickets>,
    cv: std::sync::Condvar,
}

/// Each start takes the next number; a connection waits only for the numbers handed out before
/// it looked, so starts that keep coming after it cannot hold it back.
#[derive(Default)]
struct Tickets {
    next: u64,
    live: std::collections::BTreeSet<u64>,
}

/// One start in flight; ends when dropped (after the process is recorded, or the start failed).
pub(crate) struct Started<'a>(&'a Starting, u64);

impl Starting {
    pub(crate) fn begin(&self) -> Started<'_> {
        let mut t = self.st.locked();
        let n = t.next;
        t.next += 1;
        t.live.insert(n);
        Started(self, n)
    }

    /// The starts handed out so far: those numbered below the mark.
    fn mark(&self) -> u64 {
        self.st.locked().next
    }

    fn done_before(t: &Tickets, mark: u64) -> bool {
        t.live.first().is_none_or(|n| *n >= mark)
    }

    /// Waits up to `max` until every start numbered below `mark` has ended. False when some
    /// still have not.
    fn settle(&self, mark: u64, max: std::time::Duration) -> bool {
        let (t, _) = self
            .cv
            .wait_timeout_while(self.st.locked(), max, |t| !Self::done_before(t, mark))
            .unwrap_or_else(crate::sync::recover);
        Self::done_before(&t, mark)
    }
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        self.0.st.locked().live.remove(&self.1);
        self.0.cv.notify_all();
    }
}

/// How long a connection waits for starts in flight (a fork and an insert: milliseconds).
const SETTLE_MAX: std::time::Duration = std::time::Duration::from_secs(5);

impl Runtime {
    /// Places the process ID the system reports for a connection. `None` means outside every
    /// managed process (the window, a shell in another terminal), or there are none. When there
    /// are managed processes and the peer cannot be placed, it is capped like a program inside.
    /// This keeps a peer that exits right after connecting from retaining full scopes.
    pub(crate) fn classify_socket_peer(self: &Arc<Self>, peer: Option<u32>) -> Option<Origin> {
        classify_within(self, peer, SETTLE_MAX)
    }
}

fn classify_within(
    rt: &Arc<Runtime>,
    peer: Option<u32>,
    settle: std::time::Duration,
) -> Option<Origin> {
    if peer == Some(std::process::id()) {
        return None;
    }
    // A program being started may already be the peer, before it is a root. Only an "outside"
    // answer can be wrong because of that, so only that one waits for the starts handed out so
    // far; starts that do not end in time leave nothing to call outside (fail closed).
    let mark = rt.starting.mark();
    let mut settled = rt.starting.settle(mark, std::time::Duration::ZERO);
    loop {
        match place(rt, peer) {
            Placed::At(o) => return Some(o),
            Placed::KnownOutside => return None,
            Placed::Outside(seen) if settled => {
                remember_outside(&seen);
                return None;
            }
            Placed::Outside(_) => {
                if !rt.starting.settle(mark, settle) {
                    return Some(Origin::Unplaced);
                }
                settled = true;
            }
        }
    }
}

enum Placed {
    At(Origin),
    /// Found outside a moment ago, checked against the process's current session and group: a
    /// program being started has a session (a pane) or group (a job) of its own, so it matches
    /// only through a pid reused within `OUTSIDE_TTL`, which the cache already takes as
    /// negligible.
    KnownOutside,
    /// Outside every root read now, with the processes seen.
    Outside(Vec<i32>),
}

fn place(rt: &Arc<Runtime>, peer: Option<u32>) -> Placed {
    let roots = roots(rt);
    if roots.is_empty() {
        return Placed::Outside(vec![]);
    }
    let Some(peer) = peer.and_then(|p| i32::try_from(p).ok()) else {
        // A platform that cannot name the peer cannot place it either.
        return if cfg!(any(target_os = "linux", target_os = "macos")) {
            Placed::At(Origin::Unplaced)
        } else {
            Placed::Outside(vec![])
        };
    };
    let Some(ids) = session_and_group(peer) else {
        return Placed::At(Origin::Unplaced);
    };
    // Same session or group as a pane shell or a job: inside, with no process started.
    if let Some(r) = by_group(&roots, peer, ids) {
        return Placed::At(r.origin.clone());
    }
    if known_outside(peer, ids) {
        return Placed::KnownOutside;
    }
    match walk(&roots, peer, &mut probe, &mut session_and_group) {
        (Walk::Inside(o), _) => Placed::At(o),
        (Walk::Outside, seen) => Placed::Outside(seen),
        (Walk::Unplaced, _) => Placed::At(Origin::Unplaced),
    }
}

/// The root whose program `pid` is, or whose session or process group it is in.
fn by_group(roots: &[Root], pid: i32, ids: Ids) -> Option<&Root> {
    roots.iter().find(|r| r.holds(pid, ids))
}

fn roots(rt: &Arc<Runtime>) -> Vec<Root> {
    let mut roots: Vec<Root> = vec![];
    // `end_session` holds the session-table lock while transferring an entry to the closing
    // table. Taking that same lock before the closing table makes the two snapshots gap-free.
    // The orphan table is read last, in the same order as the sweep that fills it.
    // Each session with whether it is closing and whether its exited child's leftovers are
    // settled; that flag is read under the orphan lock, which the sweep holds to settle it.
    type Tracked = (String, Arc<crate::session::Session>, bool, bool);
    let (sessions, orphans): (Vec<Tracked>, Vec<(i32, String)>) = {
        let active = rt.sessions.locked();
        let closing = rt.closing_sessions.locked();
        let sessions: Vec<(String, Arc<crate::session::Session>, bool)> = active
            .iter()
            .map(|(id, session)| (id.clone(), Arc::clone(session), false))
            .chain(closing.iter().flat_map(|(id, sessions)| {
                sessions
                    .iter()
                    .map(move |session| (id.clone(), Arc::clone(session), true))
            }))
            .collect();
        let o = rt.orphans.locked();
        let sessions = sessions
            .into_iter()
            .map(|(id, session, closing)| {
                let settled = session.leftovers_settled();
                (id, session, closing, settled)
            })
            .collect();
        let orphans = o
            .tracked
            .iter()
            .map(|(sid, o)| (*sid, o.session.clone()))
            .collect();
        (sessions, orphans)
    };
    if !sessions.is_empty() || !orphans.is_empty() {
        // A pane that is still being created has its id reserved already.
        let (panes, orphan_panes): (Vec<Option<String>>, Vec<Option<String>>) = {
            let m = rt.model.locked();
            let pane_of = |sid: &str| {
                m.panes
                    .iter()
                    .find(|p| p.session == sid)
                    .map(|p| p.id.as_str())
                    .or_else(|| m.reserved_pane(sid))
                    .map(str::to_owned)
            };
            (
                sessions.iter().map(|(sid, ..)| pane_of(sid)).collect(),
                orphans.iter().map(|(_, sid)| pane_of(sid)).collect(),
            )
        };
        for ((sid, s, closing, settled), pane) in sessions.into_iter().zip(panes) {
            let (child, tty) = s.process_identity();
            let origin = Origin::Pane { pane, session: sid };
            let exited = s.exit_info().is_some();
            let leader = child.and_then(|c| i32::try_from(c).ok());
            // Processes an exited child left in its terminal session are placed by session id
            // until the sweep has read that session and handed what remains to `orphans`.
            if exited
                && !settled
                && let Some(leader) = leader
            {
                roots.push(Root {
                    origin: origin.clone(),
                    pid: leader,
                    tty: None,
                    session_only: true,
                });
            }
            // A closing session's terminal may be reused once its child exits, so its tty no
            // longer places anyone.
            if closing && exited {
                continue;
            }
            // A pid of an exited shell may be someone else's now: only a live one is a root.
            let alive = child.filter(|_| !exited);
            if alive.is_some() || tty.is_some() {
                roots.push(Root {
                    origin,
                    pid: alive.map_or(-1, |c| c as i32),
                    tty,
                    session_only: false,
                });
            }
        }
        roots.extend(
            orphans
                .into_iter()
                .zip(orphan_panes)
                .map(|((sid, session), pane)| Root {
                    origin: Origin::Pane { pane, session },
                    pid: sid,
                    tty: None,
                    session_only: true,
                }),
        );
    }
    let job_roots: Vec<i32> = rt
        .packs
        .live_objects()
        .iter()
        .filter(|o| o["kind"] == "job")
        .filter_map(|o| o["pid"].as_i64().filter(|p| *p > 0))
        .map(|p| p as i32)
        .collect();
    let workflow_roots = rt.workflows.process_roots();
    roots.extend(job_roots.into_iter().chain(workflow_roots).map(|pid| Root {
        origin: Origin::Job,
        pid,
        tty: None,
        session_only: false,
    }));
    roots
}

enum Walk {
    Inside(Origin),
    Outside,
    /// A process on the way could not be read.
    Unplaced,
}

/// Follows parents from `peer` (`ids` names a process's session and group). Also returns the
/// processes seen, for the outside cache.
fn walk(
    roots: &[Root],
    peer: i32,
    probe: &mut dyn FnMut(i32) -> Probe,
    ids: &mut dyn FnMut(i32) -> Option<Ids>,
) -> (Walk, Vec<i32>) {
    let mut seen = vec![];
    let mut cur = peer;
    for _ in 0..MAX_DEPTH {
        if cur != peer
            && let Some(found) = ids(cur)
        {
            // A root before the cache: a reused pid must not hide the pane it is now in.
            if let Some(r) = by_group(roots, cur, found) {
                return (Walk::Inside(r.origin.clone()), seen);
            }
            if known_outside(cur, found) {
                return (Walk::Outside, seen);
            }
        }
        let row = match probe(cur) {
            Probe::Row(r) => r,
            Probe::Gone | Probe::Failed => return (Walk::Unplaced, seen),
        };
        for r in roots {
            let by_tree = r.pid > 0 && !r.session_only && (row.pid == r.pid || row.pgid == r.pid);
            let by_tty = r.tty.as_deref().is_some_and(|t| same_tty(&row.tty, t));
            if by_tree || by_tty {
                return (Walk::Inside(r.origin.clone()), seen);
            }
        }
        seen.push(cur);
        if row.ppid <= 1 || row.ppid == cur {
            return (Walk::Outside, seen);
        }
        cur = row.ppid;
    }
    // A chain this deep is not a shell tree: treat it as unplaced.
    (Walk::Unplaced, seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Row> {
        parse(text)
    }

    /// The walk over a fixed table; a missing row is a process that is gone.
    fn place(rows: &[Row], roots: &[Root], peer: i32) -> Option<Origin> {
        let mut p = |pid: i32| match rows.iter().find(|r| r.pid == pid) {
            Some(r) => Probe::Row(Row {
                pid: r.pid,
                ppid: r.ppid,
                pgid: r.pgid,
                tty: r.tty.clone(),
            }),
            None => Probe::Gone,
        };
        // The fixed table has no sessions to look up: only rows place a process.
        match walk(roots, peer, &mut p, &mut |_| None).0 {
            Walk::Inside(o) => Some(o),
            Walk::Outside => None,
            Walk::Unplaced => Some(Origin::Unplaced),
        }
    }

    fn pane(pid: i32, tty: Option<&str>) -> Root {
        Root {
            origin: Origin::Pane {
                session: "s1".into(),
                pane: Some("p1".into()),
            },
            pid,
            tty: tty.map(str::to_owned),
            session_only: false,
        }
    }

    #[test]
    fn an_exited_leader_places_only_processes_still_in_its_session() {
        let root = Root {
            session_only: true,
            ..pane(100, None)
        };
        // A background job the shell left behind keeps the shell's session id.
        assert!(root.holds(400, (Some(100), Some(400))));
        // Once that session is empty the pid may be anyone's: neither the pid nor a group of
        // that number matches.
        assert!(!root.holds(100, (Some(900), Some(900))));
        assert!(!root.holds(500, (Some(900), Some(100))));
        let t = rows("100 1 100 ??\n500 100 100 ??\n");
        assert!(place(&t, std::slice::from_ref(&root), 500).is_none());
        assert!(place(&t, &[pane(100, None)], 500).is_some());
    }

    #[test]
    fn a_descendant_of_the_pane_shell_is_inside() {
        let t = rows("100 1 100 ttys001\n200 100 200 ttys001\n300 200 200 ttys001\n900 1 900 ??\n");
        let roots = [pane(100, Some("ttys001"))];
        assert!(place(&t, &roots, 300).is_some());
        assert!(place(&t, &roots, 900).is_none());
    }

    #[test]
    fn a_program_whose_parent_exited_stays_inside_by_terminal_or_group() {
        // Reparented to init (`( cmd & )`): still on the pane's terminal.
        let t = rows("100 1 100 ttys001\n400 1 100 ttys001\n500 1 500 ttys001\n600 1 600 ??\n");
        let roots = [pane(100, Some("ttys001"))];
        assert!(place(&t, &roots, 400).is_some());
        assert!(place(&t, &roots, 500).is_some());
        // A daemon that dropped the terminal and its group (setsid, double fork) is not seen.
        assert!(place(&t, &roots, 600).is_none());
    }

    #[test]
    fn no_terminal_is_never_a_match_and_other_panes_do_not_count() {
        let t = rows("100 1 100 ??\n300 100 300 ??\n700 1 700 ttys009\n");
        let roots = [pane(-1, Some("??"))];
        assert!(place(&t, &roots, 300).is_none());
        let roots = [pane(100, None)];
        assert!(place(&t, &roots, 300).is_some());
        assert!(place(&t, &roots, 700).is_none());
    }

    #[test]
    fn a_parent_loop_or_a_missing_row_is_capped() {
        let t = rows("10 20 10 ??\n20 10 20 ??\n");
        // A chain that never ends cannot be shown to be outside.
        assert_eq!(place(&t, &[pane(5, None)], 10), Some(Origin::Unplaced));
        // The peer already exited: it cannot be shown to be outside, so it is capped.
        assert_eq!(place(&t, &[pane(5, None)], 99), Some(Origin::Unplaced));
    }

    #[test]
    fn an_unknown_session_or_group_matches_nothing() {
        let unknown = (None, None);
        // No root owns "unknown": only a root's own pid still places a process.
        for session_only in [false, true] {
            let root = Root {
                session_only,
                ..pane(100, None)
            };
            assert!(!root.holds(400, unknown));
            assert!(!pane(-1, None).holds(400, unknown));
        }
        // One part unknown does not hide a match on the other.
        assert!(pane(100, None).holds(400, (None, Some(100))));
        assert!(pane(100, None).holds(400, (Some(100), None)));
        // The outside cache never answers for it: a reused pid could not be told apart.
        assert!(!known_outside(400, unknown));
    }

    /// Runs itself again in a new PID namespace, where the system reports 0 for the session and
    /// group it inherited. Skips where namespaces cannot be created (and off Linux).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_client_whose_session_leader_is_outside_the_pid_namespace_is_placed() {
        const INNER: &str = "SEYAL_TEST_IN_PID_NAMESPACE";
        const NAME: &str = "pane_peer::tests::a_client_whose_session_leader_is_outside_the_pid_namespace_is_placed";
        let unshare = || {
            let mut c = std::process::Command::new("unshare");
            c.args([
                "--user",
                "--map-root-user",
                "--pid",
                "--fork",
                "--mount-proc",
            ]);
            c
        };
        if std::env::var_os(INNER).is_none() {
            if !unshare().arg("true").status().is_ok_and(|s| s.success()) {
                crate::test_support::skipped("cannot create a PID namespace (unshare)");
                return;
            }
            let out = unshare()
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env(INNER, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && text.contains("1 passed"),
                "{text}{}",
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        // A client that keeps the session and group it was born with, both from outside.
        let mut client = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let peer = client.id();
        assert_eq!(
            session_and_group(i32::try_from(peer).unwrap()),
            Some((None, None))
        );
        let rt = Runtime::new();
        let created = rt
            .call(
                "pane.new",
                serde_json::json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
            )
            .unwrap();
        assert_eq!(rt.classify_socket_peer(Some(peer)), None);
        // The pane's own shell is still recognised.
        let session = rt.session(created["session"].as_str().unwrap()).unwrap();
        assert!(matches!(
            rt.classify_socket_peer(session.process_identity().0),
            Some(Origin::Pane { .. })
        ));
        client.kill().unwrap();
        client.wait().unwrap();
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_job_tree_is_capped_to_read() {
        assert_eq!(Origin::Job.scopes(), ["read"]);
        assert_eq!(
            Origin::Pane {
                session: "s".into(),
                pane: None
            }
            .scopes(),
            ["read", "input"]
        );
    }

    /// A process id that is surely gone.
    fn exited_pid() -> u32 {
        let mut c = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        pid
    }

    #[test]
    fn an_exited_peer_is_capped_while_panes_exist_and_served_when_none_do() {
        let rt = Runtime::new();
        let gone = exited_pid();
        // No pane or job: nothing to protect, nothing capped (and no process table needed).
        assert_eq!(rt.classify_socket_peer(Some(gone)), None);
        rt.call(
            "pane.new",
            serde_json::json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
        // The peer left after connecting: it cannot be placed, so it is capped, 200 times over.
        for _ in 0..200 {
            assert_eq!(rt.classify_socket_peer(Some(gone)), Some(Origin::Unplaced));
        }
        // A platform or call that cannot name the peer is capped the same way.
        assert_eq!(
            rt.classify_socket_peer(None),
            cfg!(any(target_os = "linux", target_os = "macos")).then_some(Origin::Unplaced)
        );
        // This very process (the embedding application) is never capped.
        assert_eq!(rt.classify_socket_peer(Some(std::process::id())), None);
    }

    #[test]
    fn a_connection_during_a_start_waits_for_it_and_is_capped_if_it_never_ends() {
        let rt = Runtime::new();
        let other = std::os::unix::process::parent_id();
        let quick = std::time::Duration::from_millis(50);
        // No pane or job yet, but one is being started: its program may be the peer.
        let start = rt.starting.begin();
        assert_eq!(
            classify_within(&rt, Some(other), quick),
            Some(Origin::Unplaced)
        );
        // Once the start is recorded, the same connection is placed as usual.
        let t = std::time::Instant::now();
        std::thread::scope(|sc| {
            sc.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                drop(start);
            });
            assert_eq!(classify_within(&rt, Some(other), SETTLE_MAX), None);
        });
        assert!(t.elapsed() >= std::time::Duration::from_millis(100));
        assert_eq!(classify_within(&rt, Some(other), quick), None);
    }

    #[test]
    fn starts_that_begin_after_a_connection_do_not_hold_it_back() {
        let rt = Runtime::new();
        let other = std::os::unix::process::parent_id();
        let early = rt.starting.begin();
        // The connection looks while only `early` runs; `late` begins after it and outlasts
        // `early`: an unbroken stream of starts.
        let mark = rt.starting.mark();
        let late = rt.starting.begin();
        std::thread::scope(|sc| {
            sc.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                drop(early);
            });
            assert!(
                rt.starting.settle(mark, SETTLE_MAX),
                "it waited for the later start"
            );
        });
        // A connection that looks now must wait for `late` too, and is capped meanwhile.
        let quick = std::time::Duration::from_millis(50);
        assert_eq!(
            classify_within(&rt, Some(other), quick),
            Some(Origin::Unplaced)
        );
        drop(late);
        assert_eq!(classify_within(&rt, Some(other), quick), None);
    }

    #[test]
    fn an_ancestor_in_a_pane_session_is_inside_whatever_the_outside_cache_says() {
        // 300's parent 200 shows neither the pane's group nor its terminal, but is in the pane
        // shell's session (100).
        let t = rows("200 1 200 ??\n300 200 300 ??\n");
        let roots = [pane(100, Some("ttys001"))];
        let mut p = |pid: i32| match t.iter().find(|r| r.pid == pid) {
            Some(r) => Probe::Row(Row {
                pid: r.pid,
                ppid: r.ppid,
                pgid: r.pgid,
                tty: r.tty.clone(),
            }),
            None => Probe::Gone,
        };
        let mut ids = |pid: i32| (pid == 200).then_some((Some(100), Some(200)));
        // Even with 200 remembered as outside (a reused pid), the pane comes first.
        outside_cache()
            .locked()
            .insert(200, (100, 200, std::time::Instant::now()));
        let found = walk(&roots, 300, &mut p, &mut ids).0;
        outside_cache().locked().remove(&200);
        assert!(matches!(found, Walk::Inside(Origin::Pane { .. })));
    }

    #[test]
    fn a_pane_still_being_created_is_named_by_its_reserved_id() {
        let rt = Runtime::new();
        let argv = ["/bin/sh".to_string(), "-c".into(), "sleep 30".into()];
        let session = rt.new_session(&argv, None, None).unwrap();
        let reserved = rt.model.locked().reserve_pane(&session).unwrap();
        let origins: Vec<Origin> = roots(&rt).into_iter().map(|r| r.origin).collect();
        assert!(origins.contains(&Origin::Pane {
            session: session.clone(),
            pane: Some(reserved),
        }));
        rt.end_session(&session);
    }

    #[test]
    fn a_closing_pane_stays_restricted_until_its_child_exits_and_cannot_be_attached() {
        let rt = Runtime::new();
        let target = rt
            .call(
                "pane.new",
                serde_json::json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
            )
            .unwrap();
        let detached = rt
            .call(
                "pane.new",
                serde_json::json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
            )
            .unwrap();
        let target_pane = target["pane"].as_str().unwrap().to_owned();
        let session_id = detached["session"].as_str().unwrap().to_owned();
        let detached_pane = detached["pane"].as_str().unwrap();
        rt.call("pane.detach", serde_json::json!({"pane":detached_pane}))
            .unwrap();
        let session = rt.session(&session_id).unwrap();
        let peer = session.process_identity().0.unwrap();

        // Pause after removal from `sessions` and publication in `closing_sessions`, but before
        // terminate signals the process. Dropping the release sender also frees the closer if an
        // assertion fails.
        let entered = Arc::new(std::sync::Barrier::new(2));
        let (resume_tx, resume_rx) = std::sync::mpsc::channel::<()>();
        let resume_rx = std::sync::Mutex::new(resume_rx);
        *rt.session_end_checkpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new({
            let entered = Arc::clone(&entered);
            move |_, _| {
                entered.wait();
                let _ = resume_rx
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .recv();
            }
        }));
        let closing_rt = Arc::clone(&rt);
        let closing_id = session_id.clone();
        let closer = std::thread::spawn(move || closing_rt.end_session(&closing_id));
        entered.wait();

        assert!(!rt.sessions.locked().contains_key(&session_id));
        assert!(rt.closing_sessions.locked().contains_key(&session_id));
        assert_eq!(
            rt.occupied_session_count(),
            2,
            "closing sessions still consume the session limit"
        );
        assert!(
            session.exit_info().is_none(),
            "child exited before teardown resumed"
        );
        rt.sweep_closing_sessions();
        assert!(
            rt.closing_sessions.locked().contains_key(&session_id),
            "live closing identity was released"
        );
        let origin = rt
            .classify_socket_peer(Some(peer))
            .expect("closing child must be placed");
        assert_eq!(
            origin,
            Origin::Pane {
                session: session_id.clone(),
                pane: None,
            }
        );
        assert_eq!(origin.scopes(), ["read", "input"]);
        let attach = rt
            .call(
                "pane.attach",
                serde_json::json!({
                    "session":session_id,
                    "pane":target_pane,
                    "dir":"right"
                }),
            )
            .unwrap_err();
        assert_eq!(attach.code, "not_found");

        drop(resume_tx);
        closer.join().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while session.exit_info().is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "terminated pane child did not exit"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // The terminal may be reused now: only processes still in the exited child's session
        // could be placed (there are none here), never one on its tty or with its pid.
        assert!(
            roots(&rt)
                .iter()
                .filter(|root| matches!(&root.origin, Origin::Pane { session, .. } if session == &session_id))
                .all(|root| root.session_only && root.tty.is_none()),
            "exited closing identity remained classifiable by terminal or pid"
        );
        rt.sweep_closing_sessions();
        assert!(!rt.closing_sessions.locked().contains_key(&session_id));
        // Once the sweep has read the empty session (reads are rate limited), nothing of the
        // closed pane is placed any more.
        while roots(&rt).iter().any(
            |root| matches!(&root.origin, Origin::Pane { session, .. } if session == &session_id),
        ) {
            assert!(
                std::time::Instant::now() < deadline,
                "an empty session of a closed pane remained classifiable"
            );
            rt.sweep_closing_sessions();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        *rt.session_end_checkpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    /// A shell leaves a job that ignores the terminal's hangup (as `nohup` does) and then ends,
    /// either by itself with its pane left open, or because the pane is closed. The job stays in
    /// that session's pane, before and after the sweep, until it exits.
    fn a_left_job_stays_in_its_pane_until_it_exits(close: bool) {
        use std::time::{Duration, Instant};
        let dir = crate::test_support::unique_dir("left-job");
        let pidfile = dir.join("job.pid");
        let end = if close { "wait" } else { "exit 0" };
        let script = format!(
            "trap '' HUP; sleep 300 </dev/null >/dev/null 2>&1 & echo $! > '{}'; {end}",
            pidfile.display()
        );
        let rt = Runtime::new();
        // Hold table reads off until checked: before its leftovers are read, the session itself
        // must keep placing them (and a closing one must not be released).
        rt.orphans.locked().read_at = Some(Instant::now() + Duration::from_secs(3600));
        let created = rt
            .call(
                "pane.new",
                serde_json::json!({"argv":["/bin/sh","-c",script]}),
            )
            .unwrap();
        let session_id = created["session"].as_str().unwrap().to_owned();
        let session = rt.session(&session_id).unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        let job = loop {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok())
            {
                break pid;
            }
            assert!(Instant::now() < until, "the job never started");
            std::thread::sleep(Duration::from_millis(10));
        };
        let in_pane = |rt: &Arc<Runtime>| {
            matches!(
                rt.classify_socket_peer(u32::try_from(job).ok()),
                Some(Origin::Pane { ref session, .. }) if session == &session_id
            )
        };
        let tracked = |rt: &Arc<Runtime>| {
            rt.orphans
                .locked()
                .tracked
                .values()
                .any(|o| o.session == session_id)
        };
        assert!(in_pane(&rt));

        if close {
            rt.end_session(&session_id);
        }
        while session.exit_info().is_none() {
            assert!(Instant::now() < until, "the pane shell did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            crate::platform::sys::exists(job),
            "the job did not outlive its shell"
        );
        assert_eq!(
            rt.sessions.locked().contains_key(&session_id),
            !close,
            "an exited shell's pane stays open unless it is closed"
        );
        assert!(in_pane(&rt), "job lost its restriction before the sweep");
        for _ in 0..3 {
            rt.sweep_closing_sessions();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!tracked(&rt));
        assert_eq!(
            rt.closing_sessions.locked().contains_key(&session_id),
            close,
            "a closing session went before its leftovers were read"
        );
        assert!(
            in_pane(&rt),
            "job lost its restriction while its session was unread"
        );
        rt.orphans.locked().read_at = None;
        // Table reads are rate limited, and the supervisor sweeps too.
        while !tracked(&rt) {
            assert!(Instant::now() < until, "the job was never tracked");
            rt.sweep_closing_sessions();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!rt.closing_sessions.locked().contains_key(&session_id));
        assert_eq!(rt.occupied_session_count(), rt.sessions.locked().len());
        assert!(in_pane(&rt), "job lost its restriction after the sweep");

        crate::platform::sys::signal(job, rustix::process::Signal::KILL).unwrap();
        while crate::platform::sys::exists(job) {
            assert!(Instant::now() < until, "the job was not reaped");
            std::thread::sleep(Duration::from_millis(10));
        }
        while tracked(&rt) {
            assert!(Instant::now() < until, "the empty session stayed tracked");
            rt.sweep_closing_sessions();
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = rt.shutdown(Duration::from_secs(1));
        let _ = crate::test_support::remove_own(&dir);
    }

    /// What a session's earlier child left behind is settled per child: a replacement under the
    /// same session id whose child leaves a job is read again.
    #[test]
    fn a_job_left_by_a_replacement_of_an_exited_session_stays_restricted() {
        use std::time::{Duration, Instant};
        let dir = crate::test_support::unique_dir("left-job-resume");
        let pidfile = dir.join("job.pid");
        let rt = Runtime::new();
        let created = rt
            .call(
                "pane.new",
                serde_json::json!({"argv":["/bin/sh","-c","exit 0"]}),
            )
            .unwrap();
        let session_id = created["session"].as_str().unwrap().to_owned();
        let first = rt.session(&session_id).unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while !first.leftovers_settled() {
            assert!(Instant::now() < until, "the first child was never settled");
            rt.sweep_closing_sessions();
            std::thread::sleep(Duration::from_millis(50));
        }
        rt.st.meta.locked().get_mut(&session_id).unwrap().origin = Some("restored");
        let script = format!(
            "trap '' HUP; sleep 300 </dev/null >/dev/null 2>&1 & echo $! > '{}'; exit 0",
            pidfile.display()
        );
        rt.call(
            "session.resume",
            serde_json::json!({"session":session_id,"argv":["/bin/sh","-c",script]}),
        )
        .unwrap();
        let second = rt.session(&session_id).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        let job = loop {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok())
            {
                break pid;
            }
            assert!(Instant::now() < until, "the job never started");
            std::thread::sleep(Duration::from_millis(10));
        };
        while second.exit_info().is_none() {
            assert!(Instant::now() < until, "the second child did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
        let tracked = |rt: &Arc<Runtime>| {
            rt.orphans
                .locked()
                .tracked
                .values()
                .any(|o| o.session == session_id)
        };
        while !tracked(&rt) {
            assert!(
                Instant::now() < until,
                "the second child's job was never tracked"
            );
            rt.sweep_closing_sessions();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(matches!(
            rt.classify_socket_peer(u32::try_from(job).ok()),
            Some(Origin::Pane { ref session, .. }) if session == &session_id
        ));
        crate::platform::sys::signal(job, rustix::process::Signal::KILL).unwrap();
        let _ = rt.shutdown(Duration::from_secs(1));
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn a_job_left_by_a_closed_pane_stays_restricted_until_it_exits() {
        a_left_job_stays_in_its_pane_until_it_exits(true);
    }

    #[test]
    fn a_job_left_by_an_exited_shell_in_an_open_pane_stays_restricted_until_it_exits() {
        a_left_job_stays_in_its_pane_until_it_exits(false);
    }
}
