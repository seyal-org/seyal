//! The task table's own rules: which waits form a cycle, and which finished tasks make room.

use super::task::is_terminal;
use crate::sync::LockExt;

/// A notification-finished task can still own an uncertain writer. Only explicit read intent,
/// not-sent delivery, a verified settled result or a confirmed stop releases the reservation.
pub(crate) fn writer_held(id: &str, t: &super::team::Task) -> bool {
    let Some(ext) = t.ext.as_ref() else {
        return true;
    };
    if ext.close_pending.is_some() {
        return true;
    }
    // An in-process launcher owns cleanup until its exact child is either absent or stopped.
    // This fence takes precedence over a cancellation receipt that already says not_sent.
    if ext.launch_claimed && !ext.access_read {
        return true;
    }
    // A task that was tried again is replaced by its new task, which holds the folder now.
    if ext.retried_as.is_some() && t.status != "deadline" {
        return false;
    }
    if ext.access_read || t.delivery == "not_sent" || ext.writer_held == Some(false) {
        return false;
    }
    if ext.cancel.as_ref().is_some_and(|cancel| {
        cancel["confirmed"] == true
            || cancel["order"].as_array().is_some_and(|order| {
                order.iter().any(|item| {
                    item["agent"] == t.child
                        && item["confirmed"] == true
                        && item["tasks"]
                            .as_array()
                            .is_some_and(|tasks| tasks.iter().any(|task| task == id))
                })
            })
    }) {
        return false;
    }
    if matches!(t.status.as_str(), "done" | "dependency_failed") {
        return false;
    }
    true
}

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
            if who.as_ref().is_some_and(|waiter| waiter.name == agent) {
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
/// full. Live tasks are never dropped.
#[cfg(test)]
pub(crate) fn evict_finished(i: &mut super::team::TeamState) {
    evict_finished_protecting(i, &std::collections::HashSet::new());
}

pub(crate) fn eviction_plan(
    i: &super::team::TeamState,
    additionally_named: &std::collections::HashSet<String>,
) -> Vec<String> {
    eviction_plan_to(i, additionally_named, super::orch::MAX_TASKS * 3 / 4)
}

fn eviction_plan_to(
    i: &super::team::TeamState,
    additionally_named: &std::collections::HashSet<String>,
    minimum_remaining: usize,
) -> Vec<String> {
    if i.tasks.len() < super::orch::MAX_TASKS {
        return Vec::new();
    }
    // What a live task still names (the tasks it waits on, carries results of, or follows up) stays.
    let mut named: std::collections::HashSet<String> = additionally_named.clone();
    named.extend(
        i.tasks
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
            .collect::<std::collections::HashSet<_>>(),
    );
    let mut ended: Vec<(u64, String)> = i
        .tasks
        .iter()
        .filter(|(k, t)| {
            !named.contains(*k)
                && (is_terminal(&t.status)
                    || matches!(t.status.as_str(), "closed" | "parent_closed"))
                && t.ext.as_ref().is_none_or(|e| e.finished)
                && !writer_held(k, t)
        })
        .map(|(k, t)| (t.created_ms, k.clone()))
        .collect();
    ended.sort();
    let drop_n = i
        .tasks
        .len()
        .saturating_sub(minimum_remaining)
        .min(ended.len());
    ended.into_iter().take(drop_n).map(|(_, id)| id).collect()
}

#[cfg(test)]
pub(crate) fn evict_finished_protecting(
    i: &mut super::team::TeamState,
    additionally_named: &std::collections::HashSet<String>,
) {
    for id in eviction_plan(i, additionally_named) {
        i.tasks.remove(&id);
    }
}

pub(crate) fn finish_reservation_eviction(i: &mut super::team::TeamState) {
    let mut incoming = std::collections::HashSet::new();
    if let Some(id) = &i.task_eviction_syncing {
        incoming.insert(id.clone());
    }
    for id in eviction_plan_to(i, &incoming, super::orch::MAX_TASKS * 3 / 4 + 1) {
        i.tasks.remove(&id);
    }
}

/// Reconcile the one over-capacity row that can remain when a task became pinned while its
/// reservation was syncing. Call after a waiter releases its pin and after task-store restore.
/// A live reservation owns the table until its own durable write completes.
pub(crate) fn sweep_overfull(i: &mut super::team::TeamState) {
    if i.task_eviction_syncing.is_some() || i.tasks.len() <= super::orch::MAX_TASKS {
        return;
    }
    for id in eviction_plan_to(i, &std::collections::HashSet::new(), super::orch::MAX_TASKS) {
        i.tasks.remove(&id);
    }
}

impl crate::runtime::Runtime {
    /// The agents below `root`, deepest first (bounded).
    pub(super) fn descendants_deepest_first(
        &self,
        root: &str,
        root_session: &str,
    ) -> Vec<(String, String, String, u64)> {
        let a = self.agents.locked();
        if a.get(root)
            .is_none_or(|agent| agent.session != root_session)
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut stack = vec![(root.to_string(), 0usize)];
        while let Some((n, d)) = stack.pop() {
            for k in a
                .values()
                .filter(|x| x.parent.as_deref() == Some(n.as_str()))
            {
                if out.len() < 64 {
                    out.push((
                        d + 1,
                        (
                            k.name.clone(),
                            k.session.clone(),
                            k.run.id.clone(),
                            k.submission_generation,
                        ),
                    ));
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

    #[test]
    fn a_full_table_keeps_tasks_pinned_by_an_owner_await() {
        let mut i = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..max {
            i.tasks
                .insert(format!("t{n}"), task("done", n as u64, true));
        }
        i.orch.awaiting.push((1, None, vec!["t0".into()]));
        evict_finished(&mut i);
        assert!(
            i.tasks.contains_key("t0"),
            "the owner-wait target stays pinned"
        );
        assert!(!i.tasks.contains_key("t1"), "another ended task is evicted");
    }

    #[test]
    fn an_incoming_dependency_is_protected_by_the_pure_eviction_plan() {
        let mut table = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..max {
            table
                .tasks
                .insert(format!("t{n}"), task("done", n as u64, true));
        }
        let protected = std::collections::HashSet::from(["t0".to_string()]);
        let before = table.tasks.len();
        let victims = eviction_plan(&table, &protected);
        assert_eq!(
            table.tasks.len(),
            before,
            "planning never mutates the table"
        );
        assert!(!victims.contains(&"t0".to_string()));
        evict_finished_protecting(&mut table, &protected);
        assert!(table.tasks.contains_key("t0"));
        assert!(table.tasks.len() < max);
    }

    #[test]
    fn overfull_sweep_waits_for_pins_then_restores_the_hard_bound() {
        let mut table = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..=max {
            table
                .tasks
                .insert(format!("t{n}"), task("done", n as u64, true));
        }
        table
            .orch
            .awaiting
            .push((1, None, (0..=max).map(|n| format!("t{n}")).collect()));
        sweep_overfull(&mut table);
        assert_eq!(table.tasks.len(), max + 1, "pinned history is retained");

        table.orch.awaiting.clear();
        sweep_overfull(&mut table);
        assert_eq!(
            table.tasks.len(),
            max,
            "released pins permit bounded cleanup"
        );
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

    #[test]
    fn notification_completion_does_not_release_an_uncertain_writer() {
        let mut task = task("cancelled", 1, true);
        task.delivery = "delivered".into();
        task.ext.as_mut().unwrap().writer_held = Some(true);
        task.ext.as_mut().unwrap().cancel = Some(serde_json::json!({"confirmed":false}));
        assert!(writer_held("t1", &task));

        task.ext.as_mut().unwrap().cancel = Some(serde_json::json!({"confirmed":true}));
        assert!(!writer_held("t1", &task));

        task.status = "deadline".into();
        task.delivery = "not_sent".into();
        task.ext.as_mut().unwrap().cancel = None;
        assert!(!writer_held("t1", &task));

        task.delivery = "delivered".into();
        task.ext.as_mut().unwrap().writer_held = Some(true);
        task.ext.as_mut().unwrap().cancel = Some(serde_json::json!({
            "order":[{"agent":"c","confirmed":true,"tasks":["t1"]}]
        }));
        assert!(
            !writer_held("t1", &task),
            "the exact task's stop was confirmed"
        );
        assert!(
            writer_held("t2", &task),
            "another task cannot borrow the stop receipt"
        );
    }

    #[test]
    fn a_terminal_but_held_writer_is_never_evicted() {
        let mut table = super::super::team::TeamState::default();
        let max = super::super::orch::MAX_TASKS;
        for n in 0..max {
            table
                .tasks
                .insert(format!("t{n}"), task("done", n as u64, true));
        }
        let mut held = task("cancelled", 0, true);
        held.delivery = "delivered".into();
        held.ext.as_mut().unwrap().writer_held = Some(true);
        held.ext.as_mut().unwrap().cancel = Some(serde_json::json!({"confirmed":false}));
        table.tasks.insert("held".into(), held);
        evict_finished(&mut table);
        assert!(table.tasks.contains_key("held"));
    }

    #[test]
    fn legacy_undelivered_is_held_until_an_exact_stop_receipt_arrives() {
        let mut task = task("undelivered", 1, true);
        task.delivery = "undelivered".into();
        task.child_session = "session-1".into();
        task.ext.as_mut().unwrap().writer_held = None;
        assert!(
            writer_held("t1", &task),
            "legacy delivery errors are ambiguous"
        );

        task.ext.as_mut().unwrap().cancel = Some(serde_json::json!({
            "confirmed": true,
            "session": "session-1",
            "run_id": "run-1",
            "submission": 9
        }));
        assert!(!writer_held("t1", &task), "later exact stop releases it");
    }
}
