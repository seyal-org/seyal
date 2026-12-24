//! Runtime-side work helpers: review summaries and gates, inbox aggregation across hosts, and
//! search beyond the work store. Everything here reads or asks; nothing merges, pushes or runs
//! repository code.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    platform::now_ms,
    proto::ErrorBody,
    redact::scrub,
    runtime::{CallResult, Runtime, err},
    work::{self},
    work_api::{git, task_view, tree_state, we},
};

const SNIPPET: usize = 160;
const MAX_SCAN_SESSIONS: usize = 64;
const MAX_SCAN_JOBS: usize = 64;
const MAX_REMOTE_HOSTS: usize = 16;

fn snippet(text: &str, q: &str) -> Option<String> {
    let low = text.to_lowercase();
    let at = low.find(q)?;
    let mut a = at.saturating_sub(40);
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = (at + q.len() + SNIPPET).min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    Some(text[a..b].replace(['\n', '\r'], " "))
}

impl Runtime {
    pub(crate) fn task_worktree(&self, id: &str) -> Result<String, ErrorBody> {
        self.work()
            .locked()
            .task(id)
            .map_err(we)?
            .worktree
            .clone()
            .ok_or_else(|| err("invalid_params", "task has no worktree"))
    }

    /// When policy demands a review, `shipped` and `finish` need an approved one made on the
    /// exact tree that is there now.
    pub(crate) fn review_gate(&self, id: &str) -> Result<(), ErrorBody> {
        if !self.work().locked().policy.require_review {
            return Ok(());
        }
        let dir = self.task_worktree(id)?;
        let (_, fp) = tree_state(&dir)?;
        if self.work().locked().review_fresh(id, &fp) {
            Ok(())
        } else {
            Err(err(
                "review_required",
                "policy needs an approved review of the current tree (review.decide)",
            ))
        }
    }

    /// What a reviewer needs on one page: observed changes with the agents that could have
    /// written them, verification and review freshness, links. Observed vs claimed is kept apart.
    pub(crate) fn review_summary(self: &Arc<Self>, id: &str) -> CallResult {
        let task = self.work().locked().task(id).map_err(we)?.clone();
        let mut out = json!({"task": task_view(&task, now_ms()), "merge": "never automatic: a review decision is a record only"});
        let Some(dir) = task.worktree.clone() else {
            out["changes"] = Value::Null;
            out["note"] = json!("task has no worktree, so there are no observed changes");
            return Ok(out);
        };
        let (rev, fp) = tree_state(&dir)?;
        let raw = git(
            &dir,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )?;
        let count = raw.split('\0').filter(|e| e.len() > 3).count();
        let attr = self
            .call("attribution.changes", json!({"dir": dir, "limit": 50}))
            .ok();
        out["changes"] = json!({"count": count, "revision": rev, "fingerprint": fp, "source": "observed",
            "files": attr.as_ref().map(|a| a["files"].clone()),
            "attribution": "candidates only; no writer is asserted",
            "uncertainty": attr.as_ref().map(|a| a["uncertainty"].clone())});
        out["verification"] = json!(task.verification.as_ref().map(|v| json!({
            "passed": v.passed, "fresh": v.fingerprint == fp, "revision": v.revision, "at_ms": v.at_ms})));
        out["review"] = json!(task.review.as_ref().map(|r| json!({
            "decision": r.decision, "actor": r.actor, "note": r.note, "fresh": r.fingerprint == fp, "at_ms": r.at_ms})));
        out["gate"] = self
            .call("gate.status", json!({"dir": dir}))
            .unwrap_or(Value::Null);
        out["review_needed"] =
            json!(task.stage == work::Stage::Review && !self.work().locked().review_fresh(id, &fp));
        Ok(out)
    }

    /// Read another host's inbox through its own daemon. A host that cannot be reached is
    /// reported as such and its items are *unknown*, not absent.
    pub(crate) fn merge_remote_inbox(
        self: &Arc<Self>,
        h: &crate::work_api::HostRef,
        a: &crate::work_api::IList,
        views: &mut Vec<Value>,
        hosts: &mut Vec<Value>,
    ) {
        if hosts.len() > MAX_REMOTE_HOSTS {
            hosts.push(json!({"host": h.host_id, "status": "skipped", "error": "too many hosts"}));
            return;
        }
        let mut p = json!({"host_id": h.host_id, "method": "inbox.list",
            "params": {"group": a.group, "include_hidden": a.include_hidden, "limit": 500}});
        if let Some(f) = &h.forward_id {
            p["forward_id"] = json!(f);
        }
        let mut reply = self.call("host.api", p.clone());
        // A host older than paging refuses `limit`: ask again the way it understands (its own
        // answer is capped by the take(500) below, and by its reply class).
        if reply
            .as_ref()
            .is_err_and(|e| e.code == "invalid_params" && e.message.contains("limit"))
        {
            p["params"].as_object_mut().map(|o| o.remove("limit"));
            reply = self.call("host.api", p);
        }
        match reply {
            Ok(v) => {
                let items = v["items"].as_array().cloned().unwrap_or_default();
                for mut it in items.into_iter().take(500) {
                    // Remote text is data: clipped and control characters stripped.
                    if let Some(t) = it["title"].as_str() {
                        let clean: String =
                            t.chars().filter(|c| !c.is_control()).take(200).collect();
                        it["title"] = json!(clean);
                    }
                    it["host"] = json!(h.host_id);
                    views.push(it);
                }
                hosts.push(json!({"host": h.host_id, "status": "ok"}));
            }
            Err(e) => {
                views.push(json!({"key": format!("host:{}:unreachable", h.host_id), "group": "unknown",
                    "kind": "host", "id": h.host_id, "host": h.host_id, "dismissible": false, "hidden": null,
                    "title": format!("host {} could not be read; its state is unknown", h.host_id), "at_ms": now_ms()}));
                hosts.push(json!({"host": h.host_id, "status": "unreachable", "code": e.code,
                    "error": e.message.chars().filter(|c| !c.is_control()).take(200).collect::<String>()}));
            }
        }
    }

    /// Dismiss, snooze or restore on another host's inbox, where the item lives.
    pub(crate) fn forward_inbox(
        self: &Arc<Self>,
        host: &str,
        forward: Option<&str>,
        method: &str,
        params: &Value,
    ) -> CallResult {
        let mut p = json!({"host_id": host, "method": method, "params": params});
        if let Some(f) = forward {
            p["forward_id"] = json!(f);
        }
        self.call("host.api", p)
    }

    /// Search the work store and, when asked, sessions, agents, job output and live screens.
    /// Matches in output are scrubbed of likely credentials and shown as short snippets only.
    pub(crate) fn work_search(self: &Arc<Self>, a: crate::work_api::Search) -> CallResult {
        let limit = a.limit.unwrap_or(50).min(200);
        let q = a.q.trim().to_lowercase();
        if q.is_empty() || q.len() > 128 {
            return Err(err("invalid_params", "q must be 1..128 characters"));
        }
        let scopes = a.scopes.unwrap_or_else(|| {
            vec![
                "work".into(),
                "tasks".into(),
                "receipts".into(),
                "artifacts".into(),
            ]
        });
        const KNOWN: [&str; 7] = [
            "work",
            "tasks",
            "receipts",
            "artifacts",
            "sessions",
            "outputs",
            "agents",
        ];
        if let Some(bad) = scopes.iter().find(|s| !KNOWN.contains(&s.as_str())) {
            return Err(err("invalid_params", format!("unknown scope {bad}")));
        }
        let has = |s: &str| scopes.iter().any(|x| x == s);
        let mut out: Vec<Value> = self
            .work()
            .locked()
            .search(&a.q, 200)
            .into_iter()
            .filter(|h| {
                let k = h["kind"].as_str().unwrap_or("");
                has(match k {
                    "work" => "work",
                    "task" => "tasks",
                    "receipt" => "receipts",
                    _ => "artifacts",
                })
            })
            .collect();
        let literals = self.redactions();
        if (has("sessions") || has("agents"))
            && let Ok(v) = self.call("session.search", json!({"query": a.q, "limit": 50}))
        {
            for r in v["results"].as_array().cloned().unwrap_or_default() {
                let agent = r["kind"] == "agent";
                if (agent && has("agents")) || (!agent && has("sessions")) {
                    out.push(r);
                }
            }
        }
        if has("outputs") {
            let jobs = self.call("job.list", json!({})).unwrap_or_default();
            for j in jobs
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .take(MAX_SCAN_JOBS)
            {
                let id = j["job"].as_str().unwrap_or("");
                let tail = self
                    .call("job.output", json!({"job": id, "tail_bytes": 16 * 1024}))
                    .ok();
                let text = tail.as_ref().and_then(|t| t["text"].as_str()).unwrap_or("");
                if let Some(s) = snippet(text, &q) {
                    out.push(
                        json!({"kind": "job_output", "id": id, "snippet": scrub(&s, &literals),
                        "source": "bounded job output tail"}),
                    );
                }
            }
            let mut sessions: Vec<String> = self.sessions.locked().keys().cloned().collect();
            sessions.sort();
            for sid in sessions.iter().take(MAX_SCAN_SESSIONS) {
                if let Ok(r) = self.call("session.read", json!({"session": sid}))
                    && let Some(s) = snippet(r["text"].as_str().unwrap_or(""), &q)
                {
                    out.push(
                        json!({"kind": "screen", "session": sid, "snippet": scrub(&s, &literals),
                        "source": "visible screen only; scrollback is not searched"}),
                    );
                }
            }
        }
        out.truncate(limit);
        Ok(json!(out))
    }
}
