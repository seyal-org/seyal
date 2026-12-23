//! Work-store rules that sit beside the `work` module: decisions on work records, artifact retention,
//! manual review decisions and the human-set stage policy. Pure state like the rest of the
//! store: callers pass the time and the observed tree fingerprint in.

use crate::work::{
    Decision, Draft, MAX_LINKS, R, Record, Review, ReviewLink, Stage, Store, clip, fail, find, text,
};

const MAX_REVIEW_LINKS: usize = 32;
const LOCKABLE: [&str; 6] = ["plan", "doing", "verify", "review", "shipped", "todo"];

impl Store {
    /// Record a decision taken on a work record. Append-only: decisions are never edited.
    pub fn work_decide(
        &mut self,
        id: &str,
        actor: &str,
        decision: &str,
        rationale: Option<&str>,
        now: u64,
    ) -> R<Record> {
        text("actor", actor, 256)?;
        text("decision", decision, 1024)?;
        let r = find(&mut self.records, id, |r| &r.id, "work record")?;
        if r.status == "archived" {
            return fail("conflict", "record is archived");
        }
        if r.links.decisions.len() >= MAX_LINKS {
            return fail("busy", "too many decisions on this record");
        }
        r.links.decisions.push(Decision {
            at_ms: now,
            actor: actor.into(),
            text: decision.into(),
            rationale: rationale.map(clip),
        });
        r.updated_ms = now;
        Ok(r.clone())
    }

    /// Remove registrations whose retention has passed. The files are never touched.
    pub fn artifact_prune(&mut self, now: u64) -> usize {
        let n = self.artifacts.len();
        self.artifacts
            .retain(|a| a.expires_ms.is_none_or(|e| e > now));
        n - self.artifacts.len()
    }

    /// Set or clear (None) an artifact's retention, measured from `now`.
    pub fn artifact_retain(&mut self, id: &str, retain_ms: Option<u64>, now: u64) -> R<()> {
        let a = find(&mut self.artifacts, id, |a| &a.id, "artifact")?;
        a.expires_ms = retain_ms.map(|r| now.saturating_add(r));
        Ok(())
    }

    // ---- review

    /// Record a manual review decision for the tree whose fingerprint is `fingerprint`.
    /// Approval is a record, never a merge: nothing here or elsewhere merges on approval.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per stored field; a parameter struct would only restate them"
    )]
    pub fn review_decide(
        &mut self,
        id: &str,
        decision: &str,
        actor: &str,
        note: Option<String>,
        revision: String,
        fingerprint: String,
        now: u64,
    ) -> R<crate::work::Task> {
        text("actor", actor, 256)?;
        if !matches!(decision, "approved" | "changes_requested") {
            return fail(
                "invalid_params",
                "decision is approved or changes_requested",
            );
        }
        let t = self.task_mut(id)?;
        if t.stage != Stage::Review {
            return fail("conflict", "a review decision needs stage review");
        }
        if t.live_claim_holder(now).is_some_and(|h| h == actor) && decision == "approved" {
            return fail(
                "denied",
                "the holder of a task cannot approve their own work",
            );
        }
        t.review = Some(Review {
            decision: decision.into(),
            actor: actor.into(),
            note: note.map(|n| clip(&n)),
            revision,
            fingerprint,
            at_ms: now,
        });
        if decision == "changes_requested" {
            t.stage = Stage::Doing;
        }
        t.touch(now, actor, format!("review {decision}"));
        Ok(t.clone())
    }

    /// Is there an approved review made on exactly this tree?
    pub fn review_fresh(&self, id: &str, fingerprint: &str) -> bool {
        self.task(id).ok().is_some_and(|t| {
            t.review
                .as_ref()
                .is_some_and(|r| r.decision == "approved" && r.fingerprint == fingerprint)
        })
    }

    /// The task, and whether this added the link.
    pub fn review_link(
        &mut self,
        id: &str,
        kind: &str,
        target: &str,
        note: Option<String>,
        now: u64,
    ) -> R<(crate::work::Task, bool)> {
        if !matches!(kind, "artifact" | "test") {
            return fail("invalid_params", "kind is artifact or test");
        }
        text("ref", target, 1024)?;
        if kind == "artifact" && !self.artifacts.iter().any(|a| a.id == target) {
            return fail("not_found", format!("no artifact {target}"));
        }
        let t = self.task_mut(id)?;
        let new = !t
            .review_links
            .iter()
            .any(|l| l.kind == kind && l.target == target);
        if new {
            if t.review_links.len() >= MAX_REVIEW_LINKS {
                return fail("quota", "too many review links on this task");
            }
            t.review_links.push(ReviewLink {
                kind: kind.into(),
                target: target.into(),
                note: note.map(|n| clip(&n)),
                at_ms: now,
            });
            t.touch(now, "reviewer", format!("review link {kind} {target}"));
        }
        Ok((t.clone(), new))
    }

    // ---- drafts and board

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per stored field; a parameter struct would only restate them"
    )]
    pub fn draft_save(
        &mut self,
        key: &str,
        title: &str,
        prompt: &str,
        repo: Option<String>,
        host: Option<String>,
        attachments: Vec<String>,
        now: u64,
    ) -> R<Draft> {
        if key.is_empty()
            || key.len() > 64
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return fail("invalid_params", "key: 1-64 letters, digits, - or _");
        }
        // A draft may be unfinished: only the size is checked, not that a title exists.
        if title.len() > 256 || prompt.len() > crate::work::MAX_TEXT {
            return fail("invalid_params", "title over 256 bytes or prompt too large");
        }
        if attachments.len() > 64 || attachments.iter().any(|h| self.attachment_meta(h).is_err()) {
            return fail("not_found", "an attachment is unknown (put it first)");
        }
        if !self.drafts.contains_key(key) && self.drafts.len() >= 32 {
            return fail("busy", "too many drafts; discard some");
        }
        let d = Draft {
            title: title.into(),
            prompt: prompt.into(),
            repo,
            host,
            attachments,
            updated_ms: now,
        };
        self.drafts.insert(key.into(), d.clone());
        Ok(d)
    }

    /// Board columns in stage order, each card newest first.
    pub fn board(&self, work: Option<&str>, now: u64) -> serde_json::Value {
        use serde_json::json;
        let stages = [
            Stage::Todo,
            Stage::Plan,
            Stage::Doing,
            Stage::Verify,
            Stage::Review,
            Stage::Shipped,
            Stage::Done,
        ];
        let cols: Vec<_> = stages
            .iter()
            .map(|s| {
                let mut cards: Vec<&crate::work::Task> = self
                    .tasks
                    .iter()
                    .filter(|t| t.stage == *s && work.is_none_or(|w| t.work.as_deref() == Some(w)))
                    .collect();
                cards.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then(a.id.cmp(&b.id)));
                json!({"stage": s.name(), "count": cards.len(), "cards": cards.iter().take(200).map(|t| json!({
                    "id": t.id, "title": t.title, "blocked": t.blocked, "holder": t.live_claim_holder(now),
                    "host": t.host, "repo": t.repo, "attachments": t.attachments.len(), "rev": t.rev,
                    "verified": t.verification.as_ref().map(|v| v.passed)})).collect::<Vec<_>>()})
            })
            .collect();
        json!({"columns": cols, "drafts": self.drafts.keys().collect::<Vec<_>>()})
    }

    // ---- privacy (export and delete)

    /// Everything the store holds about the user's work, without attachment bytes. The caller
    /// redacts it before it leaves.
    pub fn export(&self) -> serde_json::Value {
        serde_json::json!({"records": self.records, "receipts": self.receipts, "tasks": self.tasks,
            "artifacts": self.artifacts, "attachments": self.attachments, "policy": self.policy,
            "inbox_audit": self.audit, "attachment_bytes": "not included; fetch with attachment.get"})
    }

    /// Deletes one kind of stored work data; returns how many items went. Attachment files are
    /// removed from disk too. Open work is not special: the caller has confirmed.
    pub fn purge(&mut self, what: &str) -> R<usize> {
        Ok(match what {
            "work_records" => std::mem::take(&mut self.records).len(),
            "receipts" => std::mem::take(&mut self.receipts).len(),
            "tasks" => std::mem::take(&mut self.tasks).len(),
            "artifacts" => std::mem::take(&mut self.artifacts).len(),
            "drafts" => std::mem::take(&mut self.drafts).len(),
            "attachments" => {
                let all = std::mem::take(&mut self.attachments);
                for a in &all {
                    self.remove_blob(&a.sha256);
                }
                for t in &mut self.tasks {
                    t.attachments.clear();
                }
                all.len()
            }
            _ => return fail("invalid_params", format!("cannot purge {what}")),
        })
    }

    // ---- policy

    /// Whether that changed the policy.
    pub fn policy_set(
        &mut self,
        require_review: Option<bool>,
        locked: Option<Vec<String>>,
    ) -> R<bool> {
        let before = self.policy.clone();
        if let Some(l) = &locked
            && (l.len() > LOCKABLE.len() || l.iter().any(|x| !LOCKABLE.contains(&x.as_str())))
        {
            return fail(
                "invalid_params",
                "locked_stages: any of todo, plan, doing, verify, review, shipped",
            );
        }
        if let Some(r) = require_review {
            self.policy.require_review = r;
        }
        if let Some(l) = locked {
            self.policy.locked_stages = l;
        }
        Ok(self.policy != before)
    }

    /// Search hit helper for retention-aware listings.
    pub fn artifact_live(&self, now: u64) -> impl Iterator<Item = &crate::work::Artifact> {
        self.artifacts
            .iter()
            .filter(move |a| a.expires_ms.is_none_or(|e| e > now))
    }
}
