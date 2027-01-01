//! `worktree.*`, `changes.*`, `checkpoint.*` actions over `vcs`.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use std::sync::Arc;

use crate::{
    runtime::{CallResult, Runtime, err, params},
    vcs,
};

#[derive(Deserialize)]
struct Repo {
    repo: PathBuf,
    name: Option<String>,
    base: Option<String>,
    branch: Option<String>,
    path: Option<String>,
    group: Option<String>,
    by: Option<String>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    trust: Vec<PathBuf>,
    #[serde(default)]
    open: bool,
    #[serde(default)]
    focus: bool,
    workspace: Option<String>,
}
#[derive(Deserialize)]
struct At {
    path: PathBuf,
    baseline: Option<String>,
    begin: Option<String>,
    label: Option<String>,
    id: Option<String>,
    a: Option<String>,
    b: Option<String>,
    agent: Option<String>,
    run_id: Option<String>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    allow_excluded: Vec<String>,
    #[serde(default)]
    allow_active: bool,
    enabled: Option<bool>,
}

#[derive(Deserialize)]
struct Revert {
    path: PathBuf,
    file: String,
    tree: String,
    base: Option<String>,
    hunk: Option<String>,
    from: Option<String>,
    #[serde(default)]
    allow_active: bool,
}

/// `changes.revert_hunk`: one hunk of the working file, or that file back from the checkpoint an
/// earlier call took.
fn revert_hunk(rt: &Arc<Runtime>, p: Value) -> CallResult {
    let mut a: Revert = params(p)?;
    let source = match (a.hunk.as_deref(), a.base.as_deref(), a.from.as_deref()) {
        (Some(hunk), Some(base), None) => vcs::hunk::Source::Hunk { base, hunk },
        (None, None, Some(from)) => vcs::hunk::Source::Checkpoint { from },
        _ => {
            return Err(err("invalid_params", "give hunk with base, or from alone"));
        }
    };
    a.path = rt.authorize_repo(&a.path)?;
    let root = vcs::root_of(&a.path).map_err(|_| err("not_found", "not a git repository"))?;
    // Access to one directory does not reach the files beside it.
    if std::fs::canonicalize(&a.path).ok().as_ref() != Some(&root) {
        rt.authorize_repo(&root)?;
    }
    let plan = vcs::hunk::plan(&root, &a.file, &a.tree, &source)?;
    let writers = active_writers(rt, &root);
    if !writers.is_empty() && !a.allow_active {
        return Err(err(
            "active_writer",
            format!("{writers:?} is working in this directory; wait for it or pass allow_active"),
        ));
    }
    vcs::hunk::apply(&a.path, &plan)
}

fn ge(e: String) -> crate::proto::ErrorBody {
    match e.split_once(": ") {
        Some(("untrusted_ownership", m)) => err("untrusted_ownership", m),
        Some(("not_a_repository", m)) => err("not_a_repository", m),
        Some(("excluded_overwrite", m)) => err("excluded_overwrite", m),
        Some(("not_made_by_seyal", m)) => err("not_made_by_seyal", m),
        Some(("nested_worktree", m)) => err("nested_worktree", m),
        Some(("checkpoint_root_mismatch", m)) => err("checkpoint_root_mismatch", m),
        Some(("checkpoint_root_unproven", m)) => err("checkpoint_root_unproven", m),
        _ => err("git_failed", e),
    }
}

fn need<'a>(v: &'a Option<String>, what: &str) -> Result<&'a str, crate::proto::ErrorBody> {
    v.as_deref()
        .ok_or_else(|| err("invalid_params", format!("missing {what}")))
}

fn require_optional_string(p: &Value, key: &str) -> Result<(), crate::proto::ErrorBody> {
    if p.get(key).is_some_and(|value| !value.is_string()) {
        return Err(err(
            "invalid_params",
            format!("{key} must be a string when present"),
        ));
    }
    Ok(())
}

fn require_agent_run(
    rt: &Arc<Runtime>,
    agent: &str,
    run_id: &str,
) -> Result<(), crate::proto::ErrorBody> {
    let current = rt.call("agent.get", json!({"agent": agent}))?;
    if current["run_id"].as_str() != Some(run_id) {
        return Err(err(
            "stale",
            "the named agent no longer occupies the run bound to this checkpoint",
        ));
    }
    Ok(())
}

/// Agents working in `path` right now (their process sits inside it): writers a restore must not race.
fn active_writers(rt: &Arc<Runtime>, path: &std::path::Path) -> Vec<String> {
    let Ok(dir) = vcs::root_of(path).or_else(|_| std::fs::canonicalize(path)) else {
        return vec![];
    };
    crate::agents::attrib::agent_places(rt)
        .into_iter()
        .filter(|(_, cwd, _, _)| {
            cwd.as_deref()
                .is_some_and(|c| std::path::Path::new(c).starts_with(&dir))
        })
        .filter(|(a, ..)| {
            rt.call("agent.get", json!({"agent": a}))
                .is_ok_and(|v| v["state"] == "working")
        })
        .map(|(a, ..)| a)
        .collect()
}

/// The changes of every repository an agent works in: `{agent, repos:[{repo, home, changes}],
/// repos_more}`. A repository that cannot be read carries `error` instead of `changes`.
fn agent_changes(rt: &Arc<Runtime>, agent: &str) -> CallResult {
    let view = rt.call("agent.get", json!({"agent": agent}))?;
    Ok(place_changes(rt, &view, None))
}

fn place_changes(rt: &Runtime, view: &Value, run: Option<&str>) -> Value {
    let unavailable =
        || json!({"message":"The recorded checkout is unavailable or has changed identity"});
    let home = view["home"]["repo"].as_str();
    let mut repos: Vec<&str> = view["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str())
        .collect();
    // The home repository leads; the others keep the order they were entered in.
    repos.sort_by_key(|r| Some(*r) != home);
    let repos: Vec<Value> = repos
        .iter()
        .filter_map(|&repo| {
            let mut entry = json!({"repo": repo, "home": Some(repo) == home});
            let root = std::path::Path::new(repo);
            let qualified = rt.authorized_checkout_root(root).as_deref() == Some(repo);
            if let Some(run) = run {
                if !qualified || !rt.remembered_run_checkout(run, repo) {
                    entry["error"] = unavailable();
                    return Some(entry);
                }
            } else if !qualified {
                return None;
            }
            let change = rt.review_diff(root);
            match vcs::worktree::changes(root, None, None) {
                Ok(mut c) => {
                    rt.attach_file_attribution(root, change, &mut c, 3 << 10);
                    if let Some(o) = c.as_object_mut() {
                        o.retain(|k, _| {
                            matches!(
                                k.as_str(),
                                "files" | "truncated" | "attribution" | "attribution_truncated"
                            )
                        });
                    }
                    if run.is_some_and(|id| !rt.remembered_run_checkout(id, repo)) {
                        entry["error"] = unavailable();
                    } else {
                        entry["changes"] = c;
                    }
                }
                Err(e) => entry["error"] = json!({"message": e.to_string()}),
            }
            Some(entry)
        })
        .collect();
    json!({"agent": view["agent"], "repos": repos, "repos_more": view["repos_more"].as_u64().unwrap_or(0)})
}

pub(crate) fn call(rt: &Arc<Runtime>, method: &str, p: Value) -> CallResult {
    match method {
        "worktree.repositories" => crate::worktree_repos::call(rt, &p),
        "worktree.create" => {
            let mut a: Repo = params(p)?;
            a.repo = rt.authorize_repo(&a.repo)?;
            let name = need(&a.name, "name")?;
            if a.open && a.workspace.is_none() {
                return Err(err("invalid_params", "open needs a workspace"));
            }
            let w = vcs::worktree::create(
                &a.repo,
                &vcs::worktree::Create {
                    name,
                    base: a.base.as_deref(),
                    branch: a.branch.as_deref(),
                    path: a.path.as_deref(),
                    group: a.group.as_deref(),
                    by: a.by.as_deref(),
                },
            )
            .map_err(ge)?;
            crate::worktree_repos::remember(rt, &a.repo);
            let mut out = json!({"name": w.name, "path": w.path, "branch": w.branch, "baseline": w.baseline,
                "existing_branch": w.existing_branch, "group": a.group, "by": a.by});
            if a.open {
                let t = rt.call(
                    "tab.create",
                    json!({"workspace": a.workspace, "name": name, "cwd": w.path}),
                )?;
                if let Some(placement) = t.get("placement") {
                    out["placement"] = placement.clone();
                }
                if !crate::agents::lifecycle::placement_refused(&t) {
                    if a.focus {
                        rt.call("tab.activate", json!({"tab": t["tab"]}))?;
                        rt.call("pane.focus", json!({"pane": t["pane"]}))?;
                    }
                    out["opened"] = json!({"tab": t["tab"], "pane": t["pane"], "session": t["session"], "focused": a.focus});
                }
            }
            Ok(out)
        }
        "worktree.list" => {
            let mut a: Repo = params(p)?;
            a.repo = rt.authorize_repo(&a.repo)?;
            vcs::worktree::list(&a.repo, &a.trust).map_err(ge)
        }
        "worktree.remove" => {
            let mut a: Repo = params(p)?;
            a.repo = rt.authorize_repo(&a.repo)?;
            vcs::worktree::remove(&a.repo, need(&a.name, "name")?, a.force).map_err(ge)
        }
        "changes.get" if p["path"].is_string() && p["agent"].is_string() => {
            Err(err("invalid_params", "give path or agent, not both"))
        }
        "changes.get" if !p["run_id"].is_null() => {
            if !p["path"].is_null() || !p["agent"].is_null() {
                return Err(err("invalid_params", "give run_id, path or agent"));
            }
            let id = p["run_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| err("invalid_params", "run_id must be a nonempty string"))?;
            let view = rt.call("run.get", json!({"run_id":id}))?;
            let mut out = place_changes(rt, &view, Some(id));
            out["home"] = view["home"].clone();
            out["run_id"] = json!(id);
            Ok(out)
        }
        // One agent's repositories (`agent` without `path`): its home first, then the others it
        // entered, each read like a single `changes.get` but without the diff text.
        "changes.get" if p["path"].is_null() && p["agent"].is_string() => {
            agent_changes(rt, p["agent"].as_str().unwrap_or_default())
        }
        "changes.get" => {
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            // Observed from the file system and git, never from what an agent claims.
            let change = rt.review_diff(&a.path);
            let mut changes =
                vcs::worktree::changes(&a.path, a.baseline.as_deref(), a.begin.as_deref())
                    .map_err(ge)?;
            rt.attach_file_attribution(&a.path, change, &mut changes, 24 << 10);
            Ok(changes)
        }
        "changes.revert_hunk" => revert_hunk(rt, p),
        "changes.begin" => {
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            vcs::worktree::begin(&a.path, a.label.as_deref().unwrap_or("review")).map_err(ge)
        }
        "checkpoint.create" => {
            require_optional_string(&p, "run_id")?;
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            let label = need(&a.label, "label")?;
            if let Some(run_id) = &a.run_id {
                rt.validate_run_checkout(run_id, &a.path)?;
                if let Some(agent) = &a.agent {
                    require_agent_run(rt, agent, run_id)?;
                }
            }
            // At a turn boundary only: an agent mid-turn is still writing.
            let mut note = String::new();
            let mut who = Value::Null;
            if let Some(agent) = &a.agent {
                let v = rt.call("agent.get", json!({"agent": agent}))?;
                if v["state"] == "working" && !a.force {
                    return Err(err(
                        "not_at_turn_boundary",
                        format!("{agent} is working; checkpoint after its turn or pass force"),
                    ));
                }
                who = json!({"agent": agent, "state": v["state"], "source": v["source"], "turn": v["turn"]});
                note = who.to_string();
            }
            if let (Some(agent), Some(run_id)) = (&a.agent, &a.run_id) {
                // The name may have been reused while checkpoint preflight was running. Never
                // let force turn a run-bound request into a checkpoint for the replacement.
                require_agent_run(rt, agent, run_id)?;
                rt.validate_run_checkout(run_id, &a.path)?;
            }
            let id = vcs::checkpoint_create_noted(&a.path, label, &note).map_err(ge)?;
            if let Some(run_id) = &a.run_id {
                rt.record_run_artifact(run_id, &a.path, "checkpoint", json!({"id":id}));
            }
            Ok(json!({"id": id, "taken_at": who, "excluded": vcs::worktree::excluded(&a.path)}))
        }
        "checkpoint.list" => {
            // Git holds the checkpoints, so their number has no cap here: the listing pages.
            let page: crate::paging::Page = params(p.clone())?;
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            let ids = vcs::checkpoint_list(&a.path).map_err(ge)?;
            crate::paging::listing(ids.into_iter().map(Value::String).collect(), page)
        }
        "checkpoint.diff" => {
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            vcs::worktree::checkpoint_diff(&a.path, need(&a.a, "a")?, a.b.as_deref()).map_err(ge)
        }
        "checkpoint.restore" => {
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            let id = need(&a.id, "id")?;
            let writers = active_writers(rt, &a.path);
            if a.preview {
                let pv = vcs::worktree::restore_preview(&a.path, id).map_err(ge)?;
                return Ok(
                    json!({"preview": true, "would_write": pv.write, "would_remove": pv.remove,
                    "excluded_conflicts": pv.excluded_conflicts, "active_writers": writers,
                    "safety_checkpoint": "taken automatically before the restore", "changed_anything": false}),
                );
            }
            if !writers.is_empty() && !a.allow_active {
                return Err(err(
                    "active_writer",
                    format!(
                        "{writers:?} is working in this directory; wait for it or pass allow_active"
                    ),
                ));
            }
            let (safety, verified, failed) =
                vcs::worktree::restore_checked(&a.path, id, &a.allow_excluded).map_err(ge)?;
            Ok(
                json!({"safety_checkpoint": safety, "verified": verified, "failed_removals": failed,
                "undo": {"action": "checkpoint.restore", "params": {"path": a.path, "id": safety}},
                "note": "verified means the working tree now equals the checkpoint (false also when the check itself failed); failed_removals lists files that could not be removed; undo restores the state before this call"}),
            )
        }
        "checkpoint.auto" => {
            let mut a: At = params(p)?;
            a.path = rt.authorize_repo(&a.path)?;
            let agent = need(&a.agent, "agent")?;
            rt.set_auto_checkpoint(agent, a.enabled.unwrap_or(true).then(|| a.path.clone()))?;
            Ok(
                json!({"agent": agent, "enabled": a.enabled.unwrap_or(true), "path": a.path,
                "note": "a checkpoint is taken when the agent is observed to leave working"}),
            )
        }
        other => Err(err("unknown_method", format!("no action {other}"))),
    }
}

#[cfg(test)]
mod checkpoint_run_tests {
    use super::require_agent_run;
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn named_checkpoint_run_must_match_the_current_agent_incarnation() {
        let rt = Arc::new(crate::runtime::Runtime::new());
        for name in ["first", "replacement"] {
            rt.call(
                "agent.start",
                json!({"name":name,"kind":"standin","argv":["/bin/sh","-c","sleep 60"]}),
            )
            .expect("start fixture agent");
        }
        let original = rt
            .call("agent.get", json!({"agent":"first"}))
            .expect("first agent")["run_id"]
            .as_str()
            .expect("Core run id")
            .to_owned();
        let current = rt
            .call("agent.get", json!({"agent":"replacement"}))
            .expect("replacement agent")["run_id"]
            .as_str()
            .expect("Core run id")
            .to_owned();
        assert_ne!(original, current);
        assert_eq!(
            require_agent_run(&rt, "replacement", &original)
                .expect_err("alias points to another run")
                .code,
            "stale"
        );
    }
}
