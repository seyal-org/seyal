//! The task table's own rules: which waits form a cycle, and which finished tasks make room.

use super::task::is_terminal;
use crate::sync::LockExt;

/// The first cycle that `waiter` awaiting `tasks` would close: who waits on whom through the
/// agents that run those tasks. An agent waits on the agent of each task it awaits, and an agent
/// holding a task that is waiting on others (`after`) waits on the agents of those.
pub(crate) fn cycle_in(
    i: &super::team::TeamState,
    waiter: &str,
    tasks: &[String],
) -> Option<Vec<String>> {
    let child_of = |t: &str| {
        i.tasks
            .get(t)
            .filter(|x| !is_terminal(&x.status) && !x.child.is_empty())
            .map(|x| x.child.clone())
    };
    let mut stack: Vec<(String, Vec<String>)> = tasks
        .iter()
        .filter_map(|t| child_of(t))
        .map(|c| (c.clone(), vec![waiter.to_string(), c]))
        .collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((agent, path)) = stack.pop() {
        if agent == waiter {
            return Some(path);
        }
        if !seen.insert(agent.clone()) {
            continue;
        }
        let mut next: Vec<String> = vec![];
        for (_, who, awaited) in &i.orch.awaiting {
            if *who == agent {
                next.extend(awaited.iter().filter_map(|t| child_of(t)));
            }
        }
        for t in i
            .tasks
            .values()
            .filter(|t| t.child == agent && !is_terminal(&t.status))
        {
            if let Some(e) = &t.ext {
                next.extend(e.after.iter().filter_map(|d| child_of(d)));
            }
        }
        for c in next {
            let mut np = path.clone();
            np.push(c.clone());
            stack.push((c, np));
        }
    }
    None
}

/// Makes room: forgets the oldest ended tasks (whose closing steps are done) once the table is
/// full. Live tasks are never dropped, nor a result its living parent has neither been told of
/// nor read.
pub(crate) fn evict_finished(i: &mut super::team::TeamState) {
    evict_keeping(i, &[]);
}

/// `evict_finished`, also keeping `held`: tasks a call being placed is about to name.
pub(super) fn evict_keeping(i: &mut super::team::TeamState, held: &[&String]) {
    if i.tasks.len() < super::orch::MAX_TASKS {
        return;
    }
    // What a live task still names (the tasks it waits on, carries results of, or follows up) stays.
    let named: std::collections::HashSet<String> = i
        .tasks
        .values()
        .filter(|t| {
            !is_terminal(&t.status) && !matches!(t.status.as_str(), "closed" | "parent_closed")
        })
        .filter_map(|t| t.ext.as_ref())
        .flat_map(|e| {
            e.after
                .iter()
                .chain(e.results.iter())
                .chain(e.thread.iter())
                .cloned()
                .collect::<Vec<_>>()
        })
        // And what a caller is awaiting right now: its short await calls loop on these ids.
        .chain(
            i.orch
                .awaiting
                .iter()
                .flat_map(|(_, _, ids)| ids.iter().cloned()),
        )
        .collect();
    let mut ended: Vec<(u64, String)> = i
        .tasks
        .iter()
        .filter(|(k, t)| {
            !named.contains(*k)
                && !held.contains(k)
                && !i.unread_results.contains(*k)
                && (is_terminal(&t.status)
                    || matches!(
                        t.status.as_str(),
                        "closed" | "parent_closed" | "result_ready"
                    ))
                && t.ext.as_ref().is_none_or(|e| e.finished)
        })
        .map(|(k, t)| (t.created_ms, k.clone()))
        .collect();
    ended.sort();
    let drop_n = (i.tasks.len() - super::orch::MAX_TASKS * 3 / 4).min(ended.len());
    for (_, k) in ended.into_iter().take(drop_n) {
        i.tasks.remove(&k);
    }
}

impl crate::runtime::Runtime {
    /// The agents below `root`, deepest first (bounded).
    pub(super) fn descendants_deepest_first(&self, root: &str) -> Vec<String> {
        let a = self.agents.locked();
        let mut out: Vec<(usize, String)> = vec![];
        let mut stack = vec![(root.to_string(), 0usize)];
        while let Some((n, d)) = stack.pop() {
            for k in a
                .values()
                .filter(|x| x.parent.as_deref() == Some(n.as_str()))
            {
                if out.len() < 64 {
                    out.push((d + 1, k.name.clone()));
                    stack.push((k.name.clone(), d + 1));
                }
            }
        }
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        out.into_iter().map(|x| x.1).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{task::TaskExt, team::Task};
    use super::*;

    fn task(status: &str, created: u64, finished: bool) -> Task {
        Task {
            parent: "p".into(),
            child: "c".into(),
            parent_session: String::new(),
            child_session: String::new(),
            depth: 1,
            status: status.into(),
            result: None,
            created_ms: created,
            summary: String::new(),
            delivery: String::new(),
            kind: "task",
            ext: Some(Box::new(TaskExt {
                finished,
                ..Default::default()
            })),
        }
    }

    #[test]
    fn a_full_table_forgets_the_oldest_finished_tasks_and_never_a_live_one() {
        let mut i = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..max {
            // Every fourth task is still running; the rest ended and have had their closing steps.
            let status = if n % 4 == 0 { "running" } else { "done" };
            i.tasks
                .insert(format!("t{n}"), task(status, n as u64, true));
        }
        i.tasks.insert("unfinished".into(), task("done", 0, false));
        evict_finished(&mut i);
        assert!(i.tasks.len() < max, "room was made: {}", i.tasks.len());
        assert!(
            i.tasks.contains_key("t0") && i.tasks.contains_key("t4"),
            "live tasks stay"
        );
        assert!(
            i.tasks.contains_key("unfinished"),
            "a task whose closing steps are pending stays"
        );
        assert!(
            !i.tasks.contains_key("t1"),
            "the oldest ended one went first"
        );
    }

    /// A handover/delegation never runs `finish_task`; `tick_borrowed` marks it finished once it
    /// reaches `result_ready`/closed, and then the full table must be able to reclaim it (otherwise
    /// the 256 slots fill until restart). One not yet marked finished stays.
    #[test]
    fn a_finished_result_ready_task_is_reclaimed_but_an_unfinished_one_stays() {
        let mut i = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..max {
            i.tasks
                .insert(format!("h{n}"), task("result_ready", n as u64, true));
        }
        i.tasks
            .insert("pending".into(), task("result_ready", 0, false));
        evict_finished(&mut i);
        assert!(i.tasks.len() < max, "room was made: {}", i.tasks.len());
        assert!(
            i.tasks.contains_key("pending"),
            "a result_ready task whose closing step is pending stays"
        );
        assert!(
            !i.tasks.contains_key("h1"),
            "the oldest finished result_ready one was reclaimed"
        );
    }

    /// A result whose notice did not reach the parent is kept until it is read, and the table
    /// still takes new tasks: everything else makes the room.
    #[test]
    fn a_result_the_parent_has_not_had_is_kept_until_it_is_read() {
        let mut i = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..max {
            i.tasks
                .insert(format!("h{n}"), task("result_ready", n as u64, true));
        }
        i.unread_results.insert("h0".into());
        evict_finished(&mut i);
        assert!(i.tasks.len() < max && i.tasks.contains_key("h0"));
        assert!(!i.tasks.contains_key("h1"));
        // Read: it is an ordinary ended task again, and the oldest.
        i.unread_results.remove("h0");
        for n in max..2 * max {
            if i.tasks.len() < max {
                i.tasks
                    .insert(format!("h{n}"), task("result_ready", n as u64, true));
            }
        }
        evict_finished(&mut i);
        assert!(!i.tasks.contains_key("h0"));
    }

    #[test]
    fn making_room_for_a_task_keeps_what_it_is_about_to_name() {
        let mut i = super::super::team::TeamState::default();
        for n in 0..super::super::orch::MAX_TASKS {
            i.tasks
                .insert(format!("t{n}"), task("done", n as u64, true));
        }
        evict_keeping(&mut i, &[&"t0".to_string()]);
        assert!(i.tasks.contains_key("t0") && !i.tasks.contains_key("t1"));
    }

    #[test]
    fn a_cancel_by_the_agent_is_marked_and_closing_confirms_it() {
        let mut i = super::super::team::TeamState::default();
        let mut t = task("running", 0, false);
        t.child_session = "s".into();
        i.tasks.insert("t1".into(), t);
        i.agent_cancelled("s", "t1", false);
        let t = &i.tasks["t1"];
        assert_eq!(t.status, "cancel_requested");
        assert!(t.ext.as_ref().is_some_and(|e| e.cancel.is_some()));
        i.agent_closed("c", "s");
        assert_eq!(i.tasks["t1"].status, "cancelled");
    }

    #[test]
    fn only_the_listed_statuses_end_a_task() {
        for s in [
            "done",
            "orphaned",
            "cancelled",
            "deadline",
            "dependency_failed",
            "undelivered",
        ] {
            assert!(is_terminal(s), "{s}");
        }
        for s in [
            "waiting",
            "queued",
            "running",
            "blocked",
            "cancel_requested",
            "result_ready",
            "reserving",
        ] {
            assert!(!is_terminal(s), "{s}");
        }
    }
}
