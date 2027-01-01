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
//! redacted line. Terminal output, request `detail` and parameters are never included.
//!
//! News is sent once per episode: an agent that stays blocked (or done, or failed) is one notice
//! until it moves on, also across a live handoff, which keeps its process.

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
    /// What has been sent. Saved, so each key must stay true after a restart: an agent's episode
    /// names its process, and anything keyed by a reusable request or job id names this run.
    #[serde(default)]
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
                "idle" if ev.data["turn_finished"] == true => ("agent_done", "An agent finished"),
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
    end_episodes(rt, ev);
    if !crate::events::alerts::is_early_approval(ev) {
        deliver(rt, ev);
    }
}

/// Tells this run's keys from those of an earlier one (request and job ids are reused).
fn run_id() -> u64 {
    static RUN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *RUN.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64)
    })
}

/// The process behind a session: the same across a live handoff, new after a restart.
fn process_of(rt: &Runtime, session: &str) -> Option<i32> {
    rt.get(session).ok().and_then(|s| s.leader_pid())
}

fn process_of_agent(rt: &Runtime, agent: &str) -> Option<i32> {
    let session = rt.agents.locked().get(agent).map(|a| a.session.clone())?;
    process_of(rt, &session)
}

/// An agent that moved on ends its episodes, so the next one is news again. An `unknown` screen
/// ends nothing: it is how a redraw, or a successor's first look, can read.
fn end_episodes(rt: &Runtime, ev: &Event) {
    if ev.kind != "agent.state" {
        return;
    }
    let (Some(agent), Some(state)) = (ev.data["agent"].as_str(), ev.data["state"].as_str()) else {
        return;
    };
    let ended: &[&str] = match state {
        "working" => &["agent_blocked", "approval", "agent_done", "agent_failed"],
        "blocked" => &["agent_done", "agent_failed"],
        "idle" | "done" | "failed" => &["agent_blocked", "approval"],
        _ => return,
    };
    let prefixes: Vec<String> = ended.iter().map(|k| format!("{k}:{agent}:")).collect();
    let changed = {
        let mut d = rt.more.core.d.locked();
        let before = d.notify.seen.len();
        d.notify
            .seen
            .retain(|k| !prefixes.iter().any(|p| k.starts_with(p)));
        before != d.notify.seen.len()
    };
    if changed {
        rt.more.core.save();
    }
}

/// The key under which `ev` counts as already sent.
fn episode_key(rt: &Runtime, ev: &Event, kind: &str, id: &str, state: &str) -> String {
    match ev.kind.as_str() {
        "agent.state" => {
            let process = process_of_agent(rt, id).unwrap_or_default();
            format!("{kind}:{id}:{process}")
        }
        "request.created" => {
            // A prompt asked again (lapsed, or by a successor) is the same news.
            let asked = rt.requests.locked().items.get(id).and_then(|r| {
                let v = r.review.as_ref()?;
                Some((
                    r.agent.clone()?,
                    v["session"].as_str()?.to_string(),
                    v["digest"].as_str()?.to_string(),
                ))
            });
            match asked {
                Some((agent, session, digest)) => {
                    let process = process_of(rt, &session).unwrap_or_default();
                    format!("{kind}:{agent}:{process}:{digest}")
                }
                None => format!("{kind}:{id}:{state}:{}", run_id()),
            }
        }
        // Each finish of a job is its own news; the same event is not sent twice.
        _ => format!("{kind}:{id}:{state}:{}:{}", run_id(), ev.seq),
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
    if super::alerts::is_snoozed_news(rt, ev) {
        return;
    }
    let key = episode_key(rt, ev, kind, &id, &state);
    // A submitted turn's own completion names it: a later turn is news even if no work was seen.
    let turn = ev.data["submission"]["generation"]
        .as_u64()
        .map(|g| format!("{key}#{g}"));
    let cfg = {
        let mut d = rt.more.core.d.locked();
        let n = &mut d.notify;
        if !n.types.iter().any(|t| t == kind) {
            return;
        }
        let sent = n.seen.contains(&key);
        let later_turn = turn.as_ref().is_some_and(|t| {
            let of_key = format!("{key}#");
            !n.seen.contains(t) && n.seen.iter().any(|k| k.starts_with(&of_key))
        });
        let marked = turn.filter(|t| !n.seen.contains(t));
        let unmarked = marked.is_none();
        n.seen.extend(marked);
        if sent && !later_turn {
            drop(d);
            if !unmarked {
                rt.more.core.save();
            }
            return;
        }
        if !sent {
            n.seen.push_back(key);
        }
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

    fn watching(types: &[&str]) -> Arc<Runtime> {
        let rt = Runtime::new();
        rt.call(
            "notify.config",
            json!({"provider": {"kind": "command", "argv": ["/bin/true"]},
                "types": types, "enabled": true}),
        )
        .unwrap();
        rt
    }

    fn state(seq: u64, state: &str, generation: Option<u64>) -> Event {
        let mut data = json!({"agent": "w", "state": state});
        if let Some(g) = generation {
            data["submission"] = json!({"session": "s1", "generation": g});
            data["turn_finished"] = json!(true);
        }
        Event {
            seq,
            kind: "agent.state".into(),
            data,
        }
    }

    fn notices(rt: &Arc<Runtime>, events: &[Event]) -> usize {
        let mut sent = 0;
        for ev in events {
            let held = rt.more.core.d.locked().notify.seen.clone();
            on_event(rt, ev);
            let now = rt.more.core.d.locked().notify.seen.clone();
            // A new episode adds the key itself, not only a turn's mark.
            sent += usize::from(now.iter().any(|k| !k.contains('#') && !held.contains(k)));
        }
        sent
    }

    #[test]
    fn p20c_snooze_holds_ordinary_notifications_and_keeps_requests() {
        let rt = watching(&["agent_done", "agent_failed", "agent_blocked", "approval"]);
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"w", "argv":["/bin/sh","-c","sleep 30"],
                }),
            )
            .unwrap();
        let session = &started["session"];
        let snooze = |until| {
            rt.call(
                "agent.snooze",
                json!({"agent":"w", "for_ms":0, "until_ms":until}),
            )
            .unwrap()
        };
        snooze(now_ms() + 60_000);
        let event = |seq, status, kind: Option<&str>| {
            let mut ev = state(seq, status, None);
            ev.data["session"] = session.clone();
            if let Some(kind) = kind {
                ev.data["wait"] = json!({"kind":kind, "source":"observed"});
            }
            ev
        };
        for (seq, status) in [(1, "done"), (2, "failed"), (3, "idle")] {
            let mut ordinary = event(seq, status, None);
            ordinary.data["turn_finished"] = json!(status == "idle");
            crate::events::alerts::on_event(&rt, &ordinary);
            assert_eq!(notices(&rt, &[ordinary]), 0, "{status}");
        }
        assert!(
            rt.call("alert.list", json!({})).unwrap()["alerts"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let question = event(4, "blocked", Some("input"));
        crate::events::alerts::on_event(&rt, &question);
        assert_eq!(notices(&rt, &[question]), 1);
        let alerts = rt.call("alert.list", json!({})).unwrap();
        assert_eq!(alerts["alerts"][0]["kind"], "request");

        rt.call(
            "request.create",
            json!({"kind":"approve","title":"Confirm the edit","agent":"w"}),
        )
        .unwrap();
        let alerts = rt.call("alert.list", json!({})).unwrap();
        assert_eq!(alerts["alerts"][0]["line"], "Confirm the edit");
        assert!(
            rt.more
                .core
                .d
                .locked()
                .notify
                .seen
                .iter()
                .any(|key| key.starts_with("approval:"))
        );

        snooze(now_ms().saturating_sub(1));
        let done = event(5, "done", None);
        crate::events::alerts::on_event(&rt, &done);
        assert_eq!(notices(&rt, &[done]), 1);
        let alerts = rt.call("alert.list", json!({})).unwrap();
        assert_eq!(alerts["alerts"].as_array().unwrap().len(), 3);

        snooze(now_ms() + 60_000);
        rt.call(
            "agent.report",
            json!({
                "agent":"w", "state":"blocked", "wait":{"kind":"input"}
            }),
        )
        .unwrap();
        let inbox = rt.call("agent.inbox", json!({})).unwrap();
        assert_eq!(inbox["groups"]["needs_input"][0]["agent"], "w");
    }

    #[test]
    fn one_episode_is_one_notice_and_the_next_one_is_news_again() {
        let rt = watching(&["agent_blocked", "agent_done", "agent_failed"]);
        let blocked = [
            state(1, "blocked", None),
            state(2, "blocked", None),
            state(3, "unknown", None),
            state(4, "blocked", None),
        ];
        assert_eq!(notices(&rt, &blocked), 1, "still the same episode");
        let again = [state(5, "working", None), state(6, "blocked", None)];
        assert_eq!(notices(&rt, &again), 1);
        let done = [
            state(7, "working", None),
            state(8, "done", Some(1)),
            state(9, "done", None),
            state(10, "idle", None),
            state(11, "done", None),
        ];
        assert_eq!(notices(&rt, &done), 1, "one turn, one notice");
        // The next turn finished before any work was seen.
        on_event(&rt, &state(12, "done", Some(2)));
        assert!(
            rt.more
                .core
                .d
                .locked()
                .notify
                .seen
                .iter()
                .any(|k| k.ends_with("#2")),
        );
    }

    #[test]
    fn successive_idle_turn_completions_each_dispatch_one_notice() {
        let rt = watching(&["agent_done"]);
        on_event(&rt, &state(1, "idle", None));
        assert!(rt.more.core.d.locked().notify.seen.is_empty());
        for generation in 1..=2 {
            let ev = state(generation + 1, "idle", Some(generation));
            on_event(&rt, &ev);
            on_event(&rt, &ev);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let log = rt.call("notify.log", json!({})).unwrap();
                let entries = log.as_array().unwrap();
                if entries.len() >= generation as usize {
                    assert_eq!(entries.len(), generation as usize, "{log}");
                    assert!(
                        entries.iter().all(|entry| entry["type"] == "agent_done"),
                        "{log}"
                    );
                    break;
                }
                assert!(std::time::Instant::now() < deadline, "{log}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        rt.shutdown(std::time::Duration::from_secs(10));
        assert_eq!(rt.more.core.d.locked().notify.log.len(), 2);
    }

    /// What is saved must not silence a later run that reuses an id.
    #[test]
    fn a_saved_key_of_a_reusable_id_names_its_run() {
        let rt = watching(&["job_finished"]);
        let ev = |seq| Event {
            seq,
            kind: "job.finished".into(),
            data: json!({"job": "j1"}),
        };
        deliver(&rt, &ev(1));
        deliver(&rt, &ev(1)); // the very same event again
        deliver(&rt, &ev(2)); // a later finish of the same job
        let seen = rt.more.core.d.locked().notify.seen.clone();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen.iter().all(|k| k.contains(&run_id().to_string())));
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
