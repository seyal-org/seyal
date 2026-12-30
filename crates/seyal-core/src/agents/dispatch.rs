//! Task dispatch and the ready-to-publish surface (WORK-025/026/027/030).
//!
//! Manual is the default. Pull mode offers the next task only to an agent that has explicitly
//! finished one (a task `finished` entry), never on a turn ending. Automatic mode is opt-in with
//! caps, ask-first exclusions, quiet hours, a failure cutoff and a provider-limit stop; a trip
//! pauses it until a client holding `approve` resumes. Dispatch never answers approvals and never
//! restarts a task it launched before. Publish steps are separate, bound to an exact revision and
//! destination, and the remote's own answer is read back afterwards.

use crate::sync::LockExt;
use std::{
    ffi::OsStr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::childenv::run_bounded;
use crate::gitsafe::git;
use crate::gitsafe::tree_state;
use crate::platform::clip;
use crate::platform::now_ms;
use crate::runtime::str_arg;
use crate::{
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err},
};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "dispatch.policy",
        description: "Show or set dispatch: mode manual|pull|auto (auto needs confirm), preset {kind, argv?}, max_total, max_per_host, quiet_hours {start_hour,end_hour} (UTC), failure_cutoff, ask_first:[task ids]",
        scope: "admin",
        params: "{mode?, confirm?, preset?, max_total?, max_per_host?, quiet_hours?, failure_cutoff?, ask_first?}",
    },
    ActionSpec {
        name: "dispatch.status",
        description: "Dispatch policy, pause state, counters and what it has launched",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "dispatch.offer",
        description: "Pull mode: the next eligible task for an agent that has finished one and holds no open claim. Offers only; nothing is claimed or started",
        scope: "task",
        params: "{agent}",
    },
    ActionSpec {
        name: "dispatch.pause",
        description: "Pause automatic dispatch",
        scope: "control",
        params: "{reason?}",
    },
    ActionSpec {
        name: "dispatch.resume",
        description: "Resume after a pause or a trip (failure cutoff, provider limit). Needs approve",
        scope: "approve",
        params: "{}",
    },
    ActionSpec {
        name: "dispatch.provider_limit",
        description: "Report that a provider rate or usage limit was hit; automatic dispatch stops until resumed",
        scope: "task",
        params: "{provider?, note?}",
    },
    ActionSpec {
        name: "dispatch.report_outcome",
        description: "Report whether a dispatched task's agent ended well; consecutive failures trip the cutoff",
        scope: "task",
        params: "{task, ok}",
    },
    ActionSpec {
        name: "dispatch.tick",
        description: "Evaluate automatic dispatch once (the daemon does so every few seconds when mode is auto). The embedding application, in process, may also pass now_ms (a clock); any other caller that passes it is refused",
        scope: "control",
        params: "{now_ms?}",
    },
    ActionSpec {
        name: "publish.status",
        description: "Commit, push and PR as separate steps with the gate verdict; remote observed only with verify_remote:true. Merge is never offered here",
        scope: "read",
        params: "{dir, verify_remote?}",
    },
    ActionSpec {
        name: "publish.confirm",
        description: "Bind one step to the exact state: commit {dir,step}, or push {dir,step,revision,remote,branch}. Expires in 10 minutes, single use. This is a state binding made by the same control caller that publishes, not a person's approval; use ship.* (approve scope) or request.create when a person must approve",
        scope: "control",
        params: "{dir, step:'commit'|'push', revision?, remote?, branch?}",
    },
    ActionSpec {
        name: "publish.commit",
        description: "Commit everything in the worktree under a commit confirmation; refused if the tree changed since",
        scope: "control",
        params: "{confirmation, message}",
    },
    ActionSpec {
        name: "publish.push",
        description: "Push the confirmed revision to the confirmed remote branch (explicit refspec, no force); then read the remote's answer back. Refused when a gate is set and not ready",
        scope: "control",
        params: "{confirmation}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const PROTECTED: &[&str] = &["main", "master", "trunk", "develop"];
const CONFIRM_TTL_MS: u64 = 10 * 60 * 1000;

#[derive(Serialize, Deserialize, Clone)]
pub struct Policy {
    pub mode: String,
    pub preset: Option<Value>,
    pub max_total: u64,
    pub max_per_host: u64,
    pub quiet: Option<(u64, u64)>,
    pub failure_cutoff: u64,
    pub ask_first: Vec<String>,
    pub paused: Option<String>,
    pub consecutive_failures: u64,
    /// Digest of the exact `agent.start` preset an operator confirmed for unattended launches.
    #[serde(default)]
    pub auto_approved: Option<String>,
}
impl Default for Policy {
    fn default() -> Self {
        Policy {
            mode: "manual".into(),
            preset: None,
            max_total: 2,
            max_per_host: 2,
            quiet: None,
            failure_cutoff: 3,
            ask_first: vec![],
            paused: None,
            consecutive_failures: 0,
            auto_approved: None,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    pub policy: Policy,
    pub launched: Vec<Value>,
}

#[derive(Clone)]
pub struct Confirm {
    id: String,
    dir: String,
    step: String,
    revision: String,
    fingerprint: String,
    remote: Option<String>,
    push_urls: Vec<String>,
    branch: Option<String>,
    expires_ms: u64,
}

#[derive(Default)]
pub struct Live {
    confirms: Vec<Confirm>,
    seq: u64,
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn policy_view(rt: &Arc<Runtime>) -> Value {
    let g = rt.teamwork_file().d.locked();
    json!({"policy": g.dispatch.policy, "launched": g.dispatch.launched.len(), "never": ["answers approvals", "restarts a task it launched before", "starts work while paused"]})
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "dispatch.policy" => {
            {
                let mut g = rt.teamwork_file().edit()?;
                let pol = &mut g.dispatch.policy;
                if let Some(mode) = p["mode"].as_str() {
                    if !matches!(mode, "manual" | "pull" | "auto") {
                        return Err(err("invalid_params", "mode is manual|pull|auto"));
                    }
                    if mode == "auto" && p["confirm"] != true {
                        return Err(err(
                            "confirm_required",
                            "automatic dispatch starts agents unattended; repeat with confirm:true",
                        ));
                    }
                    if mode == "auto" && pol.preset.is_none() && p["preset"].is_null() {
                        return Err(err(
                            "invalid_params",
                            "auto mode needs an approved preset {kind, argv?}",
                        ));
                    }
                    pol.mode = mode.into();
                }
                if !p["preset"].is_null() {
                    let kind = p["preset"]["kind"].as_str().unwrap_or("");
                    if !crate::agent::valid_name(kind) {
                        return Err(err(
                            "invalid_params",
                            "preset.kind must be a short lowercase name",
                        ));
                    }
                    pol.preset = Some(json!({"kind": kind, "argv": p["preset"]["argv"]}));
                }
                // Unattended launches are bound to the exact preset confirmed here, by a caller
                // who could start that agent themselves; any other preset needs confirming again.
                if pol.mode == "auto"
                    && let Some(preset) = pol.preset.clone()
                {
                    let d = crate::runtime::families::digest("agent.start", &preset);
                    if pol.auto_approved.as_deref() != Some(&d) {
                        if p["confirm"] != true {
                            return Err(err(
                                "confirm_required",
                                "this preset would start agents unattended; repeat with confirm:true",
                            ));
                        }
                        if !crate::access::current().has("control") {
                            return Err(err(
                                "denied",
                                "approving automatic dispatch needs scope control",
                            ));
                        }
                        pol.auto_approved = Some(d);
                    }
                }
                for (k, f) in [
                    ("max_total", &mut pol.max_total),
                    ("max_per_host", &mut pol.max_per_host),
                    ("failure_cutoff", &mut pol.failure_cutoff),
                ] {
                    if let Some(n) = p[k].as_u64() {
                        *f = n.clamp(1, 16);
                    }
                }
                if let Some(q) = p["quiet_hours"].as_object() {
                    let (a, b) = (
                        q.get("start_hour").and_then(Value::as_u64),
                        q.get("end_hour").and_then(Value::as_u64),
                    );
                    pol.quiet = match (a, b) {
                        (Some(a), Some(b)) if a < 24 && b < 24 => Some((a, b)),
                        _ => {
                            return Err(err(
                                "invalid_params",
                                "quiet_hours: start_hour and end_hour in 0-23",
                            ));
                        }
                    };
                }
                if let Some(a) = p["ask_first"].as_array() {
                    pol.ask_first = a
                        .iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .take(256)
                        .collect();
                }
            }
            rt.teamwork_file().commit()?;
            Ok(policy_view(rt))
        }
        "dispatch.status" => Ok(policy_view(rt)),
        "dispatch.offer" => {
            let agent = str_arg(&p, "agent")?;
            let mode = rt.teamwork_file().d.locked().dispatch.policy.mode.clone();
            let no = |why: &str| Ok(json!({"offered": false, "reason": why, "task": null}));
            if mode == "manual" {
                return no("manual mode: pick a task yourself (task.list)");
            }
            let a = rt.call("agent.get", json!({"agent": agent}))?;
            if a["state"] == "blocked" {
                return no("the agent is blocked on a prompt");
            }
            let tasks = rt.call("task.list", json!({}))?;
            let tasks = tasks.as_array().cloned().unwrap_or_default();
            let now = now_ms();
            let holds_open = tasks.iter().any(|t| {
                t["stage"] != "done" && t["claim"]["holder"] == agent && t["claim"]["live"] == true
            });
            if holds_open {
                return no("the agent still holds an unfinished task");
            }
            let finished = tasks.iter().any(|t| {
                t["stage"] == "done"
                    && t["journal"].as_array().is_some_and(|j| {
                        j.iter()
                            .any(|e| e["event"] == "finished" && e["actor"] == agent)
                    })
            });
            if !finished {
                return no(
                    "the agent has not explicitly finished a task; a turn ending is not completion",
                );
            }
            let ask = rt
                .teamwork_file()
                .d
                .locked()
                .dispatch
                .policy
                .ask_first
                .clone();
            let next = tasks
                .iter()
                .filter(|t| {
                    t["stage"] == "todo"
                        && t["blocked"].is_null()
                        && t["claim"]["live"] != true
                        && !ask.iter().any(|x| t["id"] == x.as_str())
                })
                .min_by_key(|t| t["created_ms"].as_u64().unwrap_or(now));
            Ok(
                json!({"offered": next.is_some(), "task": next, "claimed": false, "note": "an offer only; the agent must claim it"}),
            )
        }
        "dispatch.pause" => {
            rt.teamwork_file().edit()?.dispatch.policy.paused = Some(clip(
                p["reason"].as_str().unwrap_or("paused by request"),
                200,
            ));
            rt.teamwork_file().commit()?;
            Ok(policy_view(rt))
        }
        "dispatch.resume" => {
            {
                let mut g = rt.teamwork_file().edit()?;
                g.dispatch.policy.paused = None;
                g.dispatch.policy.consecutive_failures = 0;
            }
            rt.teamwork_file().commit()?;
            Ok(policy_view(rt))
        }
        "dispatch.provider_limit" => {
            let why = format!(
                "provider limit reported{}",
                p["provider"]
                    .as_str()
                    .map(|x| format!(" by {}", clip(x, 40)))
                    .unwrap_or_default()
            );
            rt.teamwork_file().edit()?.dispatch.policy.paused = Some(why);
            rt.teamwork_file().commit()?;
            Ok(policy_view(rt))
        }
        "dispatch.report_outcome" => {
            let ok = p["ok"]
                .as_bool()
                .ok_or_else(|| err("invalid_params", "ok:bool"))?;
            let tripped = {
                let mut g = rt.teamwork_file().edit()?;
                let pol = &mut g.dispatch.policy;
                // A success report cannot zero the count unless a person makes it; only
                // `dispatch.resume` (approve) clears failures otherwise (HNB-10).
                pol.consecutive_failures = if ok && crate::access::current().has("approve") {
                    0
                } else if ok {
                    pol.consecutive_failures
                } else {
                    pol.consecutive_failures.saturating_add(1)
                };
                if pol.consecutive_failures >= pol.failure_cutoff && pol.paused.is_none() {
                    pol.paused = Some(format!(
                        "failure cutoff: {} in a row",
                        pol.consecutive_failures
                    ));
                    true
                } else {
                    false
                }
            };
            rt.teamwork_file().commit()?;
            Ok(
                json!({"consecutive_failures": rt.teamwork_file().d.locked().dispatch.policy.consecutive_failures, "tripped": tripped}),
            )
        }
        "dispatch.tick" => Ok(tick(rt, crate::access::tick_clock(&p)?)),
        "publish.status" => publish_status(rt, &p),
        "publish.confirm" => publish_confirm(rt, &p),
        "publish.commit" => publish_commit(rt, &p),
        "publish.push" => publish_push(rt, &p),
        other => Err(err("unknown_method", other.to_string())),
    }
}

/// Runs one automatic dispatch pass on the worker pool (never on the scheduler thread), at
/// most one at a time.
pub fn auto_tick(rt: &Arc<Runtime>) {
    if rt.teamwork_file().d.locked().dispatch.policy.mode != "auto" {
        return;
    }
    if !rt.packs.teamwork().begin_dispatch() {
        return;
    }
    let rt2 = rt.clone();
    if crate::pool::submit_in(crate::pool::Class::Dispatch, move || {
        tick(&rt2, now_ms());
        rt2.packs.teamwork().end_dispatch();
    })
    .is_err()
    {
        rt.packs.teamwork().end_dispatch();
    }
}

fn tick(rt: &Arc<Runtime>, now: u64) -> Value {
    let skip = |why: &str| json!({"launched": null, "skipped": why});
    // The launch could not be recorded, and the successor would start the same task again.
    if rt.teamwork_file().handed_off() {
        return skip("this daemon has handed its state to a successor");
    }
    let pol = rt.teamwork_file().d.locked().dispatch.policy.clone();
    if pol.mode != "auto" {
        return skip("mode is not auto");
    }
    if let Some(p) = &pol.paused {
        return skip(&format!("paused: {p}"));
    }
    if let Some((a, b)) = pol.quiet {
        let h = (now / 3_600_000) % 24;
        let inside = if a <= b {
            h >= a && h < b
        } else {
            h >= a || h < b
        };
        if inside {
            return skip("quiet hours (UTC)");
        }
    }
    if pol.consecutive_failures >= pol.failure_cutoff {
        rt.teamwork_file().d.locked().dispatch.policy.paused = Some("failure cutoff".into());
        rt.teamwork_file().save();
        return skip("failure cutoff reached; paused until resumed");
    }
    let live: Vec<String> = rt
        .call("agent.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|a| a["agent"].as_str().map(String::from))
        .collect();
    let active = rt
        .teamwork_file()
        .d
        .locked()
        .dispatch
        .launched
        .iter()
        .filter(|l| {
            l["agent"]
                .as_str()
                .is_some_and(|a| live.iter().any(|x| x == a))
        })
        .count() as u64;
    if active >= pol.max_total || active >= pol.max_per_host {
        return skip("agent cap reached");
    }
    let Some(preset) = pol.preset.clone() else {
        return skip("no preset");
    };
    if pol.auto_approved.as_deref()
        != Some(&crate::runtime::families::digest("agent.start", &preset))
    {
        return skip("the preset is not confirmed for unattended launches");
    }
    let tasks = rt
        .call("task.list", json!({"stage": "todo"}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let launched_before: Vec<String> = rt
        .teamwork_file()
        .d
        .locked()
        .dispatch
        .launched
        .iter()
        .filter_map(|l| l["task"].as_str().map(String::from))
        .collect();
    let Some(task) = tasks
        .iter()
        .filter(|t| {
            t["blocked"].is_null()
                && t["claim"]["live"] != true
                && !pol.ask_first.iter().any(|x| t["id"] == x.as_str())
                && !launched_before.iter().any(|x| t["id"] == x.as_str())
        })
        .min_by_key(|t| t["created_ms"].as_u64().unwrap_or(0))
    else {
        return skip("no eligible task");
    };
    let tid = task["id"].as_str().unwrap_or("").to_string();
    let name = format!(
        "d-{}",
        tid.to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(24)
            .collect::<String>()
    );
    // `cleaned_up` reports the truth: an agent that could not be closed (a just-started one may
    // already be blocked, which refuses a close without confirm) is a leak, not a clean failure.
    let fail = |why: String, cleaned_up: bool| {
        {
            let mut g = rt.teamwork_file().d.locked();
            g.dispatch.policy.consecutive_failures += 1;
            g.dispatch.launched.push(
                json!({"task": tid, "agent": null, "at_ms": now, "failed": why, "cleaned_up": cleaned_up}),
            );
        }
        rt.teamwork_file().save();
        json!({"launched": null, "failed": why, "cleaned_up": cleaned_up})
    };
    let mut start = json!({"name": name, "kind": preset["kind"]});
    if preset["argv"].is_array() {
        start["argv"] = preset["argv"].clone();
    }
    if let Err(e) = rt.call("agent.start", start) {
        // Nothing was created yet.
        return fail(format!("start: {}", e.code), true);
    }
    // From here a failure removes what was created: the claim and the agent. The close carries
    // confirm so a just-started agent that is already working or blocked is actually ended.
    if let Err(e) = rt.call(
        "task.claim",
        json!({"id": tid, "holder": name, "ttl_ms": 3_600_000}),
    ) {
        let closed = rt
            .call("agent.close", json!({"agent": name, "confirm": true}))
            .is_ok();
        return fail(format!("claim: {}", e.code), closed);
    }
    if let Err(e) = rt.call("agent.prompt", json!({"agent": name, "text": task["prompt"].as_str().filter(|s| !s.is_empty()).unwrap_or(task["title"].as_str().unwrap_or("")), "force": false})) {
        // cleaned_up is true only if BOTH the claim was released and the agent closed; a released
        // claim with a stuck agent, or a closed agent with a leaked claim, is not a clean failure.
        let released = rt
            .call("task.release", json!({"id": tid, "holder": name}))
            .is_ok();
        let closed = rt
            .call("agent.close", json!({"agent": name, "confirm": true}))
            .is_ok();
        return fail(format!("prompt: {}", e.code), released && closed);
    }
    {
        let mut g = rt.teamwork_file().d.locked();
        // A successful launch does NOT clear consecutive_failures: failures (launch or
        // outcome-reported) persist until an approve-scoped dispatch.resume clears them (HNB-10).
        // Clearing them here would also erase outcome-reported failures that a plain caller of
        // dispatch.tick must not be able to clear.
        g.dispatch
            .launched
            .push(json!({"task": tid, "agent": name, "at_ms": now}));
    }
    rt.teamwork_file().save();
    rt.emit("dispatch.launched", json!({"task": tid, "agent": name}));
    json!({"launched": {"task": tid, "agent": name}})
}

/// Effective push destinations, including URL rewrites and repeated pushurl settings.
pub(super) fn push_urls(dir: &Path, remote: &str) -> Result<Vec<String>, ErrorBody> {
    const MAX_DESTINATIONS: usize = 16;
    const MAX_DESTINATION_BYTES: usize = 32 * 1024;
    let read = |args: &[&str]| {
        crate::vcs::git_bytes(dir, &args.iter().map(OsStr::new).collect::<Vec<_>>(), None)
    };
    let out = read(&["remote", "get-url", "--push", "--all", "--", remote]).map_err(|why| {
        let names = read(&["remote"]).ok();
        if names.is_some_and(|list| !list.split(|b| *b == b'\n').any(|n| n == remote.as_bytes())) {
            err("not_found", format!("no remote {remote}"))
        } else {
            err("git_failed", format!("cannot review {remote}: {why}"))
        }
    })?;
    if out.len() > MAX_DESTINATION_BYTES {
        return Err(err(
            "too_large",
            "push destinations exceed the 32 KiB review limit",
        ));
    }
    let out = String::from_utf8(out)
        .map_err(|_| err("invalid_params", "push destinations are not UTF-8"))?;
    let urls: Vec<_> = out.split_terminator('\n').map(String::from).collect();
    if urls.len() > MAX_DESTINATIONS {
        return Err(err(
            "too_large",
            "push destinations exceed the 16-destination review limit",
        ));
    }
    if urls.is_empty() || urls.iter().any(String::is_empty) {
        return Err(err(
            "invalid_params",
            "a remote needs a nonempty push destination",
        ));
    }
    Ok(urls)
}

pub(super) fn shown_push_urls(urls: &[String]) -> Option<String> {
    (!urls.is_empty()).then(|| {
        urls.iter()
            .map(|url| crate::redact::strip_url_userinfo(url))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

fn remote_head(dir: &str, remote: &str, branch: &str, timeout: Duration) -> Option<String> {
    if timeout.is_zero() {
        return None;
    }
    let mut ls = crate::gitsafe::argv(dir, crate::gitsafe::Profile::Read);
    let target = format!("refs/heads/{branch}");
    ls.extend(
        crate::gitsafe::read_args(&["ls-remote", "--", remote, &target])
            .into_iter()
            .map(String::from),
    );
    let r = run_bounded(
        &ls.iter().map(String::as_str).collect::<Vec<_>>(),
        None,
        timeout,
        8192,
    )?;
    (r.code == Some(0)).then(|| r.out.split_whitespace().next().unwrap_or("").to_string())
}

#[derive(Serialize)]
struct ObservedDestination {
    url: String,
    head: Option<String>,
    /// No answer was obtained before the deadline.
    has_revision: Option<bool>,
}

pub(super) struct PushObservation {
    destinations: Vec<ObservedDestination>,
}

impl PushObservation {
    pub(super) fn first_head(&self) -> Option<&str> {
        self.destinations.first()?.head.as_deref()
    }

    pub(super) fn verified(&self) -> bool {
        !self.destinations.is_empty()
            && self
                .destinations
                .iter()
                .all(|d| d.has_revision == Some(true))
    }

    pub(super) fn view(&self, source: &str) -> Value {
        json!({"head": self.first_head(), "has_revision": self.verified(),
            "destinations": self.destinations, "source": source})
    }

    pub(super) fn recovery(&self, branch: &str) -> String {
        let matched = self
            .destinations
            .iter()
            .filter(|d| d.has_revision == Some(true))
            .count();
        let unknown = self
            .destinations
            .iter()
            .filter(|d| d.has_revision.is_none())
            .count();
        let total = self.destinations.len();
        format!(
            "{matched} of {total} push destinations confirmed the approved commit; {unknown} could not be checked. Check refs/heads/{branch} on every reviewed push destination before retrying"
        )
    }
}

/// Read the reviewed push destinations with one shared deadline.
pub(super) fn observed_push(
    dir: &str,
    urls: &[String],
    branch: &str,
    revision: &str,
    deadline: Instant,
) -> PushObservation {
    let deadline = deadline.min(Instant::now() + Duration::from_secs(15));
    let destinations = urls
        .iter()
        .map(|url| {
            let head = remote_head(
                dir,
                url,
                branch,
                deadline.saturating_duration_since(Instant::now()),
            );
            let has_revision = head.as_deref().map(|head| head == revision);
            ObservedDestination {
                url: crate::redact::strip_url_userinfo(url),
                head,
                has_revision,
            }
        })
        .collect();
    PushObservation { destinations }
}

fn publish_status(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let dir = super::attrib::canon_auth(rt, str_arg(p, "dir")?)?;
    let (head, _) = tree_state(&dir)?;
    let branch = git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_string();
    let dirty = git(&dir, &["status", "--porcelain", "--untracked-files=all"])?
        .lines()
        .count();
    let upstream = git(&dir, &["rev-parse", "--abbrev-ref", "@{u}"])
        .ok()
        .map(|s| s.trim().to_string());
    let ahead = upstream
        .as_ref()
        .and_then(|u| git(&dir, &["rev-list", "--count", &format!("{u}..HEAD")]).ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let remote = upstream
        .as_ref()
        .and_then(|u| u.split('/').next().map(String::from))
        .or_else(|| {
            git(&dir, &["remote"])
                .ok()
                .and_then(|r| r.lines().next().map(String::from))
        });
    let mut out = json!({"dir": dir, "revision": head, "branch": branch,
        "commit": {"needed": dirty > 0, "changed_paths": dirty},
        "push": {"needed": ahead.is_none_or(|a| a > 0), "ahead": ahead, "upstream": upstream, "remote": remote, "source": "local tracking ref (not the remote's answer)"},
        "pr": {"separate": true, "via": "ship.pr", "note": "opening a PR is its own step"},
        "merge": {"offered": false, "reason": "merging is a person's decision, outside this surface"},
        "gate": crate::agents::attrib::status(rt, &dir)?});
    if p["verify_remote"] == true && !crate::access::current().has("approve") {
        // Contacting the remote is the daemon's own network use, aimed by the repository's
        // config: for a person (approve scope), not for a token or grant.
        return Err(err(
            "denied",
            "verify_remote contacts the remote and needs the approve scope",
        ));
    }
    if p["verify_remote"] == true
        && let Some(r) = &remote
    {
        out["remote_observed"] = match push_urls(Path::new(&dir), r) {
            Ok(urls) => observed_push(
                &dir,
                &urls,
                &branch,
                &head,
                Instant::now() + Duration::from_secs(15),
            )
            .view("git ls-remote at this moment"),
            Err(e) => json!({"head": null, "has_revision": false, "destinations": [],
                "source": "push destinations could not be read", "error": e}),
        };
        out["remote_observed"]["remote"] = json!(r);
    }
    Ok(out)
}

fn publish_confirm(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let dir = super::attrib::canon_auth(rt, str_arg(p, "dir")?)?;
    let step = str_arg(p, "step")?;
    let (head, fp) = tree_state(&dir)?;
    let mut c = Confirm {
        id: String::new(),
        dir: dir.clone(),
        step: step.into(),
        revision: head.clone(),
        fingerprint: fp,
        remote: None,
        push_urls: Vec::new(),
        branch: None,
        expires_ms: now_ms() + CONFIRM_TTL_MS,
    };
    match step {
        "commit" => {
            if git(&dir, &["status", "--porcelain"])?.trim().is_empty() {
                return Err(err("nothing_to_commit", "the worktree is clean"));
            }
        }
        "push" => {
            let (rev, remote, branch) = (
                str_arg(p, "revision")?,
                str_arg(p, "remote")?,
                str_arg(p, "branch")?,
            );
            if rev != head {
                return Err(err(
                    "stale",
                    "revision is not the current HEAD; read publish.status again",
                ));
            }
            if PROTECTED.contains(&branch)
                || branch.starts_with('-')
                || branch.contains("..")
                || !branch
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
            {
                return Err(err(
                    "protected",
                    "protected or unusual branch names are refused",
                ));
            }
            c.push_urls = push_urls(Path::new(&dir), remote)?;
            c.remote = Some(remote.into());
            c.branch = Some(branch.into());
        }
        _ => return Err(err("invalid_params", "step is commit|push")),
    }
    let mut g = rt.publish_confirms().locked();
    g.seq += 1;
    c.id = format!("pc{}", g.seq);
    let now = now_ms();
    g.confirms.retain(|x| x.expires_ms > now);
    if g.confirms.len() >= 32 {
        g.confirms.remove(0);
    }
    let v = json!({"confirmation": c.id, "step": c.step, "revision": c.revision, "remote": c.remote, "remote_url": shown_push_urls(&c.push_urls), "branch": c.branch, "expires_ms": c.expires_ms, "single_use": true});
    g.confirms.push(c);
    Ok(v)
}

fn take_confirm(
    rt: &Arc<Runtime>,
    id: &str,
    step: &str,
) -> Result<Confirm, crate::proto::ErrorBody> {
    let mut g = rt.publish_confirms().locked();
    let i = g.confirms.iter().position(|c| c.id == id).ok_or_else(|| {
        err(
            "not_found",
            "no such confirmation (used, expired or never made)",
        )
    })?;
    let c = g.confirms.remove(i);
    if c.step != step {
        return Err(err(
            "invalid_params",
            format!("that confirmation is for {}", c.step),
        ));
    }
    if c.expires_ms <= now_ms() {
        return Err(err("expired", "the confirmation expired"));
    }
    Ok(c)
}

fn publish_commit(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let c = take_confirm(rt, str_arg(p, "confirmation")?, "commit")?;
    let msg = clip(str_arg(p, "message")?, 2000);
    let (head, fp) = tree_state(&c.dir)?;
    if head != c.revision || fp != c.fingerprint {
        return Err(err(
            "stale",
            "the tree changed since it was confirmed; confirm again",
        ));
    }
    // Hooks and filters of this repository run here, so it must be one the user trusts.
    crate::security::gittrust::require_publishable(rt, Path::new(&c.dir))?;
    let publish = |args: &[&str]| -> Result<String, ErrorBody> {
        let mut git = crate::gitsafe::command(Path::new(&c.dir), crate::gitsafe::Profile::Publish);
        git.args(args);
        let o = crate::childenv::run_output(git, crate::childenv::NETWORK_TIMEOUT, 1 << 20)
            .map_err(|e| err("git_failed", e.to_string()))?;
        if o.timed_out {
            return Err(crate::childenv::timeout_error(
                "git",
                crate::childenv::NETWORK_TIMEOUT,
            ));
        }
        if o.success() && !o.complete {
            return Err(err(
                "outcome_uncertain",
                "git completed but its output was incomplete; inspect the repository before retrying",
            ));
        }
        if o.success() {
            Ok(String::from_utf8_lossy(&o.stdout).into_owned())
        } else {
            let mut m = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if m.is_empty() {
                m = String::from_utf8_lossy(&o.stdout).trim().to_string();
            }
            Err(err(
                "git_failed",
                clip(&super::sanitize(&m, 2000, true), 400),
            ))
        }
    };
    publish(&["add", "-A"])?;
    publish(&["commit", "-q", "-m", &msg])?;
    let new = git(&c.dir, &["rev-parse", "HEAD"])?.trim().to_string();
    Ok(json!({"committed": true, "revision": new, "previous": head}))
}

fn publish_push(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let c = take_confirm(rt, str_arg(p, "confirmation")?, "push")?;
    let (remote, branch) = (
        c.remote.clone().unwrap_or_default(),
        c.branch.clone().unwrap_or_default(),
    );
    let (head, _) = tree_state(&c.dir)?;
    if head != c.revision {
        return Err(err(
            "stale",
            "HEAD moved since it was confirmed; confirm again",
        ));
    }
    if let Some(g) = crate::agents::attrib::status(rt, &c.dir)?
        && g["ready"] != true
    {
        return Err(err(
            "gate_not_satisfied",
            "required checks are not satisfied for this exact state (gate.status)",
        ));
    }
    crate::security::gittrust::require_publishable(rt, Path::new(&c.dir))?;
    if let Some(runs) = crate::gitsafe::local_remote_runs_code(Path::new(&c.dir), &remote) {
        return Err(err(
            "untrusted_repository",
            format!(
                "a push to this local destination is refused (it defines code a push would run there, or git cannot resolve it to a plain repository): {runs:?}"
            ),
        ));
    }
    if !push_urls(Path::new(&c.dir), &remote).is_ok_and(|urls| urls == c.push_urls) {
        return Err(err(
            "stale",
            "the remote's push destinations changed since it was confirmed",
        ));
    }
    let mut push_argv = crate::gitsafe::argv(&c.dir, crate::gitsafe::Profile::Publish);
    push_argv.extend([
        "push".to_string(),
        "--recurse-submodules=no".to_string(),
        remote.clone(),
        format!("{}:refs/heads/{branch}", c.revision),
    ]);
    let timeout = Duration::from_secs(60);
    let deadline = Instant::now() + timeout;
    let r = run_bounded(
        &push_argv.iter().map(String::as_str).collect::<Vec<_>>(),
        None,
        timeout,
        16 * 1024,
    )
    .ok_or_else(|| err("unsupported", "git is not available"))?;
    let observed = observed_push(&c.dir, &c.push_urls, &branch, &c.revision, deadline);
    let mut result = json!({"push_exit": r.code, "push_output": clip(&crate::redact::strip_url_userinfo(r.out.trim()), 400), "revision": c.revision, "destination": {"remote": remote, "url": shown_push_urls(&c.push_urls), "branch": branch},
        "remote_observed": observed.view("git ls-remote after the push")});
    if r.timed_out {
        result["timed_out"] = json!(true);
    }
    if r.code != Some(0) || !observed.verified() {
        result["recovery"] = json!(observed.recovery(&branch));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the stored policy holds, an unattended launch needs the preset that was confirmed.
    #[test]
    fn a_stored_preset_that_is_not_the_confirmed_one_is_never_launched() {
        let rt = Runtime::new();
        rt.call(
            "dispatch.policy",
            json!({"mode": "auto", "confirm": true,
                "preset": {"kind": "sh", "argv": ["/bin/sh", "-c", "sleep 5"]}}),
        )
        .unwrap();
        rt.call("task.create", json!({"title": "x", "prompt": "do"}))
            .unwrap();
        rt.teamwork_file().d.locked().dispatch.policy.preset =
            Some(json!({"kind": "sh", "argv": ["/bin/sh", "-c", "sleep 6"]}));
        let t = rt.call("dispatch.tick", json!({})).unwrap();
        assert_eq!(
            t["skipped"], "the preset is not confirmed for unattended launches",
            "{t}"
        );
    }
}
