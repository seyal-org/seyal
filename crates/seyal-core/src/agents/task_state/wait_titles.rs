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
        let mut dependencies = self.x_team(|team| {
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
                    let run = task.ext.as_ref()?.run_id.as_ref()?;
                    (ids.insert(id) && !is_terminal(&task.status))
                        .then(|| (task.child.clone(), task.child_session.clone(), run.clone()))
                })
                .take(MAX_AWAIT_TASKS + 1)
                .collect::<Vec<_>>()
        });
        match dependencies.len() {
            0 => None,
            1 => {
                let (child, session, run) = dependencies.pop()?;
                let visible = self
                    .agents
                    .locked()
                    .get(&child)
                    .is_some_and(|agent| agent.session == session && agent.run.id == run);
                let label = format!("Waiting for {child}");
                Some(if visible && label.chars().count() <= 32 {
                    label
                } else {
                    "Waiting for 1 task".into()
                })
            }
            n if n > MAX_AWAIT_TASKS => Some("Waiting for tasks".into()),
            n => Some(format!("Waiting for {n} tasks")),
        }
    }
}
