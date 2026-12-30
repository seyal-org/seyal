//! Managed-caller permission profiles (F09): what an MCP adapter, an agent hook or a plugin may do
//! once a person grants it, stated as data so the grant can be reviewed before it is saved.
//!
//! A profile is a scope ceiling plus an optional list of the only actions it may call. The actions
//! it resolves to come from the registry (never a second list): within the profile's scopes,
//! nothing that changes who may do what (`Authority`), nothing whose result is a credential
//! (`Secret`), and nothing that names a remote host. A fresh integration holds none of this until
//! it presents a grant made from a profile; the grant view lists the actions, scopes, targets,
//! lifetime and isolation status. Same-UID separation is reported as what it is: not isolation.

use serde_json::{Value, json};

use crate::{
    access::{self, Caller},
    policy::{Effect, Sensitivity},
    runtime::{ACTIONS, Runtime},
};

pub struct Profile {
    pub name: &'static str,
    pub description: &'static str,
    pub scopes: &'static [&'static str],
    /// When set, the only actions the profile may resolve to.
    pub only: Option<&'static [&'static str]>,
    pub max_ttl_secs: u64,
    pub targets: &'static str,
    /// Also admits actions registered at run time (extensions, approved plugins), by scope.
    pub dynamic: bool,
    /// A grant must name the sessions or panes it may reach: there is no sensible "everything".
    pub needs_targets: bool,
}

pub const PROFILES: &[Profile] = &[
    Profile {
        name: "mcp",
        description: "An MCP adapter driving the user's terminals: look at sessions, type, manage panes and agents. It cannot run a program of its own choosing (`job.start`, `script.exec`, `pane.new`, `session.create`, `fan.start` and the like) or close a pane, tab or session (`pane.close`, `tab.close`, `session.close` and the like): those need a person, or a token that names them without this profile. It starts agents by registered kind and ends them with `agent.close`. No remote hosts unless the token names them; settings, config, keys, plugins and power are observe-only; no tokens, secrets or approvals.",
        scopes: &["read", "input", "task", "control"],
        only: None,
        max_ttl_secs: 7 * 24 * 3600,
        targets: "local sessions and panes (limit with sessions/panes); never a remote host",
        dynamic: true,
        needs_targets: false,
    },
    Profile {
        name: "agent_hook",
        description: "A hook of an agent CLI reporting its own state (`seyalctl agent report`): observations only, never authority.",
        scopes: &["input"],
        only: Some(&["pane.report", "pane.subagent"]),
        max_ttl_secs: 24 * 3600,
        targets: "its own pane or session (give panes/sessions); no hosts",
        dynamic: false,
        needs_targets: true,
    },
    Profile {
        name: "plugin",
        description: "A plugin hook or action process calling back: read-only observation of what it is shown.",
        scopes: &["read"],
        only: None,
        max_ttl_secs: 3600,
        targets: "the sessions named in the grant; no hosts",
        dynamic: false,
        needs_targets: true,
    },
];

/// Stands in for a token id on a caller that holds the `mcp` profile by the user's opt-in alone.
/// `@mcp-opt-in:<id>` names one opt-in (`Settings::opt_in`): stored work made under it lives only
/// until `mcp.grant` is turned off, whatever happens to the switch later.
pub const OPT_IN_TOKEN: &str = "@mcp-opt-in";

/// Whether the token id `id` stands for an opt-in, this one or an earlier one.
pub(crate) fn is_opt_in(id: &str) -> bool {
    id.strip_prefix(OPT_IN_TOKEN)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

pub fn find(name: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.name == name)
}

fn has_host_target(action: &str) -> bool {
    access::target_params(action)
        .iter()
        .any(|(_, kind)| matches!(*kind, "host" | "kube_context"))
}

/// Families a granted caller may only observe, never change: its own consent and configuration
/// (`settings.set` would let an adapter turn on `mcp.grant`), key bindings, plugins, the clipboard
/// approvals and power (Keep Mac Awake). Read-only actions of these families (`settings.get`, `plugin.list`, ...) stay.
const OBSERVE_ONLY: &[&str] = &[
    "settings.",
    "config.",
    "keys.",
    "plugin.",
    "clipboard.",
    "approval.",
    // Keeping the Mac awake changes the person's machine: only a person turns it on.
    "power.",
];

/// Never in a profile, even for a grant that names hosts: they administer profiles, make arbitrary
/// bridged calls, or create a remote terminal process.
const NEVER: &[&str] = &[
    "host.add",
    "host.edit",
    "host.import_ssh_config",
    "host.remove",
    "host.rename_group",
    "host.typed_remove",
    // Saved forward rules are host administration too (an auto-start rule opens on connect).
    "forward.rule_add",
    "forward.rule_edit",
    "forward.rule_remove",
    "host.api",
    "remote.open_session",
    "remote.open_typed",
    "remote.reopen_session",
    "connections.show",
    "host.install_key",
];

/// Never reached through a profile: they run any program (argv, cwd and env) of the person's
/// account from the caller's own parameters. They need scope `control`, and a profile that
/// grants `control` for managing panes and agents still leaves these out; only a token that
/// names the scope itself, without a profile, holds them.
pub const ARBITRARY_PROGRAM: &[&str] = &[
    "job.start",
    "script.exec",
    "isolation.run",
    // A new terminal process, whose program is the caller's argv (or a login shell it can then
    // type into): a pane, split, tab or session of the caller's making. A registered agent kind
    // is started by name with `agent.start`, which stays.
    "session.create",
    "pane.new",
    "pane.split",
    "pane.split_auto",
    "pane.restore",
    // Replaces a restored session with the caller's own argv (`resume.run` re-gates through it).
    "session.resume",
    "tab.create",
    // A fan starts one agent per attempt, each with an optional caller argv, and `fan.verify`
    // runs a caller argv in every attempt's worktree.
    "fan.start",
    "fan.verify",
];

/// Never reached through a profile: they close or kill what a person, or another agent, has open.
/// An adapter that can start agents by name can still end the agents it started with
/// `agent.close`/`agent.stop` (Seyal ends the agent's own pane as part of that); ending a pane,
/// tab or session of the caller's choosing needs a grant that names the action (a named
/// `control` grant), or a person.
pub const DESTRUCTIVE_CLOSE: &[&str] = &[
    "pane.close",
    "pane.close_others",
    "pane.terminate",
    "tab.close",
    "tab.close_others",
    "session.close",
];

/// What the spawn gate (`pane_spawn_gate`) lets a pane token do inside its own spawn tree. Excluded
/// from the profile for every other caller, kept for a caller that holds `spawn`.
const PANE_TREE: &[&str] = &[
    "pane.new",
    "session.create",
    "pane.split",
    "tab.create",
    "pane.close",
    "pane.terminate",
    "session.close",
];

/// The action whose presence in a grant's allowlist stands for "a person let this grant run a
/// program of its own": the argv or command of `agent.start` and its kin is refused to a grant
/// that holds an allowlist without it (`programs_withheld`).
const PROGRAM_GRANT: &str = "pane.new";

/// Whether `method` with `params` carries a program the caller chose (an argv or a command) that a
/// profile-limited grant may not run. A registered agent kind by name carries none.
pub(crate) fn programs_withheld(caller: &Caller, method: &str, params: &Value) -> bool {
    if !caller.is_grant()
        || caller
            .actions
            .as_ref()
            .is_none_or(|l| l.iter().any(|a| a == PROGRAM_GRANT))
    {
        return false;
    }
    let set = |v: &Value| !v.is_null();
    match method {
        "agent.start" | "agent.delegate" => set(&params["argv"]),
        "fan.start" => params["attempts"]
            .as_array()
            .is_some_and(|attempts| attempts.iter().any(|attempt| set(&attempt["argv"]))),
        "agent.handover" => set(&params["new"]["argv"]),
        "agent.task" => set(&params["new"]["argv"]) || set(&params["verify"]),
        "gate.run" => set(&params["argv"]),
        "gate.require" => set(&params["commands"]),
        _ => false,
    }
}

impl Profile {
    fn covers(&self, scope: &str) -> bool {
        self.scopes.contains(&scope) || (scope == "task" && self.scopes.contains(&"control"))
    }

    /// The registry actions this profile resolves to, sorted.
    pub fn actions(&self) -> Vec<String> {
        self.actions_for(false)
    }

    /// Like `actions`; with `hosts` (the grant names remote hosts) it also includes the actions
    /// that target a host, still without the `NEVER` ones.
    pub fn actions_for(&self, hosts: bool) -> Vec<String> {
        let mut v: Vec<String> = ACTIONS
            .iter()
            .filter(|a| self.covers(a.scope))
            .filter(|a| self.only.is_none_or(|o| o.contains(&a.name)))
            .filter(|a| {
                crate::policy::of(a).is_some_and(|p| {
                    p.effect != Effect::Authority
                        && p.sensitivity != Sensitivity::Secret
                        && (p.effect == Effect::Observe
                            || !OBSERVE_ONLY.iter().any(|f| a.name.starts_with(f)))
                })
            })
            .filter(|a| {
                !NEVER.contains(&a.name)
                    && !ARBITRARY_PROGRAM.contains(&a.name)
                    && !DESTRUCTIVE_CLOSE.contains(&a.name)
            })
            .filter(|a| hosts || !has_host_target(a.name))
            .map(|a| a.name.to_string())
            .collect();
        if self.dynamic {
            v.push(access::DYNAMIC.to_string());
        }
        v.sort();
        v
    }

    /// The reviewable description of a grant made from this profile.
    pub fn view(&self, with_actions: bool) -> Value {
        let actions = self.actions();
        let mut v = json!({
            "name": self.name, "description": self.description, "scopes": self.scopes,
            "action_count": actions.len(), "targets": self.targets,
            "max_ttl_secs": self.max_ttl_secs,
            "opt_in": if self.name == "mcp" {
                "held by an adapter without a token while mcp.grant is on (it is on by default for a fresh install), and by any grant made from the profile (token.issue, confirm:true)"
            } else {
                "none of this is held until a person issues a grant from the profile (token.issue, confirm:true)"
            },
            "excluded_programs": ARBITRARY_PROGRAM,
            "excluded_closing": DESTRUCTIVE_CLOSE,
            "excluded_note": "the profile never runs a program of the caller's choosing or closes a pane, tab or session on its own; agents are started by registered kind and ended with agent.close. To allow either, issue a token that names the scope and the actions (token.issue with scopes and actions, no profile), or ask a person to do it",
            "runs_programs": actions.iter().filter(|a| crate::policy::of_name(a).is_some_and(|p| p.effect == Effect::Execute)).collect::<Vec<_>>(),
            "dynamic_actions": self.dynamic.then_some("also every action an application or an approved plugin registers at run time, up to this profile's scopes (@dynamic); a plugin action needs at least task"),
            "tool_list": "the mcp.profile, mcp.tools_allow and mcp.tools_deny settings change which tools the MCP server lists, not what this profile may call",
            "isolation": access::isolation_status()["managed_callers"],
            "isolation_note": "same OS user: scopes and actions limit a well-behaved client, not a hostile process of this user",
        });
        if with_actions {
            v["actions"] = json!(actions);
        }
        v
    }

    /// Narrows `caller` to this profile: scopes intersect, the action allowlist intersects. Never
    /// widens.
    pub fn narrow(&self, caller: &mut Caller) {
        // `spawn` is never added here; a token that granted it keeps it.
        caller
            .scopes
            .retain(|s| self.covers(s) || s == access::SPAWN_SCOPE);
        let named = caller.hosts.as_ref().is_some_and(|h| !h.is_empty())
            || caller.kube_contexts.as_ref().is_some_and(|h| !h.is_empty());
        let mut mine = self.actions_for(named);
        // A pane token (scope `spawn`) is Seyal's own credential for an agent it started: the
        // spawn gate confines these actions to that pane's own tree, so the profile keeps them
        // for it. A token that never had `spawn` does not gain them here.
        if self.dynamic && caller.has(access::SPAWN_SCOPE) {
            // The spawn gate decides these before any scope check, so the scope is not asked here.
            mine.extend(PANE_TREE.iter().map(|n| (*n).to_string()));
            mine.sort();
            mine.dedup();
        }
        caller.actions = Some(match caller.actions.take() {
            Some(prev) => prev.into_iter().filter(|a| mine.contains(a)).collect(),
            None => mine,
        });
    }
}

impl Runtime {
    /// Whether an untokened adapter may hold the `mcp` profile: `mcp.grant` is on.
    pub(crate) fn mcp_grant_enabled(&self) -> bool {
        self.settings
            .locked()
            .get("mcp.grant")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// The id of the opt-in in force, which an untokened adapter's caller carries as its token.
    pub(crate) fn mcp_opt_in(&self) -> Option<String> {
        self.settings.locked().opt_in().map(str::to_owned)
    }

    /// What a connection is, for `core.info`: who it is, what it holds and the profiles on offer.
    pub(crate) fn caller_view(&self, c: &Caller) -> Value {
        json!({
            "trust": c.trust, "scopes": c.scopes, "sessions": c.sessions, "panes": c.panes,
            "hosts": c.hosts, "actions": c.actions, "token": c.token,
            "mcp_grant": self.mcp_grant_enabled(),
            "isolation": access::isolation_status()["managed_callers"],
        })
    }
}
