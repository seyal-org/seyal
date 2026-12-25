//! Handoff packs, workflow composition, file browsing and repository identity
//! (WORK-014/015/019/023).
//!
//! A flow is an explicit list of steps with named dependencies; values pass between steps as
//! typed JSON references, never string interpolation. A failed step skips only its dependents.
//! Composed calls are limited to read/input/task actions so a flow cannot widen its caller.

use crate::sync::LockExt;
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::redact::scrub;
use crate::runtime::call_low;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "context.pack",
        description: "Build a scoped handoff for another agent: scrubbed notes, explicit file paths (no contents), optional gate evidence summary, optional screen recap. No credentials or history unless asked; deliver:true sends it as a prompt",
        scope: "task",
        params: "{to, from?, notes, task?, files?:[path], gate_dir?, include_recap?, deliver?}",
    },
    ActionSpec {
        name: "flow.run",
        description: "Run steps [{id, action, params?, needs?, idempotent?, retries?}]. Params may hold {\"$ref\":\"step.path\"} for typed values from earlier steps. A failed step skips only its dependents; only idempotent steps retry",
        scope: "task",
        params: "{steps:[...], dry_run?}",
    },
    ActionSpec {
        name: "files.roots",
        description: "Show or set the directories the file browser may read. Empty by default: nothing is browsable until set",
        scope: "admin",
        params: "{set?:[path]}",
    },
    ActionSpec {
        name: "files.list",
        description: "List a directory inside an authorized root (bounded, symlinks not followed out of the root); with host_id, on that host through its own daemon and roots",
        scope: "read",
        params: "{path, host_id?, forward_id?}",
    },
    ActionSpec {
        name: "files.preview",
        description: "Preview a text file inside an authorized root, bounded and scrubbed of likely credentials. Content is never executed",
        scope: "read",
        params: "{path, max_bytes?, host_id?, forward_id?}",
    },
    ActionSpec {
        name: "files.select",
        description: "Resolve a path inside an authorized root to its canonical form for use by another action. Transfers nothing",
        scope: "read",
        params: "{path, host_id?, forward_id?}",
    },
    ActionSpec {
        name: "repo.identity",
        description: "Normalize a git remote URL (or a local repo's origin) to host/owner/repo; null with a reason when the form is not recognized",
        scope: "read",
        params: "{url?, dir?}",
    },
    ActionSpec {
        name: "federation.arbitrate",
        description: "Given claim reports from hosts, the owner host's report is authoritative; others are unconfirmed; an owner that has not reported lately makes the task unknown, never a duplicate assignment",
        scope: "read",
        params: "{repo, owner_host, reports:[{host, task, holder, at_ms}], now_ms?, window_ms?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const MAX_STEPS: usize = 32;
const MAX_OUT: usize = 64 * 1024;

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

/// Text from another host is data: control characters are dropped (a newline or tab stays in
/// file previews), long strings are cut, depth is bounded.
fn clean_remote(v: &Value, depth: usize) -> Value {
    match v {
        _ if depth > 6 => Value::Null,
        Value::String(s) => json!(
            s.chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .take(1 << 20)
                .collect::<String>()
        ),
        Value::Array(a) => Value::Array(
            a.iter()
                .take(1000)
                .map(|x| clean_remote(x, depth + 1))
                .collect(),
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .take(100)
                .map(|(k, x)| {
                    (
                        k.chars().filter(|c| !c.is_control()).take(64).collect(),
                        clean_remote(x, depth + 1),
                    )
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `files.*` against another host: asked of that host's own daemon through `host.api`, so its
/// authorized roots (empty by default) decide, never ours. Nothing is transferred or executed.
fn remote_files(rt: &Arc<Runtime>, m: &str, p: &Value) -> CallResult {
    let host = str_arg(p, "host_id")?;
    let mut inner = p.clone();
    if let Some(o) = inner.as_object_mut() {
        o.remove("host_id");
        o.remove("forward_id");
    }
    let mut call = json!({"host_id": host, "method": m, "params": inner});
    if let Some(f) = p["forward_id"].as_str() {
        call["forward_id"] = json!(f);
    }
    let r = rt.call("host.api", call)?;
    Ok(
        json!({"host": host, "remote": true, "authorized_by": "the remote daemon's own roots", "result": clean_remote(&r, 0),
        "note": "listed or previewed there; no file was transferred (host.copy_from does that, explicitly)"}),
    )
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    if matches!(m, "files.list" | "files.preview" | "files.select") && !p["host_id"].is_null() {
        return remote_files(rt, m, &p);
    }
    match m {
        "context.pack" => pack(rt, &p),
        "flow.run" => run(rt, &p),
        "files.roots" => {
            if let Some(set) = p["set"].as_array() {
                let mut roots = vec![];
                for r in set {
                    let c = std::fs::canonicalize(r.as_str().unwrap_or(""))
                        .ok()
                        .filter(|c| c.is_dir())
                        .ok_or_else(|| {
                            err("invalid_params", "each root must be an existing directory")
                        })?;
                    if c == Path::new("/") {
                        return Err(err(
                            "invalid_params",
                            "the filesystem root cannot be a browse root",
                        ));
                    }
                    roots.push(c.display().to_string());
                }
                rt.more.core.d.locked().flow.roots = roots;
                rt.more.core.save();
            }
            Ok(json!({"roots": rt.more.core.d.locked().flow.roots}))
        }
        "files.list" => {
            let dir = authorize(rt, str_arg(&p, "path")?)?;
            if !dir.is_dir() {
                return Err(err("invalid_params", "not a directory"));
            }
            let roots = roots(rt);
            // Held open below the root: if the directory is swapped for a link while it is
            // listed, the listing is refused instead of describing somewhere else.
            let held = rt.open_dir_in(&dir.to_string_lossy(), &roots)?;
            // Listed through the held descriptor, never through the path again.
            let listed =
                crate::roots::list_held(&held, 2000).map_err(|e| err("io", e.to_string()))?;
            let mut rows = vec![];
            for e in listed.into_iter().take(500) {
                // Seyal's own stores are not even named (a listing of a state directory).
                if rt.refuse_state(&dir.join(&e.name)).is_err() {
                    continue;
                }
                let link_out = e.kind == "symlink"
                    && std::fs::canonicalize(dir.join(&e.name))
                        .ok()
                        .is_none_or(|c| !roots.iter().any(|r| c.starts_with(r)));
                let kind = if e.kind == "symlink" && link_out {
                    "symlink_outside_root"
                } else {
                    e.kind
                };
                rows.push(json!({"name": clip(&e.name.to_string_lossy(), 255), "kind": kind, "size": e.size}));
            }
            Ok(json!({"path": dir, "entries": rows, "truncated": rows.len() >= 500}))
        }
        "files.preview" => {
            use std::io::Read;
            let f = authorize(rt, str_arg(&p, "path")?)?;
            if !std::fs::metadata(&f).is_ok_and(|m| m.is_file()) {
                return Err(err("invalid_params", "only regular files can be previewed"));
            }
            // Opened below the root without following links (a swap after the check is refused).
            let file = rt.open_read_in(&f.to_string_lossy(), &roots(rt))?;
            let meta = file.metadata().map_err(|e| err("io", e.to_string()))?;
            let cap = p["max_bytes"].as_u64().unwrap_or(16 * 1024).min(128 * 1024) as usize;
            let mut buf = Vec::new();
            file.take(cap as u64)
                .read_to_end(&mut buf)
                .map_err(|e| err("io", e.to_string()))?;
            if buf.iter().take(4096).any(|b| *b == 0) {
                return Ok(
                    json!({"path": f, "binary": true, "size": meta.len(), "executed": false}),
                );
            }
            let text = String::from_utf8_lossy(&buf).into_owned();
            let safe = scrub(&text, &rt.redactions());
            Ok(
                json!({"path": f, "binary": false, "size": meta.len(), "truncated": meta.len() as usize > cap, "redacted": safe != text, "text": safe, "executed": false}),
            )
        }
        "files.select" => {
            let f = authorize(rt, str_arg(&p, "path")?)?;
            rt.refuse_state(&f)?;
            Ok(json!({"path": f, "transferred": false}))
        }
        "repo.identity" => {
            let url = match (p["url"].as_str(), p["dir"].as_str()) {
                (Some(u), _) => u.to_string(),
                (None, Some(d)) => crate::gitsafe::git(d, &["remote", "get-url", "origin"])
                    .map_err(|_| err("not_found", "no origin remote"))?
                    .trim()
                    .to_string(),
                _ => return Err(err("invalid_params", "url or dir is required")),
            };
            Ok(match normalize_repo(&url) {
                Ok(id) => {
                    json!({"identity": id, "confidence": "normalized from the URL text only; forks and mirrors are different identities"})
                }
                Err(why) => json!({"identity": null, "reason": why}),
            })
        }
        "federation.arbitrate" => arbitrate(&p),
        other => Err(err("unknown_method", other.to_string())),
    }
}

fn roots(rt: &Arc<Runtime>) -> Vec<PathBuf> {
    rt.more
        .core
        .d
        .locked()
        .flow
        .roots
        .iter()
        .map(PathBuf::from)
        .collect()
}

fn authorize(rt: &Arc<Runtime>, path: &str) -> Result<PathBuf, crate::proto::ErrorBody> {
    let roots = roots(rt);
    if roots.is_empty() {
        return Err(err("denied", "no browse roots are set (files.roots)"));
    }
    let c = std::fs::canonicalize(path).map_err(|_| err("not_found", "path does not exist"))?;
    if roots.iter().any(|r| c.starts_with(r)) {
        Ok(c)
    } else {
        Err(err("denied", "path is outside the authorized roots"))
    }
}

/// host/owner/repo from https, ssh and scp-style URLs; `Err(reason)` when unsure.
pub fn normalize_repo(url: &str) -> Result<String, String> {
    let u = url.trim();
    let (host, path) = if let Some((_, rest)) = u.split_once("://") {
        let (auth, path) = rest.split_once('/').ok_or("no path")?;
        let hostport = auth.rsplit('@').next().unwrap_or(auth);
        let (h, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        };
        let port = port.filter(|p| !matches!(*p, "22" | "443" | "80" | ""));
        (
            match port {
                Some(p) => format!("{}:{p}", h.to_lowercase()),
                None => h.to_lowercase(),
            },
            path.to_string(),
        )
    } else if let Some((auth, path)) = u
        .split_once(':')
        .filter(|(a, _)| !a.contains('/') && a.contains('@'))
    {
        (
            auth.rsplit('@').next().unwrap_or(auth).to_lowercase(),
            path.to_string(),
        )
    } else {
        return Err("not a recognized remote URL (local paths have no identity)".into());
    };
    let path = path
        .trim_matches('/')
        .trim_end_matches(".git")
        .trim_end_matches('/');
    let segs: Vec<&str> = path.split('/').collect();
    let ok = |s: &&str| {
        !s.is_empty()
            && *s != ".."
            && *s != "."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if host.is_empty()
        || segs.len() < 2
        || !segs.iter().all(ok)
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':'))
    {
        return Err("unexpected host or path characters".into());
    }
    Ok(format!("{host}/{}", segs.join("/")))
}

fn arbitrate(p: &Value) -> CallResult {
    let repo = str_arg(p, "repo")?;
    let owner = str_arg(p, "owner_host")?;
    let now = p["now_ms"].as_u64().unwrap_or_else(now_ms);
    let window = p["window_ms"].as_u64().unwrap_or(120_000);
    let reports = p["reports"].as_array().cloned().unwrap_or_default();
    let mut tasks: std::collections::BTreeMap<String, Vec<&Value>> = Default::default();
    for r in &reports {
        tasks
            .entry(r["task"].as_str().unwrap_or("").to_string())
            .or_default()
            .push(r);
    }
    let owner_seen = reports
        .iter()
        .filter(|r| r["host"] == owner)
        .filter_map(|r| r["at_ms"].as_u64())
        .max();
    let owner_fresh = owner_seen.is_some_and(|t| now.saturating_sub(t) <= window);
    let rows: Vec<Value> = tasks
        .iter()
        .map(|(task, rs)| {
            let o = rs.iter().find(|r| r["host"] == owner && r["at_ms"].as_u64().is_some_and(|t| now.saturating_sub(t) <= window));
            let others: Vec<Value> = rs.iter().filter(|r| r["host"] != owner).map(|r| json!({"host": r["host"], "holder": r["holder"], "status": "unconfirmed"})).collect();
            match o {
                Some(o) => json!({"task": task, "state": "assigned", "authority": owner, "holder": o["holder"], "others": others}),
                None => json!({"task": task, "state": "unknown", "reason": if owner_fresh { "the owner host has no claim for it" } else { "the owner host has not reported lately (possible partition)" }, "unconfirmed_claims": others}),
            }
        })
        .collect();
    Ok(
        json!({"repo": repo, "owner_host": owner, "owner_fresh": owner_fresh, "tasks": rows, "duplicate_assignment_asserted": false}),
    )
}

fn pack(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let to = str_arg(p, "to")?;
    let literals = rt.redactions();
    let raw = clip(str_arg(p, "notes")?, 16 * 1024);
    let notes = scrub(&raw, &literals);
    let files: Vec<String> = serde_json::from_value(p["files"].clone()).unwrap_or_default();
    if files.len() > 20 {
        return Err(err("invalid_params", "up to 20 files"));
    }
    let mut paths = vec![];
    for f in &files {
        let c = rt.authorize_read(f).map_err(|e| {
            if e.code == "not_found" {
                err("not_found", format!("{} does not exist", clip(f, 80)))
            } else {
                e
            }
        })?;
        paths.push(c.display().to_string());
    }
    let mut pack = json!({"to": to, "task": p["task"], "notes": notes, "files": paths, "files_note": "paths only; contents are not included",
        "redacted": notes != raw, "included": ["notes", "files"], "excluded": ["credentials", "conversation history", "terminal history"]});
    if let Some(d) = p["gate_dir"].as_str() {
        let st = crate::agents::attrib::status(rt, d)?;
        pack["evidence"] = st
            .map(|s| json!({"ready": s["ready"], "revision": s["revision"], "checks": s["checks"]}))
            .unwrap_or(Value::Null);
        if let Some(list) = pack["included"].as_array_mut() {
            list.push(json!("gate evidence summary"));
        }
    }
    if p["include_recap"] == true
        && let Some(from) = p["from"].as_str()
    {
        let v = rt.call("agent.get", json!({"agent": from}))?;
        if v["text_withheld"] == "private" {
            return Err(err("private", "this agent's output is marked private"));
        }
        pack["recap"] = json!({"source": "observed", "text": scrub(&clip(v["text"].as_str().unwrap_or(""), 2048), &literals)});
        if let Some(list) = pack["included"].as_array_mut() {
            list.push(json!("screen recap"));
        }
    }
    let mut text = format!("Handoff notes:\n{notes}\n");
    if !paths.is_empty() {
        text.push_str(&format!("Files: {}\n", paths.join(", ")));
    }
    if let Some(r) = pack.get("recap") {
        text.push_str(&format!(
            "Recap (observed): {}\n",
            r["text"].as_str().unwrap_or("")
        ));
    }
    pack["delivered"] = json!(false);
    if p["deliver"] == true {
        rt.call("agent.prompt", json!({"agent": to, "text": text}))?;
        pack["delivered"] = json!(true);
    }
    Ok(pack)
}

fn run(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let _slot = crate::pool::Permit::acquire()?;
    let steps = p["steps"]
        .as_array()
        .ok_or_else(|| err("invalid_params", "steps:[...] is required"))?;
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(err("invalid_params", format!("1-{MAX_STEPS} steps")));
    }
    let mut ids: Vec<String> = vec![];
    for s in steps {
        let id = s["id"].as_str().unwrap_or("");
        if id.is_empty()
            || id.len() > 24
            || !id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(err("invalid_params", "step ids are 1-24 of [a-z0-9_]"));
        }
        if ids.iter().any(|x| x == id) {
            return Err(err("invalid_params", format!("duplicate step id {id}")));
        }
        ids.push(id.into());
    }
    let needs = |s: &Value| -> Vec<String> {
        s["needs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(String::from))
            .collect()
    };
    // validation: known needs, allowed actions, refs only to declared dependencies, no cycles
    for s in steps {
        let action = s["action"].as_str().unwrap_or("");
        if action.is_empty()
            || action.starts_with("flow.")
            || action.starts_with("script.")
            || action.starts_with("schedule.")
        {
            return Err(err(
                "invalid_params",
                format!("step {}: action {action:?} cannot run in a flow", s["id"]),
            ));
        }
        let spec = crate::runtime::ACTIONS
            .iter()
            .find(|a| a.name == action)
            .ok_or_else(|| {
                err(
                    "unknown_method",
                    format!("step {}: no action {action}", s["id"]),
                )
            })?;
        if !matches!(spec.scope, "read" | "input" | "task") {
            return Err(err(
                "denied",
                format!(
                    "step {}: {action} needs scope {}; flows are limited to read, input and task",
                    s["id"], spec.scope
                ),
            ));
        }
        for n in needs(s) {
            if !ids.contains(&n) {
                return Err(err(
                    "invalid_params",
                    format!("step {} needs unknown step {n}", s["id"]),
                ));
            }
        }
        let mut refs = vec![];
        collect_refs(&s["params"], &mut refs);
        for r in refs {
            let target = r.split('.').next().unwrap_or("");
            if !needs(s).iter().any(|n| n == target) {
                return Err(err(
                    "invalid_params",
                    format!(
                        "step {} references {target} without listing it in needs",
                        s["id"]
                    ),
                ));
            }
        }
    }
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<usize> = vec![];
    while order.len() < steps.len() {
        let next = (0..steps.len())
            .find(|i| !order.contains(i) && needs(&steps[*i]).iter().all(|n| done.contains(n)));
        let Some(i) = next else {
            return Err(err(
                "invalid_params",
                "the steps contain a dependency cycle",
            ));
        };
        order.push(i);
        done.insert(ids[i].clone());
    }
    if p["dry_run"] == true {
        return Ok(
            json!({"valid": true, "order": order.iter().map(|i| ids[*i].clone()).collect::<Vec<_>>()}),
        );
    }
    let mut outs: HashMap<String, Value> = HashMap::new();
    let mut ok_ids: BTreeSet<String> = BTreeSet::new();
    let mut results = vec![];
    for i in order {
        let s = &steps[i];
        let id = ids[i].clone();
        if let Some(bad) = needs(s).into_iter().find(|n| !ok_ids.contains(n)) {
            results.push(json!({"id": id, "status": "skipped", "because": bad}));
            continue;
        }
        let params = match resolve(&s["params"], &outs) {
            Ok(v) => {
                if v.is_null() {
                    json!({})
                } else {
                    v
                }
            }
            Err(e) => {
                results.push(json!({"id": id, "status": "failed", "error": {"code": "ref_unresolved", "message": e}, "attempts": 0}));
                continue;
            }
        };
        let tries = if s["idempotent"] == true {
            1 + s["retries"].as_u64().unwrap_or(0).min(2)
        } else {
            1
        };
        let (mut attempts, mut last) = (0, None);
        while attempts < tries {
            attempts += 1;
            match call_low(rt, s["action"].as_str().unwrap_or(""), params.clone()) {
                Ok(v) => {
                    last = Some(Ok(v));
                    break;
                }
                Err(e) => {
                    let stop = matches!(
                        e.code.as_str(),
                        "invalid_params" | "denied" | "unknown_method" | "outcome_uncertain"
                    );
                    last = Some(Err(e));
                    if stop {
                        break;
                    }
                }
            }
        }
        match last {
            Some(Ok(v)) => {
                let shown = if v.to_string().len() > MAX_OUT { json!({"truncated": true}) } else { v.clone() };
                outs.insert(id.clone(), v);
                ok_ids.insert(id.clone());
                results.push(json!({"id": id, "status": "ok", "output": shown, "attempts": attempts}));
            }
            Some(Err(e)) => results.push(json!({"id": id, "status": "failed", "error": {"code": e.code, "message": e.message}, "attempts": attempts})),
            None => {}
        }
    }
    let failed = results.iter().filter(|r| r["status"] == "failed").count();
    let skipped = results.iter().filter(|r| r["status"] == "skipped").count();
    Ok(
        json!({"ok": failed == 0 && skipped == 0, "partial": failed + skipped > 0 && !ok_ids.is_empty(), "steps": results,
        "retry_note": "re-run only failed and skipped steps; steps that succeeded are not repeated by a flow"}),
    )
}

fn collect_refs(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) if m.len() == 1 && m.contains_key("$ref") => {
            out.push(m["$ref"].as_str().unwrap_or("").to_string())
        }
        Value::Object(m) => m.values().for_each(|x| collect_refs(x, out)),
        Value::Array(a) => a.iter().for_each(|x| collect_refs(x, out)),
        _ => {}
    }
}

fn resolve(v: &Value, outs: &HashMap<String, Value>) -> Result<Value, String> {
    match v {
        Value::Object(m) if m.len() == 1 && m.contains_key("$ref") => {
            let r = m["$ref"].as_str().unwrap_or("");
            let mut parts = r.split('.');
            let mut cur = outs
                .get(parts.next().unwrap_or(""))
                .ok_or_else(|| format!("no output for {r}"))?;
            for part in parts {
                cur = match part.parse::<usize>() {
                    Ok(i) if cur.is_array() => cur.get(i),
                    _ => cur.get(part),
                }
                .ok_or_else(|| format!("{r}: no field {part}"))?;
            }
            Ok(cur.clone())
        }
        Value::Object(m) => m
            .iter()
            .map(|(k, x)| Ok((k.clone(), resolve(x, outs)?)))
            .collect::<Result<serde_json::Map<_, _>, String>>()
            .map(Value::Object),
        Value::Array(a) => a
            .iter()
            .map(|x| resolve(x, outs))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        other => Ok(other.clone()),
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub struct Data {
    pub roots: Vec<String>,
}
