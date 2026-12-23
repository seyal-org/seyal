//! What the task driver does for a handover or a delegation, and how a turn that settled with no
//! report becomes an inferred result.
//!
//! A handover's or delegation's statuses and result handling stay what they were (the receiver
//! mails its result back; `result_ready` and `closed` are theirs), so the driver here only
//! watches; it never completes or closes them.

use std::sync::Arc;

use serde_json::Value;

use super::{now_ms, task::Inferred};
use crate::runtime::Runtime;
use crate::sync::LockExt;

impl Runtime {
    /// One look at a handover or delegation. Returns true when there is nothing left to watch.
    pub(super) fn tick_borrowed(self: &Arc<Self>, id: &str) -> bool {
        let Some((status, child, session, ext)) = self.x_inner(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.status.clone(),
                    t.child.clone(),
                    t.child_session.clone(),
                    t.ext.clone().unwrap_or_default(),
                )
            })
        }) else {
            return true;
        };
        if super::task::is_terminal(&status)
            || matches!(status.as_str(), "closed" | "parent_closed")
        {
            return true;
        }
        if status == "running"
            && ext.inferred.is_none()
            && let Ok((view, _)) = self.x_state_in_session(&child, Some(&session))
        {
            self.note_inferred(id, &child, &session, &ext, &view);
        }
        false
    }

    /// True when the task's turn settled without a report and the system inferred a result.
    pub(super) fn has_inferred(&self, id: &str) -> bool {
        self.x_inner(|i| {
            i.tasks.get(id).is_some_and(|t| {
                t.result.is_none() && t.ext.as_ref().is_some_and(|e| e.inferred.is_some())
            })
        })
    }

    /// When the child's turn for this task settled and no report came, records what the system
    /// saw as an inferred result (never the task's reported result) and returns it. The turn is
    /// the one the task's text went in under: if another prompt was submitted since, nothing is
    /// inferred, so a later turn's screen is never read as this task's answer.
    pub(super) fn note_inferred(
        self: &Arc<Self>,
        id: &str,
        child: &str,
        session: &str,
        ext: &super::task::TaskExt,
        view: &Value,
    ) -> Option<Inferred> {
        if let Some(x) = &ext.inferred {
            return Some(x.clone());
        }
        let generation = ext.submission?;
        if view["submission_settled"] != true
            || !super::ready(view)
            || view["submission"]["generation"].as_u64() != Some(generation)
            || self.x_inner(|i| i.tasks.get(id).is_none_or(|t| t.result.is_some()))
        {
            return None;
        }
        let (text, source) = self.settled_evidence(child, session, generation, view);
        let found = Inferred {
            text: super::task::bounded(&text),
            source,
            at_ms: now_ms(),
        };
        self.x_inner(|i| {
            if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                e.inferred.get_or_insert_with(|| found.clone());
            }
        });
        self.persist_task(id);
        Some(found)
    }

    /// The best evidence of a settled turn, in this order: the agent's own end-of-turn reply
    /// (hook), the transcript, the screen.
    fn settled_evidence(
        &self,
        child: &str,
        session: &str,
        generation: u64,
        view: &Value,
    ) -> (String, &'static str) {
        let (reply, named, kind) = {
            let agents = self.agents.locked();
            match agents
                .get(child)
                .filter(|a| a.session == session && a.submission_generation == generation)
            {
                Some(a) => (
                    a.submission_report.as_ref().and_then(|r| r.reply.clone()),
                    a.transcript.clone(),
                    a.kind.clone(),
                ),
                None => (None, None, String::new()),
            }
        };
        if let Some(r) = reply.filter(|r| !r.trim().is_empty()) {
            return (r, "hook");
        }
        if let Some(named) = named
            && let Some(profile) = self.x_inner(|i| {
                i.manifest
                    .active
                    .kind(&kind)
                    .and_then(|k| k.transcript.clone())
            })
        {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            if let Ok(x) = super::transcript::read(
                &named.path,
                &profile,
                home.as_deref(),
                1,
                &self.redactions(),
            ) && let Some(last) = x.entries.last().filter(|t| !t.trim().is_empty())
            {
                return (last.clone(), "transcript");
            }
        }
        let text = view["text"].as_str().unwrap_or("");
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        (tail[tail.len().saturating_sub(40)..].join("\n"), "screen")
    }
}
