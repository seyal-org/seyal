//! Claims and supervises the launch phase for an admitted task.

use std::sync::Arc;

use crate::runtime::Runtime;

impl Runtime {
    /// Claim the effect boundary without hiding the reservation from writer and fanout limits.
    /// Cancellation and suspension use the same Teamwork lock, so exactly one wins this race.
    pub(super) fn claim_task_launch(&self, id: &str) -> bool {
        self.x_team(|team| {
            let Some(task) = team.tasks.get_mut(id) else {
                return false;
            };
            if task.status != "reserving"
                || task.ext.as_ref().is_none_or(|ext| ext.launch_claimed)
            {
                return false;
            }
            let Some(ext) = task.ext.as_mut() else {
                return false;
            };
            ext.launch_claimed = true;
            true
        })
    }

    pub(super) fn task_launch_active(&self, id: &str) -> bool {
        self.x_team(|team| {
            team.tasks.get(id).is_some_and(|task| {
                task.status == "reserving"
                    && task.ext.as_ref().is_some_and(|ext| ext.launch_claimed)
            })
        })
    }

    pub(super) fn task_active_after_launch(&self, id: &str) -> bool {
        self.x_team(|team| {
            team.tasks.get(id).is_some_and(|task| {
                matches!(task.status.as_str(), "queued" | "waiting" | "running")
            })
        })
    }

    pub(super) fn spawn_task_driver(self: &Arc<Self>, id: String, results: Vec<String>) {
        let weak = Arc::downgrade(self);
        self.life.spawn("seyal-task", move |life| {
            loop {
                let Some(rt) = weak.upgrade() else { return };
                if let Ok(admission) = life.admit() {
                    let _scope = admission.enter();
                    if rt.tick_task(&id, &results) {
                        return;
                    }
                }
                drop(rt);
                if !life.sleep(std::time::Duration::from_millis(250)) {
                    return;
                }
            }
        });
    }
}
