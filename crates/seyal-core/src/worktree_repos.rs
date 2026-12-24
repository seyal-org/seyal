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
    time::{Duration, Instant},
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
/// How long one listing may spend reading folders; what is found by then is returned, with
/// `truncated: true`, so a slow disk never holds the palette's worker for long.
const BUDGET: Duration = Duration::from_secs(5);

/// Remembers the repository a worktree was just created in.
pub(crate) fn remember(rt: &Runtime, repo: &Path) {
    let Some(root) = vcs::worktree::main_root(repo) else {
        return;
    };
    let root = root.to_string_lossy().into_owned();
    {
        let mut d = rt.more.review.d.locked();
        let known = &mut d.worktree_repos;
        known.retain(|r| r != &root);
        known.insert(0, root);
        known.truncate(MAX_KNOWN);
    }
    rt.more.review.save();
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
    // Sessions known to run here; one whose location is unknown is not (#431).
    let local: std::collections::HashSet<String> = rt
        .st
        .meta
        .locked()
        .iter()
        .filter(|(_, m)| !m.off_this_machine())
        .map(|(s, _)| s.clone())
        .collect();
    let mut dirs = Vec::new();
    let mut focused = None;
    for row in rt.pane_titles(None).unwrap_or_default() {
        let Some(sid) = row["session"].as_str().filter(|s| local.contains(*s)) else {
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

/// The worktrees of `root` that `worktree.remove` accepts, as `worktree.list` reports them.
fn linked(root: &Path) -> Vec<Value> {
    // Asked once for the repository, not once per worktree.
    let bare = vcs::worktree::is_bare(root);
    vcs::worktree::list(root, &[])
        .ok()
        .and_then(|v| v["worktrees"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w["is_base"] != true && vcs::worktree::removable(root, bare, w))
        .take(MAX_WORKTREES)
        .collect()
}

pub(crate) fn call(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let with_worktrees = p["worktrees"].as_bool().unwrap_or(false);
    let started = Instant::now();
    let out_of_time = || started.elapsed() > BUDGET;
    let mut truncated = false;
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
        if out_of_time() {
            truncated = true;
            break;
        }
        if let Some(root) = resolve(dir) {
            let sources = seen.entry(root).or_default();
            if !sources.contains(&"pane") {
                sources.push("pane");
            }
        }
    }
    // Only as many remembered repositories as are ever kept, whatever the file holds.
    let known: Vec<String> = rt
        .more
        .review
        .d
        .locked()
        .worktree_repos
        .iter()
        .take(MAX_KNOWN)
        .cloned()
        .collect();
    for path in known {
        if out_of_time() {
            truncated = true;
            break;
        }
        // A repository that has gone away is simply not listed.
        if let Some(root) = resolve(Path::new(&path)) {
            let sources = seen.entry(root).or_default();
            if !sources.contains(&"worktree") {
                sources.push("worktree");
            }
        }
    }
    // The focused pane's repository first, then by name and path; the cap comes after, so the
    // repository the person is in is never the one dropped.
    let mut order: Vec<(PathBuf, Vec<&'static str>)> = seen.into_iter().collect();
    order.sort_by(|(a, _), (b, _)| {
        let focus = |p: &PathBuf| focus_root.as_ref() != Some(p);
        focus(a)
            .cmp(&focus(b))
            .then_with(|| a.file_name().cmp(&b.file_name()))
            .then_with(|| a.cmp(b))
    });
    if order.len() > MAX_REPOS {
        order.truncate(MAX_REPOS);
        truncated = true;
    }
    let mut rows = Vec::with_capacity(order.len());
    for (root, sources) in order {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let mut row = json!({"path": root, "name": name, "sources": sources,
            "focused": focus_root.as_ref() == Some(&root)});
        if with_worktrees {
            if out_of_time() {
                truncated = true;
            } else {
                row["worktrees"] = Value::Array(linked(&root));
            }
        }
        rows.push(row);
    }
    Ok(json!({"repositories": rows, "truncated": truncated}))
}
