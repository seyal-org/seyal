//! What `activity.state` parses to: agents with their lineage, and jobs and processes.
use super::{Dot, StateMark, Wait, opt, path, plain};
use serde_json::Value;
use std::cmp::Reverse;

/// Where something lives, so a click can take the person there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::app) struct Place {
    pub workspace: String,
    pub tab: String,
    pub pane: String,
}

pub(in crate::app) fn place(x: &Value) -> Option<Place> {
    Some(Place {
        pane: opt(&x["pane"], 64).or_else(|| opt(&x["held_pane"], 64))?,
        tab: opt(&x["tab"], 64).unwrap_or_default(),
        workspace: opt(&x["workspace"], 64).unwrap_or_default(),
    })
}

/// One agent of the sidebar's activity list, subagents nested.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct AgentNode {
    pub name: String,
    pub session: Option<String>,
    pub run_id: Option<String>,
    pub(in crate::app) owned_tasks: Option<super::owned_tasks::OwnedTasks>,
    pub title: String,
    /// Whether the agent has a name of its own, not one Core generated from its kind.
    pub named: bool,
    /// The agent's kind as Core reports it (`claude`, `codex`, a manifest-only kind...), which
    /// picks its icon from the icon manifest.
    pub kind: Option<String>,
    /// How many agents of lineage lie above it (a `parent` that is itself listed), for the
    /// indent. Rows stay in the flat list whatever the depth.
    pub depth: usize,
    pub message: Option<String>,
    pub state_secs: Option<u64>,
    /// When the state began on the wall clock (ms since the epoch); absent from a 1.0.0 service.
    pub state_since_ms: Option<u64>,
    pub dot: Dot,
    pub has_projection: bool,
    pub projection: Option<StateMark>,
    pub parent: Option<String>,
    pub place: Option<Place>,
    /// Core's scoped, fixed start folder (not the pane's current folder).
    pub home: Option<String>,
    pub home_repo: Option<String>,
    pub home_branch: Option<String>,
    /// Core's verified process directory, absent after exit or outside an authorized checkout.
    pub current_dir: Option<String>,
    pub repos: Vec<String>,
    pub exited: bool,
    pub subagents: Vec<String>,
    /// Finished and not looked at yet.
    pub unseen: bool,
}

/// The exact agent row last selected with the keyboard.
#[derive(Clone, Debug)]
pub(in crate::app) struct AgentSelection {
    pub name: String,
    session: Option<String>,
    run_id: Option<String>,
    place: Option<Place>,
    /// The row of the finished agents folded under the lead `name`, not the lead itself.
    fold: bool,
}

impl AgentSelection {
    pub(in crate::app) fn new(agent: &AgentNode) -> Self {
        Self {
            name: agent.name.clone(),
            session: agent.session.clone(),
            run_id: agent.run_id.clone(),
            place: agent.place.clone(),
            fold: false,
        }
    }

    /// The fold row of the request led by `lead`.
    pub(in crate::app) fn folded(lead: &AgentNode) -> Self {
        Self {
            fold: true,
            ..Self::new(lead)
        }
    }

    pub(in crate::app) fn is_fold_of(&self, lead: &AgentNode) -> bool {
        self.fold && self.name == lead.name
    }

    pub(in crate::app) fn matches(&self, agent: &AgentNode) -> bool {
        !self.fold
            && self.name == agent.name
            && self.session == agent.session
            && self.run_id == agent.run_id
            && self.place == agent.place
    }
}

/// A background job or process.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct BgItem {
    pub label: String,
    /// The program's name, for its tile.
    pub program: String,
    /// Whether this program is in the foreground of its pane.
    pub foreground: bool,
    pub owner: Option<String>,
    pub id: Option<String>,
    pub secs: u64,
    pub place: Option<Place>,
}

/// Bounded run history projected into the existing Activity panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum RunState {
    Starting,
    Running,
    Idle,
    Waiting,
    Completed,
    Failed,
    Cancelled,
    #[default]
    Unknown,
}

impl RunState {
    pub(in crate::app) fn parse(value: &str) -> Self {
        match value {
            "starting" | "queued" => Self::Starting,
            "running" | "active" | "working" => Self::Running,
            "idle" => Self::Idle,
            "waiting" | "blocked" => Self::Waiting,
            "completed" | "done" => Self::Completed,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" => Self::Cancelled,
            _ => Self::Unknown,
        }
    }

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Idle => "Idle",
            Self::Waiting => "Waiting",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Unknown => "Unknown",
        }
    }
}

/// How a run's disposition reads to a person (`closed` and `orphaned` are Core's words). A closed
/// run can have unfinished work, so only a recorded outcome says Done or Failed; the words
/// match the Summary's state pill.
pub(in crate::app) fn disposition_label(disposition: &str, state: RunState) -> String {
    match disposition {
        "live" => "Live".into(),
        "closed" => match state {
            RunState::Completed => "Done".into(),
            RunState::Failed => "Failed".into(),
            RunState::Cancelled => "Cancelled".into(),
            _ => "Ended".into(),
        },
        "orphaned" => "Ended at restart".into(),
        other => plain(other, 24),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct RunItem {
    pub run_id: String,
    pub started_ms: u64,
    /// When the run ended, as Core recorded it; absent while it lives or for older service data.
    pub ended_ms: Option<u64>,
    /// What kind of agent it is, as Core names it; empty when not reported.
    pub kind: String,
    /// How many files the run's Git evidence says it changed; absent when Core did not say.
    pub files: Option<u64>,
    /// The title of the task the run was given, when Core kept it.
    pub title: Option<String>,
    /// Whether a task receipt names this run as the one a task was given to.
    pub task_given: bool,
    /// Whether a task given to this run is recorded as failed.
    pub task_failed: bool,
    pub agent: String,
    pub state: RunState,
    pub disposition: String,
    pub source: String,
    pub activity: String,
    pub pinned: bool,
    pub needs_attention: bool,
    pub root_run_id: Option<String>,
    pub parent_run_id: Option<String>,
    pub depth: usize,
}

pub(in crate::app) fn parse_runs(value: &Value) -> Vec<RunItem> {
    let mut runs = value["items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .filter_map(|item| {
            Some(RunItem {
                run_id: opt(&item["run_id"], 96)?,
                started_ms: item["started_ms"].as_u64().unwrap_or(0),
                ended_ms: item["ended_ms"].as_u64(),
                kind: opt(&item["kind"], 24).unwrap_or_default(),
                files: item["files_touched"].as_u64(),
                title: opt(&item["title"], 48),
                task_given: item["task_given"] == true,
                task_failed: item["task_failed"] == true,
                agent: opt(&item["agent"], 48).unwrap_or_else(|| "Run".into()),
                state: RunState::parse(opt(&item["state"], 32).as_deref().unwrap_or("")),
                disposition: opt(&item["disposition"], 24).unwrap_or_else(|| "live".into()),
                source: opt(&item["source"], 24).unwrap_or_else(|| "unverified".into()),
                activity: opt(&item["activity"], 120).unwrap_or_default(),
                pinned: item["pinned"] == true,
                needs_attention: item["wait"].is_object() || item["stalled"] == true,
                root_run_id: opt(&item["root_run_id"], 96),
                parent_run_id: opt(&item["parent_run_id"], 96),
                depth: 0,
            })
        })
        .collect::<Vec<_>>();
    order_run_tree(&mut runs);
    runs
}

/// Keep exact roots together and place a known parent before its children, even when a parent
/// arrived on a later page. Missing ancestors remain top-level with their parent id visible.
pub(in crate::app) fn order_run_tree(runs: &mut Vec<RunItem>) {
    runs.sort_by(|a, b| {
        b.started_ms
            .cmp(&a.started_ms)
            .then_with(|| a.run_id.cmp(&b.run_id))
    });
    let positions: std::collections::HashMap<String, usize> = runs
        .iter()
        .enumerate()
        .map(|(i, run)| (run.run_id.clone(), i))
        .collect();
    let mut roots = Vec::new();
    for run in runs.iter() {
        let root = run.root_run_id.as_deref().unwrap_or(&run.run_id).to_owned();
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let mut ordered = Vec::with_capacity(runs.len());
    let mut visited = std::collections::HashSet::new();
    for root in roots {
        let members = runs
            .iter()
            .enumerate()
            .filter(|(_, run)| run.root_run_id.as_deref().unwrap_or(&run.run_id) == root)
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let children = |parent: &str| {
            let mut rows = members
                .iter()
                .copied()
                .filter(|&index| runs[index].parent_run_id.as_deref() == Some(parent))
                .collect::<Vec<_>>();
            rows.sort_by(|&a, &b| {
                runs[b]
                    .started_ms
                    .cmp(&runs[a].started_ms)
                    .then_with(|| runs[a].run_id.cmp(&runs[b].run_id))
            });
            rows
        };
        let mut top = members
            .iter()
            .copied()
            .filter(|&index| {
                runs[index].parent_run_id.as_deref().is_none_or(|parent| {
                    positions.get(parent).is_none_or(|&parent_index| {
                        runs[parent_index]
                            .root_run_id
                            .as_deref()
                            .unwrap_or(&runs[parent_index].run_id)
                            != root
                    })
                })
            })
            .collect::<Vec<_>>();
        top.sort_by(|&a, &b| {
            runs[b]
                .started_ms
                .cmp(&runs[a].started_ms)
                .then_with(|| runs[a].run_id.cmp(&runs[b].run_id))
        });
        let mut stack = top
            .into_iter()
            .rev()
            .map(|index| (index, 0usize))
            .collect::<Vec<_>>();
        while let Some((index, depth)) = stack.pop() {
            if !visited.insert(index) {
                continue;
            }
            let mut run = runs[index].clone();
            run.depth = depth.min(3);
            ordered.push(run);
            let mut nested = children(&runs[index].run_id)
                .into_iter()
                .filter(|child| !visited.contains(child))
                .map(|child| (child, depth.saturating_add(1)))
                .collect::<Vec<_>>();
            nested.reverse();
            stack.append(&mut nested);
        }
        // Any remaining nodes are cycles; show them without inventing ancestry.
        for index in members {
            if visited.insert(index) {
                let mut run = runs[index].clone();
                run.depth = 0;
                ordered.push(run);
            }
        }
    }
    *runs = ordered;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Activity {
    pub agents: Vec<AgentNode>,
    pub subagent_total: usize,
    /// Every background job and process Core reported (the Activity view and the inbox list all
    /// of them).
    pub background: Vec<BgItem>,
    pub runs: Vec<RunItem>,
    /// Stable Core cursor pair for the next recent run page.
    pub runs_cursor: Option<Value>,
    pub runs_as_of: Option<Value>,
    pub runs_more: bool,
    pub runs_loading: bool,
    /// Bounded status when retained run history is unavailable; previous rows remain visible.
    pub runs_notice: Option<String>,
    /// The sidebar's order of `agents`: lineage children right under their parent, the most
    /// urgent family first. Every agent is in it once.
    pub tree: Vec<usize>,
    /// What each agent that waits for an answer asks, by agent name.
    pub questions: std::collections::HashMap<String, String>,
    /// The role an agent was started with, and the name its kind gives itself, by agent name.
    pub roles: std::collections::HashMap<String, String>,
    pub kind_labels: std::collections::HashMap<String, String>,
    pub blocked: usize,
    pub active_workspace: String,
    pub active_tab: String,
}

impl Activity {
    /// Whether the agent on `pane` finished and has not been looked at.
    pub(crate) fn unseen_pane(&self, pane: &str) -> bool {
        self.agents
            .iter()
            .any(|a| a.unseen && a.place.as_ref().is_some_and(|p| p.pane == pane))
    }
}

pub(in crate::app) fn agent_display_name(name: &str, kind: Option<&str>) -> String {
    let Some(kind) = kind.filter(|kind| !kind.is_empty()) else {
        return plain(name, 48);
    };
    let generated = name
        .strip_prefix(kind)
        .and_then(|suffix| suffix.strip_prefix('-'))
        .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|c| c.is_ascii_hexdigit()));
    if !generated {
        return plain(name, 48);
    }
    let kind = plain(kind, 48);
    let mut chars = kind.chars();
    chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

pub(in crate::app) fn parse_activity(state: &Value) -> Activity {
    let a = &state["activity"];
    let agents: Vec<AgentNode> = a["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let name = opt(&x["agent"], 48)?;
            let title = agent_display_name(&name, x["kind"].as_str());
            let wait = Wait::parse(&x["wait"])
                .or_else(|| Wait::parse(&x["current_task"]["needs_attention"]));
            let state = if wait.as_ref().is_some_and(|w| {
                matches!(w.kind, super::WaitKind::Approval | super::WaitKind::Input)
            }) {
                "blocked"
            } else {
                x["state"].as_str().unwrap_or("")
            };
            Some(AgentNode {
                named: title == plain(&name, 48),
                kind: opt(&x["kind"], 48),
                depth: 0,
                title,
                name,
                session: opt(&x["session"], 64),
                run_id: opt(&x["run_id"], 96),
                owned_tasks: super::owned_tasks::OwnedTasks::parse(&x["owned_tasks"]),
                message: opt(&x["message"], 160).filter(|text| !text.trim().is_empty()),
                state_secs: x["state_secs"].as_u64(),
                state_since_ms: x["state_since_ms"].as_u64(),
                dot: Dot::with_wait(state, x["unseen"] == true, wait.as_ref()),
                has_projection: x.get("state_id").is_some(),
                projection: StateMark::parse(x),
                parent: opt(&x["parent"], 48),
                unseen: x["unseen"] == true,
                place: place(x),
                home: x["home"]["path"]
                    .as_str()
                    .map(path)
                    .filter(|s| !s.is_empty()),
                // Core leaves the repository out when it is the home folder itself.
                home_repo: x["home"]["repo"]
                    .as_str()
                    .or_else(|| x["home"]["path"].as_str())
                    .map(path)
                    .filter(|s| !s.is_empty()),
                home_branch: opt(&x["home"]["worktree"]["branch"], 160)
                    .or_else(|| opt(&x["home"]["branch"], 160)),
                current_dir: x["current_dir"]
                    .as_str()
                    .map(path)
                    .filter(|s| !s.is_empty()),
                repos: x["repos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(8)
                    .chain(x.get("last_other_repo"))
                    .filter_map(|r| r.as_str().map(path).filter(|s| !s.is_empty()))
                    .collect(),
                exited: x["exited"] == true,
                subagents: x["subagents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| opt(&s["kind"], 48).unwrap_or_else(|| "subagent".into()))
                    .collect(),
            })
        })
        .collect();
    let mut agents = agents;
    let tree = tree_order(&mut agents);
    let background: Vec<BgItem> = a["background"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| BgItem {
            label: plain(x["label"].as_str().unwrap_or(""), 160),
            program: plain(x["program"].as_str().unwrap_or(""), 48),
            foreground: x["foreground"].as_bool().unwrap_or(false),
            owner: opt(&x["agent"], 48),
            id: x["id"]
                .as_u64()
                .map(|id| id.to_string())
                .or_else(|| opt(&x["id"], 64)),
            secs: x["secs"].as_u64().unwrap_or(0),
            place: place(x),
        })
        .collect();
    Activity {
        subagent_total: agents.iter().map(|g| g.subagents.len()).sum(),
        blocked: agents
            .iter()
            .filter(|g| {
                if g.has_projection {
                    g.projection
                        .as_ref()
                        .is_some_and(|mark| mark.status.needs_you())
                } else {
                    g.dot.needs_you()
                }
            })
            .count(),
        agents,
        background,
        runs: Vec::new(),
        runs_cursor: None,
        runs_as_of: None,
        runs_more: false,
        runs_loading: false,
        runs_notice: None,
        tree,
        questions: a["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                let wait = Wait::parse(&x["wait"])
                    .or_else(|| Wait::parse(&x["current_task"]["needs_attention"]))?;
                (wait.kind == super::WaitKind::Input).then_some(())?;
                Some((opt(&x["agent"], 48)?, wait.detail?))
            })
            .collect(),
        roles: by_name(&a["agents"], "role"),
        kind_labels: by_name(&a["agents"], "kind_label"),
        active_workspace: opt(&a["active"]["workspace"], 64).unwrap_or_default(),
        active_tab: opt(&a["active"]["tab"], 64).unwrap_or_default(),
    }
}

/// One bounded text field of each agent row, by agent name.
fn by_name(agents: &Value, field: &str) -> std::collections::HashMap<String, String> {
    agents
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((opt(&x["agent"], 48)?, opt(&x[field], 48)?)))
        .collect()
}

/// The deepest indent a lineage draws; deeper agents stay listed at this depth.
pub(in crate::app) const MAX_DEPTH: usize = 3;

/// Smaller keys come first in the tree. Use the legacy signal for older Core replies.
pub(in crate::app) fn urgency(agent: &AgentNode) -> Reverse<(bool, u8)> {
    Reverse(if let Some(mark) = &agent.projection {
        mark.rank()
    } else if agent.has_projection {
        (false, 0)
    } else {
        (
            false,
            match agent.dot {
                Dot::Approval | Dot::Blocked => 3,
                Dot::Failed | Dot::Unseen => 2,
                Dot::Working => 1,
                _ => 0,
            },
        )
    })
}

/// The sidebar's order of `agents`, and each agent's `depth`: lineage children right under their
/// parent. A family is placed by the most urgent state anywhere in it, so a blocked child is not
/// buried under a calm parent; within one rank families, and siblings in a family, keep a stable
/// order by name. Only a `parent` that names a listed agent nests; any other parent leaves the
/// agent at the top. Every agent is in the result exactly once, whatever the lineage (a cycle
/// falls back to the top level).
pub(in crate::app) fn tree_order(agents: &mut [AgentNode]) -> Vec<usize> {
    let names: std::collections::HashMap<&str, usize> = agents
        .iter()
        .enumerate()
        .map(|(i, a)| (a.name.as_str(), i))
        .collect();
    let parent_of = |i: usize| {
        agents[i]
            .parent
            .as_deref()
            .and_then(|p| names.get(p).copied())
            .filter(|p| *p != i)
    };
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); agents.len()];
    let mut roots = Vec::new();
    for i in 0..agents.len() {
        match parent_of(i) {
            Some(p) => kids[p].push(i),
            None => roots.push(i),
        }
    }
    let by_name = |a: &usize, b: &usize| agents[*a].name.cmp(&agents[*b].name);
    for k in &mut kids {
        k.sort_by(by_name);
    }
    // The most urgent rank in a subtree (cycles are cut by `seen`).
    fn family_urgency(
        i: usize,
        agents: &[AgentNode],
        kids: &[Vec<usize>],
        seen: &mut Vec<bool>,
    ) -> Reverse<(bool, u8)> {
        if std::mem::replace(&mut seen[i], true) {
            return Reverse((false, 0));
        }
        kids[i]
            .iter()
            .map(|k| family_urgency(*k, agents, kids, seen))
            .chain([urgency(&agents[i])])
            .min()
            .unwrap_or(Reverse((false, 0)))
    }
    let mut ranked: Vec<_> = roots
        .iter()
        .map(|r| {
            let mut seen = vec![false; agents.len()];
            (family_urgency(*r, agents, &kids, &mut seen), *r)
        })
        .collect();
    ranked.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then_with(|| by_name(a, b)));
    let mut order: Vec<(usize, usize)> = Vec::with_capacity(agents.len());
    let mut seen = vec![false; agents.len()];
    let mut stack: Vec<(usize, usize)> = ranked.iter().rev().map(|(_, i)| (*i, 0)).collect();
    while let Some((i, depth)) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        order.push((i, depth));
        stack.extend(kids[i].iter().rev().map(|k| (*k, depth + 1)));
    }
    // A cycle has no root: its members are listed at the top, in name order.
    let mut rest: Vec<usize> = (0..agents.len()).filter(|i| !seen[*i]).collect();
    rest.sort_by(by_name);
    order.extend(rest.into_iter().map(|i| (i, 0)));
    for (i, depth) in &order {
        agents[*i].depth = (*depth).min(MAX_DEPTH);
    }
    order.into_iter().map(|(i, _)| i).collect()
}
