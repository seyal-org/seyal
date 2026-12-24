//! The usage ledger's budget check, consulted before a task, handover or delegation starts new
//! work. It never touches work that already runs: a stop refuses this start only.
//!
//! The run is the thread a follow-up continues (when it names one); the team is the root agent of
//! the sender, so one orchestrator's whole tree shares one team budget. With no budget set (the
//! default) the check is `ok` and nothing here changes a reply.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

/// What the budget said about a start that may go ahead.
pub(crate) struct BudgetNote {
    /// The check's answer to put in the reply (`warn`, or `ask` once a person said yes).
    pub reply: Option<Value>,
    /// The request whose yes this start spent, to give back if nothing started.
    pub spent: Option<String>,
}

impl Runtime {
    /// A task or handover is sent as the caller's own agent; sending as another agent is a
    /// person's call (HNB-11).
    pub(super) fn check_sender(&self, from: &str) -> Result<(), crate::proto::ErrorBody> {
        let caller = crate::access::current();
        // The caller's own agent: the one in its pane, or one its grant started (recorded as the
        // grant's work).
        let session = self.agents.locked().get(from).map(|a| a.session.clone());
        let holds = caller.token.as_ref().is_some_and(|t| {
            self.st.tokens.locked().owned.get(t).is_some_and(|w| {
                w.iter()
                    .any(|(_, id, sess)| id == from || (sess.is_some() && *sess == session))
            })
        });
        if self.caller_agent().is_some_and(|c| c.name == from) || holds || caller.has("approve") {
            return Ok(());
        }
        Err(err(
            "denied",
            format!("this caller may send only as its own agent, not as {from}"),
        ))
    }

    /// `ok` and `warn` go ahead (a warn is reported in the reply); `ask` becomes a request to
    /// the person and the start waits for the same call to be repeated after a yes; `stop`
    /// refuses with the reason.
    pub(crate) fn task_budget_gate(
        self: &Arc<Self>,
        action: &str,
        from: &str,
        thread: Option<&str>,
        p: &Value,
    ) -> Result<BudgetNote, crate::proto::ErrorBody> {
        let team = self.root_of(from);
        let check = self.usage_budget_check(thread, Some(&team));
        let message = check["message"].as_str().unwrap_or("a budget is reached");
        match check["decision"].as_str() {
            Some("stop") => Err(err(
                "denied",
                format!(
                    "{action} was not started: {message}. Running work is not affected; raise the budget (usage.budget.set) to start more"
                ),
            )),
            Some("ask") => match self.pane_spawn_approval_id(action, p)? {
                crate::approvals::SpawnApproval::Spent(yes) => Ok(BudgetNote {
                    reply: Some(json!({"decision": "ask", "approved": true, "message": message})),
                    spent: Some(yes),
                }),
                crate::approvals::SpawnApproval::Pending(request) => Err(err(
                    "approval_required",
                    format!(
                        "{action}: {message}; ask the person to approve request {request}, then repeat the same call (it is not queued)"
                    ),
                )),
            },
            Some("warn") => Ok(BudgetNote {
                reply: Some(
                    json!({"decision": "warn", "message": message, "reasons": check["reasons"]}),
                ),
                spent: None,
            }),
            _ => Ok(BudgetNote {
                reply: None,
                spent: None,
            }),
        }
    }

    /// Runs `start` (a handover or a delegation) behind the budget gate and reports a warning in
    /// its reply. A person's yes that was spent is not given back if `start` then fails.
    pub(super) fn with_task_budget(
        self: &Arc<Self>,
        action: &str,
        from: &str,
        p: &Value,
        start: impl FnOnce() -> CallResult,
    ) -> CallResult {
        let note = self.task_budget_gate(action, from, None, p)?;
        let mut out = start()?;
        if let Some(b) = note.reply {
            out["budget"] = b;
        }
        Ok(out)
    }
}
