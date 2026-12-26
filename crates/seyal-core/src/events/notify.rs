//! Outbound inbox notifications (WORK-032), e.g. to a phone.
//!
//! Opt-in and off by default. Core knows only a [`Provider`] interface; the one implementation is
//! `command`: an absolute argv run without a shell, the notice as JSON on stdin, bounded by a
//! timeout and a concurrency cap. Core makes no network call itself: whatever the command does is
//! the user's choice and runs with their privileges.
//!
//! Only allowed types are ever sent (`approval`, `agent_blocked`, `agent_done`, `agent_failed`, `job_finished`).
//! A notice carries a generic title, the type, the id of the exact request/agent/job (so the
//! receiving side can open exactly that item through an authenticated client), and one short
//! redacted line. Terminal output, request `detail` and parameters are never included. Each
//! event is delivered once per run (deduped by the event's log sequence, not by a reusable id).

use crate::sync::LockExt;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::{
    proto::Event,
    runtime::{ActionSpec, CallResult, Runtime, err},
};

pub const TYPES: &[&str] = &[
    "approval",
    "agent_blocked",
    "agent_done",
    "agent_failed",
    "job_finished",
];
const MAX_RUNNING: usize = 4;
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_SEEN: usize = 512;
const MAX_LOG: usize = 50;
static RUNNING: AtomicUsize = AtomicUsize::new(0);

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "notify.config",
        description: "Show or set outbound notifications (opt-in, off by default): enabled, types (approval, agent_blocked, agent_done, agent_failed, job_finished), provider {kind:'command', argv:[absolute path, ...]}. Core makes no network call; the command receives one JSON notice on stdin",
        scope: "admin",
        params: "{enabled?, types?:[string], provider?:{kind:'command', argv:[string]}|null}",
    },
    ActionSpec {
        name: "notify.test",
        description: "Send one synthetic notice through the configured provider and report the result (works even when disabled, never includes real data)",
        scope: "admin",
        params: "{}",
    },
    ActionSpec {
        name: "notify.log",
        description: "Recent delivery attempts: type, id, ok, error (no notice text)",
        scope: "read",
        params: "{}",
    },
];

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
pub struct ProviderCfg {
    pub kind: String,
    pub argv: Vec<String>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    pub enabled: bool,
    pub types: Vec<String>,
    pub provider: Option<ProviderCfg>,
    /// Which events this run has already delivered, so one event is never sent twice. Kept only
    /// for this run (never persisted): an event's durable identity is its log sequence, which a
    /// restart resets, and request/agent ids are reused across restarts — persisting it would
    /// suppress a later, distinct notification whose id happened to repeat.
    #[serde(skip)]
    pub seen: VecDeque<String>,
    #[serde(default)]
    pub log: VecDeque<Value>,
}

/// What a provider is given. Fixed fields only.
#[derive(Serialize, Clone, Debug)]
pub struct Notice {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub id: String,
    pub summary: String,
    pub at_ms: u64,
}

/// A way to deliver a notice. New providers implement this; core never assumes a network.
pub trait Provider: Send {
    fn deliver(&self, n: &Notice) -> Result<(), String>;
}

struct Command(Vec<String>);

impl Provider for Command {
    fn deliver(&self, n: &Notice) -> Result<(), String> {
        use std::{
            io::Write,
            process::{Command as C, Stdio},
        };
        let mut child = C::new(&self.0[0])
            .args(&self.0[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start provider: {e}"))?;
        let body = serde_json::to_vec(n).unwrap_or_default();
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(&body); // a provider that ignores stdin is fine
        }
        let end = std::time::Instant::now() + TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(s)) => return Err(format!("provider exited with {s}")),
                Ok(None) if std::time::Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("provider timed out and was killed".into());
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn provider(cfg: &ProviderCfg) -> Result<Box<dyn Provider>, String> {
    match cfg.kind.as_str() {
        "command" => Ok(Box::new(Command(cfg.argv.clone()))),
        k => Err(format!(
            "provider kind {k:?} is not supported (only command)"
        )),
    }
}

fn validate(c: &ProviderCfg) -> Result<(), String> {
    if c.kind != "command" {
        return Err("provider kind must be command (core has no network provider)".into());
    }
    match c.argv.first() {
        Some(a) if std::path::Path::new(a).is_absolute() && c.argv.len() <= 32 => Ok(()),
        _ => Err("argv[0] must be an absolute path (at most 32 arguments)".into()),
    }
}

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn view(d: &Data) -> Value {
    json!({"enabled": d.enabled, "types": d.types, "allowed_types": TYPES,
        "provider": d.provider, "network": "none (core makes no network call)"})
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "notify.config" => {
            let mut d = rt.more.core.edit()?;
            let n = &mut d.notify;
            if let Some(ts) = p.get("types") {
                let ts: Vec<String> = serde_json::from_value(ts.clone())
                    .map_err(|_| err("invalid_params", "types must be an array of strings"))?;
                if let Some(bad) = ts.iter().find(|t| !TYPES.contains(&t.as_str())) {
                    return Err(err(
                        "invalid_params",
                        format!("type {bad:?} is not allowed (allowed: {TYPES:?})"),
                    ));
                }
                n.types = ts;
            }
            match p.get("provider") {
                Some(Value::Null) => n.provider = None,
                Some(v) => {
                    let c: ProviderCfg = serde_json::from_value(v.clone())
                        .map_err(|_| err("invalid_params", "provider is {kind, argv}"))?;
                    validate(&c).map_err(|e| err("invalid_params", e))?;
                    n.provider = Some(c);
                }
                None => {}
            }
            if let Some(e) = p.get("enabled").and_then(Value::as_bool) {
                if e && n.provider.is_none() {
                    return Err(err("invalid_params", "set a provider before enabling"));
                }
                n.enabled = e;
            }
            let v = view(n);
            drop(d);
            rt.more.core.commit()?;
            Ok(v)
        }
        "notify.test" => {
            let cfg = rt.more.core.d.locked().notify.provider.clone();
            let cfg = cfg.ok_or_else(|| err("not_configured", "no provider is configured"))?;
            let n = Notice {
                kind: "test".into(),
                title: "Seyal test notification".into(),
                id: "test".into(),
                summary: "This is a test; no real data is included".into(),
                at_ms: now_ms(),
            };
            let r = bounded(|| provider(&cfg)?.deliver(&n));
            Ok(json!({"ok": r.is_ok(), "error": r.err()}))
        }
        "notify.log" => Ok(json!(rt.more.core.d.locked().notify.log)),
        _ => Err(err("unknown_method", format!("no action {m}"))),
    }
}

fn bounded(f: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if RUNNING.fetch_add(1, Ordering::SeqCst) >= MAX_RUNNING {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        return Err("too many notifications in flight".into());
    }
    let r = f();
    RUNNING.fetch_sub(1, Ordering::SeqCst);
    r
}

/// Maps an event to (type, id, dedupe state, title, summary source), or none if not notifiable.
fn classify(rt: &Runtime, ev: &Event) -> Option<(&'static str, String, String, String, String)> {
    match ev.kind.as_str() {
        "request.created" => {
            let id = ev.data["id"].as_str()?.to_string();
            let rq = rt.requests.locked();
            let r = rq.items.get(&id)?;
            // only a person's decision is worth a phone buzz; the request's own title is the line
            (r.kind == "approve").then(|| {
                (
                    "approval",
                    id.clone(),
                    "created".into(),
                    "Approval needed".into(),
                    r.title.clone(),
                )
            })
        }
        "agent.state" => {
            let id = ev.data["agent"].as_str()?.to_string();
            let (t, title) = match ev.data["state"].as_str()? {
                "blocked" => ("agent_blocked", "An agent is blocked"),
                "done" => ("agent_done", "An agent finished"),
                "failed" => ("agent_failed", "An agent failed"),
                _ => return None,
            };
            Some((t, id.clone(), t.into(), title.into(), format!("agent {id}")))
        }
        "job.finished" => {
            let id = ev.data["job"]
                .as_str()
                .or_else(|| ev.data["id"].as_str())?
                .to_string();
            Some((
                "job_finished",
                id.clone(),
                "finished".into(),
                "A job finished".into(),
                format!("job {id}"),
            ))
        }
        _ => None,
    }
}

/// Called for every event. Cheap when disabled; delivery happens off the caller's thread. A
/// reported approval is held by the alert policy's grace and delivered from there.
pub(crate) fn on_event(rt: &Runtime, ev: &Event) {
    if !crate::events::alerts::is_early_approval(ev) {
        deliver(rt, ev);
    }
}

/// Sends the notice for `ev` if outbound notifications want it.
pub(crate) fn deliver(rt: &Runtime, ev: &Event) {
    {
        let d = rt.more.core.d.lock().unwrap_or_else(|e| e.into_inner());
        if !d.notify.enabled || d.notify.provider.is_none() {
            return;
        }
    }
    let Some((kind, id, state, title, line)) = classify(rt, ev) else {
        return;
    };
    let cfg = {
        let mut d = rt.more.core.d.lock().unwrap_or_else(|e| e.into_inner());
        let n = &mut d.notify;
        if !n.types.iter().any(|t| t == kind) {
            return;
        }
        // Keyed by the event's durable identity (its log sequence), not by a name or id that
        // repeats: a later, distinct blocked/done/approval for the same agent or request is its
        // own event and is delivered, while the very same event is never delivered twice.
        let key = format!("{kind}:{id}:{state}:{}", ev.seq);
        if n.seen.contains(&key) {
            return; // never deliver the same event twice (this run only)
        }
        n.seen.push_back(key);
        while n.seen.len() > MAX_SEEN {
            n.seen.pop_front();
        }
        n.provider.clone()
    };
    let Some(cfg) = cfg else { return };
    let notice = Notice {
        kind: kind.into(),
        title,
        id: id.clone(),
        summary: clip(&rt.redact_text(&line), 160),
        at_ms: now_ms(),
    };
    let more = rt.more.clone();
    crate::runtime::lifecycle::spawn_tracked_in(&rt.life, move || {
        let r = bounded(|| provider(&cfg)?.deliver(&notice));
        let mut d = more.core.d.lock().unwrap_or_else(|e| e.into_inner());
        d.notify.log.push_back(json!({"type": kind, "id": id, "ok": r.is_ok(), "error": r.err(), "at_ms": notice.at_ms}));
        while d.notify.log.len() > MAX_LOG {
            d.notify.log.pop_front();
        }
        drop(d);
        more.core.save();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dedupe record is kept only for this run: persisting it would, after a restart that
    /// reuses an id, suppress a genuinely new notification.
    #[test]
    fn the_seen_set_is_not_persisted() {
        let mut d = Data::default();
        d.seen.push_back("job_finished:j1:finished:1".into());
        let v = serde_json::to_value(&d).unwrap();
        assert!(v.get("seen").is_none(), "seen was serialized");
        let back: Data = serde_json::from_value(v).unwrap();
        assert!(back.seen.is_empty(), "seen came back from disk");
    }

    /// A later, distinct event with the same (type, id, state) is its own event and is delivered;
    /// only the very same event (same log sequence) is suppressed.
    #[test]
    fn a_distinct_later_event_with_a_reused_id_is_not_suppressed() {
        let rt = Runtime::new();
        rt.call(
            "notify.config",
            json!({"provider": {"kind": "command", "argv": ["/bin/true"]},
                "types": ["job_finished"], "enabled": true}),
        )
        .unwrap();
        let ev = |seq| Event {
            seq,
            kind: "job.finished".into(),
            data: json!({"job": "j1"}),
        };
        deliver(&rt, &ev(1));
        deliver(&rt, &ev(1)); // the very same event again: suppressed
        deliver(&rt, &ev(2)); // a later, distinct finish of the same job: delivered
        let seen = rt.more.core.d.locked().notify.seen.len();
        assert_eq!(seen, 2, "a distinct later event was wrongly deduped");
    }

    #[test]
    fn provider_config_is_validated() {
        let ok = ProviderCfg {
            kind: "command".into(),
            argv: vec!["/bin/true".into()],
        };
        assert!(validate(&ok).is_ok());
        assert!(
            validate(&ProviderCfg {
                kind: "webhook".into(),
                argv: vec![]
            })
            .is_err()
        );
        assert!(
            validate(&ProviderCfg {
                kind: "command".into(),
                argv: vec!["notify-send".into()]
            })
            .is_err()
        );
    }
}
