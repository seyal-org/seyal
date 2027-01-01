use serde_json::json;

use super::task_state::is_terminal;
use crate::agents::team::Task;
use crate::runtime::Runtime;

impl Runtime {
    pub(in crate::agents) fn set_live_task_status(
        task: &mut Task,
        status: &str,
        why: Option<&str>,
    ) {
        if is_terminal(&task.status)
            || task
                .ext
                .as_ref()
                .is_some_and(|ext| ext.close_pending.is_some())
        {
            return;
        }
        task.status = status.into();
        if let Some(ext) = task.ext.as_mut() {
            if let Some(why) = why {
                ext.close_note = Some(json!({"why": why}));
            }
            if is_terminal(status) {
                ext.failed_turn = None;
                // A borrowed worker has no owned-pane closing steps.
                if task.kind != "task" {
                    ext.finished = true;
                }
            }
        }
    }

    pub(in crate::agents) fn set_status(&self, id: &str, status: &str, why: Option<&str>) {
        self.x_team(|i| {
            if let Some(task) = i.tasks.get_mut(id) {
                Self::set_live_task_status(task, status, why);
            }
        });
        self.persist_task(id);
    }
}
