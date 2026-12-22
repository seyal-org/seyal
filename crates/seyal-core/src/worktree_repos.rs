//! `worktree.repositories`: the repositories a person can pick for a new or removed worktree.
//!
//! Two sources, both already known to Core: the local panes' process-verified folders, and
//! the repositories where Seyal created a worktree (a short list kept in the state file, written
//! by `worktree.create`). Several panes, subfolders and linked worktrees of one repository
//! resolve to its main root and are listed once. Reading runs git only through `vcs`, which
//! keeps a repository's own hooks and filters switched off. The action is untargeted, so a
//! caller limited to certain panes, sessions or hosts is refused (`access`): it never learns of a
//! repository through this list that it could not already see.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};

use crate::{
    runtime::{CallResult, Runtime},
    sync::LockExt,
    vcs,
};

/// Repositories kept from created worktrees, newest first.
pub(crate) const MAX_KNOWN: usize = 32;
/// Repositories one answer lists, and worktrees listed for each.
const MAX_REPOS: usize = 64;
const MAX_WORKTREES: usize = 64;

/// Remembers the repository a worktree was just created in.
pub(crate) fn remember(rt: &Runtime, repo: &Path) {
    let Some(root) = vcs::worktree::main_root(repo) else {
        return;
    };
    let root = root.to_string_lossy().into_owned();
    {
        let mut d = rt.more.d.locked();
        let known = &mut d.worktree_repos;
        known.retain(|r| r != &root);
        known.insert(0, root);
        known.truncate(MAX_KNOWN);
    }
    rt.more.save();
}

/// The folders of local panes (no remote session: its folder is not on this machine), with the
/// folder of the focused pane first noted.
fn pane_folders(rt: &Arc<Runtime>) -> (Vec<PathBuf>, Option<PathBuf>) {
    let focus = {
        let m = rt.model.locked();
        m.workspaces
            .get(m.active_workspace)
            .and_then(|w| w.tabs.get(w.active_tab))
            .and_then(|t| t.focus.clone())
    };
    let remote: std::collections::HashSet<String> = rt
        .st
        .meta
        .locked()
        .iter()
        .filter(|(_, m)| m.host.is_some())
        .map(|(s, _)| s.clone())
        .collect();
    let mut dirs = Vec::new();
    let mut focused = None;
    for row in rt.pane_titles(None).unwrap_or_default() {
        let Some(sid) = row["session"].as_str().filter(|s| !remote.contains(*s)) else {
            continue;
        };
        // Only the process-verified folder: what a shell reports is output, not evidence.
        let Some(dir) = rt
            .session(sid)
            .and_then(|s| crate::runtime::state::verified_cwd(&s))
            .map(PathBuf::from)
        else {
            continue;
        };
        if row["pane"].as_str() == focus.as_deref() {
            focused = Some(dir.clone());
        }
        dirs.push(dir);
    }
    (dirs, focused)
}

/// Worktrees of `root` other than its main checkout, as `worktree.list` reports them.
fn linked(root: &Path) -> Vec<Value> {
    vcs::worktree::list(root, &[])
        .ok()
        .and_then(|v| v["worktrees"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w["is_base"] != true)
        .take(MAX_WORKTREES)
        .collect()
}

pub(crate) fn call(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let with_worktrees = p["worktrees"].as_bool().unwrap_or(false);
    let (dirs, focused) = pane_folders(rt);
    // Resolve each folder once; a folder that is no repository (or is not ours) is left out.
    let mut seen: BTreeMap<PathBuf, Vec<&'static str>> = BTreeMap::new();
    let mut resolved: BTreeMap<PathBuf, Option<PathBuf>> = BTreeMap::new();
    let mut resolve = |dir: &Path| -> Option<PathBuf> {
        resolved
            .entry(dir.to_path_buf())
            .or_insert_with(|| vcs::worktree::main_root(dir))
            .clone()
    };
    let focus_root = focused.as_deref().and_then(&mut resolve);
    for dir in &dirs {
        if let Some(root) = resolve(dir) {
            let sources = seen.entry(root).or_default();
            if !sources.contains(&"pane") {
                sources.push("pane");
            }
        }
    }
    let known: Vec<String> = rt.more.d.locked().worktree_repos.clone();
    for path in known {
        // A repository that has gone away is simply not listed.
        if let Some(root) = resolve(Path::new(&path)) {
            let sources = seen.entry(root).or_default();
            if !sources.contains(&"worktree") {
                sources.push("worktree");
            }
        }
    }
    let mut rows: Vec<(bool, Value)> = seen
        .into_iter()
        .take(MAX_REPOS)
        .map(|(root, sources)| {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string());
            let mut row = json!({"path": root, "name": name, "sources": sources,
                "focused": focus_root.as_ref() == Some(&root)});
            if with_worktrees {
                row["worktrees"] = Value::Array(linked(&root));
            }
            (focus_root.as_ref() == Some(&root), row)
        })
        .collect();
    // The focused pane's repository first, then by name and path.
    rows.sort_by(|(fa, a), (fb, b)| {
        fb.cmp(fa)
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
            .then_with(|| a["path"].as_str().cmp(&b["path"].as_str()))
    });
    Ok(json!({"repositories": rows.into_iter().map(|(_, r)| r).collect::<Vec<_>>()}))
}
