//! Words for a verified Teamwork dependency or an explicit result wait.

use serde_json::Value;

use crate::agents::task::{MAX_AWAIT_TASKS, is_terminal};
use crate::{runtime::Runtime, sync::LockExt};

impl Runtime {
    pub(super) fn agent_wait_title(&self, view: &Value) -> Option<String> {
        // Assignment metadata can identify siblings outside a scoped caller's view.
        if !crate::access::acts_for_person(&crate::access::current())
            || self.pack_state("teamwork") != crate::packs::PackState::On
        {
            return None;
        }
        let name = view["agent"].as_str()?;
        let session = view["session"].as_str()?;
        let run = view["run_id"].as_str()?;
        let dependencies = self.x_team(|team| {
            let scheduled = team
                .current_assignment(name, session)
                .filter(|(_, task)| task.status == "waiting")
                .and_then(|(_, task)| task.ext.as_ref())
                .filter(|ext| ext.run_id.as_deref() == Some(run));
            let awaited = team
                .orch
                .awaiting
                .iter()
                .filter(|(_, waiter, _)| {
                    waiter
                        .as_ref()
                        .is_some_and(|waiter| waiter.session.as_deref() == Some(session))
                })
                .flat_map(|(_, _, tasks)| tasks);
            let mut ids = std::collections::HashSet::new();
            scheduled
                .into_iter()
                .flat_map(|ext| &ext.after)
                .chain(awaited)
                .filter_map(|id| {
                    let task = team.tasks.get(id)?;
                    let run = task.ext.as_ref().and_then(|ext| ext.run_id.clone());
                    (ids.insert(id) && !is_terminal(&task.status)).then(|| {
                        (
                            id.clone(),
                            task.child.clone(),
                            task.child_session.clone(),
                            run,
                        )
                    })
                })
                .take(MAX_AWAIT_TASKS + 1)
                .collect::<Vec<_>>()
        });
        let count = dependencies.len();
        if count == 0 {
            return None;
        }
        let agents = self.agents.locked();
        let mut names = Vec::new();
        for (id, name, session, run) in dependencies.into_iter().take(MAX_AWAIT_TASKS) {
            let label = if agents.get(&name).is_some_and(|agent| {
                agent.session == session && run.as_deref() == Some(agent.run.id.as_str())
            }) {
                name
            } else {
                format!("task {id}")
            };
            if !names.contains(&label) {
                names.push(label);
            }
        }
        if count > MAX_AWAIT_TASKS {
            names.push("more tasks".into());
        }
        Some(format!("Waiting for {}", names.join(", ")))
    }
}
