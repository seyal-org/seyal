//! Store: tasks: stages, blocking, claims and verification.

use super::*;

impl Store {
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per stored field; a parameter struct would only restate them"
    )]
    pub fn task_create(
        &mut self,
        title: &str,
        prompt: &str,
        repo: Option<String>,
        host: Option<String>,
        worktree: Option<String>,
        work: Option<String>,
        actor: &str,
        now: u64,
    ) -> R<Task> {
        text("title", title, 256)?;
        if prompt.len() > MAX_TEXT {
            return fail("invalid_params", "prompt too large");
        }
        if let Some(w) = &work {
            self.work_get(w)?;
        }
        if self.tasks.len() >= MAX_TASKS {
            return fail("busy", "too many tasks");
        }
        let mut t = Task {
            id: self.id("t"),
            title: title.into(),
            prompt: prompt.into(),
            repo,
            host,
            worktree,
            work: work.clone(),
            stage: Stage::Todo,
            blocked: None,
            claim: None,
            attachments: vec![],
            verification: None,
            rev: 0,
            created_ms: now,
            updated_ms: now,
            journal: vec![],
            review: None,
            review_links: vec![],
            verifying: false,
        };
        t.touch(now, actor, "created");
        if let Some(w) = work {
            let _ = self.work_link(&w, "task", &t.id, now);
        }
        self.tasks.push(t.clone());
        Ok(t)
    }

    pub fn task(&self, id: &str) -> R<&Task> {
        self.tasks.iter().find(|t| t.id == id).ok_or(WorkErr {
            code: "not_found",
            msg: format!("no task {id}"),
        })
    }

    pub(crate) fn task_mut(&mut self, id: &str) -> R<&mut Task> {
        find(&mut self.tasks, id, |t| &t.id, "task")
    }

    pub fn task_update(
        &mut self,
        id: &str,
        title: Option<String>,
        prompt: Option<String>,
        worktree: Option<String>,
        actor: &str,
        now: u64,
    ) -> R<Task> {
        if let Some(t) = &title {
            text("title", t, 256)?;
        }
        if prompt.as_ref().is_some_and(|p| p.len() > MAX_TEXT) {
            return fail("invalid_params", "prompt too large");
        }
        let t = self.task_mut(id)?;
        if t.stage == Stage::Done {
            return fail("conflict", "task is done");
        }
        if let Some(x) = title {
            t.title = x;
        }
        if let Some(x) = prompt {
            t.prompt = x;
        }
        if worktree.is_some() {
            t.worktree = worktree;
            // A different worktree invalidates earlier verification and review.
            t.verification = None;
            t.review = None;
        }
        t.touch(now, actor, "updated");
        Ok(t.clone())
    }

    /// The task, and whether this attached it (an attachment it already has stays as it is).
    pub fn task_attach(&mut self, id: &str, hash: &str, actor: &str, now: u64) -> R<(Task, bool)> {
        self.attachment_meta(hash)?;
        let t = self.task_mut(id)?;
        let new = !t.attachments.iter().any(|h| h == hash);
        if new {
            if t.attachments.len() >= 64 {
                return fail("quota", "too many attachments on task");
            }
            t.attachments.push(hash.into());
            t.touch(now, actor, format!("attached {}", &hash[..12]));
        }
        Ok((t.clone(), new))
    }

    /// Atomic claim. One live holder at a time; the same holder repeating is idempotent; a stale
    /// holder is released with evidence in the journal.
    pub fn task_claim(
        &mut self,
        id: &str,
        holder: &str,
        ttl_ms: Option<u64>,
        now: u64,
    ) -> R<ClaimOutcome> {
        text("holder", holder, 256)?;
        let ttl = ttl_ms
            .unwrap_or(DEFAULT_CLAIM_TTL_MS)
            .clamp(1, MAX_CLAIM_TTL_MS);
        let t = self.task_mut(id)?;
        if t.stage == Stage::Done {
            return fail("conflict", "task is done");
        }
        if let Some(b) = &t.blocked {
            return fail("blocked", format!("task is blocked: {b}"));
        }
        let mut stale = None;
        if let Some(c) = t.claim.clone() {
            if c.live(now) {
                if c.holder != holder {
                    return fail(
                        "conflict",
                        format!("claimed by {} until {}", c.holder, c.expires_ms),
                    );
                }
                let claim = Claim {
                    holder: holder.into(),
                    claimed_ms: c.claimed_ms,
                    expires_ms: now + ttl,
                };
                t.claim = Some(claim.clone());
                t.rev += 1;
                t.updated_ms = now;
                return Ok(ClaimOutcome {
                    claim,
                    repeated: true,
                    released_stale: None,
                });
            }
            t.touch(
                now,
                holder,
                format!(
                    "released stale claim of {} (expired {})",
                    c.holder, c.expires_ms
                ),
            );
            stale = Some(c);
        }
        let claim = Claim {
            holder: holder.into(),
            claimed_ms: now,
            expires_ms: now + ttl,
        };
        t.claim = Some(claim.clone());
        t.touch(now, holder, "claimed");
        Ok(ClaimOutcome {
            claim,
            repeated: false,
            released_stale: stale,
        })
    }

    /// Holder-only. Releasing a task nobody holds is a no-op (safe after a lost response).
    pub fn task_release(&mut self, id: &str, holder: &str, now: u64) -> R<bool> {
        let t = self.task_mut(id)?;
        match &t.claim {
            None => Ok(false),
            Some(c) if c.holder == holder => {
                t.claim = None;
                t.touch(now, holder, "released");
                Ok(true)
            }
            Some(c) if !c.live(now) => Ok(false),
            Some(c) => fail("denied", format!("claim is held by {}", c.holder)),
        }
    }

    /// Release every expired claim; returns (task, former holder) as evidence.
    pub fn task_reap(&mut self, now: u64) -> Vec<(String, Claim)> {
        let mut out = vec![];
        for t in &mut self.tasks {
            if let Some(c) = t.claim.clone()
                && !c.live(now)
            {
                t.claim = None;
                t.touch(
                    now,
                    "system",
                    format!("released stale claim of {}", c.holder),
                );
                out.push((t.id.clone(), c));
            }
        }
        out
    }

    /// Complete a task: only the live holder, from review or shipped. `verified` is the
    /// caller's check that the verification gate is satisfied.
    pub fn task_finish(&mut self, id: &str, holder: &str, verified: bool, now: u64) -> R<Task> {
        let t = self.task_mut(id)?;
        match t.live_claim(now) {
            Some(c) if c.holder == holder => {}
            Some(c) => return fail("denied", format!("claim is held by {}", c.holder)),
            None => return fail("denied", "finish needs a live claim"),
        }
        if !matches!(t.stage, Stage::Review | Stage::Shipped) {
            return fail("conflict", "finish needs stage review or shipped");
        }
        if !verified {
            return fail(
                "verification",
                "verification missing, failed or stale for the current revision",
            );
        }
        t.stage = Stage::Done;
        t.claim = None;
        t.touch(now, holder, "finished");
        Ok(t.clone())
    }

    pub fn task_stage(
        &mut self,
        id: &str,
        to: Stage,
        actor: &str,
        verified: bool,
        now: u64,
    ) -> R<(Task, bool)> {
        if self.policy.locked_stages.iter().any(|x| x == to.name())
            && self.task(id).is_ok_and(|t| t.stage != to)
        {
            return fail(
                "policy",
                format!("stage {} is locked by policy (task.policy)", to.name()),
            );
        }
        let t = self.task_mut(id)?;
        if to == Stage::Done {
            return fail("invalid_params", "use task.finish to complete a task");
        }
        if t.stage == Stage::Done {
            return fail("conflict", "task is done");
        }
        if t.stage == to {
            return Ok((t.clone(), false));
        }
        if let Some(c) = t.live_claim(now)
            && c.holder != actor
        {
            return fail("denied", format!("claim is held by {}", c.holder));
        }
        if let Some(b) = &t.blocked {
            return fail("blocked", format!("task is blocked: {b}"));
        }
        let forward = to > t.stage;
        if forward && Some(to) != t.stage.next() && !(t.stage == Stage::Todo && to == Stage::Doing)
        {
            return fail(
                "conflict",
                format!("cannot go from {} to {}", t.stage.name(), to.name()),
            );
        }
        if to == Stage::Doing && forward && t.live_claim(now).is_none() {
            return fail("denied", "starting work needs a live claim");
        }
        if forward && matches!(to, Stage::Review | Stage::Shipped) && !verified {
            return fail(
                "verification",
                "verification missing, failed or stale for the current revision",
            );
        }
        let from = t.stage;
        t.stage = to;
        t.touch(
            now,
            actor,
            format!("stage {} -> {}", from.name(), to.name()),
        );
        Ok((t.clone(), true))
    }

    pub fn task_block(&mut self, id: &str, reason: &str, actor: &str, now: u64) -> R<Task> {
        text("reason", reason, 1024)?;
        let t = self.task_mut(id)?;
        if t.stage == Stage::Done {
            return fail("conflict", "task is done");
        }
        t.blocked = Some(reason.into());
        t.touch(now, actor, format!("blocked: {reason}"));
        Ok(t.clone())
    }

    pub fn task_unblock(&mut self, id: &str, actor: &str, now: u64) -> R<Task> {
        let t = self.task_mut(id)?;
        if t.blocked.take().is_none() {
            return fail("conflict", "task is not blocked");
        }
        t.touch(now, actor, "unblocked");
        Ok(t.clone())
    }

    /// Offer the oldest eligible task. Never claims or moves it.
    pub fn task_next(&self, now: u64) -> Option<&Task> {
        self.tasks
            .iter()
            .filter(|t| {
                t.stage == Stage::Todo && t.blocked.is_none() && t.live_claim(now).is_none()
            })
            .min_by_key(|t| t.created_ms)
    }

    // ---- verification bookkeeping

    /// Mark verification started and return the worktree to run it in.
    pub fn verify_begin(&mut self, id: &str) -> R<String> {
        let t = self.task_mut(id)?;
        if t.stage != Stage::Verify {
            return fail("conflict", "task must be in stage verify");
        }
        if t.verifying {
            return fail("conflict", "verification already running");
        }
        let Some(w) = t.worktree.clone() else {
            return fail("invalid_params", "task has no worktree");
        };
        t.verifying = true;
        Ok(w)
    }

    pub fn verify_abort(&mut self, id: &str) {
        if let Ok(t) = self.task_mut(id) {
            t.verifying = false;
        }
    }

    /// Store the result. A failure returns the task to `doing` for correction.
    pub fn verify_finish(&mut self, id: &str, v: Verification, now: u64) -> R<Task> {
        let t = self.task_mut(id)?;
        t.verifying = false;
        let passed = v.passed;
        t.verification = Some(v);
        if passed {
            t.touch(now, "verifier", "verification passed");
        } else {
            t.stage = Stage::Doing;
            t.touch(now, "verifier", "verification failed: returned to doing");
        }
        Ok(t.clone())
    }

    // ---- search
}
