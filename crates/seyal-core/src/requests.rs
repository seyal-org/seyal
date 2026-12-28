//! Core-owned human requests: approvals, pickers, prompts. Any client can answer, so a terminal
//! popover and a phone are equivalent. Requests expire; nothing is approved by default.

use crate::sync::LockExt;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

const ACP_PERMISSION_TTL_MS: u64 = 60_000;

use crate::runtime::{CallResult, Runtime, err, params};

const MAX_PENDING: usize = 256;
const DEFAULT_TTL: Duration = Duration::from_secs(600);
const MAX_ITEMS: usize = 200;
/// Longest a request may stay open: seven days. A larger `timeout_ms` is clamped to it.
const MAX_TIMEOUT_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const MAX_TITLE: usize = 200;
/// Room for a plugin approval to list every hook, action and pane (see `plugins::approval_detail`).
pub(crate) const MAX_DETAIL: usize = 16_000;
const MAX_ID: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Answered,
    Expired,
    Cancelled,
}

impl Status {
    fn name(&self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Answered => "answered",
            Status::Expired => "expired",
            Status::Cancelled => "cancelled",
        }
    }
}

/// One selectable choice: a stable id and the text shown for it.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
}

/// Limits a prompt's value must meet.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Schema {
    /// `string` (default), `integer`, `number` or `boolean`.
    #[serde(rename = "type")]
    pub ty: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
    pub pattern: Option<String>,
}

pub struct Req {
    pub kind: String,
    pub title: String,
    pub detail: Option<String>,
    pub items: Vec<Item>,
    pub min: usize,
    pub max: usize,
    pub default: Option<Value>,
    pub schema: Option<Schema>,
    pub agent: Option<String>,
    /// Who made the request (the connection's client id, if known).
    pub requester: Option<String>,
    /// The pane that had focus when the request was made; clients give focus back to it.
    pub return_pane: Option<String>,
    pub status: Status,
    pub answer: Option<Value>,
    pub resolved_by: Option<String>,
    pub reason: Option<String>,
    /// Core-computed description of what an approval authorizes (see `approval_review`).
    pub review: Option<Value>,
    /// Idempotency key of the accepted answer.
    pub answer_key: Option<String>,
    /// What the request becomes if it expires unanswered (never an approval).
    pub on_timeout: Option<Value>,
    pub created: Instant,
    pub expires: Instant,
}

#[derive(Default)]
pub struct Requests {
    pub items: HashMap<String, Req>,
    pub next: u64,
    /// Clients that said they can answer, with when that lapses.
    pub responders: HashMap<String, Instant>,
}

impl Requests {
    /// Marks overdue requests expired and returns the ids that just changed.
    pub(crate) fn expire(&mut self) -> Vec<String> {
        let now = Instant::now();
        let mut changed = Vec::new();
        for (id, r) in self.items.iter_mut() {
            if r.status == Status::Pending && r.expires <= now {
                match r.on_timeout.take() {
                    Some(v) => {
                        r.status = Status::Answered;
                        r.answer = Some(v);
                        r.resolved_by = Some("timeout_default".into());
                    }
                    None => r.status = Status::Expired,
                }
                r.reason = Some("timeout".into());
                changed.push(id.clone());
            }
        }
        self.responders.retain(|_, until| *until > now);
        // Keep memory bounded: drop the oldest finished requests.
        if self.items.len() > MAX_PENDING {
            let mut done: Vec<_> = self
                .items
                .iter()
                // A request an approval or a schedule refers to (it carries a review) is not
                // evicted to make room, unless the store is double its bound (HNB-07).
                .filter(|(_, r)| {
                    r.status != Status::Pending
                        && (r.review.is_none() || self.items.len() > 2 * MAX_PENDING)
                })
                .map(|(k, r)| (k.clone(), r.created))
                .collect();
            done.sort_by_key(|x| x.1);
            for (k, _) in done.into_iter().take(self.items.len() - MAX_PENDING) {
                self.items.remove(&k);
            }
        }
        changed
    }
}

/// Text a client shows inside its own approval chrome: control characters (which could move the
/// cursor or fake chrome), bidirectional and zero-width formatting characters are dropped, and
/// the length is bounded. Newlines stay only where the text is a body (`detail`).
fn clean(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !crate::approval_review::is_invisible(*c))
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .take(max)
        .collect()
}

/// A title or requester: one plain line, as an approval shows other people's text (AGT-06).
fn one_line(text: &str, max: usize) -> String {
    crate::approval_review::plain(text)
        .chars()
        .take(max)
        .collect()
}

fn view(id: &str, r: &Req) -> Value {
    json!({"id": id, "kind": r.kind, "title": r.title, "detail": r.detail,
        "options": r.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
        "items": r.items.iter().map(|i| json!({"id": i.id, "label": i.label})).collect::<Vec<_>>(),
        "min": (r.kind == "multi").then_some(r.min), "max": (r.kind == "multi").then_some(r.max),
        "default": r.default, "schema": r.schema.as_ref().map(|s| json!({"type": s.ty, "min": s.min, "max": s.max, "min_len": s.min_len, "max_len": s.max_len, "pattern": s.pattern})),
        "agent": r.agent, "requester": r.requester, "return_pane": r.return_pane,
        "status": r.status.name(), "answer": r.answer, "resolved_by": r.resolved_by, "reason": r.reason,
        "age_secs": r.created.elapsed().as_secs(),
        "expires_in_ms": (r.status == Status::Pending)
            .then(|| r.expires.saturating_duration_since(Instant::now()).as_millis() as u64),
        "review": r.review})
}

/// Ranks `query` against `text`: prefix, substring, then in-order letters; None if it does not
/// match. Lower is better.
fn rank(text: &str, query: &str) -> Option<usize> {
    let (t, q) = (text.to_lowercase(), query.to_lowercase());
    if q.is_empty() {
        return Some(0);
    }
    if t.starts_with(&q) {
        return Some(1);
    }
    if let Some(i) = t.find(&q) {
        return Some(2 + i);
    }
    let mut it = t.chars();
    q.chars()
        .all(|c| it.any(|x| x == c))
        .then_some(1000 + t.len())
}

fn check_value(schema: &Schema, v: &Value) -> Result<(), String> {
    match schema.ty.as_deref().unwrap_or("string") {
        "string" => {
            let t = v.as_str().ok_or("value must be a string")?;
            let n = t.chars().count();
            if let Some(m) = schema.min_len.filter(|m| n < *m) {
                return Err(format!("value is shorter than {m} characters"));
            }
            if let Some(m) = schema.max_len.filter(|m| n > *m) {
                return Err(format!("value is longer than {m} characters"));
            }
            if let Some(p) = &schema.pattern {
                let re = regex::Regex::new(p).map_err(|_| "the request's pattern is invalid")?;
                if !re.is_match(t) {
                    return Err("value does not match the required pattern".into());
                }
            }
        }
        "integer" | "number" => {
            let n = if schema.ty.as_deref() == Some("integer") {
                v.as_i64()
                    .map(|i| i as f64)
                    .ok_or("value must be an integer")?
            } else {
                v.as_f64().ok_or("value must be a number")?
            };
            if schema.min.is_some_and(|m| n < m) || schema.max.is_some_and(|m| n > m) {
                return Err("value is outside the allowed range".into());
            }
        }
        "boolean" => {
            v.as_bool().ok_or("value must be true or false")?;
        }
        _ => return Err("schema type must be string, integer, number or boolean".into()),
    }
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct Create {
    kind: String,
    title: String,
    detail: Option<String>,
    #[serde(default)]
    options: Vec<Value>,
    agent: Option<String>,
    timeout_ms: Option<u64>,
    default: Option<Value>,
    schema: Option<Schema>,
    min: Option<usize>,
    max: Option<usize>,
    pane: Option<String>,
    /// wait (default) | fail: refuse at once when no client has said it can answer.
    if_no_responder: Option<String>,
    /// The answer taken when nobody answers in time (never `true` for an approval).
    on_timeout: Option<Value>,
}
#[derive(Deserialize)]
struct Answer {
    id: String,
    approve: Option<bool>,
    value: Option<Value>,
    values: Option<Vec<String>>,
    #[serde(default)]
    cancel: bool,
    reason: Option<String>,
    client: Option<String>,
    answer_key: Option<String>,
}
#[derive(Deserialize)]
struct Responder {
    client: String,
    /// Stays a responder this long without renewing; 0 withdraws.
    ttl_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Wait {
    id: String,
    timeout_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Items {
    id: String,
    query: Option<String>,
    limit: Option<usize>,
}

fn ctx_client() -> Option<String> {
    crate::runtime::state::current_ctx().and_then(|c| c["client"].as_str().map(String::from))
}

fn parse_items(options: &[Value]) -> Result<Vec<Item>, crate::proto::ErrorBody> {
    if options.len() > MAX_ITEMS {
        return Err(err(
            "invalid_params",
            format!("at most {MAX_ITEMS} options"),
        ));
    }
    let mut out: Vec<Item> = Vec::new();
    for o in options {
        let (id, label) = match o {
            Value::String(t) => (t.clone(), t.clone()),
            Value::Object(m) => {
                let id = m.get("id").and_then(Value::as_str);
                let label = m.get("label").and_then(Value::as_str);
                match (id, label) {
                    (Some(i), Some(l)) => (i.to_string(), l.to_string()),
                    (Some(i), None) => (i.to_string(), i.to_string()),
                    _ => return Err(err("invalid_params", "an option needs an id")),
                }
            }
            _ => return Err(err("invalid_params", "options are strings or {id, label}")),
        };
        if id.is_empty() || id.len() > MAX_ID || id.chars().any(char::is_control) {
            return Err(err(
                "invalid_params",
                "option ids are 1..=64 bytes without controls",
            ));
        }
        if out.iter().any(|i| i.id == id) {
            return Err(err("invalid_params", format!("duplicate option id {id}")));
        }
        out.push(Item {
            id,
            label: clean(&label, MAX_TITLE),
        });
    }
    Ok(out)
}

impl Runtime {
    /// Routes one exact ACP permission request to the existing Core request queue. The provider
    /// option ids are the pick ids, so a person’s answer can only return an option ACP offered.
    /// The caller has no grant/policy shortcut here; qualification must add one explicitly.
    pub(crate) fn request_acp_permission(
        self: &Arc<Self>,
        request: &crate::agents::acp::PermissionRequest,
    ) -> Result<Option<crate::agents::acp::PermissionDecision>, crate::agents::acp::PermissionError> {
        use crate::agents::acp::PermissionError;
        if request.options.is_empty() || request.options.len() > MAX_ITEMS {
            return Err(PermissionError::CoreUnavailable);
        }
        let mut options = Vec::with_capacity(request.options.len());
        for option in &request.options {
            if option.option_id.is_empty()
                || option.option_id.len() > MAX_ID
                || option.option_id.chars().any(char::is_control)
            {
                return Err(PermissionError::CoreUnavailable);
            }
            let label = if option.kind.is_empty() {
                option.name.clone()
            } else {
                format!("{} ({})", option.name, option.kind)
            };
            options.push(json!({"id":option.option_id,"label":label}));
        }
        let title = request
            .tool_call
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| format!("ACP permission: {}", one_line(s, MAX_TITLE / 2)))
            .unwrap_or_else(|| "ACP permission request".into());
        let detail = request
            .tool_call
            .get("kind")
            .and_then(Value::as_str)
            .map(|kind| format!("The ACP agent requests permission for tool kind: {}", one_line(kind, MAX_TITLE)))
            .unwrap_or_else(|| "Review the agent’s tool request and choose one of its advertised options.".into());
        let review = json!({
            "kind":"acp_permission",
            "run_id":request.binding.run_id,
            "connection_id":request.binding.connection_id,
            "session":request.binding.session,
            "generation":request.binding.generation,
            "request_id":request.request_id,
            "tool_kind":request.tool_call.get("kind"),
            "tool_title":request.tool_call.get("title"),
            "options":request.options.iter().map(|option| json!({"option_id":option.option_id,"name":option.name,"kind":option.kind})).collect::<Vec<_>>(),
            "effect":"The chosen option id is returned to this exact ACP request. ACP mediates agent permission but does not sandbox the process."
        });
        let created = self
            .request_create_reviewed(
                json!({
                    "kind":"pick",
                    "title":title,
                    "detail":detail,
                    "agent":request.binding.run_id,
                    "options":options,
                    "timeout_ms":ACP_PERMISSION_TTL_MS
                }),
                review,
            )
            .map_err(|_| PermissionError::CoreUnavailable)?;
        let id = created["id"].as_str().ok_or(PermissionError::CoreUnavailable)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ACP_PERMISSION_TTL_MS);
        let waited = loop {
            let still_bound = {
                let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                registry.by_run.get(&request.binding.run_id).is_some_and(|run| {
                    run.connection_id == request.binding.connection_id
                        && run.session == request.binding.session
                        && run.generation == request.binding.generation
                })
            };
            if !still_bound {
                self.withdraw_request(id, "acp_run_ended");
                return Err(PermissionError::RunEnded);
            }
            let cancelled = {
                let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                registry.by_run.get(&request.binding.run_id)
                    .is_some_and(|run| run.status == crate::agents::acp::managed::Status::CancelRequested)
            };
            if cancelled {
                self.withdraw_request(id, "acp_turn_cancelled");
                return Ok(None);
            }
            let waiting = self
                .request_call("request.wait", json!({"id":id,"timeout_ms":250}))
                .map_err(|_| PermissionError::CoreUnavailable)?;
            if waiting["status"] != "pending" || std::time::Instant::now() >= deadline {
                break waiting;
            }
            let cancelled = {
                let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                registry.by_run.get(&request.binding.run_id)
                    .is_some_and(|run| run.status == crate::agents::acp::managed::Status::CancelRequested)
            };
            if cancelled {
                self.withdraw_request(id, "acp_turn_cancelled");
                return Ok(None);
            }
        };
        let cancelled = {
            let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            registry.by_run.get(&request.binding.run_id)
                .is_some_and(|run| run.status == crate::agents::acp::managed::Status::CancelRequested)
        };
        if cancelled {
            self.withdraw_request(id, "acp_turn_cancelled");
            return Ok(None);
        }
        if waited["status"] != "answered" {
            if waited["status"] == "pending" {
                self.withdraw_request(id, "acp_permission_expired");
            }
            return Ok(None);
        }
        let Some(option_id) = waited["answer"].as_str().map(str::to_owned) else {
            return Ok(None);
        };
        let decision = request.decision(Some(option_id));
        if request.accepted_option(&decision).is_none() {
            return Ok(None);
        }
        Ok(Some(decision))
    }

    /// Creates a request. `review` is Core's own description of what an approval authorizes; no
    /// client can supply it through `request.create`.
    pub(crate) fn create_request(self: &Arc<Self>, a: Create, review: Option<Value>) -> CallResult {
        if !matches!(a.kind.as_str(), "approve" | "pick" | "multi" | "prompt") {
            return Err(err(
                "invalid_params",
                "kind must be approve, pick, multi or prompt",
            ));
        }
        let items = parse_items(&a.options)?;
        if !matches!(a.kind.as_str(), "pick" | "multi") && !items.is_empty() {
            return Err(err("invalid_params", "only pick and multi take options"));
        }
        if a.kind != "prompt" && (a.schema.is_some() || a.default.is_some()) {
            return Err(err("invalid_params", "schema and default are for prompts"));
        }
        if let Some(pat) = a.schema.as_ref().and_then(|s| s.pattern.as_ref())
            && regex::Regex::new(pat).is_err()
        {
            return Err(err("invalid_params", "pattern is not a valid expression"));
        }
        if let Some(d) = &a.default {
            let schema = a.schema.clone().unwrap_or_default();
            check_value(&schema, d).map_err(|m| err("invalid_params", format!("default: {m}")))?;
        }
        let (min, max) = (a.min.unwrap_or(1), a.max.unwrap_or(items.len().max(1)));
        if a.kind == "multi" && (min > max || max > items.len().max(1)) {
            return Err(err(
                "invalid_params",
                "min must not exceed max, and max not the option count",
            ));
        }
        let mut rq = self.requests.locked();
        let swept = rq.expire();
        match a.if_no_responder.as_deref() {
            None | Some("wait") => {}
            Some("fail") => {
                if rq.responders.is_empty() {
                    return Err(err(
                        "no_responder",
                        "no client has said it can answer requests (request.responder)",
                    ));
                }
            }
            Some(_) => {
                return Err(err("invalid_params", "if_no_responder is wait or fail"));
            }
        }
        if let Some(v) = &a.on_timeout {
            let valid = match a.kind.as_str() {
                "approve" => *v == json!(false),
                "pick" => v.as_str().is_some_and(|x| items.iter().any(|o| o.id == x)),
                "prompt" => v.as_str().is_some_and(|x| x.len() <= 4096),
                _ => false,
            };
            if !valid {
                return Err(err(
                    "invalid_params",
                    "on_timeout: false for approve (never true), an option for pick, text for prompt",
                ));
            }
        }
        if rq
            .items
            .values()
            .filter(|r| r.status == Status::Pending)
            .count()
            >= MAX_PENDING
        {
            return Err(err("busy", "too many pending requests"));
        }
        rq.next += 1;
        let id = format!("r{}", rq.next);
        let now = Instant::now();
        // An empty list is an explicit non-answer, never a request nobody can satisfy.
        let empty = matches!(a.kind.as_str(), "pick" | "multi") && items.is_empty();
        let focused = self.model.locked().focused_pane();
        rq.items.insert(
            id.clone(),
            Req {
                kind: a.kind,
                title: one_line(&a.title, MAX_TITLE),
                detail: a.detail.map(|d| clean(&d, MAX_DETAIL)),
                items,
                min,
                max,
                default: a.default,
                schema: a.schema,
                agent: a.agent.map(|x| clean(&x, MAX_ID)),
                requester: ctx_client().map(|c| one_line(&c, MAX_ID)),
                return_pane: a.pane.or(focused),
                status: if empty {
                    Status::Cancelled
                } else {
                    Status::Pending
                },
                answer: empty.then(|| json!({"cancelled": true, "reason": "no_options"})),
                resolved_by: None,
                reason: empty.then(|| "no_options".to_string()),
                review,
                answer_key: None,
                on_timeout: a.on_timeout,
                created: now,
                expires: now
                    + a.timeout_ms
                        .map(|ms| Duration::from_millis(ms.min(MAX_TIMEOUT_MS)))
                        .unwrap_or(DEFAULT_TTL),
            },
        );
        let responders = rq.responders.len();
        drop(rq);
        for old in swept {
            self.emit("request.withdrawn", json!({"id": old, "reason": "expired"}));
        }
        if empty {
            return Ok(json!({"id": id, "status": "cancelled", "reason": "no_options"}));
        }
        self.emit("request.created", json!({"id": id}));
        // Nothing is decided here: the caller gets an id to wait on, never an approval.
        Ok(json!({"id": id, "status": "requires_input", "responders": responders}))
    }

    /// The schedule or subscription that pending request `id` asks to approve, if any.
    fn schedule_to_bind(&self, id: &str) -> Option<String> {
        let rq = self.requests.locked();
        rq.items
            .get(id)
            .filter(|r| r.status == Status::Pending && r.expires > Instant::now())
            .and_then(|r| r.review.as_ref())
            .filter(|v| v["approve_via"]["action"] == "schedule.approve")
            .and_then(|v| v["approve_via"]["params"]["id"].as_str().map(String::from))
    }

    /// `request.create` for Core's own callers, with the Core-computed `review` attached before
    /// any client can see the request.
    pub(crate) fn request_create_reviewed(self: &Arc<Self>, p: Value, review: Value) -> CallResult {
        self.create_request(params(p)?, Some(review))
    }
}

impl Runtime {
    /// Marks overdue requests expired and tells every client to withdraw them. Called by the
    /// runtime's sweeper so a timeout reaches clients without anyone asking.
    pub(crate) fn sweep_requests(self: &Arc<Self>) {
        let changed = self.requests.locked().expire();
        if !changed.is_empty() {
            self.request_cv.notify_all();
        }
        for id in changed {
            self.emit("request.withdrawn", json!({"id": id, "reason": "expired"}));
        }
        // A held config change whose request lapsed keeps the approved value; one that waits
        // out the pause after a no is asked about when it is over.
        self.consent_settle();
    }

    /// Resolves every pending request as cancelled with `reason`, so whoever waits on one (an
    /// agent) gets a denied answer instead of hanging, and tells every client to withdraw it.
    /// Used when the service stops; returns how many were withdrawn.
    pub(crate) fn withdraw_pending_requests(&self, reason: &str) -> usize {
        let ids: Vec<String> = {
            let mut rq = self.requests.locked();
            let mut ids = vec![];
            for (id, r) in rq.items.iter_mut() {
                if r.status == Status::Pending {
                    r.status = Status::Cancelled;
                    r.reason = Some(reason.to_owned());
                    r.answer = Some(json!({"cancelled": true, "reason": reason}));
                    r.resolved_by = Some("core".into());
                    ids.push(id.clone());
                }
            }
            ids
        };
        if !ids.is_empty() {
            self.request_cv.notify_all();
        }
        for id in &ids {
            self.emit(
                "request.withdrawn",
                json!({"id": id, "reason": reason, "by": "core"}),
            );
        }
        ids.len()
    }

    /// Core's own withdrawal of one pending request (for example a held change the file no
    /// longer asks for): it needs no caller's scope and is recorded as Core's.
    pub(crate) fn withdraw_request(&self, id: &str, reason: &str) {
        let done = {
            let mut rq = self.requests.locked();
            match rq.items.get_mut(id) {
                Some(r) if r.status == Status::Pending => {
                    r.status = Status::Cancelled;
                    r.reason = Some(reason.to_owned());
                    r.answer = Some(json!({"cancelled": true, "reason": reason}));
                    r.resolved_by = Some("core".into());
                    true
                }
                _ => false,
            }
        };
        if done {
            self.request_cv.notify_all();
            self.emit(
                "request.withdrawn",
                json!({"id": id, "reason": reason, "by": "core"}),
            );
        }
    }

    pub(crate) fn request_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "request.create" => self.create_request(params(p)?, None),
            "request.list" => {
                let swept = self.requests.locked().expire();
                for old in swept {
                    self.emit("request.withdrawn", json!({"id": old, "reason": "expired"}));
                }
                #[derive(Deserialize)]
                struct L {
                    status: Option<String>,
                    #[serde(flatten)]
                    page: crate::paging::Page,
                }
                let a: L = params(p)?;
                if let Some(s) = a.status.as_deref()
                    && !["pending", "answered", "expired", "cancelled"].contains(&s)
                {
                    return Err(err(
                        "invalid_params",
                        "status is pending, answered, expired or cancelled",
                    ));
                }
                let rq = self.requests.locked();
                let mut v: Vec<_> = rq
                    .items
                    .iter()
                    .filter(|(_, r)| a.status.as_deref().is_none_or(|s| r.status.name() == s))
                    .map(|(k, r)| (r.created, view(k, r)))
                    .collect();
                v.sort_by_key(|x| x.0);
                crate::paging::listing(v.into_iter().map(|x| x.1).collect(), a.page)
            }
            "request.items" => {
                let a: Items = params(p)?;
                let rq = self.requests.locked();
                let r = rq
                    .items
                    .get(&a.id)
                    .ok_or_else(|| err("not_found", format!("no request {}", a.id)))?;
                let q = a.query.unwrap_or_default();
                let mut hits: Vec<(usize, usize, &Item)> = r
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, it)| {
                        rank(&it.label, &q)
                            .or_else(|| rank(&it.id, &q))
                            .map(|k| (k, i, it))
                    })
                    .collect();
                hits.sort_by_key(|h| (h.0, h.1));
                let total = hits.len();
                let shown: Vec<Value> = hits
                    .into_iter()
                    .take(a.limit.unwrap_or(MAX_ITEMS).min(MAX_ITEMS))
                    .map(|(_, _, it)| json!({"id": it.id, "label": it.label}))
                    .collect();
                Ok(json!({"items": shown, "matches": total, "empty": r.items.is_empty()}))
            }
            "request.answer" | "request.cancel" => {
                let mut a: Answer = params(p)?;
                if method == "request.cancel" {
                    a.cancel = true;
                }
                let client = ctx_client().or_else(|| a.client.clone());
                // A held config change is answered, or dismissed, by a person only.
                self.consent_guard(&a.id)?;
                // An approval of a schedule or subscription is recorded by the same binding as
                // `schedule.approve`, whichever client answers: approve_via is not advice. It is
                // made after the answer is recorded, so a request that expired or was denied in
                // the meantime never leaves its schedule approved.
                let bind = if !a.cancel && a.approve == Some(true) {
                    self.schedule_to_bind(&a.id)
                } else {
                    None
                };
                let mut rq = self.requests.locked();
                let swept = rq.expire();
                let r = rq
                    .items
                    .get_mut(&a.id)
                    .ok_or_else(|| err("not_found", format!("no request {}", a.id)))?;
                // A routed agent prompt is answered by a person; an agent must not be able to
                // dismiss it so that nobody is asked.
                if a.cancel
                    && r.review
                        .as_ref()
                        .is_some_and(|v| v["kind"] == "agent_prompt")
                    && !crate::access::current().has("approve")
                {
                    return Err(err(
                        "denied",
                        "an agent's approval prompt is dismissed only by a person (scope approve)",
                    ));
                }
                // Only the requester's own connection, or approve, cancels a request (HNB-07).
                if a.cancel
                    && !crate::access::current().has("approve")
                    && !(r.requester.is_some()
                        && r.requester == ctx_client().map(|c| one_line(&c, MAX_ID)))
                {
                    return Err(err(
                        "denied",
                        "a request is cancelled by the connection that made it or by a caller with scope approve",
                    ));
                }
                if r.status != Status::Pending {
                    // The same answer repeated (a lost reply, a retry) is acknowledged, not applied twice.
                    if r.status == Status::Answered
                        && a.answer_key.is_some()
                        && r.answer_key == a.answer_key
                    {
                        return Ok(json!({"repeated": true}));
                    }
                    if r.status == Status::Cancelled && a.cancel {
                        return Ok(json!({"cancelled": true, "repeated": true}));
                    }
                    // One resolution wins; a later or stale reply learns how it ended.
                    let by = r.resolved_by.clone().unwrap_or_else(|| "nobody".into());
                    let msg = format!("request is no longer pending: {} by {by}", r.status.name());
                    drop(rq);
                    for old in swept {
                        self.emit("request.withdrawn", json!({"id": old, "reason": "expired"}));
                    }
                    return Err(err("conflict", msg));
                }
                let cancel_reason = a.cancel.then(|| {
                    a.reason
                        .as_deref()
                        .map_or_else(|| "cancelled".into(), |text| clean(text, MAX_ID))
                });
                let (status, answer) = if let Some(reason) = &cancel_reason {
                    (
                        Status::Cancelled,
                        json!({"cancelled": true, "reason": reason}),
                    )
                } else {
                    let answer = match r.kind.as_str() {
                        "approve" => json!(
                            a.approve
                                .ok_or_else(|| err("invalid_params", "approve is required"))?
                        ),
                        "pick" => {
                            let v = a
                                .value
                                .ok_or_else(|| err("invalid_params", "value is required"))?;
                            if !v
                                .as_str()
                                .is_some_and(|s| r.items.iter().any(|o| o.id == s))
                            {
                                return Err(err(
                                    "invalid_params",
                                    "value must be one of the options",
                                ));
                            }
                            v
                        }
                        "multi" => {
                            let mut v = a
                                .values
                                .ok_or_else(|| err("invalid_params", "values is required"))?;
                            if v.iter().any(|x| !r.items.iter().any(|o| &o.id == x)) {
                                return Err(err(
                                    "invalid_params",
                                    "every value must be one of the options",
                                ));
                            }
                            let n = v.len();
                            v.sort();
                            v.dedup();
                            if v.len() != n {
                                return Err(err("invalid_params", "values must not repeat"));
                            }
                            if n < r.min || n > r.max {
                                return Err(err(
                                    "invalid_params",
                                    format!("choose between {} and {} options", r.min, r.max),
                                ));
                            }
                            // Stable order: as the options were listed.
                            let ordered: Vec<&str> = r
                                .items
                                .iter()
                                .filter(|o| v.contains(&o.id))
                                .map(|o| o.id.as_str())
                                .collect();
                            json!(ordered)
                        }
                        _ => {
                            let v = a
                                .value
                                .or_else(|| r.default.clone())
                                .ok_or_else(|| err("invalid_params", "value is required"))?;
                            check_value(&r.schema.clone().unwrap_or_default(), &v)
                                .map_err(|m| err("invalid_params", m))?;
                            v
                        }
                    };
                    (Status::Answered, answer)
                };
                r.status = status;
                r.reason = cancel_reason;
                r.answer = Some(answer);
                r.answer_key = a.answer_key.map(|k| k.chars().take(128).collect());
                r.resolved_by = Some(client.clone().unwrap_or_else(|| "answer".into()));
                let reason = if a.cancel { "cancelled" } else { "answered" };
                drop(rq);
                self.request_cv.notify_all();
                for old in swept {
                    self.emit("request.withdrawn", json!({"id": old, "reason": "expired"}));
                }
                self.emit(
                    if a.cancel {
                        "request.cancelled"
                    } else {
                        "request.answered"
                    },
                    json!({"id": a.id, "by": client}),
                );
                self.emit(
                    "request.withdrawn",
                    json!({"id": a.id, "reason": reason, "by": client}),
                );
                // A held config-file change takes effect (or is declined) as soon as it is answered.
                self.consent_settle();
                if let Some(sched) = bind {
                    self.call(
                        "schedule.approve",
                        json!({"id": sched, "via_request": a.id}),
                    )?;
                }
                Ok(Value::Null)
            }
            "request.responder" => {
                let a: Responder = params(p)?;
                if a.client.is_empty() || a.client.len() > 64 {
                    return Err(err("invalid_params", "client must be 1..64 characters"));
                }
                let mut rq = self.requests.locked();
                rq.expire();
                match a.ttl_ms.unwrap_or(60_000) {
                    0 => {
                        rq.responders.remove(&a.client);
                    }
                    ms => {
                        if rq.responders.len() >= 64 && !rq.responders.contains_key(&a.client) {
                            return Err(err("busy", "too many responders"));
                        }
                        rq.responders.insert(
                            a.client,
                            Instant::now() + Duration::from_millis(ms.min(3_600_000)),
                        );
                    }
                }
                Ok(json!({"responders": rq.responders.len()}))
            }
            "request.wait" => {
                let a: Wait = params(p)?;
                let end = Instant::now() + crate::pool::wait(a.timeout_ms, 60_000);
                let mut rq = self.requests.locked();
                let mut gone = false;
                loop {
                    let swept = rq.expire();
                    if !swept.is_empty() {
                        drop(rq);
                        for old in swept {
                            self.emit("request.withdrawn", json!({"id": old, "reason": "expired"}));
                        }
                        rq = self.requests.locked();
                    }
                    let r = rq
                        .items
                        .get(&a.id)
                        .ok_or_else(|| err("not_found", format!("no request {}", a.id)))?;
                    let left = end.saturating_duration_since(Instant::now());
                    if r.status != Status::Pending || left.is_zero() || self.life.stopping() || gone
                    {
                        return Ok(view(&a.id, r));
                    }
                    let until_expiry = r.expires.saturating_duration_since(Instant::now());
                    rq = self
                        .request_cv
                        .wait_timeout(
                            rq,
                            left.min(until_expiry)
                                .min(crate::runtime::lifecycle::WAIT_SLICE)
                                .max(Duration::from_millis(5)),
                        )
                        .unwrap_or_else(crate::sync::recover)
                        .0;
                    // Looked at with the lock released: the check reads a socket and the token store.
                    drop(rq);
                    gone = crate::runtime::lifecycle::cancelled();
                    rq = self.requests.locked();
                }
            }
            "attention.list" => {
                let mut items = vec![];
                {
                    let mut rq = self.requests.locked();
                    rq.expire();
                    for (k, r) in rq.items.iter().filter(|(_, r)| r.status == Status::Pending) {
                        items.push(json!({"type": "request", "id": k, "title": r.title, "agent": r.agent, "age_secs": r.created.elapsed().as_secs()}));
                    }
                }
                for a in self
                    .call("agent.list", json!({}))?
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    if a["state"] == "blocked" {
                        items.push(json!({"type": "agent_blocked", "agent": a["agent"], "source": a["source"], "since_secs": a["state_secs"]}));
                    }
                }
                Ok(json!(items))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
