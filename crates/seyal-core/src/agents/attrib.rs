//! Change attribution and evidence gates (AGT-031/032).
//!
//! Attribution is observed, never claimed: a changed path is listed with its modification time
//! and the agents that *could* have written it (their process sits inside the worktree and
//! existed at that time). `attributed_to` stays null unless the worktree was leased to one agent
//! (provenance) and that agent is the only observed process in it. Gates bind check results to the exact
//! HEAD and diff fingerprint; any later change makes the evidence stale. Finishing an agent
//! turn never makes a gate pass and no gate grants merge authority.

use crate::sync::LockExt;
use std::{path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::childenv::run_bounded;
use crate::gitsafe::git;
use crate::gitsafe::tree_state;
use crate::platform::clip;
use crate::platform::now_ms;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

/// Agent ages are whole seconds, so a start time may read up to a second late.
const AGE_SLACK_MS: u64 = 1000;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "attribution.changes",
        description: "Changed paths of a worktree with mtime and the agents that could have written them. Never asserts who did; lists the uncertainty",
        scope: "read",
        params: "{dir, limit?}",
    },
    ActionSpec {
        name: "attribution.lease",
        description: "Record that a worktree belongs to exactly one agent (provenance). Only then can attribution.changes name that agent, and only while it is the sole observed process there and no person typed in it. release:true removes the lease",
        scope: "control",
        params: "{dir, agent, release?}",
    },
    ActionSpec {
        name: "gate.require",
        description: "Set the checks a worktree needs before it counts as ready, with the argv stored for each check (commands:{check:[argv]} names every check). allow_claimed lets manually recorded results count. Needs approve: it decides what counts as passing",
        scope: "approve",
        params: "{dir, checks:[string], commands?:{check:[string]}, allow_claimed?}",
    },
    ActionSpec {
        name: "gate.run",
        description: "Run the command gate.require stored for a check, in the worktree as a job, and record the observed result against the exact HEAD and diff; evidence is void if the tree changed while it ran. A caller's own argv is refused. A gate stored without commands (legacy) cannot run",
        scope: "control",
        params: "{dir, check, argv?:[string], timeout_ms?}",
    },
    ActionSpec {
        name: "gate.record",
        description: "Record a check result by hand (claimed). Bound to the current HEAD and diff",
        scope: "task",
        params: "{dir, check, passed, note?}",
    },
    ActionSpec {
        name: "gate.status",
        description: "Per required check: satisfied, failed, stale (older revision or diff), or missing. ready is not merge authority",
        scope: "read",
        params: "{dir}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Evidence {
    pub check: String,
    pub passed: bool,
    pub source: String,
    pub revision: String,
    pub fingerprint: String,
    pub at_ms: u64,
    pub void: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Gate {
    pub checks: Vec<String>,
    /// The argv of each check, stored by `gate.require`. Empty for a gate stored before commands
    /// existed (`legacy`): it stays readable and takes manual records, but `gate.run` refuses it.
    #[serde(default)]
    pub commands: std::collections::BTreeMap<String, Vec<String>>,
    pub allow_claimed: bool,
    pub evidence: Vec<Evidence>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    pub gates: std::collections::BTreeMap<String, Gate>,
}

impl Gate {
    /// A gate with a check that has no stored command: made before `gate.require` stored them.
    pub fn legacy(&self) -> bool {
        self.checks.iter().any(|c| !self.commands.contains_key(c))
    }
}

/// The commands of a `gate.require`: one argv for every check and for no other name.
fn commands_of(
    p: &Value,
    checks: &[String],
) -> Result<std::collections::BTreeMap<String, Vec<String>>, crate::proto::ErrorBody> {
    let named = p["commands"].as_object().ok_or_else(|| {
        err(
            "invalid_params",
            "commands:{check:[argv]} is required: gate.run runs only the command stored here",
        )
    })?;
    let mut out = std::collections::BTreeMap::new();
    for (name, v) in named {
        let argv: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|_| err("invalid_params", "each command is an argv array of strings"))?;
        if !checks.contains(name)
            || argv.is_empty()
            || argv.len() > 64
            || argv.iter().any(|a| a.len() > 4096 || a.contains('\0'))
            || argv[0].trim().is_empty()
        {
            return Err(err(
                "invalid_params",
                format!("command for {name}: a named check, 1-64 arguments of up to 4096 bytes"),
            ));
        }
        out.insert(name.clone(), argv);
    }
    if let Some(missing) = checks.iter().find(|c| !out.contains_key(*c)) {
        return Err(err(
            "invalid_params",
            format!("check {missing} has no command in commands"),
        ));
    }
    Ok(out)
}

/// [`canon`] for a directory the caller names: it must be a repository the caller may use.
pub(crate) fn canon_auth(rt: &Arc<Runtime>, dir: &str) -> Result<String, crate::proto::ErrorBody> {
    let c = canon(dir)?;
    rt.authorize_repo(Path::new(&c))
        .map(|p| p.display().to_string())
}

fn canon(dir: &str) -> Result<String, crate::proto::ErrorBody> {
    std::fs::canonicalize(dir)
        .ok()
        .filter(|p| p.is_dir())
        .map(|p| p.display().to_string())
        .ok_or_else(|| err("not_found", format!("{dir} is not a directory")))
}

/// Gate verdict for a directory: None when no gate is set.
pub fn status(rt: &Arc<Runtime>, dir: &str) -> Result<Option<Value>, crate::proto::ErrorBody> {
    let dir = canon_auth(rt, dir)?;
    let Some(g) = rt.more.review.d.locked().attrib.gates.get(&dir).cloned() else {
        return Ok(None);
    };
    let (rev, fp) = tree_state(&dir)?;
    let mut rows = vec![];
    for c in &g.checks {
        let latest = g
            .evidence
            .iter()
            .rev()
            .find(|e| &e.check == c && e.void.is_none());
        let (state, why) = match latest {
            None => ("missing", "no recorded result".to_string()),
            Some(e) if e.revision != rev || e.fingerprint != fp => (
                "stale",
                "the revision or diff changed after this result".into(),
            ),
            Some(e) if !e.passed => ("failed", "the check failed".into()),
            Some(e) if e.source != "observed" && !g.allow_claimed => (
                "unverified",
                "recorded by hand; the gate wants an observed run".into(),
            ),
            Some(_) => ("satisfied", "bound to the current revision and diff".into()),
        };
        rows.push(json!({"check": c, "state": state, "why": why, "source": latest.map(|e| e.source.clone()), "at_ms": latest.map(|e| e.at_ms)}));
    }
    let ready = !rows.is_empty() && rows.iter().all(|r| r["state"] == "satisfied");
    Ok(Some(
        json!({"dir": dir, "revision": rev, "fingerprint": clip(&fp, 16), "checks": rows, "ready": ready,
        "legacy": g.legacy(),
        "merge_authority": false, "agent_turn_end_grants_merge": false, "note": "ready means the required checks hold for this exact state; merging still needs a person"}),
    ))
}

/// Process ids of agents with the directory they run in, when it can be observed.
pub(crate) fn agent_places(rt: &Arc<Runtime>) -> Vec<(String, Option<String>, u64, bool)> {
    let list = rt
        .call("agent.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    list.iter()
        .filter_map(|a| {
            let sid = a["session"].as_str()?;
            let s = rt.session(sid)?;
            let pid = s.pids().0?;
            let cwd = run_bounded(
                &["lsof", "-a", "-d", "cwd", "-p", &pid.to_string(), "-Fn"],
                None,
                Duration::from_secs(3),
                8192,
            )
            .and_then(|r| {
                r.out
                    .lines()
                    .find_map(|l| l.strip_prefix('n').map(String::from))
            })
            .and_then(|c| std::fs::canonicalize(c).ok())
            .map(|p| p.display().to_string());
            Some((
                a["agent"].as_str()?.to_string(),
                cwd,
                a["age_secs"].as_u64().unwrap_or(0) * 1000,
                s.human_idle().is_some(),
            ))
        })
        .collect()
}

/// The (status, path) of each entry of `git status --porcelain=v1 -z`. A rename or copy is
/// `XY new\0old\0`: the old name is a record of its own with no status, and is skipped. Nothing
/// slices by byte offset, so a multibyte name cannot panic (HNC-07).
fn status_records(raw: &str) -> Vec<(String, &str)> {
    let mut out = vec![];
    let mut recs = raw.split('\0');
    while let Some(rec) = recs.next() {
        let (Some(xy), Some(path), Some(b' ')) = (
            rec.get(..2),
            rec.get(3..).filter(|p| !p.is_empty()),
            rec.as_bytes().get(2).copied(),
        ) else {
            continue;
        };
        if xy.contains(['R', 'C']) {
            recs.next();
        }
        out.push((xy.to_string(), path));
    }
    out
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "attribution.changes" => {
            let dir = canon_auth(rt, str_arg(&p, "dir")?)?;
            let raw = git(
                &dir,
                &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            )?;
            let places = agent_places(rt);
            let now = now_ms();
            let leased = rt.more.live.locked().leases.get(&dir).cloned();
            let human_in_dir = places.iter().any(|(_, c, _, h)| {
                *h && c.as_deref().is_some_and(|c| Path::new(c).starts_with(&dir))
            });
            let mut files = vec![];
            for (xy, path) in status_records(&raw)
                .into_iter()
                .take(p["limit"].as_u64().unwrap_or(200).min(1000) as usize)
            {
                let mtime = std::fs::metadata(Path::new(&dir).join(path))
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64);
                let cands: Vec<Value> = places
                    .iter()
                    .filter(|(_, cwd, age, _)| cwd.as_deref().is_some_and(|c| Path::new(c).starts_with(&dir)) && mtime.is_none_or(|t| now.saturating_sub(*age).saturating_sub(AGE_SLACK_MS) <= t))
                    .map(|(a, ..)| json!({"agent": a, "basis": "process directory is inside the worktree and the agent existed at that time"}))
                    .collect();
                // Named only with provenance (a lease) and a sole observed candidate; never by guess.
                let attributed = match (&leased, cands.as_slice()) {
                    (Some(l), [only])
                        if only["agent"].as_str() == Some(l.as_str()) && !human_in_dir =>
                    {
                        json!({"agent": l, "basis": "provenance: this worktree was made for this agent and it is the only observed process here",
                            "excludes": "only processes Seyal runs; editors and other tools are not observed"})
                    }
                    _ => Value::Null,
                };
                files.push(json!({"path": path, "status": clip(&xy, 2), "mtime_ms": mtime, "candidates": cands, "attributed_to": attributed}));
            }
            let human = places.iter().any(|(_, c, _, h)| {
                *h && c.as_deref().is_some_and(|c| Path::new(c).starts_with(&dir))
            });
            Ok(
                json!({"dir": dir, "files": files, "source": "observed", "exclusive_writer_verified": false,
                "uncertainty": ["editors, scripts and other processes are not observed", "a candidate is not a writer; only provenance recorded by the writer could prove that",
                    if human { "a person has typed into a session in this worktree" } else { "no typing by a person was seen in agent sessions here" }]}),
            )
        }
        "attribution.lease" => {
            let dir = canon_auth(rt, str_arg(&p, "dir")?)?;
            let agent = str_arg(&p, "agent")?.to_string();
            if p["release"] == true {
                let had = rt.more.live.locked().leases.remove(&dir).is_some();
                return Ok(json!({"dir": dir, "released": had}));
            }
            rt.call("agent.get", json!({"agent": agent}))?;
            let mut g = rt.more.live.locked();
            if let Some(other) = g.leases.get(&dir).filter(|o| **o != agent) {
                return Err(err("conflict", format!("already leased to {other}")));
            }
            if g.leases.len() >= 64 {
                return Err(err("limit", "too many leases"));
            }
            g.leases.insert(dir.clone(), agent.clone());
            Ok(json!({"dir": dir, "agent": agent}))
        }
        "gate.require" => {
            let dir = canon_auth(rt, str_arg(&p, "dir")?)?;
            let checks: Vec<String> = serde_json::from_value(p["checks"].clone())
                .map_err(|_| err("invalid_params", "checks:[string]"))?;
            if checks.is_empty()
                || checks.len() > 32
                || checks.iter().any(|c| c.is_empty() || c.len() > 64)
            {
                return Err(err("invalid_params", "1-32 check names of up to 64 bytes"));
            }
            let commands = commands_of(&p, &checks)?;
            let mut g = rt.more.review.edit()?;
            let e = g.attrib.gates.entry(dir.clone()).or_default();
            e.checks = checks;
            e.commands = commands;
            e.allow_claimed = p["allow_claimed"] == true;
            drop(g);
            rt.more.review.commit()?;
            Ok(status(rt, &dir)?.unwrap_or(Value::Null))
        }
        "gate.run" | "gate.record" => {
            let dir = canon_auth(rt, str_arg(&p, "dir")?)?;
            let check = str_arg(&p, "check")?.to_string();
            if m == "gate.run" && !p["argv"].is_null() {
                return Err(err(
                    "invalid_params",
                    "gate.run runs only the command stored by gate.require; it takes no argv",
                ));
            }
            let stored = {
                let g = rt.more.review.d.locked();
                let Some(gate) = g.attrib.gates.get(&dir) else {
                    return Err(err(
                        "not_found",
                        "no gate is set for this directory (gate.require)",
                    ));
                };
                if !gate.checks.contains(&check) {
                    return Err(err(
                        "invalid_params",
                        format!("{check} is not a required check of this gate"),
                    ));
                }
                gate.commands.get(&check).cloned()
            };
            if m == "gate.run" && stored.is_none() {
                return Err(err(
                    "not_configured",
                    "this gate was stored without commands (legacy) and cannot run a check; set it again with gate.require and commands",
                ));
            }
            let (rev, fp) = tree_state(&dir)?;
            let (passed, source, void) = if m == "gate.run" {
                let id = rt.call_implied("job.start", json!({"argv": stored, "cwd": dir}))?["job"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                rt.call("job.wait", json!({"job": id, "timeout_ms": p["timeout_ms"].as_u64().unwrap_or(60_000).min(600_000)}))?;
                let j = rt.call("job.get", json!({"job": id}))?;
                let (rev2, fp2) = tree_state(&dir)?;
                let void = (rev2 != rev || fp2 != fp)
                    .then(|| "the tree changed while the check ran".to_string());
                (j["state"] == "succeeded", "observed", void)
            } else {
                (
                    p["passed"]
                        .as_bool()
                        .ok_or_else(|| err("invalid_params", "passed:bool"))?,
                    "claimed",
                    None,
                )
            };
            let ev = Evidence {
                check: check.clone(),
                passed,
                source: source.into(),
                revision: rev,
                fingerprint: fp,
                at_ms: now_ms(),
                void: void.clone(),
            };
            let mut g = rt.more.review.edit()?;
            let Some(e) = g.attrib.gates.get_mut(&dir) else {
                return Err(err("not_found", "no gate for this directory"));
            };
            e.evidence.push(ev);
            if e.evidence.len() > 128 {
                e.evidence.remove(0);
            }
            drop(g);
            rt.more.review.commit()?;
            Ok(
                json!({"check": check, "passed": passed, "source": source, "void": void, "status": status(rt, &dir)?}),
            )
        }
        "gate.status" => Ok(status(rt, str_arg(&p, "dir")?)?.unwrap_or(
            json!({"gate": null, "ready": null, "note": "no gate is set for this directory"}),
        )),
        other => Err(err("unknown_method", other.to_string())),
    }
}

#[cfg(test)]
mod status_tests {
    use super::status_records;

    #[test]
    fn status_records_handle_renames_and_multibyte_names() {
        let raw = "R  new name.rs\0old.rs\0?? héllo/ü.txt\0 M a.rs\0\0é\0";
        assert_eq!(
            status_records(raw),
            vec![
                ("R ".to_string(), "new name.rs"),
                ("??".to_string(), "héllo/ü.txt"),
                (" M".to_string(), "a.rs"),
            ]
        );
    }
}
