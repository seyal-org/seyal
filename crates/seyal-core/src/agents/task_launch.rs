//! Claims and supervises the launch phase for an admitted task.

use std::sync::Arc;

use serde_json::json;

use super::task::is_terminal;
use crate::runtime::Runtime;

impl Runtime {
    /// Claim the effect boundary without hiding the reservation from writer and fanout limits.
    /// Cancellation and suspension use the same Teamwork lock, so exactly one wins this race.
    pub(super) fn claim_task_launch(&self, id: &str) -> bool {
        self.x_team(|team| {
            let Some(task) = team.tasks.get_mut(id) else {
                return false;
            };
            if task.status != "reserving" || task.ext.as_ref().is_none_or(|ext| ext.launch_claimed)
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

    /// A cancellation during launch remains held until the launcher proves no child survived.
    pub(super) fn settle_cancelled_launch(&self, id: &str) -> bool {
        let prior = self.x_team(|team| {
            let task = team
                .tasks
                .get_mut(id)
                .filter(|task| task.status == "cancelled")?;
            let prior = task.ext.as_ref().map(|ext| {
                (
                    task.delivery.clone(),
                    ext.admission_pending,
                    ext.writer_held,
                    ext.cancel.clone(),
                )
            })?;
            task.delivery = "not_sent".into();
            if let Some(ext) = task.ext.as_mut() {
                ext.admission_pending = false;
                ext.writer_held = Some(false);
                if let Some(cancel) = ext.cancel.as_mut() {
                    cancel["confirmed"] = serde_json::Value::Bool(true);
                    cancel["why"] =
                        serde_json::Value::String("launch cleanup was confirmed".into());
                }
            }
            Some(prior)
        });
        let Some((delivery, admission_pending, writer_held, cancel)) = prior else {
            return false;
        };
        if self.persist_task_checked(id).is_ok() {
            self.x_team(|team| {
                if let Some(task) = team
                    .tasks
                    .get_mut(id)
                    .filter(|task| task.status == "cancelled")
                    && let Some(ext) = task.ext.as_mut()
                    && ext.writer_held == Some(false)
                {
                    // The release is now durable; retiring the volatile fence publishes it.
                    ext.launch_claimed = false;
                }
            });
            return true;
        }
        self.x_team(|team| {
            if let Some(task) = team
                .tasks
                .get_mut(id)
                .filter(|task| task.status == "cancelled")
                && let Some(ext) = task.ext.as_mut()
                && !ext.admission_pending
                && ext.writer_held == Some(false)
            {
                task.delivery = delivery;
                ext.admission_pending = admission_pending;
                ext.writer_held = writer_held;
                ext.launch_claimed = true;
                ext.cancel = cancel;
            }
        });
        false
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

    pub(super) fn suspend_task(&self, id: &str) {
        self.discard_task_screen_reply(id);
        let changed = self.x_team(|i| {
            let Some(t) = i.tasks.get_mut(id) else { return false };
            if is_terminal(&t.status) || matches!(t.status.as_str(), "closed" | "parent_closed") {
                return false;
            }
            if matches!(t.delivery.as_str(), "queued" | "waiting" | "none" | "reserving") {
                t.delivery = "not_sent".into();
                if let Some(e) = t.ext.as_mut() {
                    e.writer_held = Some(false);
                }
            }
            t.status = "suspended".into();
            if let Some(e) = t.ext.as_mut() {
                e.finished = false;
                e.close_note = Some(json!({"why": "Teamwork was switched off. Existing worker effects were left alone; delivery will not resume automatically. Re-enable Teamwork and submit an explicit follow-up with thread, or reconcile the worker manually."}));
            }
            true
        });
        if changed {
            self.persist_task(id);
            self.emit(
                "agent.task_suspended",
                json!({"task": id, "reason": "teamwork_off"}),
            );
        }
    }

    /// The handover worker calls this only at its guarded pre-send boundary.
    pub(super) fn suspend_task_not_sent(&self, id: &str) {
        self.discard_task_screen_reply(id);
        let changed = self.x_team(|i| {
            let Some(t) = i.tasks.get_mut(id) else { return false };
            if t.status != "running" || t.delivery != "delivering" {
                return false;
            }
            t.status = "suspended".into();
            t.delivery = "not_sent".into();
            if let Some(e) = t.ext.as_mut() {
                e.writer_held = Some(false);
                e.finished = false;
                e.close_note = Some(json!({"why":"Teamwork was switched off before delivery. No prompt was sent; submit an explicit follow-up after re-enabling."}));
            }
            true
        });
        if changed {
            self.persist_task(id);
        }
    }
}
