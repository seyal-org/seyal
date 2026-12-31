//! Git trust policy (SEC-021): which repositories may run their own hooks and filters, and the
//! gate every publishing step passes. Reading a repository never runs anything it defines (see
//! `gitsafe`); committing or pushing runs its hooks, so the repository has to be trusted first,
//! by an explicit decision of a person holding `approve`. Trust is bound to the canonical path
//! and to a fingerprint of the hooks and program-naming config: change a hook and trust lapses.

use crate::sync::LockExt;
use std::{collections::BTreeMap, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::runtime::str_arg;
use crate::{
    gitsafe,
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err},
};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "git.status",
        description: "What a repository defines that git would run (hooks, filters, drivers, helpers), whether it is trusted, and why committing or pushing would be refused. Runs nothing from the repository",
        scope: "read",
        params: "{path}",
    },
    ActionSpec {
        name: "git.trust",
        description: "Trust (or stop trusting) a repository's own hooks and filters for commit and push. Bound to its path and to a fingerprint of what it would run: any change withdraws trust. confirm must be \"trust\"",
        scope: "approve",
        params: "{path, trusted?, confirm:'trust'}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const MAX_TRUSTED: usize = 128;

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    /// Canonical repository path -> fingerprint it was trusted at.
    #[serde(default)]
    pub trusted: BTreeMap<String, String>,
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| match m {
        "git.status" => repo(rt, &p).map(|(path, f)| view(rt, &path, &f)),
        _ => trust(rt, &p),
    })
}

fn repo(rt: &Arc<Runtime>, p: &Value) -> Result<(String, gitsafe::Findings), ErrorBody> {
    let given = str_arg(p, "path")?;
    let c = std::fs::canonicalize(given).map_err(|_| err("not_found", "path does not exist"))?;
    let c = rt.authorize_repo(&c)?;
    if !c.join(".git").exists() {
        return Err(err(
            "invalid_params",
            "path must be the top directory of a repository (or linked worktree)",
        ));
    }
    let path = c.display().to_string();
    Ok((path.clone(), gitsafe::inspect(Path::new(&path))))
}

/// Trust state of a repository as of now: `trusted`, `changed_since_trusted`, `untrusted`, or
/// `nothing_to_trust` when it defines no code at all.
pub(crate) fn state_of(rt: &Arc<Runtime>, dir: &Path) -> &'static str {
    let Ok(c) = std::fs::canonicalize(dir) else {
        return "untrusted";
    };
    let f = gitsafe::inspect(&c);
    if !f.runs_code() {
        return "nothing_to_trust";
    }
    state(rt, &c.display().to_string(), &f)
}

fn state(rt: &Arc<Runtime>, path: &str, f: &gitsafe::Findings) -> &'static str {
    match rt.review_file().d.locked().gittrust.trusted.get(path) {
        Some(fp) if *fp == f.fingerprint => "trusted",
        Some(_) => "changed_since_trusted",
        None => "untrusted",
    }
}

fn view(rt: &Arc<Runtime>, path: &str, f: &gitsafe::Findings) -> Value {
    let st = state(rt, path, f);
    json!({"path": path, "state": st, "runs_code": f.runs_code(), "hooks": f.hooks, "config": f.config,
        "fingerprint": f.fingerprint,
        "publish_allowed": !f.runs_code() || st == "trusted",
        "reading": "always safe: hooks, filters, drivers and the file-system monitor of the repository are switched off for every read",
        "publishing": "commit, merge and push run the hooks above; they are never skipped (no --no-verify)"})
}

fn trust(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    if p["confirm"] != "trust" {
        return Err(err(
            "confirm_required",
            "this lets the repository's own hooks and filters run on commit, merge and push; repeat with confirm:\"trust\"",
        ));
    }
    let (path, f) = repo(rt, p)?;
    let want = p["trusted"].as_bool().unwrap_or(true);
    let changed = {
        let mut g = rt.review_file().edit()?;
        let before = g.gittrust.trusted.get(&path).cloned();
        if want {
            if !g.gittrust.trusted.contains_key(&path) && g.gittrust.trusted.len() >= MAX_TRUSTED {
                return Err(err("busy", "too many trusted repositories"));
            }
            g.gittrust
                .trusted
                .insert(path.clone(), f.fingerprint.clone());
        } else {
            g.gittrust.trusted.remove(&path);
        }
        g.gittrust.trusted.get(&path) != before.as_ref()
    };
    rt.review_file().commit()?;
    if changed {
        rt.emit("git.trust", json!({"path": path, "trusted": want}));
    }
    Ok(view(rt, &path, &f))
}

/// The gate for commit and push: a repository that defines nothing to run passes; one that does
/// must be trusted at its current fingerprint. Never bypasses: it refuses.
pub(crate) fn require_publishable(rt: &Arc<Runtime>, dir: &Path) -> Result<(), ErrorBody> {
    let c = std::fs::canonicalize(dir)
        .map_err(|_| err("not_found", "repository path does not exist"))?;
    let f = gitsafe::inspect(&c);
    if !f.runs_code() {
        return Ok(());
    }
    let path = c.display().to_string();
    match state(rt, &path, &f) {
        "trusted" => Ok(()),
        st => Err(err(
            "untrusted_repository",
            format!(
                "this repository defines code that git would run on commit, merge or push (hooks: {:?}, config: {:?}) and it is {}. Required hooks are never skipped; a person must trust it first: git.trust {{path, confirm:\"trust\"}}",
                f.hooks,
                f.config,
                if st == "untrusted" {
                    "not trusted"
                } else {
                    "changed since it was trusted"
                }
            ),
        )),
    }
}
