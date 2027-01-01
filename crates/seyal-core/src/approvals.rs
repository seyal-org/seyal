//! Approval enforcement (SEC-003): a person's yes for one exact operation, usable once.
//!
//! An agent that may not do something itself asks (`approval.request`) for one action with
//! exact params. A person holding `approve` answers the ordinary request that was created. The
//! agent then redeems it with `approval.run`, which checks everything and spends the grant in one
//! step before the action runs:
//! - the *nonce* (known only to the requester; stored hashed) proves who may redeem,
//! - the action and the params must equal what the person saw (any change is `mutated`),
//! - it has not expired and was answered yes, and
//! - it has not been used: a replay fails even when the first run failed, except for a pane size
//!   refusal before a Kubernetes or saved-host pane starts.
//!
//! The approved action runs with the scope it needs, but only that one call. `admin` and
//! `approve` actions can never be run this way, and nothing is persisted: a restart revokes every
//! open grant.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    redact::scrub,
    requests::Status,
    runtime::{ACTIONS, CallResult, Runtime, err, params},
    security::token,
};

const MAX_OPEN: usize = 256;
const DEFAULT_TTL_MS: u64 = 10 * 60 * 1000;
const MAX_TTL_MS: u64 = 60 * 60 * 1000;
const MAX_PARAMS_BYTES: usize = 16 * 1024;
const MAX_APPROVAL_DETAIL_CHARS: usize = 2_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApprovalUse {
    Ready,
    Running,
    Spent,
}

pub struct Approval {
    action: String,
    params: Value,
    requested_by: String,
    request: String,
    nonce_hash: String,
    created: Instant,
    expires: Instant,
    usage: ApprovalUse,
    pane_owner: Option<String>,
    retry: bool,
    closed_target: Option<Value>,
    /// Who asked: only an identical caller may redeem it.
    requester: crate::access::Caller,
    /// The token it was requested with, else the connection (`None`: the embedding application).
    binding: Option<String>,
}

#[derive(Default)]
pub struct Approvals {
    items: HashMap<String, Approval>,
    next: u64,
}

pub fn handles(m: &str) -> bool {
    matches!(m, "approval.request" | "approval.status" | "approval.run")
}

#[derive(Deserialize)]
struct Req {
    action: String,
    #[serde(default)]
    params: Value,
    requested_by: Option<String>,
    ttl_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Run {
    approval: String,
    nonce: String,
    action: String,
    #[serde(default)]
    params: Value,
}
#[derive(Deserialize)]
struct Id {
    approval: String,
}

fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Who is speaking beyond their scopes: the token id when the connection authenticated with one,
/// else the connection itself. Two untokened connections hold identical scopes, so scopes alone
/// would not tell them apart.
fn binding() -> Option<String> {
    let ctx = crate::runtime::state::current_ctx()?;
    ctx["token"]
        .as_str()
        .map(|t| format!("token:{t}"))
        .or_else(|| ctx["client"].as_str().map(|c| format!("conn:{c}")))
}

fn pane_approval_owner() -> Option<String> {
    let caller = crate::access::current();
    let (pane, session) = crate::access::spawn_source(&caller)?;
    let ctx = crate::runtime::state::current_ctx().unwrap_or_default();
    let token = ctx["token"].as_str().unwrap_or_default();
    Some(format!("{pane}:{session}:{token}"))
}

/// What asking for a pane-spawn approval found: a yes that was spent now, or a request that waits.
pub(crate) enum SpawnApproval {
    Spent(String),
    Pending(String),
}

impl Runtime {
    /// Pending approvals bound to a pane and its current session. A similarly named request
    /// from an unbound client cannot set a pane's approval indicator.
    pub(crate) fn panes_awaiting_approval(&self) -> HashSet<(String, String)> {
        let now = Instant::now();
        let approvals = self.approvals.locked();
        let requests = self.requests.locked();
        approvals
            .items
            .values()
            .filter(|a| a.usage == ApprovalUse::Ready && a.expires > now)
            .filter_map(|a| {
                let (pane, session) = crate::access::spawn_source(&a.requester)?;
                let request = requests.items.get(&a.request)?;
                (request.status == Status::Pending && request.expires > now)
                    .then(|| (pane.to_owned(), session.to_owned()))
            })
            .collect()
    }

    fn approval_state(&self, a: &Approval, now: Instant) -> &'static str {
        if a.usage != ApprovalUse::Ready {
            return "used";
        }
        let st = self
            .requests
            .locked()
            .items
            .get(&a.request)
            .map(|r| (r.status.clone(), r.answer.clone()));
        match st {
            Some((Status::Answered, Some(Value::Bool(true)))) => {
                if a.expires <= now {
                    "expired"
                } else {
                    "approved"
                }
            }
            Some((Status::Answered, _)) => "denied",
            Some((Status::Cancelled, _)) => "cancelled",
            Some((Status::Expired, _)) => "expired",
            Some((Status::Pending, _)) if a.expires <= now => "expired",
            Some((Status::Pending, _)) => "pending",
            None => "expired",
        }
    }

    fn create_approval(self: &Arc<Self>, a: Req, retry: bool) -> CallResult {
        let spec = ACTIONS
            .iter()
            .find(|s| s.name == a.action)
            .ok_or_else(|| err("not_found", format!("no action {}", a.action)))?;
        if !crate::policy::of(spec).is_some_and(|p| p.approvable) {
            return Err(err(
                "denied",
                "admin and approve actions cannot be run through an approval",
            ));
        }
        let args = if a.params.is_null() {
            json!({})
        } else {
            a.params
        };
        if !args.is_object() || args.to_string().len() > MAX_PARAMS_BYTES {
            return Err(err("invalid_params", "params: an object of at most 16 KiB"));
        }
        if a.action == "workflow.save" {
            Self::validate_workflow_save_approval(&args)?;
        }
        let ttl = a.ttl_ms.unwrap_or(DEFAULT_TTL_MS).clamp(1, MAX_TTL_MS);
        let who = a
            .requested_by
            .map(|s| s.chars().take(64).collect::<String>())
            .unwrap_or_else(|| "client".into());
        let nonce =
            token::random_hex(16).map_err(|e| err("internal", format!("no randomness: {e}")))?;
        // The person approves what the request card shows, and the grant binds the full
        // parameters. Redaction can hide text (an unterminated key marker hides everything after
        // it), so a request whose shown text would differ from its parameters is refused.
        let detail = args.to_string();
        if scrub(&detail, &self.redactions()) != detail {
            return Err(err(
                "invalid_params",
                "params look like they contain a secret, which the approval cannot show; use secret.job with a stored secret name instead",
            ));
        }
        // Keep the original approval display ceiling, applied to the text as shown. Never cut: the
        // approval binds the full parameters, so a request over this limit is refused.
        if detail.chars().count() > MAX_APPROVAL_DETAIL_CHARS {
            return Err(err(
                "invalid_params",
                format!(
                    "params: the approval detail must fit {} characters to be read in full",
                    MAX_APPROVAL_DETAIL_CHARS
                ),
            ));
        }
        let mut open = self.approvals.locked();
        let now = Instant::now();
        open.items.retain(|_, x| {
            (x.usage != ApprovalUse::Spent && x.expires > now)
                || now.duration_since(x.created) < Duration::from_secs(60)
        });
        if open.items.len() >= MAX_OPEN {
            return Err(err("busy", "too many open approvals"));
        }
        let mut review = self.approval_review(&a.action, &args, None);
        if a.action == "workflow.save" {
            review["kind"] = json!("workflow_save");
            review["consequence"] = json!(
                "Saves the displayed definition to the local workflow library. No command runs."
            );
        }
        let closed_target = if matches!(a.action.as_str(), "closed.reopen" | "closed.reopen_last") {
            let target = self.closed_approval_target(&a.action, &args)?;
            review["kind"] = json!("closed_reopen");
            let mut shown = target.clone();
            if let Some(hosts) = shown["hosts"].as_array_mut() {
                for host in hosts.iter_mut().filter_map(Value::as_object_mut) {
                    host.remove("launch_fingerprint");
                }
            }
            review["closed_item"] = shown;
            let mut destination = Vec::new();
            if let Some(hosts) = target["hosts"].as_array() {
                for host in hosts {
                    let label = host["name"].as_str().unwrap_or_default();
                    let address = host["endpoint"].as_str().unwrap_or_default();
                    let port = host["port"]
                        .as_u64()
                        .map(|port| format!(" port {port}"))
                        .unwrap_or_default();
                    let via = host["via"]
                        .as_str()
                        .map(|via| format!(" via {via}"))
                        .unwrap_or_default();
                    destination.push(format!("{label} ({address}{port}{via})"));
                }
            }
            review["consequence"] = if destination.is_empty() {
                json!("Reopens the selected item.")
            } else {
                json!(format!(
                    "Reopens this item and may reconnect to {}.",
                    destination.join(", ")
                ))
            };
            Some(target)
        } else {
            None
        };
        let req = self.request_create_reviewed(
            json!({"kind":"approve","title":format!("{who} asks to run {}", a.action),
                "detail": detail, "agent": who, "timeout_ms": ttl, "on_timeout": false}),
            review,
        )?;
        let request = req["id"].as_str().unwrap_or("").to_string();
        open.next += 1;
        let id = format!("ap{}", open.next);
        open.items.insert(
            id.clone(),
            Approval {
                action: a.action,
                params: args,
                requested_by: who,
                request: request.clone(),
                nonce_hash: token::hash(&nonce),
                created: now,
                expires: now + Duration::from_millis(ttl),
                usage: ApprovalUse::Ready,
                pane_owner: pane_approval_owner(),
                retry,
                closed_target,
                requester: crate::access::current(),
                binding: binding(),
            },
        );
        Ok(
            json!({"approval": id, "request": request, "nonce": nonce, "expires_in_ms": ttl,
            "note": "keep the nonce private: it is the only way to redeem the approval, once"}),
        )
    }

    /// Reuses an existing request for an exact retry from the same pane token and consumes a
    /// person's yes once; says which request's yes was spent, so a call that then fails before it
    /// started anything can give back exactly that one.
    pub(crate) fn pane_spawn_approval_id(
        self: &Arc<Self>,
        method: &str,
        params: &Value,
    ) -> Result<SpawnApproval, crate::proto::ErrorBody> {
        let owner = pane_approval_owner();
        let now = Instant::now();
        let mut open = self.approvals.locked();
        if let Some(grant) = open.items.values_mut().find(|a| {
            a.retry
                && a.usage == ApprovalUse::Ready
                && a.expires > now
                && a.pane_owner == owner
                && a.action == method
                && a.params == *params
        }) {
            match self.approval_state(grant, now) {
                "approved" => {
                    grant.usage = ApprovalUse::Spent;
                    return Ok(SpawnApproval::Spent(grant.request.clone()));
                }
                "pending" => return Ok(SpawnApproval::Pending(grant.request.clone())),
                "expired" => grant.usage = ApprovalUse::Spent,
                state => {
                    return Err(err(
                        "denied",
                        format!("spawn request {} was {state}", grant.request),
                    ));
                }
            }
        }
        drop(open);
        let req = self.create_approval(
            Req {
                action: method.into(),
                params: params.clone(),
                requested_by: crate::access::spawn_source(&crate::access::current())
                    .map(|(pane, _)| format!("pane {pane}")),
                ttl_ms: None,
            },
            true,
        )?;
        req["request"]
            .as_str()
            .map(|id| SpawnApproval::Pending(id.to_owned()))
            .ok_or_else(|| err("internal", "spawn approval has no request id"))
    }

    /// Gives back the yes of request `request` that `pane_spawn_approval_id` spent for a call that
    /// then failed before it started anything, so the person is not asked twice.
    pub(crate) fn pane_spawn_refund(&self, request: &str) {
        let now = Instant::now();
        let mut open = self.approvals.locked();
        if let Some(a) = open.items.values_mut().find(|a| {
            a.request == request && a.retry && a.usage == ApprovalUse::Spent && a.expires > now
        }) {
            a.usage = ApprovalUse::Ready;
        }
    }

    pub(crate) fn approval_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "approval.request" => self.create_approval(params(p)?, false),
            "approval.status" => {
                let a: Id = params(p)?;
                let open = self.approvals.locked();
                let x = open
                    .items
                    .get(&a.approval)
                    .ok_or_else(|| err("not_found", format!("no approval {}", a.approval)))?;
                if let Some(owner) = pane_approval_owner()
                    && x.pane_owner.as_deref() != Some(owner.as_str())
                {
                    return Err(err(
                        "denied",
                        "a pane token may see only its own spawn approvals",
                    ));
                }
                let now = Instant::now();
                Ok(
                    json!({"approval": a.approval, "state": self.approval_state(x, now), "action": x.action,
                    "requested_by": x.requested_by, "request": x.request,
                    "expires_in_ms": x.expires.saturating_duration_since(now).as_millis() as u64}),
                )
            }
            "approval.run" => {
                let a: Run = params(p)?;
                let args = if a.params.is_null() {
                    json!({})
                } else {
                    a.params
                };
                // These actions can return a typed size refusal before starting the pane program.
                let may_refuse_placement = matches!(
                    a.action.as_str(),
                    "kube.open_pane"
                        | "kube.exec_pane"
                        | "kube.logs_pane"
                        | "kube.port_forward"
                        | "host.install_key"
                );
                // Claim under one lock: two racing redeemers cannot both pass.
                let (spec_scope, closed_target) = {
                    let mut open = self.approvals.locked();
                    let now = Instant::now();
                    let x = open
                        .items
                        .get(&a.approval)
                        .ok_or_else(|| err("not_found", format!("no approval {}", a.approval)))?;
                    if let Some(owner) = pane_approval_owner()
                        && x.pane_owner.as_deref() != Some(owner.as_str())
                    {
                        return Err(err(
                            "denied",
                            "a pane token may redeem only its own spawn approvals",
                        ));
                    }
                    if x.requester != crate::access::current() || x.binding != binding() {
                        return Err(err(
                            "denied",
                            "this approval was requested by a different caller or connection",
                        ));
                    }
                    if !same_secret(&x.nonce_hash, &token::hash(&a.nonce)) {
                        return Err(err(
                            "bad_nonce",
                            "the nonce does not belong to this approval",
                        ));
                    }
                    match self.approval_state(x, now) {
                        "used" => return Err(err("replay", "this approval was already used")),
                        "expired" => return Err(err("expired", "this approval has expired")),
                        "denied" | "cancelled" => {
                            return Err(err("denied", "the approval was not granted"));
                        }
                        "pending" => return Err(err("not_approved", "nobody has approved it yet")),
                        _ => {}
                    }
                    if x.action != a.action || x.params != args {
                        return Err(err(
                            "mutated",
                            "the action or params differ from what was approved",
                        ));
                    }
                    let scope = ACTIONS
                        .iter()
                        .find(|s| s.name == a.action)
                        .map(|s| s.scope)
                        .ok_or_else(|| err("not_found", format!("no action {}", a.action)))?;
                    let closed_target = x.closed_target.clone();
                    if let Some(item) = open.items.get_mut(&a.approval) {
                        item.usage = if may_refuse_placement {
                            ApprovalUse::Running
                        } else {
                            ApprovalUse::Spent
                        };
                    }
                    (scope, closed_target)
                };
                let used = || {
                    self.emit(
                        "approval.used",
                        json!({"approval": a.approval, "action": a.action}),
                    );
                };
                if !may_refuse_placement {
                    used();
                }
                // The one approved call runs with the scope it needs; nothing else does.
                let caller = crate::access::current();
                let r = if let Some(shown) = closed_target {
                    // An approval for this action supplies confirmation only. Keep all the
                    // original restrictions and refuse if any of the reviewed hosts changed.
                    let mut args = args;
                    args["confirm"] = Value::Bool(true);
                    self.with_reviewed_close(shown, || self.call(&a.action, args))
                } else if a.action == "workflow.save" {
                    let approved =
                        crate::access::Caller::approved(&caller, &a.action, "control", &args);
                    crate::access::with_caller(Some(approved), || {
                        self.with_workflow_save_approval(|| self.call(&a.action, args))
                    })
                } else if pane_approval_owner().is_some() {
                    if crate::access::spawn_creates(&a.action, &args) {
                        self.invoke_pane_spawn(&caller, &a.action, args, true)
                    } else {
                        self.gate(&caller, &a.action, &args)
                            .and_then(|()| self.call(&a.action, args))
                    }
                } else {
                    // Only this action's scope and the approved targets, never the embedder's
                    // authority; what it starts ends with the grant that asked.
                    let approved =
                        crate::access::Caller::approved(&caller, &a.action, spec_scope, &args);
                    crate::access::with_caller(Some(approved), || self.call(&a.action, args))
                };
                let refused = may_refuse_placement
                    && r.as_ref()
                        .is_ok_and(|v| v["placement"]["reason"] == "minimum_size");
                if may_refuse_placement {
                    if let Some(item) = self.approvals.locked().items.get_mut(&a.approval) {
                        item.usage = if refused {
                            ApprovalUse::Ready
                        } else {
                            ApprovalUse::Spent
                        };
                    }
                    if !refused {
                        used();
                    }
                }
                match r {
                    Ok(v) => Ok(json!({"approval": a.approval, "spent": !refused, "result": v})),
                    Err(e) => Err(err(
                        &e.code,
                        format!("{} (the approval is spent: ask again to retry)", e.message),
                    )),
                }
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
