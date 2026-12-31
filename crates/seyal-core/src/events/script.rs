//! Scripting surface (SCRIPT-008..011, ADR-0003): no embedded interpreter. Custom actions are
//! JSON plugin actions and tapes; this file adds the helpers a script needs: typed invocation with
//! an explicit origin and bounded recursion, typed argument parsing, bounded exec, timers and
//! event subscriptions that stop on timeout or repeated errors.

use crate::sync::LockExt;
use std::{cell::Cell, sync::Arc, time::Duration};

use serde_json::{Map, Value, json};

use crate::events::sched::{self, New};
use crate::platform::clip;
use crate::platform::now_ms;
use crate::runtime::call_low;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "script.invoke",
        description: "Call an action from a script: explicit origin, typed result {ok,value|error}, depth limit 4, timeout. Limited to read/input/task scope actions",
        scope: "task",
        params: "{action, params?, origin, timeout_ms?}",
    },
    ActionSpec {
        name: "script.args",
        description: "Parse typed script inputs into one object: kv:[\"k=text\",\"k:=<json>\"], json, file, stdin. Duplicate keys across sources are an error; nothing is interpolated",
        scope: "read",
        params: "{origin, kv?, json?, file?, stdin?}",
    },
    ActionSpec {
        name: "script.exec",
        description: "Run argv as a bounded job on host:\"local\" and return a typed result. Runs any program of the person's account, so it needs control",
        scope: "control",
        params: "{argv, host, cwd?, timeout_ms?}",
    },
    ActionSpec {
        name: "script.after",
        description: "Run an action once after ms (schedule engine)",
        scope: "task",
        params: "{name, ms, action, params?}",
    },
    ActionSpec {
        name: "script.every",
        description: "Run an action every ms (min 1000), until max_runs, ttl_ms or repeated failure",
        scope: "task",
        params: "{name, ms, action, params?, max_runs?, ttl_ms?}",
    },
    ActionSpec {
        name: "script.cancel",
        description: "Cancel a timer by schedule id",
        scope: "task",
        params: "{id}",
    },
    ActionSpec {
        name: "script.subscribe",
        description: "Run an action when an event kind (exact, or prefix.*) is seen. Stops after max_fires, ttl_ms or 3 handler errors. The handler gets no event text",
        scope: "task",
        params: "{name, kinds:[string], action, params?, max_fires?, ttl_ms?}",
    },
    ActionSpec {
        name: "script.unsubscribe",
        description: "Remove a subscription",
        scope: "task",
        params: "{id}",
    },
    ActionSpec {
        name: "script.list",
        description: "Script timers and subscriptions",
        scope: "read",
        params: "{}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const MAX_DEPTH: u32 = 4;

/// The pool lane a composed call runs in. A call made from inside another composed call
/// (`depth > 0`) does not compete for the top-level lane: its parent already holds a slot and
/// waits, so a full lane of waiting parents would starve its own children until the timeout. It
/// runs in the small `Nested` lane instead (its own ceiling, so it cannot take every worker).
/// Nesting is bounded by `MAX_DEPTH`.
fn script_lane(depth: u32) -> Option<crate::pool::Class> {
    Some(if depth == 0 {
        crate::pool::Class::Script
    } else {
        crate::pool::Class::Nested
    })
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    #[test]
    fn nested_calls_use_their_own_lane_and_top_level_calls_the_script_lane() {
        assert_eq!(script_lane(0), Some(crate::pool::Class::Script));
        for d in 1..=MAX_DEPTH {
            assert_eq!(
                script_lane(d),
                Some(crate::pool::Class::Nested),
                "depth {d}"
            );
        }
    }

    fn sub_state(rt: &std::sync::Arc<Runtime>, id: &str) -> (u64, u64, u64) {
        let g = rt.automation_file().d.locked();
        let s = g.sched.subs.iter().find(|s| s.id == id).unwrap();
        (s.fires, s.failures, s.after_seq)
    }

    /// A handler the Subscription lane has no room for is skipped and not counted (no fire, no
    /// failure, the event cursor stays), and runs on a later tick once there is room.
    #[test]
    fn a_busy_lane_skips_a_subscription_handler_without_recording_it() {
        let _turn = crate::pool::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::pool::{self, Class};
        use std::sync::atomic::{AtomicBool, Ordering};
        let rt = Runtime::new();
        let id = rt
            .call(
                "script.subscribe",
                json!({"name": "w", "kinds": ["session.created"], "action": "session.list", "max_fires": 5}),
            )
            .unwrap()["subscription"]
            .as_str()
            .unwrap()
            .to_string();
        let before = sub_state(&rt, &id);
        let release = std::sync::Arc::new(AtomicBool::new(false));
        let hold = |r: std::sync::Arc<AtomicBool>| {
            move || {
                while !r.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        };
        for _ in 0..Class::Subscription.max_running() {
            pool::submit_in(Class::Subscription, hold(release.clone())).unwrap();
        }
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while pool::lanes()
            .0
            .iter()
            .any(|(c, r, _)| *c == Class::Subscription && *r < Class::Subscription.max_running())
        {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..Class::Subscription.max_queued() {
            pool::submit_in(Class::Subscription, hold(release.clone())).unwrap();
        }
        rt.emit("session.created", json!({"session": "sx"}));
        let fired = fire_subs(&rt, crate::platform::now_ms(), false);
        assert_eq!(fired[0]["skipped"], "worker pool busy", "{fired:?}");
        assert_eq!(sub_state(&rt, &id), before, "nothing recorded");
        release.store(true, Ordering::SeqCst);
        let idle_by = std::time::Instant::now() + Duration::from_secs(60);
        while pool::load() != (0, 0) {
            assert!(
                std::time::Instant::now() < idle_by,
                "the pool never drained"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let fired = fire_subs(&rt, crate::platform::now_ms(), true);
        assert_eq!(fired[0]["ok"], true, "{fired:?}");
        assert_eq!(sub_state(&rt, &id).0, 1);
    }

    /// A subscription stored by a target-restricted creator only fires for events that creator
    /// may see (#506); events it may not see are skipped and the cursor still moves past them.
    #[test]
    fn a_restricted_creator_only_fires_for_its_own_targets() {
        let _turn = crate::pool::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let rt = Runtime::new();
        let id = rt
            .call(
                "script.subscribe",
                json!({"name": "w", "kinds": ["session.created"], "action": "session.list", "max_fires": 5}),
            )
            .unwrap()["subscription"]
            .as_str()
            .unwrap()
            .to_string();
        let mut creator = crate::access::current();
        creator.sessions = Some(vec!["mine".into()]);
        set_sub(&rt, &id, |s| s.creator = Some(creator));
        rt.emit("session.created", json!({"session": "other"}));
        let fired = fire_subs(&rt, crate::platform::now_ms(), true);
        assert!(fired.is_empty(), "{fired:?}");
        let (fires, _, after) = sub_state(&rt, &id);
        assert_eq!(fires, 0);
        assert_eq!(after, rt.last_seq(), "cursor moved past the hidden event");
        rt.emit("session.created", json!({"session": "mine"}));
        let fired = fire_subs(&rt, crate::platform::now_ms(), true);
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(sub_state(&rt, &id).0, 1);
    }

    #[test]
    fn an_idle_tick_writes_again_what_a_failed_save_left_behind() {
        let dir = crate::test_support::unique_dir("subs-save-retry");
        let rt = Runtime::with_state(Some(dir.join("state.json")));
        rt.call(
            "script.subscribe",
            json!({"name": "w", "kinds": ["never.matches"], "action": "session.list", "max_fires": 100}),
        )
        .unwrap();
        let file = dir.join("more/automation.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap(); // the next write cannot replace it
        rt.emit("some.event", json!({}));
        fire_subs(&rt, now_ms(), true);
        std::fs::remove_dir(&file).unwrap();
        fire_subs(&rt, now_ms(), true);
        assert!(file.is_file(), "the failed save was not tried again");
    }

    /// With a subscription alive but no new events, a tick must not rewrite (and fsync)
    /// automation.json: the scheduler used to do so twice a second for as long as any subscription
    /// existed.
    #[test]
    fn an_idle_subscription_tick_does_not_rewrite_automation_json() {
        let dir = crate::test_support::unique_dir("subs-idle-no-write");
        let rt = Runtime::with_state(Some(dir.join("state.json")));
        rt.call(
            "script.subscribe",
            json!({"name": "w", "kinds": ["never.matches"], "action": "session.list", "max_fires": 100}),
        )
        .unwrap();
        // Settle: let the cursor catch up to the end of the log.
        for _ in 0..3 {
            fire_subs(&rt, now_ms(), true);
        }
        let seq0 = rt.last_seq();
        let writes0 = *rt.automation_file().write_lock_for_test();
        fire_subs(&rt, now_ms(), true);
        // Only assert when the pass was genuinely idle (no event raced in from elsewhere).
        if rt.last_seq() == seq0 {
            assert_eq!(
                *rt.automation_file().write_lock_for_test(),
                writes0,
                "an idle subscription tick rewrote automation.json"
            );
        }
    }
}
const MAX_FILE: u64 = 64 * 1024;

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

fn valid_origin(o: &str) -> bool {
    !o.is_empty()
        && o.len() <= 48
        && o.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
}

fn origin(p: &Value) -> Result<String, crate::proto::ErrorBody> {
    let o = str_arg(p, "origin")?;
    if valid_origin(o) {
        Ok(o.into())
    } else {
        Err(err("invalid_params", "origin: up to 48 of [A-Za-z0-9:_.-]"))
    }
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "script.invoke" => {
            let o = origin(&p)?;
            let action = str_arg(&p, "action")?.to_string();
            if action.starts_with("script.") || action.starts_with("flow.") {
                return Err(err(
                    "denied",
                    "a script cannot invoke script or flow helpers (bounded recursion)",
                ));
            }
            let depth = DEPTH.with(|d| d.get());
            if depth >= MAX_DEPTH {
                return Err(err(
                    "depth",
                    format!("script depth limit {MAX_DEPTH} reached"),
                ));
            }
            let params = if p["params"].is_null() {
                json!({})
            } else {
                p["params"].clone()
            };
            let wait = crate::pool::wait(p["timeout_ms"].as_u64(), 10_000);
            // The inner call may not out-wait the invoke: its own timeout is capped to ours.
            let mut params = params;
            if let Some(t) = params.get_mut("timeout_ms")
                && t.as_u64().is_some_and(|v| v as u128 > wait.as_millis())
            {
                *t = json!(wait.as_millis() as u64);
            }
            let rt2 = rt.clone();
            let a2 = action.clone();
            let out = crate::pool::run_timeout_task_in(script_lane(depth), wait, move || {
                // Pool threads are reused: the guard leaves the depth as found, also on a panic.
                struct Depth;
                impl Drop for Depth {
                    fn drop(&mut self) {
                        DEPTH.with(|d| d.set(0));
                    }
                }
                DEPTH.with(|d| d.set(depth + 1));
                let _reset = Depth;
                call_low(&rt2, &a2, params)
            })?;
            Ok(match out {
                Some(Ok(v)) => json!({"ok": true, "value": v, "origin": o, "action": action}),
                Some(Err(e)) => {
                    json!({"ok": false, "error": {"code": e.code, "message": e.message}, "origin": o, "action": action})
                }
                None => {
                    json!({"ok": false, "error": {"code": "timeout", "message": "the call exceeded timeout_ms and was abandoned (cancelled if it had not started); an action already running may still finish"}, "origin": o, "action": action})
                }
            })
        }
        "script.args" => {
            let o = origin(&p)?;
            let mut out = Map::new();
            let mut sources = vec![];
            let mut put = |src: &str, k: String, v: Value| -> Result<(), crate::proto::ErrorBody> {
                if k.is_empty() || k.len() > 64 {
                    return Err(err("invalid_params", "argument names are 1-64 bytes"));
                }
                if out.insert(k.clone(), v).is_some() {
                    return Err(err(
                        "conflict",
                        format!("{k} given twice (second source: {src})"),
                    ));
                }
                Ok(())
            };
            let obj_of =
                |v: &Value, src: &str| -> Result<Map<String, Value>, crate::proto::ErrorBody> {
                    v.as_object().cloned().ok_or_else(|| {
                        err("invalid_params", format!("{src} must be a JSON object"))
                    })
                };
            if !p["json"].is_null() {
                for (k, v) in obj_of(&p["json"], "json")? {
                    put("json", k, v)?;
                }
                sources.push("json");
            }
            if let Some(f) = p["file"].as_str() {
                let mut file = rt.open_read(f)?;
                let meta = file
                    .metadata()
                    .map_err(|_| err("not_found", "file not readable"))?;
                if !meta.is_file() || meta.len() > MAX_FILE {
                    return Err(err(
                        "invalid_params",
                        "file must be a regular file under 64 KiB",
                    ));
                }
                let mut raw = vec![];
                std::io::Read::read_to_end(&mut file, &mut raw)
                    .map_err(|e| err("io", e.to_string()))?;
                let v: Value = serde_json::from_slice(&raw)
                    .map_err(|e| err("invalid_params", format!("file is not JSON: {e}")))?;
                for (k, v) in obj_of(&v, "file")? {
                    put("file", k, v)?;
                }
                sources.push("file");
            }
            if let Some(s) = p["stdin"].as_str() {
                if s.len() as u64 > MAX_FILE {
                    return Err(err("invalid_params", "stdin is limited to 64 KiB"));
                }
                let v: Value = serde_json::from_str(s)
                    .map_err(|e| err("invalid_params", format!("stdin is not JSON: {e}")))?;
                for (k, v) in obj_of(&v, "stdin")? {
                    put("stdin", k, v)?;
                }
                sources.push("stdin");
            }
            for kv in p["kv"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some((k, j)) = kv.split_once(":=") {
                    let v: Value = serde_json::from_str(j)
                        .map_err(|e| err("invalid_params", format!("{k}: not JSON: {e}")))?;
                    put("kv", k.into(), v)?;
                } else if let Some((k, v)) = kv.split_once('=') {
                    put("kv", k.into(), json!(v))?;
                } else {
                    return Err(err(
                        "invalid_params",
                        format!("{} is not key=value", clip(kv, 40)),
                    ));
                }
                if !sources.contains(&"kv") {
                    sources.push("kv");
                }
            }
            Ok(json!({"args": out, "origin": o, "sources": sources, "interpolated": false}))
        }
        "script.exec" => {
            if p["host"] != "local" {
                return Err(err(
                    "invalid_params",
                    "host must be \"local\"; use host.api for another host",
                ));
            }
            let mut sp = json!({"argv": p["argv"]});
            if let Some(c) = p["cwd"].as_str() {
                sp["cwd"] = json!(c);
            }
            let id = rt.call("job.start", sp)?["job"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let t = crate::pool::wait_ms(p["timeout_ms"].as_u64(), 10_000).min(60_000);
            let w = rt.call("job.wait", json!({"job": id, "timeout_ms": t}))?;
            let info = rt.call("job.get", json!({"job": id}))?;
            if info["state"] == "running" {
                let _ = rt.call("job.cancel", json!({"job": id}));
            }
            let out = rt.call("job.output", json!({"job": id, "tail_bytes": 64 * 1024}))?;
            Ok(
                json!({"host": "local", "job": id, "state": info["state"], "exit": info["exit"], "timed_out": info["state"] == "running" && w["finished"] != true,
                "output": out["text"], "output_dropped": out["dropped"], "typed": true}),
            )
        }
        "script.after" | "script.every" => {
            let (name, ms) = (
                str_arg(&p, "name")?,
                p["ms"]
                    .as_u64()
                    .ok_or_else(|| err("invalid_params", "ms is required"))?,
            );
            let once = m == "script.after";
            sched::add(
                rt,
                New {
                    name: name.into(),
                    owner: format!("script:{name}"),
                    action: str_arg(&p, "action")?.into(),
                    params: if p["params"].is_null() {
                        json!({})
                    } else {
                        p["params"].clone()
                    },
                    every_ms: (!once).then_some(ms),
                    at_ms: once.then(|| now_ms() + ms),
                    max_runs: p["max_runs"].as_u64(),
                    max_failures: Some(3),
                    expires_ms: p["ttl_ms"]
                        .as_u64()
                        .map(|t| now_ms() + t.min(24 * 3600 * 1000)),
                    catchup: None,
                    overlap: None,
                },
            )
        }
        "script.cancel" => rt.call("schedule.remove", json!({"id": p["id"]})),
        "script.subscribe" => {
            let name = str_arg(&p, "name")?;
            let kinds: Vec<String> = serde_json::from_value(p["kinds"].clone())
                .map_err(|_| err("invalid_params", "kinds:[string] is required"))?;
            if kinds.is_empty()
                || kinds.len() > 16
                || kinds
                    .iter()
                    .any(|k| k.is_empty() || k.len() > 64 || k.starts_with("script."))
            {
                return Err(err(
                    "invalid_params",
                    "1-16 event kinds; script.* events cannot be subscribed to",
                ));
            }
            let action = str_arg(&p, "action")?.to_string();
            let params = if p["params"].is_null() {
                json!({})
            } else {
                p["params"].clone()
            };
            let scope = sched::check_action(rt, &action, &params)?;
            let id = {
                let mut g = rt.automation_file().edit()?;
                if g.sched.subs.len() >= 64 {
                    return Err(err("limit", "too many subscriptions"));
                }
                g.sched.next += 1;
                format!("v{}", g.sched.next)
            };
            let request = (scope != "read")
                .then(|| {
                    sched::open_request(
                        rt,
                        &format!("subscription {}", clip(name, 40)),
                        &id,
                        &action,
                        &params,
                        json!({"kind": "subscription", "name": crate::approval_review::plain(name), "id": id,
                            "events": kinds, "remove_action": "script.unsubscribe"}),
                    )
                })
                .flatten();
            let mut g = rt
                .automation_file()
                .edit()
                .inspect_err(|_| sched::withdraw_request(rt, request.as_deref()))?;
            if g.sched.subs.len() >= 64 {
                drop(g);
                sched::withdraw_request(rt, request.as_deref());
                return Err(err("limit", "too many subscriptions"));
            }
            g.sched.subs.push(sched::Sub {
                id: id.clone(),
                owner: format!("script:{name}"),
                kinds,
                action,
                params,
                max_fires: p["max_fires"].as_u64().unwrap_or(100).clamp(1, 10_000),
                expires_ms: now_ms()
                    + p["ttl_ms"]
                        .as_u64()
                        .unwrap_or(3_600_000)
                        .min(24 * 3_600_000),
                after_seq: rt.last_seq(),
                creator: Some(crate::access::current()),
                request: request.clone(),
                ..Default::default()
            });
            drop(g);
            rt.automation_file().commit()?;
            Ok(
                json!({"subscription": id, "needs_approval": scope != "read", "approved": false, "request": request}),
            )
        }
        "script.unsubscribe" => {
            let id = str_arg(&p, "id")?;
            let mut g = rt.automation_file().edit()?;
            let n = g.sched.subs.len();
            g.sched.subs.retain(|s| s.id != id);
            if n == g.sched.subs.len() {
                return Err(err("not_found", "no such subscription"));
            }
            drop(g);
            rt.automation_file().commit()?;
            Ok(json!({"removed": id}))
        }
        "script.list" => {
            let g = rt.automation_file().d.locked();
            Ok(json!({
                "timers": g.sched.schedules.iter().filter(|s| s.owner.starts_with("script:")).map(|s| json!({"id": s.id, "owner": s.owner, "action": s.action, "runs": s.runs, "stopped": s.stopped})).collect::<Vec<_>>(),
                "subscriptions": g.sched.subs.iter().map(|s| json!({"id": s.id, "owner": s.owner, "kinds": s.kinds, "action": s.action, "approved": sched::approved(&s.action, &s.params, &s.approved_hash), "request": s.request, "fires": s.fires, "max_fires": s.max_fires, "expires_ms": s.expires_ms})).collect::<Vec<_>>()}))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

fn matches_kind(pat: &str, kind: &str) -> bool {
    match pat.strip_suffix(".*") {
        Some(prefix) => kind
            .strip_prefix(prefix)
            .is_some_and(|r| r.starts_with('.')),
        None => pat == kind,
    }
}

/// Runs subscriptions against events seen since each one last looked. A handler runs on the
/// bounded worker pool as the subscription's creator, only while a stored approval matches its
/// exact action and params (read actions need none). Events caused by handlers themselves are
/// skipped (the cursor moves past them once the handler ends), and handler errors stop a
/// subscription after three. With `wait` the outcomes are returned; otherwise not awaited.
pub fn fire_subs(rt: &Arc<Runtime>, now: u64, wait: bool) -> Vec<Value> {
    let subs: Vec<sched::Sub> = rt.automation_file().d.locked().sched.subs.clone();
    if subs.is_empty() {
        return vec![];
    }
    let min = subs.iter().map(|s| s.after_seq).min().unwrap_or(0);
    let events = rt.events_after(min, Duration::ZERO);
    let mut fired = vec![];
    let mut pending = vec![];
    let mut dead: Vec<(String, String)> = vec![];
    // Only persist when something actually changed this pass: an idle subscription must not make
    // the scheduler rewrite and fsync automation.json on every tick (twice a second).
    let mut dirty = false;
    for s in subs {
        if s.expires_ms <= now {
            dead.push((s.id, "expired".into()));
            continue;
        }
        if !sched::creator_live(rt, &s.creator) {
            dead.push((s.id, sched::creator_dead_reason(rt, &s.creator).into()));
            continue;
        }
        let hit = events.iter().find(|e| {
            e.seq > s.after_seq
                && !e.kind.starts_with("script.")
                && s.kinds.iter().any(|k| matches_kind(k, &e.kind))
                && s.creator.as_ref().map_or(e.kind != "run.updated", |c| {
                    crate::events::poll::event_visible_to(c, e)
                })
        });
        let Some(e) = hit else {
            let seq = events
                .last()
                .map(|e| e.seq)
                .unwrap_or(s.after_seq)
                .max(s.after_seq);
            if seq != s.after_seq {
                set_sub(rt, &s.id, |x| x.after_seq = seq);
                dirty = true;
            }
            continue;
        };
        let after = rt.last_seq();
        if !sched::approved(&s.action, &s.params, &s.approved_hash) {
            if after != s.after_seq {
                set_sub(rt, &s.id, |x| x.after_seq = after);
                dirty = true;
            }
            fired.push(json!({"subscription": s.id, "ok": false, "skipped": "needs approval", "event": e.kind}));
            continue;
        }
        if !rt.packs.automation().mark_inflight(&s.id) {
            continue; // its previous handler is still running; look again next tick
        }
        let mut params = s.params.clone();
        if let Some(o) = params.as_object_mut() {
            o.entry("event")
                .or_insert(json!({"kind": e.kind, "seq": e.seq}));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (rt2, s2, kind) = (rt.clone(), s.clone(), e.kind.clone());
        let submitted = crate::pool::submit_in(crate::pool::Class::Subscription, move || {
            let r = crate::runtime::state::contain(&rt2, "subscription", || {
                sched::run_as(&rt2, &s2.creator, &s2.action, params)
            });
            let ok = matches!(r, Some(Ok(_)));
            let after = rt2.last_seq();
            let mut gone = None;
            set_sub(&rt2, &s2.id, |x| {
                x.after_seq = after;
                x.fires += 1;
                x.failures = if ok { 0 } else { x.failures + 1 };
                if x.failures >= 3 {
                    gone = Some("stopped after 3 handler errors");
                } else if x.fires >= x.max_fires {
                    gone = Some("max_fires reached");
                }
            });
            if !ok {
                rt2.emit(
                    "script.handler_error",
                    json!({"subscription": s2.id, "owner": s2.owner, "action": s2.action}),
                );
            }
            if let Some(why) = gone {
                rt2.automation_file()
                    .d
                    .locked()
                    .sched
                    .subs
                    .retain(|x| x.id != s2.id);
                rt2.emit(
                    "script.subscription_ended",
                    json!({"subscription": s2.id, "reason": why}),
                );
            }
            rt2.packs.automation().clear_inflight(&s2.id);
            rt2.automation_file().save();
            let _ = tx.send(json!({"subscription": s2.id, "ok": ok, "event": kind}));
        });
        match submitted {
            Ok(_) => pending.push(rx),
            Err(_) => {
                rt.packs.automation().clear_inflight(&s.id);
                fired.push(
                    json!({"subscription": s.id, "ok": false, "skipped": "worker pool busy"}),
                );
            }
        }
    }
    if wait {
        for rx in pending {
            if let Ok(v) = rx.recv_timeout(Duration::from_millis(crate::pool::MAX_WAIT_MS)) {
                fired.push(v);
            }
        }
    }
    if !dead.is_empty() {
        let mut g = rt.automation_file().d.locked();
        g.sched
            .subs
            .retain(|s| !dead.iter().any(|(id, _)| *id == s.id));
        drop(g);
        dirty = true;
        for (id, why) in dead {
            rt.emit(
                "script.subscription_ended",
                json!({"subscription": id, "reason": why}),
            );
        }
    }
    // Firing handlers persist their own cursor and counters from the pool worker; here we write
    // only if a main-thread change (a cursor advance or a removed subscription) needs it.
    // A save that failed is tried again on the next tick, idle or not.
    let unsaved = {
        use crate::runtime::more_store::StoreFile;
        rt.automation_file()
            .store_status()
            .locked()
            .write_error
            .is_some()
    };
    if dirty || unsaved {
        rt.automation_file().save();
    }
    fired
}

fn set_sub(rt: &Arc<Runtime>, id: &str, f: impl FnOnce(&mut sched::Sub)) {
    if let Some(s) = rt
        .automation_file()
        .d
        .locked()
        .sched
        .subs
        .iter_mut()
        .find(|s| s.id == id)
    {
        f(s);
    }
}
