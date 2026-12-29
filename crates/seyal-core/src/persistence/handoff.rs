//! Live handoff design surface (STATE-009/025, ADR-0004): a versioned snapshot of what a
//! successor daemon would have to take over, and a verifier that compares a snapshot with the
//! running state. Live PTY handoff itself is NOT implemented; nothing here claims it. Cold
//! restart (runtime::state) stays the supported path and is reported as distinct.

use crate::sync::LockExt;
use std::sync::Arc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::childenv::pid_alive;
use crate::platform::now_ms;
use crate::private::write_durable;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "handoff.plan",
        description: "What a daemon upgrade would do here: live handoff support (none yet), which processes a cold restart ends, and the warnings to show first",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "handoff.live",
        description: "Live upgrade: start a successor seyald (this build, or exe:/absolute/path), pass every running terminal to it so processes keep their pids, then exit. Refused while jobs run; on any failure this daemon keeps serving",
        scope: "admin",
        params: "{exe?}",
    },
    ActionSpec {
        name: "handoff.snapshot",
        description: "Versioned snapshot (seyal.handoff/1) of sessions, process ids, screen digests and layout revision; write:true stores it. Evidence for a handoff, not a handoff",
        scope: "admin",
        params: "{write?}",
    },
    ActionSpec {
        name: "handoff.verify",
        description: "Compare a snapshot (inline or the stored one) with the running state: process ids alive and unchanged, screen continuity, version compatibility. Says which recovery applies",
        scope: "read",
        params: "{snapshot?}",
    },
];

pub const SCHEMA_VERSION: u64 = 1;

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sessions(rt: &Arc<Runtime>, compare_screens: bool) -> Vec<Value> {
    let mut ids: Vec<String> = rt.sessions.locked().keys().cloned().collect();
    ids.sort();
    ids.iter()
        .filter_map(|id| {
            let s = rt.session(id)?;
            let (pid, pgid) = s.pids();
            let text = rt.call("session.read", json!({"session": id})).ok()?;
            let mut row = json!({"session": id, "pid": pid, "pgid": pgid,
                "generation": text["generation"], "exited": text["exited"]});
            if compare_screens {
                row["screen_sha256"] = json!(digest(text["text"].as_str().unwrap_or("")));
            }
            Some(row)
        })
        .collect()
}

fn snapshot(rt: &Arc<Runtime>) -> Value {
    json!({"schema": "seyal.handoff", "version": SCHEMA_VERSION, "taken_ms": now_ms(),
        "daemon": {"version": env!("CARGO_PKG_VERSION"), "protocol": crate::proto::VERSION, "pid": std::process::id(), "boot": rt.st.boot},
        "platform": std::env::consts::OS, "layout_revision": rt.layout_revision(), "sessions": sessions(rt, true),
        "claims": {"live_handoff": false, "pids_survive": "unverified"}})
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "handoff.plan" => {
            let running = rt
                .call("job.list", json!({}))
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter(|j| j["state"] == "running")
                .count();
            let s = sessions(rt, false);
            let under_daemon = rt.sx.shutdown.locked().is_some();
            Ok(json!({
                "live_handoff": {"supported": under_daemon && !seyal_protocol::release_policy::manual_service_restart_for_this_build(), "action": "handoff.live",
                    "reason": if seyal_protocol::release_policy::manual_service_restart_for_this_build() { "Stable macOS releases require an explicit cold service restart. Live handoff is unavailable." } else if under_daemon { "/4 transfers live PTYs, bounded history ownership, and bracketed paste. Older handoff envelopes are refused; running jobs are not transferred" } else { "not running under seyald; there is no daemon to hand off" }},
                "cold_restart": {"supported": true, "ends_processes": s.iter().filter(|x| x["exited"] == false).map(|x| json!({"session": x["session"], "pid": x["pid"]})).collect::<Vec<_>>(),
                    "running_jobs": running, "restores": "layout and fresh shells; no process continues"},
                "warnings": [if seyal_protocol::release_policy::manual_service_restart_for_this_build() { "Stable macOS upgrades require an explicit service stop. Running shell processes and jobs end, then the saved layout opens with fresh shells.".to_owned() } else { format!("an upgrade by cold restart ends {} running session process(es) and {running} job(s)", s.iter().filter(|x| x["exited"] == false).count()) }],
                "snapshot_schema": format!("seyal.handoff/{SCHEMA_VERSION}")}))
        }
        "handoff.live" => {
            if seyal_protocol::release_policy::manual_service_restart_for_this_build() {
                return Err(err(
                    "unsupported",
                    "Stable macOS releases require an explicit cold service restart. Live handoff is unavailable.",
                ));
            }
            let exe = p["exe"].as_str().map(std::path::PathBuf::from);
            crate::persistence::live::start(rt, exe)
        }
        "handoff.snapshot" => {
            let snap = snapshot(rt);
            let mut out = json!({"snapshot": snap, "written": false});
            if p["write"] == true {
                let dir = rt
                    .st
                    .dir
                    .as_ref()
                    .ok_or_else(|| err("unsupported", "no state directory"))?;
                let f = dir.join("more").join("handoff.json");
                write_durable(&f, snap.to_string().as_bytes())
                    .map_err(|e| err("io", e.to_string()))?;
                out["written"] = json!(true);
                out["path"] = json!(f);
            }
            Ok(out)
        }
        "handoff.verify" => {
            let snap: Value = if p["snapshot"].is_object() {
                p["snapshot"].clone()
            } else {
                let f = rt
                    .st
                    .dir
                    .as_ref()
                    .map(|d| d.join("more").join("handoff.json"))
                    .ok_or_else(|| err("unsupported", "no state directory"))?;
                serde_json::from_slice(
                    &std::fs::read(&f).map_err(|_| err("not_found", "no stored snapshot"))?,
                )
                .map_err(|_| err("invalid_params", "stored snapshot is not JSON"))?
            };
            if snap["schema"] != "seyal.handoff"
                || snap["version"].as_u64().is_none_or(|v| v > SCHEMA_VERSION)
            {
                return Ok(
                    json!({"verdict": "incompatible", "recovery": "cold_restart", "reason": "snapshot schema is not supported by this build; nothing was assumed"}),
                );
            }
            Ok(verify(rt, &snap, true))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

/// Compare observed successors to an inspection snapshot or a private adoption offer.
/// The live offer proves PID and generation before I/O release; it carries no screen digest.
pub(super) fn verify(rt: &Arc<Runtime>, snap: &Value, compare_screens: bool) -> Value {
    let now = sessions(rt, compare_screens);
    let mut rows = vec![];
    let mut all_alive = true;
    for s in snap["sessions"].as_array().into_iter().flatten() {
        let id = s["session"].as_str().unwrap_or("");
        let cur = now.iter().find(|x| x["session"] == id);
        let pid = s["pid"].as_i64().unwrap_or(0) as i32;
        let alive = pid_alive(pid);
        let same_pid = cur.is_some_and(|c| c["pid"] == s["pid"]);
        let output_continues = cur
            .and_then(|c| c["generation"].as_u64())
            .zip(s["generation"].as_u64())
            .is_some_and(|(current, expected)| current >= expected);
        all_alive &= alive;
        let mut row = json!({"session": id, "snapshot_pid": pid, "pid_alive": alive,
            "attached_to_same_pid": same_pid, "output_continues": output_continues});
        if compare_screens {
            row["screen_unchanged"] =
                json!(cur.is_some_and(|c| c["screen_sha256"] == s["screen_sha256"]));
        }
        rows.push(row);
    }
    let continuous = !rows.is_empty()
        && rows.iter().all(|r| {
            r["pid_alive"] == true
                && r["attached_to_same_pid"] == true
                && r["output_continues"] == true
        });
    json!({
        "verdict": if continuous {
            "continuous"
        } else if all_alive && !rows.is_empty() {
            "children_alive_not_attached"
        } else {
            "not_continuous"
        },
        "recovery": if continuous { "none" } else { "cold_restart" },
        "daemon_pid_changed": snap["daemon"]["pid"] != json!(std::process::id()),
        "sessions": rows,
        "note": if compare_screens {
            "pid and screen evidence only; it shows continuity, not that a handoff happened"
        } else {
            "pid and generation checked in the successor before PTY ownership release"
        }
    })
}
