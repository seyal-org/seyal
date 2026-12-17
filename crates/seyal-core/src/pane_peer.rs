//! Where a socket client runs (consent hardening): inside a Seyal pane, inside a managed job, or
//! somewhere else. A program in a pane can unset its pane's token and connect as an unrestricted
//! same-user client, so the connection itself is classified: the peer's process id (from the
//! operating system, see `peer::peer_pid_of`) is walked up its parents, and a process also counts
//! as inside a pane when it holds that pane's terminal as its controlling terminal or leads a
//! process group the pane's shell started. Anything inside is capped at what a pane token may do,
//! whatever token or environment it presents. See `docs/design/consent-hardening.md` for what this
//! does and does not protect (a program that left the tree on purpose is not recognised).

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
}

impl Origin {
    /// The scopes this origin may ever hold: a pane token's own (read and input), a job's only
    /// read. A token can only narrow these further.
    pub(crate) fn scopes(&self) -> Vec<String> {
        match self {
            Origin::Pane { .. } => vec!["read".into(), "input".into()],
            Origin::Job => vec!["read".into()],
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

/// A fresh read of the process table (never the cached one: a program started a moment ago is
/// exactly the one to place). None when `ps` is missing or fails.
fn table() -> Option<Vec<Row>> {
    let o = crate::childenv::run_bounded(
        &["ps", "-A", "-o", "pid=,ppid=,pgid=,tty="],
        None,
        PS_TIMEOUT,
        8 << 20,
    )
    .filter(|o| !o.timed_out && o.code == Some(0))?;
    Some(parse(&o.out))
}

/// One root of the walk: a program Core started and what it holds.
struct Root {
    origin: Origin,
    pid: i32,
    tty: Option<String>,
}

fn same_tty(a: &str, b: &str) -> bool {
    !matches!(a, "?" | "??" | "-") && a == b
}

/// Places `peer` (a process id from the operating system). `None` when it is outside every pane
/// and job, or when it cannot be told (no process table): an unknown client is served as before,
/// never refused, so the owner's own terminal and the window app are not locked out by a failed
/// `ps`.
pub(crate) fn classify(rt: &Arc<Runtime>, peer: u32) -> Option<Origin> {
    let peer = i32::try_from(peer).ok()?;
    if peer as u32 == std::process::id() {
        return None;
    }
    let mut roots: Vec<Root> = vec![];
    let sessions: Vec<(String, Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .map(|(id, s)| (id.clone(), s.clone()))
        .collect();
    if !sessions.is_empty() {
        let panes: Vec<(String, String)> = rt
            .model
            .locked()
            .panes
            .iter()
            .map(|p| (p.session.clone(), p.id.clone()))
            .collect();
        for (sid, s) in sessions {
            let (child, tty) = s.process_identity();
            let origin = Origin::Pane {
                pane: panes.iter().find(|p| p.0 == sid).map(|p| p.1.clone()),
                session: sid,
            };
            // A pid of an exited shell may be someone else's now: only a live one is a root.
            let alive = child.filter(|_| s.exit_info().is_none());
            if alive.is_some() || tty.is_some() {
                roots.push(Root {
                    origin,
                    pid: alive.map_or(-1, |c| c as i32),
                    tty,
                });
            }
        }
    }
    let job_roots: Vec<i32> = rt
        .jobs
        .locked()
        .map
        .values()
        .filter_map(|j| {
            let g = j.0.locked();
            (g.finished.is_none() && g.pid > 0).then_some(g.pid)
        })
        .collect();
    roots.extend(job_roots.into_iter().map(|pid| Root {
        origin: Origin::Job,
        pid,
        tty: None,
    }));
    if roots.is_empty() {
        return None;
    }
    let rows = table()?;
    place(&rows, &roots, peer)
}

fn place(rows: &[Row], roots: &[Root], peer: i32) -> Option<Origin> {
    let by_pid: std::collections::HashMap<i32, &Row> = rows.iter().map(|r| (r.pid, r)).collect();
    let mut cur = peer;
    for _ in 0..MAX_DEPTH {
        let row = by_pid.get(&cur)?;
        for r in roots {
            let by_tree = r.pid > 0 && (row.pid == r.pid || row.pgid == r.pid);
            let by_tty = r.tty.as_deref().is_some_and(|t| same_tty(&row.tty, t));
            if by_tree || by_tty {
                return Some(r.origin.clone());
            }
        }
        if row.ppid <= 1 || row.ppid == cur {
            return None;
        }
        cur = row.ppid;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Row> {
        parse(text)
    }

    fn pane(pid: i32, tty: Option<&str>) -> Root {
        Root {
            origin: Origin::Pane {
                session: "s1".into(),
                pane: Some("p1".into()),
            },
            pid,
            tty: tty.map(str::to_owned),
        }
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
    fn a_parent_loop_or_missing_row_ends_the_walk() {
        let t = rows("10 20 10 ??\n20 10 20 ??\n");
        assert!(place(&t, &[pane(5, None)], 10).is_none());
        assert!(place(&t, &[pane(5, None)], 99).is_none());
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
}
