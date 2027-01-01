//! The compact, owner-only projection of a lead's retained tasks for panel.state.

use super::{task::add_task_state_fields, team::Task, titles::short_title};
use crate::{packs::PackState, runtime::Runtime};
use serde_json::{Value, json};
use std::collections::HashMap;

const MAX_ROWS: usize = 12;

impl Runtime {
    pub(crate) fn add_panel_tasks(&self, activity: &mut Value, agents: &[Value]) {
        if !crate::access::acts_for_person(&crate::access::current())
            || self.pack_state("teamwork") != PackState::On
        {
            return;
        }
        let Some(visible) = activity["agents"].as_array_mut() else {
            return;
        };
        let live: HashMap<_, _> = agents
            .iter()
            .filter_map(|row| Some(((row["agent"].as_str()?, row["session"].as_str()?), row)))
            .collect();
        let mut groups = self.x_team(|team| {
            let grouped = group_tasks(visible, &team.tasks);
            grouped
                .into_iter()
                .map(|(index, mut tasks)| {
                    tasks.sort_unstable_by_key(|&(id, task)| (task.created_ms, id));
                    let count = tasks.len();
                    let done = tasks
                        .iter()
                        .filter(|(_, task)| task.status == "done")
                        .count();
                    let rows: Vec<_> = tasks
                        .into_iter()
                        .take(MAX_ROWS)
                        .map(|(_, task)| {
                            let mut row = json!({"worker": task.child, "status": task.status});
                            let child = live
                                .get(&(task.child.as_str(), task.child_session.as_str()))
                                .copied();
                            let (status, restarted, previous) = task.ext.as_ref().map_or(
                                (task.status.as_str(), false, None),
                                |ext| {
                                    (
                                        Self::task_state_basis(
                                            &task.status,
                                            ext,
                                            super::task_borrowed::settled_handover_reply(task)
                                                .is_some(),
                                            child,
                                        ),
                                        ext.orphaned_at_restart,
                                        ext.status_before_uncertain.as_deref(),
                                    )
                                },
                            );
                            add_task_state_fields(&mut row, status, restarted, previous);
                            let title = task
                                .ext
                                .as_ref()
                                .and_then(|ext| ext.title.as_deref())
                                .unwrap_or(&task.summary);
                            (row, title.to_owned())
                        })
                        .collect();
                    (index, count, done, rows)
                })
                .collect::<Vec<_>>()
        });
        for (index, count, done, rows) in &mut groups {
            let rows: Vec<_> = rows
                .drain(..)
                .map(|(mut row, title)| {
                    row["title"] = json!(
                        short_title(&self.scrub_text(&title)).unwrap_or_else(|| "Task".into())
                    );
                    row
                })
                .collect();
            visible[*index]["owned_tasks"] = json!({"count": count, "done": done, "rows": rows});
        }
    }
}

fn group_tasks<'a>(
    visible: &[Value],
    tasks: &'a HashMap<String, Task>,
) -> HashMap<usize, Vec<(&'a str, &'a Task)>> {
    let owners: HashMap<_, _> = visible
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let name = row["agent"].as_str()?;
            let session = row["session"].as_str().filter(|s| !s.is_empty())?;
            Some(((name, session), index))
        })
        .collect();
    let mut grouped: HashMap<usize, Vec<_>> = HashMap::new();
    for (id, task) in tasks {
        if let Some(index) = owners.get(&(task.parent.as_str(), task.parent_session.as_str())) {
            grouped.entry(*index).or_default().push((id.as_str(), task));
        }
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(parent: &str, session: &str, status: &str, at: u64) -> Task {
        Task {
            parent: parent.into(),
            parent_session: session.into(),
            child: format!("worker-{at}"),
            child_session: format!("session-{at}"),
            depth: 1,
            status: status.into(),
            result: None,
            created_ms: at,
            summary: format!("Task {at}"),
            delivery: "delivered".into(),
            kind: "delegate",
            ext: None,
        }
    }

    #[test]
    fn p10c_panel_tasks_are_bounded_and_belong_to_the_exact_lead() {
        let rt = Runtime::new();
        rt.x_team(|team| {
            for i in 0..15 {
                team.tasks.insert(
                    format!("t{i}"),
                    task("lead", "s1", if i == 0 { "done" } else { "running" }, i),
                );
            }
            team.tasks
                .insert("stale".into(), task("lead", "old", "done", 0));
            team.tasks
                .insert("other".into(), task("other", "s2", "waiting", 0));
        });
        let mut activity = json!({"agents":[
            {"agent":"lead","session":"s1"},{"agent":"other","session":"s2"},
            {"agent":"lead","session":"new"},{"agent":"worker-1","session":"session-1"}
        ]});
        rt.add_panel_tasks(&mut activity, &[]);
        let lead = &activity["agents"][0]["owned_tasks"];
        assert_eq!(lead["count"], 15);
        assert_eq!(lead["done"], 1);
        let rows = lead["rows"].as_array().unwrap();
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(rows[0]["title"], "Task 0");
        assert_eq!(rows[0]["state_word"], "Done");
        assert_eq!(rows[1]["worker"], "worker-1");
        assert_eq!(activity["agents"][1]["owned_tasks"]["count"], 1);
        assert!(activity["agents"][2].get("owned_tasks").is_none());
        assert!(activity["agents"][3].get("owned_tasks").is_none());
    }
}
