//! Agent lifecycle: where a new agent goes (tab, split, auto grid), what closing one means, and
//! the clean end of an agent record however its session ends.
//!
//! Closing, terminating and detaching are three different things:
//! - `agent.close` ends the agent record *and* its pane's process (children are detached, not
//!   killed; delegations are reported as orphaned). A working or blocked agent needs `confirm`.
//! - `agent.close {detach:true}` ends only the record: the pane and its process stay as a plain
//!   pane (the program keeps running; nothing tracks it as an agent), except while approval is
//!   unresolved: detaching would remove the safety guard while leaving the PTY writable.
//! - `pane.terminate`, `pane.close`, `tab.close` and `workspace.close` end sessions; the agent
//!   record on each ends with its session through `agent_session_ended`.

use crate::sync::LockExt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::launch::{Origin, Resolved};
use crate::{
    agent::{Agent, valid_name},
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
};

/// Where `agent.start` puts the new agent.
#[derive(Deserialize, Default, Clone)]
pub(crate) struct Place {
    pub workspace: Option<String>,
    /// `tab`, `split` or `auto`; none keeps the older behaviour (a tab only when `workspace` is given).
    pub placement: Option<String>,
    /// The pane the new one relates to (split target, workspace to use); default is the focused pane.
    pub anchor: Option<String>,
    /// Working directory of the new agent: an existing absolute path (not `dir`).
    pub cwd: Option<String>,
    /// Split direction for `split` ONLY (not a folder): right (default) or down.
    pub dir: Option<String>,
    /// Whether the new pane or tab takes focus. Default: yes for a person, no when an agent asked.
    pub focus: Option<bool>,
}

/// See [`Runtime::caller_agent`].
pub(crate) struct CallerAgent {
    pub name: String,
    pub pane: String,
    pub session: String,
}

pub(crate) struct Placed {
    pub session: String,
    pub pane: Option<String>,
}

impl Runtime {
    pub(crate) fn setting_u64(&self, key: &str, default: u64) -> u64 {
        self.settings
            .locked()
            .get(key)
            .and_then(|v| v.as_u64())
            .unwrap_or(default)
    }

    /// (workspace, tab, tab name, panes in that tab) of a pane that is tiled in a tab.
    pub(crate) fn tab_of_pane_id(&self, pane: &str) -> Option<(String, String, String, usize)> {
        let m = self.model.locked();
        for w in &m.workspaces {
            for t in &w.tabs {
                let Some(root) = &t.root else { continue };
                let mut ids = Vec::new();
                root.panes(&mut ids);
                if ids.iter().any(|i| i == pane) {
                    return Some((w.id.clone(), t.id.clone(), t.name.clone(), ids.len()));
                }
            }
        }
        None
    }

    /// The tiled pane with the most area in the tab of `anchor`; `anchor` wins a tie.
    fn largest_pane(&self, anchor: &str) -> Option<String> {
        let m = self.model.locked();
        let tab = m
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| {
                t.root.as_ref().is_some_and(|r| {
                    let mut ids = Vec::new();
                    r.panes(&mut ids);
                    ids.iter().any(|i| i == anchor)
                })
            })?
            .id
            .clone();
        let rects = m.tab_rects(&tab).ok()?;
        let area = |r: &[f32; 4]| r[2] * r[3];
        let best = rects.iter().map(|(_, r)| area(r)).fold(0.0_f32, f32::max);
        let near = |a: f32| (a - best).abs() < 1e-4;
        rects
            .iter()
            .find(|(id, r)| id == anchor && near(area(r)))
            .or_else(|| rects.iter().find(|(_, r)| near(area(r))))
            .map(|(id, _)| id.clone())
    }

    /// The pane in front of the person: the active tab's focus.
    fn focused_pane(&self) -> Option<String> {
        let m = self.model.locked();
        let w = m.workspaces.get(m.active_workspace)?;
        w.tabs.get(w.active_tab)?.focus.clone()
    }

    fn active_tab_and_focus(&self) -> (Option<String>, Option<String>) {
        let m = self.model.locked();
        let Some(w) = m.workspaces.get(m.active_workspace) else {
            return (None, None);
        };
        let t = w.tabs.get(w.active_tab);
        (t.map(|t| t.id.clone()), t.and_then(|t| t.focus.clone()))
    }

    /// Creates the session and its pane or tab for a new agent.
    pub(crate) fn place_agent(
        self: &Arc<Self>,
        name: &str,
        launch: &Resolved,
        pl: &Place,
        automatic_name: bool,
    ) -> Result<Placed, ErrorBody> {
        let argv = &launch.argv;
        // The admitted agent.start also places a manifest command. Caller-provided argv
        // still needs the direct layout action. Both paths keep the original caller's gate.
        let place = |method, params| match launch.origin {
            Origin::Kind | Origin::Resume => self.call_implied(method, params),
            Origin::Explicit => self.call(method, params),
        };
        if let Some(c) = &pl.cwd
            && !(std::path::Path::new(c).is_absolute() && std::path::Path::new(c).is_dir())
        {
            return Err(err(
                "invalid_params",
                "cwd must be an existing absolute directory",
            ));
        }
        // `dir` is the split direction, never a folder: a path there is a mistake for `cwd`.
        if let Some(d) = pl.dir.as_deref()
            && !matches!(d, "right" | "down")
        {
            return Err(err(
                "invalid_params",
                "dir is the split direction (right or down); use cwd for the working directory",
            ));
        }
        let mode = match (pl.placement.as_deref(), &pl.workspace) {
            (Some(m @ ("tab" | "split" | "auto")), _) => m,
            (Some(_), _) => {
                return Err(err("invalid_params", "placement is tab, split or auto"));
            }
            (None, Some(_)) => "tab",
            (None, None) => {
                // No place asked for: a session of its own, shown nowhere until attached.
                let cwd = pl.cwd.as_deref().map(std::path::Path::new);
                let session = self.new_session_in(argv, None, None, cwd)?;
                return Ok(Placed {
                    session,
                    pane: None,
                });
            }
        };
        let (before_tab, before_focus) = self.active_tab_and_focus();
        let source = crate::pane_spawn::origin();
        let anchor = if let Some(source) = &source {
            if self.tab_of_pane_id(&source.pane).is_none() {
                return Err(err("not_found", "the source pane is no longer attached"));
            }
            Some(source.pane.clone())
        } else {
            pl.anchor
                .clone()
                .filter(|a| self.tab_of_pane_id(a).is_some())
                .or_else(|| self.focused_pane())
        };
        let cap = self.setting_u64("agents.auto_tab_cap", 4) as usize;
        let anchor_tab = anchor.as_deref().and_then(|a| self.tab_of_pane_id(a));
        let in_tab = match (mode, &anchor, &anchor_tab) {
            ("split", Some(_), Some(_)) => true,
            ("auto", Some(_), Some((_, _, _, n))) => cap == 0 || *n < cap,
            ("split" | "auto", ..) if pl.workspace.is_none() => {
                return Err(err(
                    "invalid_params",
                    "split and auto need a pane to split; none is focused",
                ));
            }
            _ => false,
        };
        let made = if in_tab {
            let Some(pane) = anchor.clone() else {
                return Err(err(
                    "invalid_params",
                    "split and auto need a pane to split; none is focused",
                ));
            };
            if mode == "split" {
                // `dir` was validated to be right or down on entry.
                let dir = pl.dir.as_deref().unwrap_or("right");
                place(
                    "pane.split",
                    json!({"pane": pane, "dir": dir, "argv": argv, "cwd": pl.cwd}),
                )?
            } else {
                let scheme =
                    (self.setting_str("agents.auto_scheme") != "tab").then_some("longest_side");
                // Split the biggest pane (the anchor on a tie), so a tab fills as a grid
                // instead of the anchor being halved again and again.
                let target = if source.is_some() {
                    pane
                } else {
                    self.largest_pane(&pane).unwrap_or(pane)
                };
                place(
                    "pane.split_auto",
                    json!({"pane": target, "argv": argv, "cwd": pl.cwd, "scheme": scheme}),
                )?
            }
        } else {
            let workspace = match pl
                .workspace
                .clone()
                .or_else(|| anchor_tab.as_ref().map(|t| t.0.clone()))
            {
                Some(w) => w,
                None if source.is_some() => {
                    return Err(err(
                        "not_found",
                        "the source workspace is no longer attached",
                    ));
                }
                None => {
                    let m = self.model.locked();
                    m.workspaces.get(m.active_workspace).map(|w| w.id.clone())
                }
                .map_or_else(
                    || {
                        self.call("workspace.create", json!({"name": "main"}))
                            .map(|v| v["workspace"].as_str().unwrap_or_default().to_string())
                    },
                    Ok,
                )?,
            };
            place(
                "tab.create",
                json!({"workspace": workspace, "name": name, "argv": argv, "cwd": pl.cwd}),
            )?
        };
        let session = made["session"].as_str().unwrap_or_default().to_string();
        let pane = made["pane"].as_str().map(String::from);
        if let Some(p) = &pane {
            let _ = self.set_agent_placement_title(p, name, automatic_name);
            if let Some(a) = &anchor {
                self.x_inner(|i| i.pane_parent.insert(p.clone(), a.clone()));
            }
            if pl.focus == Some(false) {
                if let Some(t) = &before_tab {
                    // Restoring the view the caller's own authorized spawn disturbed.
                    let _ = crate::access::as_embedding(|| {
                        self.call("tab.activate", json!({"tab": t}))
                    });
                }
                if let Some(f) = &before_focus {
                    let _ =
                        crate::access::as_embedding(|| self.call("pane.focus", json!({"pane": f})));
                }
            } else {
                let _ = crate::access::as_embedding(|| self.call("pane.focus", json!({"pane": p})));
            }
        }
        Ok(Placed { session, pane })
    }

    /// The agent the current caller *is*: the one on its pane token's pane. Creates nothing: a pane
    /// whose agent nobody registered has only the name its record would get, and the record is made
    /// when a start or a handover in its name goes ahead.
    pub(crate) fn caller_agent(&self) -> Option<CallerAgent> {
        let c = crate::access::ambient()?;
        let (Some(panes), Some(sessions)) = (&c.panes, &c.sessions) else {
            return None;
        };
        let ([pane], [session]) = (panes.as_slice(), sessions.as_slice()) else {
            return None;
        };
        Some(CallerAgent {
            name: self.pane_agent_name(pane, session),
            pane: pane.clone(),
            session: session.clone(),
        })
    }

    /// Fills in what `agent.start` leaves out: a unique name, the parent and anchor from whoever
    /// asked, the placement, a worktree's directory. Never overrides what the caller gave.
    pub(crate) fn start_defaults(self: &Arc<Self>, p: &mut Value) -> Result<(), ErrorBody> {
        if p.get("worktree_created").is_some() {
            return Err(err(
                "invalid_params",
                "worktree_created is reserved for Core",
            ));
        }
        // Refuse a bad `dir` or `cwd` before anything is created (a worktree, below).
        if let Some(d) = p["dir"].as_str()
            && !matches!(d, "right" | "down")
        {
            return Err(err(
                "invalid_params",
                "dir is the split direction (right or down); use cwd for the working directory",
            ));
        }
        if p["worktree"].is_null()
            && let Some(c) = p["cwd"].as_str()
            && !(std::path::Path::new(c).is_absolute() && std::path::Path::new(c).is_dir())
        {
            return Err(err(
                "invalid_params",
                "cwd must be an existing absolute directory",
            ));
        }
        // From here on the name used for placement, reporting and publication must agree.
        let alias = p
            .as_object_mut()
            .and_then(|object| object.remove("agent_name"));
        if p["name"].is_null()
            && let Some(alias) = alias
        {
            p["name"] = alias;
        }
        let from_caller = self.caller_agent();
        let caller_name = from_caller.as_ref().map(|caller| caller.name.as_str());
        // A plain pane's occupant may only be registered when its first child is published.
        // Its name is already reserved for the parent of that launch.
        if let Some(name) = caller_name
            && p["name"].as_str() == Some(name)
        {
            return Err(err(
                "conflict",
                format!("agent {name} is the calling pane's agent"),
            ));
        }
        let by_agent = from_caller.is_some();
        let anchor_agent = from_caller
            .as_ref()
            .map(|c| c.name.clone())
            .or_else(|| p["from"].as_str().map(String::from))
            .or_else(|| p["parent"].as_str().map(String::from));
        let anchor_pane = match (&from_caller, &anchor_agent) {
            (Some(c), _) => Some(c.pane.clone()),
            (None, Some(a)) => self.agents.locked().get(a).and_then(|x| x.pane.clone()),
            (None, None) => None,
        };
        if p["parent"].is_null()
            && let Some(a) = &anchor_agent
        {
            p["parent"] = json!(a);
        }
        // The depth and fan-out limits hold for every way an agent gets a parent, not only
        // `agent.delegate` (HNB-05).
        // A tool in a pane is already held to children and depth by the pane-spawn gate.
        if let Some(par) = p["parent"].as_str()
            && crate::pane_spawn::origin().is_none()
        {
            self.check_spawn_limits(par)?;
        }
        if p["anchor"].is_null()
            && let Some(a) = &anchor_pane
        {
            p["anchor"] = json!(a);
        }
        // Kind: given, else the program's name.
        if p["kind"].as_str().is_none_or(str::is_empty) {
            let prog = p["argv"][0].as_str().unwrap_or("agent");
            let base = prog.rsplit('/').next().unwrap_or("agent").to_lowercase();
            p["kind"] = json!(base);
        }
        if p["name"].as_str().is_none_or(str::is_empty) {
            // Named after the worktree it asks for, when it names one, else after its kind.
            let wanted = match &p["worktree"] {
                Value::String(n) => Some(n.as_str()),
                Value::Object(o) => o.get("name").and_then(|v| v.as_str()),
                _ => None,
            };
            let kind = wanted
                .map(|w| w.trim_start_matches(|c: char| !c.is_ascii_alphabetic()))
                .filter(|w| !w.is_empty())
                .or_else(|| p["kind"].as_str())
                .unwrap_or("agent");
            let stem: String = kind
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .take(24)
                .collect();
            let stem = if valid_name(&stem) {
                stem
            } else {
                "agent".to_string()
            };
            let taken = |n: &str| caller_name == Some(n) || self.agents.locked().contains_key(n);
            let mut name = stem.clone();
            let mut i = 2;
            while taken(&name) {
                name = format!("{stem}-{i}");
                i += 1;
            }
            p["name"] = json!(name);
        }
        // Asked for a tab, or started from a running agent: a tab named after the new agent.
        if p["placement"].is_null() && (p["tab"] == true || anchor_agent.is_some()) {
            p["placement"] = json!("tab");
        }
        if p["focus"].is_null() && by_agent {
            p["focus"] = json!(false);
        }
        // A worktree for the agent to work in: its path becomes the working directory. A name
        // `agent.start` would refuse is refused first, so nothing is made for a start that fails.
        if !p["worktree"].is_null() {
            let name = p["name"].as_str().unwrap_or("");
            if !valid_name(name) {
                return Err(err(
                    "invalid_params",
                    "name must match [a-z][a-z0-9_-]{0,31}",
                ));
            }
            if self.agents.locked().contains_key(name) {
                return Err(err("conflict", format!("agent {name} already exists")));
            }
            let (repo, wname, branch) = match &p["worktree"] {
                Value::String(n) => (None, Some(n.clone()), None),
                Value::Object(o) => (
                    o.get("repo").and_then(|v| v.as_str()).map(String::from),
                    o.get("name").and_then(|v| v.as_str()).map(String::from),
                    o.get("branch").and_then(|v| v.as_str()).map(String::from),
                ),
                Value::Bool(true) => (None, None, None),
                _ => {
                    return Err(err(
                        "invalid_params",
                        "worktree is a name or {repo?, name?, branch?}",
                    ));
                }
            };
            let repo = repo
                .or_else(|| p["cwd"].as_str().map(String::from))
                .ok_or_else(|| err("invalid_params", "worktree needs a repo (or cwd)"))?;
            let wname = wname.unwrap_or_else(|| p["name"].as_str().unwrap_or("agent").to_string());
            let mut create = json!({"repo": repo, "name": wname, "by": p["name"]});
            if let Some(branch) = branch {
                create["branch"] = json!(branch);
            }
            let w = self.call("worktree.create", create)?;
            p["cwd"] = w["path"].clone();
            p["worktree_created"] = json!({"name": w["name"], "path": w["path"],
                "branch": w["branch"], "repo": repo});
        }
        if p["cwd"].is_null()
            && let Some(a) = &anchor_pane
        {
            // The new agent starts where the one that asked is working (when the setting allows).
            if let Some(c) = self.inherited_cwd(a) {
                p["cwd"] = json!(c.display().to_string());
            }
        }
        Ok(())
    }

    /// Ends an agent's record: children are detached (their lifetime is their own), delegations
    /// that waited on it or that it waited on are marked, and listeners are told. Idempotent.
    pub(crate) fn finish_agent(
        &self,
        name: &str,
        expected: &str,
        reason: &str,
    ) -> Result<(Agent, Value), ErrorBody> {
        self.finish_agent_inner(name, expected, reason, true)?
            .ok_or_else(|| {
                err(
                    "approval_pending",
                    format!(
                        "agent {name} has an unresolved approval. Use an authorized pane or session termination to end it."
                    ),
                )
            })
    }

    /// Ends an observed record only while it has no unresolved approval guard. The check and
    /// removal share the Agent lock, so a report cannot install a guard between them.
    pub(crate) fn finish_observed_agent(
        &self,
        name: &str,
        expected: &str,
    ) -> Result<bool, ErrorBody> {
        self.finish_agent_inner(name, expected, "process_ended", true)
            .map(|finished| finished.is_some())
    }

    fn finish_agent_inner(
        &self,
        name: &str,
        expected: &str,
        reason: &str,
        protect_approval: bool,
    ) -> Result<Option<(Agent, Value)>, ErrorBody> {
        let mut agents = self.agents.locked();
        let ag = agents
            .get(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        if ag.session != expected {
            return Err(err(
                "agent_replaced",
                format!("agent {name} changed sessions"),
            ));
        }
        if protect_approval && ag.approval_guard.is_some() {
            return Ok(None);
        }
        let ag = agents
            .remove(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        let mut detached: Vec<String> = agents
            .values_mut()
            .filter(|c| c.parent.as_deref() == Some(name))
            .map(|c| {
                c.parent = None;
                c.name.clone()
            })
            .collect();
        detached.sort();
        let ended = self.packs.on_agent_closed(self, name, expected);
        self.x_inner(|i| i.pane_parent.retain(|_, v| ag.pane.as_ref() != Some(v)));
        drop(agents);
        // x_forget rechecks the exact occupant under the agent -> extension lock order. Drop the
        // removal guard first so it can distinguish a replacement published after this removal.
        self.x_forget(name, expected);
        let persistence_debt = ended
            .persist_tasks
            .iter()
            .filter(|task_id| !self.finalize_agent_closed_task(task_id, expected))
            .cloned()
            .collect::<Vec<_>>();
        let report = json!({"agent": name, "session":expected, "run_id":ag.run.id, "reason": reason, "detached_children": detached,
            "orphaned_tasks": {"child_closed": ended.as_child, "parent_closed": ended.as_parent},
            "persistence_debt": persistence_debt});
        self.run_closed(&ag, reason);
        self.emit("agent.closed", report.clone());
        Ok(Some((ag, report)))
    }

    /// Called as a session ends: the agent that ran in it ends with it.
    pub(crate) fn agent_session_ended(&self, session: &str) {
        let name = self
            .agents
            .locked()
            .values()
            .find(|a| a.session == session)
            .map(|a| a.name.clone());
        if let Some(n) = name {
            let _ = self.finish_agent_inner(&n, session, "session_ended", false);
        }
        // Pane-spawn ancestry also tracks headless ACP sessions, whose adapter process does not
        // have a PTY/session close path to retire this record.
        self.pane_tree.locked().end(session);
    }

    /// Panes that closing `pane`, `tab` or `workspace` would take along, and the agents on them.
    fn impact(self: &Arc<Self>, p: &Value) -> Result<Value, ErrorBody> {
        let mut panes: Vec<String> = vec![];
        if let Some(a) = p["agent"].as_str() {
            let agents = self.agents.locked();
            let agent = agents
                .get(a)
                .ok_or_else(|| err("not_found", format!("no agent {a}")))?;
            self.check_spawn_session(&agent.session)?;
            panes.extend(agent.pane.clone());
        } else if let Some(x) = p["pane"].as_str() {
            panes.push(x.to_string());
        } else if p["tab"].is_string() || p["workspace"].is_string() {
            let m = self.model.locked();
            for w in &m.workspaces {
                if p["workspace"].as_str().is_some_and(|x| x != w.id) {
                    continue;
                }
                for t in &w.tabs {
                    if p["tab"].as_str().is_some_and(|x| x != t.id) {
                        continue;
                    }
                    if let Some(r) = &t.root {
                        r.panes(&mut panes);
                    }
                }
            }
        } else {
            return Err(err(
                "invalid_params",
                "name an agent, pane, tab or workspace",
            ));
        }
        let names: Vec<String> = {
            let a = self.agents.locked();
            let mut n: Vec<String> = a
                .values()
                .filter(|x| x.pane.as_ref().is_some_and(|q| panes.contains(q)))
                .map(|x| x.name.clone())
                .collect();
            n.sort();
            n
        };
        let mut items = vec![];
        let mut running = false;
        for n in &names {
            let Ok(v) = self.x_view(n) else { continue };
            let busy = matches!(v["state"].as_str(), Some("working" | "blocked"))
                || v["approval_pending"] == true
                || (v["text_withheld"] == "foreground_changed" && v["process"]["exited"] == false);
            running |= busy;
            let kids: Vec<String> = self
                .agents
                .locked()
                .values()
                .filter(|c| {
                    c.parent.as_deref() == Some(n) && self.check_spawn_session(&c.session).is_ok()
                })
                .map(|c| c.name.clone())
                .collect();
            let tasks = v["session"].as_str().map_or_else(Vec::new, |sid| {
                self.packs.agent_facts(self, n, sid, None).open_tasks
            });
            items.push(json!({"agent": n, "state": v["state"], "running": busy,
                "children": kids, "open_delegations": tasks}));
        }
        Ok(json!({"panes": panes, "agents": items, "running": running,
            "note": "closing ends these agents; children are detached, open delegations are reported as orphaned"}))
    }

    pub(crate) fn agent_lifecycle_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.close_impact" if p["agent"].as_str().is_some_and(|n| self.is_acp(n)) => self
                .structured_view(p["agent"].as_str().unwrap_or_default(), None, false)
                .map(|v| {
                    let running =
                        matches!(v["state"].as_str(), Some("working" | "blocked" | "unknown"));
                    json!({"running":running,"agents":[v],"panes":[]})
                }),
            "agent.close_impact" => self.impact(p),
            "agent.close" => self.x_close(p, None),
            _ => return None,
        })
    }

    pub(super) fn x_close(self: &Arc<Self>, p: &Value, expected: Option<&str>) -> CallResult {
        let name = p["agent"].as_str().unwrap_or("").to_string();
        let sid = self.x_session(&name)?;
        self.check_agent_session(&name, &sid, expected)?;
        if self.is_acp(&name) {
            if p["detach"] == true {
                return Err(err(
                    "unsupported_driver",
                    "a headless session cannot be detached as a terminal",
                ));
            }
            self.discard_screen_reply(&sid, None);
            let closed = self.close_acp(p, Some(&sid))?;
            let persistence_debt = self.confirm_closed_agent_tasks_stopped(&sid);
            if !persistence_debt.is_empty() {
                return Err(err(
                    "persistence_unavailable",
                    format!(
                        "closed agent, but stop receipts remain unsettled: {}",
                        persistence_debt.join(", ")
                    ),
                ));
            }
            if let Some(id) = closed["run_id"].as_str() {
                self.finish_run_git(id);
            }
            return Ok(closed);
        }
        let impact = self.impact(&json!({"agent": name}))?;
        let detach = p["detach"] == true;
        if impact["running"] == true && p["confirm"] != true && !detach {
            return Err(err(
                "confirmation_required",
                format!(
                    "{name} is working or waiting on an approval; closing ends it. Repeat with confirm:true, or detach:true to keep the process running as a plain pane. Impact: {}",
                    impact["agents"]
                ),
            ));
        }
        self.discard_screen_reply(&sid, None);
        let (ag, report) =
            self.finish_agent(&name, &sid, if detach { "detached" } else { "closed" })?;
        let persistence_debt = report["persistence_debt"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !detach {
            match &ag.pane {
                Some(p) => {
                    self.call_implied("pane.terminate", json!({"pane": p, "confirm": true}))?;
                }
                None => self.end_session(&ag.session),
            }
        }
        self.finish_run_git(&ag.run.id);
        if !persistence_debt.is_empty() {
            return Err(err(
                "persistence_unavailable",
                format!(
                    "closed agent, but task receipts remain unsettled: {}",
                    persistence_debt.join(", ")
                ),
            ));
        }
        let mut out = report;
        out["mode"] = json!(if detach { "detach" } else { "close" });
        out["pane"] = json!(ag.pane);
        Ok(out)
    }

    /// Revocation cleanup uses the recorded session so a reused name can never be closed.
    pub(crate) fn close_owned_agent(
        self: &Arc<Self>,
        name: &str,
        expected_session: &str,
    ) -> CallResult {
        if self.acp_session_tracked(name, expected_session) {
            return self.revoke_acp_agent(name, expected_session);
        }
        self.x_close(
            &json!({"agent":name,"confirm":true}),
            Some(expected_session),
        )
    }
}
