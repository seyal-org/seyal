//! Store: search and the activity inbox model.

use super::*;

impl Store {
    pub fn search(&self, q: &str, limit: usize) -> Vec<Value> {
        let q = q.to_lowercase();
        let hit = |s: &str| s.to_lowercase().contains(&q);
        let mut out = vec![];
        for r in &self.records {
            if hit(&r.objective) || hit(&r.owner) {
                out.push(json!({"kind":"work","id":r.id,"title":r.objective}));
            }
        }
        for t in &self.tasks {
            if hit(&t.title) || hit(&t.prompt) {
                out.push(json!({"kind":"task","id":t.id,"title":t.title,"stage":t.stage.name()}));
            }
        }
        for r in &self.receipts {
            if hit(&r.actor) || hit(&r.target) || hit(&r.inputs.to_string()) {
                out.push(
                    json!({"kind":"receipt","id":r.id,"title":r.target,"outcome":r.outcome.name()}),
                );
            }
        }
        for a in &self.artifacts {
            if hit(&a.path) || hit(&a.sha256) {
                out.push(json!({"kind":"artifact","id":a.id,"title":a.path}));
            }
        }
        out.truncate(limit);
        out
    }

    // ---- inbox

    /// Items derived from this store. `extra` adds items owned elsewhere (approvals, agents).
    pub fn inbox(
        &mut self,
        extra: Vec<Item>,
        now: u64,
        group: Option<&str>,
        include_hidden: bool,
    ) -> Vec<(Item, Option<Hidden>)> {
        let mut items = self.own_items(now);
        items.extend(extra);
        // Unsnooze: expired snoozes simply stop hiding.
        let mut out: Vec<(Item, Option<Hidden>)> = items
            .into_iter()
            .filter(|i| group.is_none_or(|g| g == i.group))
            .map(|i| {
                let h = self
                    .hidden
                    .get(&i.key)
                    .filter(|h| h.until_ms.is_none_or(|u| u > now))
                    .cloned();
                (i, h)
            })
            .filter(|(_, h)| include_hidden || h.is_none())
            .collect();
        // Attention first: blocked, failed, unknown, working, done; newest first inside a group.
        let rank = |g: &str| GROUPS.iter().position(|x| *x == g).unwrap_or(9);
        out.sort_by(|a, b| {
            let order = |g: &str| match g {
                "blocked" => 0,
                "failed" => 1,
                "unknown" => 2,
                _ => 3 + rank(g),
            };
            order(a.0.group)
                .cmp(&order(b.0.group))
                .then(b.0.at_ms.cmp(&a.0.at_ms))
        });
        out
    }

    fn own_items(&self, now: u64) -> Vec<Item> {
        let mut v = vec![];
        for t in &self.tasks {
            let mut push = |group: &'static str, state: &str, title: String, dismissible: bool| {
                v.push(Item {
                    key: format!("task:{}:{state}", t.id),
                    group,
                    kind: "task",
                    id: t.id.clone(),
                    title,
                    at_ms: t.updated_ms,
                    dismissible,
                    host: t.host.clone().unwrap_or_else(|| "local".into()),
                });
            };
            if let Some(b) = &t.blocked {
                push(
                    "blocked",
                    "blocked",
                    format!("{}: blocked: {b}", t.title),
                    false,
                );
            } else if t.verification.as_ref().is_some_and(|x| !x.passed) && t.stage < Stage::Review
            {
                push(
                    "failed",
                    "verify_failed",
                    format!("{}: verification failed", t.title),
                    true,
                );
            } else if matches!(t.stage, Stage::Shipped | Stage::Done) {
                push(
                    "done",
                    t.stage.name(),
                    format!("{}: {}", t.title, t.stage.name()),
                    true,
                );
            } else if t.live_claim(now).is_some() && t.stage != Stage::Todo {
                push(
                    "working",
                    t.stage.name(),
                    format!("{}: {}", t.title, t.stage.name()),
                    true,
                );
            } else if t.stage == Stage::Review {
                push(
                    "working",
                    "review",
                    format!("{}: awaiting review", t.title),
                    true,
                );
            }
        }
        for r in self.receipts.iter().rev().take(100) {
            let (group, dismissible) = match r.outcome {
                Outcome::Failed => ("failed", true),
                Outcome::TransportError | Outcome::Unknown => ("unknown", true),
                Outcome::Queued | Outcome::Running => ("working", true),
                Outcome::Succeeded | Outcome::Verified => ("done", true),
                Outcome::Cancelled => ("done", true),
            };
            v.push(Item {
                key: format!("receipt:{}:{}", r.id, r.outcome.name()),
                group,
                kind: "receipt",
                id: r.id.clone(),
                title: format!("{} {}: {}", r.actor, r.target, r.outcome.name()),
                at_ms: r.ended_ms.unwrap_or(r.started_ms),
                dismissible,
                host: r.host.clone(),
            });
        }
        v
    }

    /// Dismiss (`until_ms` None) or snooze an informational item, keeping an audit entry.
    /// `items` is the current inbox; an unknown key or a non-dismissible item is refused.
    pub fn inbox_hide(
        &mut self,
        items: &[Item],
        key: &str,
        until_ms: Option<u64>,
        now: u64,
    ) -> R<()> {
        let Some(it) = items.iter().find(|i| i.key == key) else {
            return fail("not_found", "no such inbox item");
        };
        if !it.dismissible {
            return fail(
                "denied",
                "approvals and blocked work cannot be dismissed or snoozed",
            );
        }
        if until_ms.is_some_and(|u| u <= now) {
            return fail("invalid_params", "snooze must end in the future");
        }
        let before = self.hidden.get(key);
        if until_ms.is_none() && before.is_some_and(|h| h.until_ms.is_none()) {
            return Ok(()); // Already dismissed: a resent call changes nothing.
        }
        if before.is_none() && self.hidden.len() >= MAX_DISMISSALS {
            // Drop the oldest hidden entry; the audit log keeps the record.
            if let Some(k) = self
                .hidden
                .iter()
                .min_by_key(|(_, h)| h.at_ms)
                .map(|(k, _)| k.clone())
            {
                self.hidden.remove(&k);
            }
        }
        self.hidden.insert(
            key.into(),
            Hidden {
                at_ms: now,
                until_ms,
            },
        );
        self.log_audit(
            key,
            if until_ms.is_some() {
                "snooze"
            } else {
                "dismiss"
            },
            now,
        );
        Ok(())
    }

    pub fn inbox_restore(&mut self, key: &str, now: u64) -> R<()> {
        if self.hidden.remove(key).is_none() {
            return fail("not_found", "item is not hidden");
        }
        self.log_audit(key, "restore", now);
        Ok(())
    }

    fn log_audit(&mut self, key: &str, action: &str, now: u64) {
        self.audit.push(Audit {
            at_ms: now,
            key: key.into(),
            action: action.into(),
        });
        if self.audit.len() > MAX_AUDIT {
            self.audit.remove(0);
        }
    }
}
