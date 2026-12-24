//! Store: work records, receipts and the artifact registry.

use super::*;

impl Store {
    pub fn work_create(&mut self, objective: &str, owner: &str, now: u64) -> R<Record> {
        text("objective", objective, 4096)?;
        text("owner", owner, 256)?;
        if self.records.len() >= MAX_RECORDS {
            return fail("busy", "too many work records; archive and prune");
        }
        let r = Record {
            id: self.id("w"),
            objective: objective.into(),
            owner: owner.into(),
            links: Links::default(),
            status: "open".into(),
            outcome: None,
            created_ms: now,
            updated_ms: now,
        };
        self.records.push(r.clone());
        Ok(r)
    }

    pub fn work_get(&self, id: &str) -> R<&Record> {
        self.records.iter().find(|r| r.id == id).ok_or(WorkErr {
            code: "not_found",
            msg: format!("no work record {id}"),
        })
    }

    /// The record, and whether this added the link (a link it already has stays as it is).
    pub fn work_link(&mut self, id: &str, kind: &str, value: &str, now: u64) -> R<(Record, bool)> {
        text("ref", value, 1024)?;
        match kind {
            "task" if !self.tasks.iter().any(|t| t.id == value) => {
                return fail("not_found", format!("no task {value}"));
            }
            "artifact" if !self.artifacts.iter().any(|a| a.id == value) => {
                return fail("not_found", format!("no artifact {value}"));
            }
            "receipt" if !self.receipts.iter().any(|r| r.id == value) => {
                return fail("not_found", format!("no receipt {value}"));
            }
            "change" if !valid_change_ref(value) => {
                return fail(
                    "invalid_params",
                    "a change is a commit id (7-64 hex) or a plain branch/tag name",
                );
            }
            _ => {}
        }
        let r = find(&mut self.records, id, |r| &r.id, "work record")?;
        if r.status == "archived" {
            return fail("conflict", "record is archived");
        }
        let list = match kind {
            "session" => &mut r.links.sessions,
            "agent" => &mut r.links.agents,
            "worktree" => &mut r.links.worktrees,
            "task" => &mut r.links.tasks,
            "change" => &mut r.links.changes,
            "artifact" => &mut r.links.artifacts,
            "receipt" => &mut r.links.receipts,
            _ => {
                return fail(
                    "invalid_params",
                    "kind must be session, agent, worktree, task, change, artifact or receipt",
                );
            }
        };
        let new = !list.iter().any(|x| x == value);
        if new {
            if list.len() >= MAX_LINKS {
                return fail("busy", "too many links");
            }
            list.push(value.into());
            r.updated_ms = now;
        }
        Ok((r.clone(), new))
    }

    pub fn work_close(&mut self, id: &str, outcome: Option<String>, now: u64) -> R<Record> {
        let r = find(&mut self.records, id, |r| &r.id, "work record")?;
        if r.status != "open" {
            return fail("conflict", format!("record is {}", r.status));
        }
        r.status = "closed".into();
        r.outcome = outcome.map(|o| clip(&o));
        r.updated_ms = now;
        Ok(r.clone())
    }

    pub fn work_archive(&mut self, id: &str, now: u64) -> R<Record> {
        let r = find(&mut self.records, id, |r| &r.id, "work record")?;
        if r.status != "closed" {
            return fail("conflict", "only a closed record can be archived");
        }
        r.status = "archived".into();
        r.updated_ms = now;
        Ok(r.clone())
    }

    // ---- receipts

    pub fn receipt_start(
        &mut self,
        actor: &str,
        target: &str,
        inputs: &Value,
        work: Option<String>,
        queued: bool,
        now: u64,
    ) -> R<Receipt> {
        self.receipt_open(
            ROpen {
                actor,
                target,
                inputs,
                work,
                queued,
                host: None,
                mutation: false,
                retry_of: None,
            },
            now,
        )
    }

    /// Open a receipt. A mutation is never started blind: while an earlier attempt of the same
    /// operation (same actor, host, target and redacted inputs) is open or has an unknown
    /// outcome, or already succeeded, a new one is refused. A retry names the attempt it
    /// replaces and is only allowed after that attempt is known to have failed or been cancelled.
    pub fn receipt_open(&mut self, a: ROpen<'_>, now: u64) -> R<Receipt> {
        text("actor", a.actor, 256)?;
        text("target", a.target, 1024)?;
        let host = a.host.unwrap_or_else(local_host);
        text("host", &host, 256)?;
        if let Some(w) = &a.work {
            self.work_get(w)?;
        }
        let inputs = redact(a.inputs);
        let fp = {
            let mut h = Sha256::new();
            for part in [a.actor, host.as_str(), a.target, &inputs.to_string()] {
                h.update((part.len() as u64).to_le_bytes());
                h.update(part.as_bytes());
            }
            hex(&h.finalize())
        };
        let mut attempt = 1;
        if a.retry_of.is_some() && !a.mutation {
            return fail("invalid_params", "retry_of applies to mutations only");
        }
        if a.mutation {
            if let Some(prev) = &a.retry_of {
                let p = self.receipt_get(prev)?;
                if !p.mutation || p.fp != fp {
                    return fail(
                        "conflict",
                        "retry_of must be an earlier attempt of the same operation",
                    );
                }
                if self
                    .receipts
                    .iter()
                    .any(|r| r.retry_of.as_deref() == Some(prev))
                {
                    return fail("conflict", format!("{prev} was already retried"));
                }
                match p.outcome {
                    Outcome::Failed | Outcome::Cancelled => attempt = p.attempt + 1,
                    o => {
                        return fail(
                            "outcome_uncertain",
                            format!(
                                "attempt {prev} is {}: resolve it with evidence (receipt.resolve) before retrying; {}",
                                o.name(),
                                match o {
                                    Outcome::Succeeded | Outcome::Verified =>
                                        "it already took effect",
                                    Outcome::Queued | Outcome::Running => "it is still open",
                                    _ => "it may or may not have taken effect",
                                }
                            ),
                        );
                    }
                }
            } else if let Some(p) = self.receipts.iter().rev().find(|r| {
                r.mutation
                    && r.fp == fp
                    && !matches!(r.outcome, Outcome::Failed | Outcome::Cancelled)
            }) {
                return fail(
                    "outcome_uncertain",
                    format!(
                        "an earlier attempt {} of this mutation is {}: resolve it, or retry it with retry_of once it failed",
                        p.id,
                        p.outcome.name()
                    ),
                );
            }
        }
        if self.receipts.len() >= MAX_RECEIPTS {
            // Evict the oldest receipt that is finished and certain; never an open or uncertain
            // one, and never the last record of a mutation that took effect.
            // A mutation that took effect keeps its receipt: with it gone, the same operation
            // could be started again and take effect twice (HNB-08).
            let Some(i) = self.receipts.iter().position(|r| {
                !r.outcome.uncertain()
                    && !matches!(r.outcome, Outcome::Queued | Outcome::Running)
                    && !(r.mutation && matches!(r.outcome, Outcome::Succeeded | Outcome::Verified))
            }) else {
                return fail("busy", "too many unresolved receipts");
            };
            self.receipts.remove(i);
        }
        let r = Receipt {
            id: self.id("r"),
            work: a.work,
            actor: a.actor.into(),
            target: a.target.into(),
            started_ms: now,
            ended_ms: None,
            inputs,
            outcome: if a.queued {
                Outcome::Queued
            } else {
                Outcome::Running
            },
            exit: None,
            evidence: None,
            note: None,
            started_by: crate::runtime::state::actor_ctx(),
            ended_by: None,
            host,
            mutation: a.mutation,
            retry_of: a.retry_of,
            attempt,
            fp,
        };
        self.receipts.push(r.clone());
        Ok(r)
    }

    pub fn receipt_get(&self, id: &str) -> R<&Receipt> {
        self.receipts.iter().find(|r| r.id == id).ok_or(WorkErr {
            code: "not_found",
            msg: format!("no receipt {id}"),
        })
    }

    /// Record how an open (queued/running) receipt ended. `verified` is never claimed here.
    pub fn receipt_finish(
        &mut self,
        id: &str,
        outcome: Outcome,
        exit: Option<i32>,
        evidence: Option<String>,
        note: Option<String>,
        now: u64,
    ) -> R<Receipt> {
        if outcome == Outcome::Verified || outcome == Outcome::Queued {
            return fail(
                "invalid_params",
                "finish takes running, succeeded, failed, cancelled, transport_error or unknown",
            );
        }
        let r = find(&mut self.receipts, id, |r| &r.id, "receipt")?;
        if !matches!(r.outcome, Outcome::Queued | Outcome::Running) {
            return fail(
                "conflict",
                format!("receipt is already {}", r.outcome.name()),
            );
        }
        if outcome == Outcome::Running && r.outcome == Outcome::Running {
            return fail("conflict", "receipt is already running");
        }
        r.outcome = outcome;
        if outcome != Outcome::Running {
            r.ended_ms = Some(now);
            r.ended_by = crate::runtime::state::actor_ctx();
        }
        r.exit = exit;
        r.evidence = evidence.map(|e| clip(&e));
        r.note = note.map(|n| clip(&n));
        Ok(r.clone())
    }

    /// Settle an uncertain receipt (or confirm a succeeded one) with observed evidence.
    pub fn receipt_resolve(
        &mut self,
        id: &str,
        outcome: Outcome,
        evidence: Option<String>,
        note: Option<String>,
        now: u64,
    ) -> R<Receipt> {
        let r = find(&mut self.receipts, id, |r| &r.id, "receipt")?;
        let ok = match (r.outcome, outcome) {
            (
                cur,
                Outcome::Succeeded | Outcome::Failed | Outcome::Cancelled | Outcome::Verified,
            ) if cur.uncertain() => true,
            (Outcome::Succeeded, Outcome::Verified) => true,
            _ => false,
        };
        if !ok {
            return fail(
                "conflict",
                format!(
                    "cannot resolve {} receipt to {}",
                    r.outcome.name(),
                    outcome.name()
                ),
            );
        }
        r.outcome = outcome;
        r.ended_ms = Some(now);
        r.ended_by = crate::runtime::state::actor_ctx();
        if evidence.is_some() {
            r.evidence = evidence.map(|e| clip(&e));
        }
        r.note = note.map(|n| clip(&n));
        Ok(r.clone())
    }

    // ---- artifacts

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per stored field; a parameter struct would only restate them"
    )]
    pub fn artifact_add(
        &mut self,
        host: Option<String>,
        path: &str,
        work: Option<String>,
        media_type: Option<String>,
        digest: (String, u64),
        retain_ms: Option<u64>,
        now: u64,
    ) -> R<Artifact> {
        text("path", path, 4096)?;
        if let Some(w) = &work {
            self.work_get(w)?;
        }
        if self.artifacts.len() >= MAX_ARTIFACTS {
            self.artifact_prune(now);
        }
        if self.artifacts.len() >= MAX_ARTIFACTS {
            return fail("busy", "too many artifacts; remove some");
        }
        let a = Artifact {
            id: self.id("a"),
            work,
            host: host.unwrap_or_else(|| "local".into()),
            path: path.into(),
            sha256: digest.0,
            size: digest.1,
            media_type: media_type.unwrap_or_else(|| guess_media_type(path).into()),
            created_ms: now,
            expires_ms: retain_ms.map(|r| now.saturating_add(r)),
        };
        self.artifacts.push(a.clone());
        Ok(a)
    }

    pub fn artifact_remove(&mut self, id: &str) -> R<()> {
        let n = self.artifacts.len();
        self.artifacts.retain(|a| a.id != id);
        if self.artifacts.len() == n {
            return fail("not_found", format!("no artifact {id}"));
        }
        Ok(())
    }

    // ---- attachments (content addressed)
}
