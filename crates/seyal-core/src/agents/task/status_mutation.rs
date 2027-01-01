use serde_json::json;

use super::task_state::is_terminal;
use crate::runtime::Runtime;

impl Runtime {
    pub(in crate::agents) fn set_status(&self, id: &str, status: &str, why: Option<&str>) {
        self.x_team(|i| {
            if let Some(t) = i.tasks.get_mut(id)
                && !is_terminal(&t.status)
                && !t
                    .ext
                    .as_ref()
                    .is_some_and(|ext| ext.close_pending.is_some())
            {
                t.status = status.into();
                if let Some(e) = t.ext.as_mut() {
                    if let Some(w) = why {
                        e.close_note = Some(json!({"why": w}));
                    }
                    // A borrowed worker has no owned-pane closing steps. Its watcher can stop
                    // on this transition, so persist both terminal status and eligibility.
                    if t.kind != "task" && is_terminal(status) {
                        e.finished = true;
                    }
                }
            }
        });
        self.persist_task(id);
    }
}
