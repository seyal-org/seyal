use super::*;

impl Runtime {
    /// Settles a completed child through the verification module's deadline and cancellation gate.
    pub(in crate::agents) fn complete(self: &Arc<Self>, id: &str, status: &str, source: &str) {
        self.discard_task_screen_reply(id);
        self.complete_task(id, status, source);
    }

    pub(in crate::agents) fn discard_task_screen_reply(&self, id: &str) {
        let pending = self.x_team(|i| {
            i.tasks.get(id).and_then(|t| {
                t.ext
                    .as_ref()
                    .and_then(|e| e.submission.map(|g| (t.child_session.clone(), g)))
            })
        });
        if let Some((session, generation)) = pending {
            self.discard_screen_reply(&session, Some(generation));
        }
    }

    /// True when the task was cancelled or ended, or its deadline has passed.
    pub(in crate::agents) fn task_stopped(&self, id: &str) -> bool {
        self.x_team(|i| {
            i.tasks.get(id).is_none_or(|t| {
                is_terminal(&t.status)
                    || t.ext
                        .as_ref()
                        .is_some_and(|ext| ext.close_pending.is_some())
                    || t.status == "cancel_requested"
                    || t.ext
                        .as_ref()
                        .and_then(|e| e.deadline_ms)
                        .is_some_and(|d| now_ms() >= d)
            })
        })
    }

    /// Closing steps once a task has ended: the optional clean close, the wake notice and the
    /// event. Runs once. Returns true when the driver may stop.
    pub(super) fn finish_task(self: &Arc<Self>, id: &str) -> bool {
        self.discard_task_screen_reply(id);
        let Some(snapshot) = self.x_team(|i| {
            i.tasks.get_mut(id).map(|t| {
                let e = t.ext.get_or_insert_with(Default::default);
                if e.finished || e.close_pending.is_some() {
                    return None;
                }
                e.finished = true;
                Some((
                    t.status.clone(),
                    t.child.clone(),
                    t.child_session.clone(),
                    t.parent.clone(),
                    t.parent_session.clone(),
                    e.clone(),
                ))
            })
        }) else {
            return true;
        };
        let Some((status, child, child_session, parent, parent_session, ext)) = snapshot else {
            return true;
        };
        if status == "done" && ext.close == "when_clean" {
            let note = self.close_when_clean(id, &child, &child_session, &ext);
            self.x_team(|i| {
                if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                    e.close_note = Some(note);
                }
            });
        }
        self.persist_task(id);
        self.emit(
            "agent.task_finished",
            json!({"task": id, "status": status, "agent": child}),
        );
        // Metadata only, only to an orchestrator that is an agent, never while it awaits this
        // very task (it is about to be told), and the delivery waits for idle and no typing.
        let awaited = self.x_team(|i| {
            i.orch.awaiting.iter().any(|(_, who, ts)| {
                who.as_ref().is_some_and(|waiter| {
                    waiter.session.as_deref() == Some(parent_session.as_str())
                }) && ts.iter().any(|t| t == id)
            })
        });
        if ext.wake
            && !awaited
            && !parent_session.is_empty()
            && self
                .agents
                .locked()
                .get(&parent)
                .is_some_and(|a| a.session == parent_session)
        {
            let line = format!(
                "Seyal: task {id} ended ({status}). Read it with agent.await {{\"tasks\":[\"{id}\"]}}. This notice carries no result text."
            );
            self.deliver_when_ready(&parent, &parent_session, &line, None, 120);
        }
        true
    }
}
