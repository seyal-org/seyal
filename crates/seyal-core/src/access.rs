//! Who is calling and what that caller may reach (SEC: target restrictions, composed calls).
//!
//! A [`Caller`] is a connection's scopes plus optional target lists. Two rules live here so every
//! path uses the same one:
//! - the *gate* (`Caller::authorize`): scope check, then, for a target-restricted caller, a check
//!   against a declared per-action target schema. An action with no declared schema is denied to a
//!   target-restricted caller (default deny); undeclared parameters are never consulted.
//! - the *ambient caller*: the thread-local caller of the request being served, which composed
//!   calls (`call_low`, schedules, flows) run under instead of a fixed ceiling.
//!
//! In-process calls with no ambient caller are the embedding application and keep every scope.

use std::cell::RefCell;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    proto::ErrorBody,
    runtime::{Runtime, err},
    sync::LockExt,
};

/// Scopes: read, input, task (jobs), control (layout/sessions; implies task), admin (state and
/// privacy), approve (stop, tokens). A connection starts with all and can only narrow.
pub const ALL_SCOPES: &[&str] = &["read", "input", "task", "control", "admin", "approve"];

/// Granted only by a token that lists it (a pane token does); never part of a fresh connection,
/// so narrowing a connection to a pane does not by itself let it start agents.
pub const SPAWN_SCOPE: &str = "spawn";

/// An action-allowlist entry that admits every action registered at run time (application
/// extensions and approved plugins), which no list made in advance can name.
pub const DYNAMIC: &str = "@dynamic";

/// Actions a target-restricted connection may always call: they name and reveal no target.
pub const OPEN: &[&str] = &[
    "core.info",
    "core.hello",
    "core.auth",
    "core.restrict",
    "core.health",
    "actions.list",
    "actions.search",
    "actions.describe",
    "palette.scopes",
    "api.schema",
    // The handler restricts the detailed onboarding view to the person and the bounded workers
    // projection to eligible live leads. Keeping the entry reachable lets that check run for a
    // pane caller instead of failing the generic no-target default deny.
    "agent.guide",
    // The task reply handler checks the same exact task giver rule as agent.await. Its selector
    // is an opaque task id, not a terminal target.
    "agent.reply",
    "events.poll",
    // The action itself proves the target from kernel peer identity; its JSON cannot name one.
    "agent.screen_reply_challenge",
    "help",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Session,
    Pane,
    Host,
    /// A Kubernetes context name (CONN-012).
    Kube,
}

use Kind::{Host, Kube, Pane, Session};

/// Per action: the parameters that name a target, each required and checked against the
/// caller's list of that kind. Anything not listed here is not a target for that action.
fn schema(method: &str) -> Option<&'static [(&'static str, Kind)]> {
    const S: &[(&str, Kind)] = &[("session", Session)];
    const P: &[(&str, Kind)] = &[("pane", Pane)];
    const PP: &[(&str, Kind)] = &[("a", Pane), ("b", Pane)];
    const SP: &[(&str, Kind)] = &[("session", Session), ("pane", Pane)];
    const HP: &[(&str, Kind)] = &[("host_id", Host), ("pane", Pane)];
    const PT: &[(&str, Kind)] = &[("pane", Pane), ("target", Pane)];
    const H: &[(&str, Kind)] = &[("host_id", Host)];
    const HH: &[(&str, Kind)] = &[("host", Host)];
    const K: &[(&str, Kind)] = &[("context", Kube)];
    const PK: &[(&str, Kind)] = &[("pane", Pane), ("context", Kube)];
    Some(match method {
        "session.close"
        | "session.rename"
        | "review.fixed"
        | "session.send_text"
        | "session.type_text"
        | "workflow.run"
        | "session.paste"
        | "session.paste_image"
        | "session.send_key"
        | "session.select"
        | "session.mouse"
        | "session.wheel"
        | "session.selection"
        | "session.find"
        | "session.prompts"
        | "session.prompt_jump"
        | "session.scroll"
        | "session.link_at"
        | "session.click_cursor"
        | "session.foreground"
        | "session.select_drag"
        | "session.select_end"
        | "session.hyperlink_at"
        | "session.resize"
        | "session.theme"
        | "screen.image"
        | "session.read"
        | "session.command_results"
        | "session.copy_command"
        | "session.screen"
        | "session.wait"
        | "session.run"
        | "session.clear"
        | "session.reset"
        | "session.resume"
        | "session.resize_owner"
        | "pane.capture"
        | "tape.run"
        | "tape.record_start"
        | "tape.record_pause"
        | "tape.record_stop"
        | "copymode.enter"
        | "copymode.move"
        | "copymode.select"
        | "copymode.swap_ends"
        | "copymode.search"
        | "copymode.yank"
        | "copymode.cancel"
        | "copymode.state"
        | "history.get"
        | "history.save"
        | "history.restore"
        | "history.clear"
        | "buffer.paste"
        | "session.insert_path"
        | "session.hints"
        | "capture.start"
        | "capture.stop"
        | "resume.run"
        | "resume.report" => S,
        "resume.recovery"
        | "pane.restore"
        | "pane.split"
        | "pane.close"
        | "pane.terminate"
        | "pane.focus"
        | "pane.detach"
        | "pane.nudge"
        | "pane.break_out"
        | "pane.split_preview"
        | "pane.neighbors"
        | "pane.reveal"
        | "pane.icon"
        | "pane.resize_edge"
        | "pane.zoom"
        | "pane.float"
        | "pane.dock"
        | "pane.float_rect"
        | "pane.resize"
        | "pane.resize_cells"
        | "pane.resize_percent"
        | "pane.reorder"
        | "pane.title"
        | "pane.objective.get"
        | "pane.objective.set"
        | "pane.objective.clear"
        | "pane.report"
        | "pane.subagent"
        | "pane.timeline"
        | "pane.snapshot_at"
        | "pane.timeline_clear"
        | "activity.seen"
        | "pane.multifocus"
        | "pane.split_auto"
        | "pane.rotate_split"
        | "pane.cycle"
        | "pane.focus_directional"
        | "pane.move"
        | "pane.close_others"
        | "plugin.pane"
        | "kube.pane_context"
        | "sshkey.generate"
        | "sshkey.add_to_agent" => P,
        "pane.swap" => PP,
        "pane.attach" => SP,
        "remote.open_session" | "host.install_key" => HP,
        "remote.open_typed" | "remote.reopen_session" => P,
        "pane.retile" => PT,
        "host.status"
        | "host.check"
        | "host.ports"
        | "host.connect"
        | "host.disconnect"
        | "host.exec"
        | "host.api"
        | "forward.list"
        | "forward.open"
        | "host.edit"
        | "forward.rule_add"
        | "forward.rule_edit"
        | "forward.rule_remove"
        | "forward.rule_list"
        | "host.known_hosts_path"
        | "host.remove"
        | "host.copy_to"
        | "host.copy_from"
        | "host.copy_cancel"
        | "forward.socket"
        | "remote.fetch_open"
        | "remote.open_url"
        | "forward.close" => H,
        "kube.open_pane" | "kube.namespaces" | "kube.pods" | "kube.exec_pane"
        | "kube.logs_pane" | "kube.port_forward" | "kube.label_context" => K,
        "kube.pane_set" => PK,
        "remote.exec" | "remote.read_file" | "remote.write_file" | "remote.session"
        | "compose.attach" => HH,
        _ => return None,
    })
}

/// True when `method` declares which parameters name its targets.
pub fn has_target_schema(method: &str) -> bool {
    schema(method).is_some()
}

/// True when `method` is explicitly classified: open, declared, or listed as untargeted.
pub fn is_classified(method: &str) -> bool {
    OPEN.contains(&method)
        || has_target_schema(method)
        || crate::untargeted::UNTARGETED.contains(&method)
}

/// Parameters that widen an action beyond the declared target when true.
fn widening(method: &str) -> &'static [&'static str] {
    match method {
        "history.save" | "history.clear" | "pane.timeline_clear" => &["all"],
        // Closing an emptied workspace is what `workspace.close` does, so a caller limited to
        // panes may not ask for it.
        "pane.close" | "pane.terminate" => &["close_empty_workspace"],
        _ => &[],
    }
}

/// Targeted actions whose effect reaches panes, tabs or focus beyond the pane they name: closing
/// every other pane, moving focus to a neighbour, moving a pane into another tab, changing the tab
/// shown. A target-restricted caller may not call them whatever it names (HNA-01, HND-04). A new
/// action with such an effect is added here; `policy::problems` flags the likely ones.
pub const BEYOND_TARGET: &[&str] = &[
    "pane.close_others",
    "pane.cycle",
    "pane.focus_directional",
    "pane.move",
    "pane.reveal",
    "pane.break_out",
];

/// What stands behind a caller's identity (F08). Scopes and targets say what a caller may ask for;
/// the trust class says how far that claim can be believed.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    /// The application that embeds the runtime, in process. Not a boundary: it can read memory.
    Embedded,
    /// A connection, token, plugin or agent of the same OS user: scopes and targets constrain
    /// what it is allowed to ask, but any process of that user that can open the socket can ask as
    /// a fresh connection. NOT isolation, and the default for anything not proven otherwise.
    #[default]
    Managed,
    /// A peer whose identity the operating system vouches for and that is a different principal.
    /// Never produced today: the service accepts only its own user (`peercred`), so there is no
    /// cross-UID caller to classify. Reserved so the model has a place for it.
    OsIsolated,
}

/// The one pane and session a pane-scoped caller with the spawn scope acts from; `None` for any
/// other caller (pane spawning requires a pane token).
pub(crate) fn spawn_source(caller: &Caller) -> Option<(&str, &str)> {
    match (caller.panes.as_deref(), caller.sessions.as_deref()) {
        (Some([pane]), Some([session])) if caller.has(SPAWN_SCOPE) => Some((pane, session)),
        _ => None,
    }
}

/// Whether this call creates a pane, tab or session (so it needs the spawn checks).
pub(crate) fn spawn_creates(method: &str, p: &Value) -> bool {
    matches!(
        method,
        "pane.new" | "pane.split" | "tab.create" | "session.create" | "agent.start"
    ) || (matches!(method, "agent.handover" | "agent.task") && p["new"].is_object())
}

/// Clipboard access (F09). `write` is a remote host putting text on the local clipboard
/// (remote to local); `read` is a remote host reading it (local to remote). A caller that
/// presents a grant holds neither unless its allowlist names that direction
/// (`clipboard.request:read` or `clipboard.request:write`, only ever added by an explicit
/// `clipboard` choice when the grant is made). Callers with no grant (the person at the CLI or
/// the app) are governed by `clipboard.policy` alone.
pub fn clipboard_allowed(caller: &Caller, direction: &str) -> bool {
    !caller.is_grant()
        || caller.actions.as_ref().is_some_and(|l| {
            l.iter()
                .any(|a| a == &format!("clipboard.request:{direction}"))
        })
}

/// A persisted or received caller is never more trusted than `Managed`: only code in this process
/// creates `Embedded` or `OsIsolated`.
fn clamp_trust<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Trust, D::Error> {
    Trust::deserialize(d).map(|_| Trust::Managed)
}

/// Builds between two releases stored only that another machine's grant was calling, not which:
/// such a caller names none that stands, so what it left behind does not run.
fn remote_grant<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Unnamed(bool),
        Id(Option<String>),
    }
    Ok(match Stored::deserialize(d)? {
        Stored::Unnamed(was) => was.then(|| "remote:unnamed".to_string()),
        Stored::Id(id) => id,
    })
}

/// A connection's grant.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Caller {
    #[serde(default, deserialize_with = "clamp_trust")]
    pub trust: Trust,
    pub scopes: Vec<String>,
    pub sessions: Option<Vec<String>>,
    pub panes: Option<Vec<String>>,
    pub hosts: Option<Vec<String>>,
    /// When set, only these Kubernetes contexts may be targeted (CONN-012).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kube_contexts: Option<Vec<String>>,
    /// When set, the only action families allowed on host and context targets (CONN-012).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub families: Option<Vec<String>>,
    /// When set, the only actions (besides `OPEN` ones) this caller may call: a grant's allowlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<String>>,
    /// The token this caller authenticated with. A stored caller (schedule, subscription) is only
    /// as alive as its token: `sched::run_as` stops when it is revoked or expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The grant that asked for the approved call this caller runs. The call is a person's
    /// decision, so it is not held to that grant's limits (`token` stays empty), but what it
    /// starts or leaves waiting is the grant's and ends with it: see [`Caller::grant`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_for: Option<String>,
    /// The grant of another machine this caller acts for, by the id that machine gave it
    /// (`host.api`, `core.restrict {grant}`; see `remote::grants`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "remote_grant"
    )]
    pub remote_grant: Option<String>,
}

impl Caller {
    /// The embedding application: every scope, no target limits, trust `Embedded`.
    pub fn embedded() -> Caller {
        Caller {
            trust: Trust::Embedded,
            ..Caller::full()
        }
    }

    /// Every scope, no target limits: a fresh same-user connection (trust `Managed`).
    pub fn full() -> Caller {
        Caller {
            trust: Trust::Managed,
            scopes: ALL_SCOPES.iter().map(|s| s.to_string()).collect(),
            sessions: None,
            panes: None,
            hosts: None,
            kube_contexts: None,
            families: None,
            actions: None,
            token: None,
            approved_for: None,
            remote_grant: None,
        }
    }

    /// The grant this caller's work lives and ends with: its own token, or the one an approved
    /// call was made for. `None` for a person and for the embedding application.
    pub fn grant(&self) -> Option<&str> {
        self.token
            .as_deref()
            .or(self.approved_for.as_deref())
            .or(self.remote_grant.as_deref())
    }

    /// Whether a grant is calling, of this machine or another, and not a person: what only a
    /// person may do is refused to it whatever its scopes.
    pub fn is_grant(&self) -> bool {
        self.token.is_some() || self.remote_grant.is_some()
    }

    /// Every scope, no limit on targets or actions and no grant: what a fresh connection holds.
    pub(crate) fn unlimited(&self) -> bool {
        ALL_SCOPES
            .iter()
            .all(|s| self.scopes.iter().any(|x| x == s))
            && !self.restricted()
            && self.actions.is_none()
            && !self.is_grant()
    }

    pub fn has(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope) || (scope == "task" && self.has("control"))
    }

    pub fn restricted(&self) -> bool {
        self.sessions.is_some()
            || self.panes.is_some()
            || self.hosts.is_some()
            || self.kube_contexts.is_some()
    }

    /// Whether this caller's grant allows calling `method` at all (the open actions always). An
    /// allowlist names built-in actions; the entry [`DYNAMIC`] additionally admits actions an
    /// application or an approved plugin registers at run time (still subject to scope and policy).
    pub fn allows_action(&self, method: &str) -> bool {
        OPEN.contains(&method)
            || self.actions.as_ref().is_none_or(|l| {
                l.iter().any(|a| a == method)
                    || (l.iter().any(|a| a == DYNAMIC) && crate::runtime::spec_of(method).is_none())
            })
    }

    fn require_action(&self, method: &str) -> Result<(), ErrorBody> {
        if self.allows_action(method) || implied(method) {
            return Ok(());
        }
        let mut message = format!("{method} is not among the actions this grant allows");
        if matches!(
            method,
            "agent.start" | "pane.new" | "pane.split" | "pane.split_auto" | "tab.create"
        ) {
            message.push_str(
                ". Ask the operator to use token.issue without a profile, with scope control and the required action, then reconnect with the issued token.",
            );
        }
        Err(err("denied", message))
    }

    /// Narrows one target list: the result is the intersection, never wider.
    pub fn narrow(slot: &mut Option<Vec<String>>, list: Vec<String>) {
        *slot = Some(match slot.take() {
            Some(prev) => prev.into_iter().filter(|s| list.contains(s)).collect(),
            None => list,
        });
    }

    /// Binds this caller to the grant `core.auth` answered: its scopes, action list, targets and
    /// families. Only ever narrows, but for the pane scope a grant was issued with, which a
    /// caller that narrowed nothing yet takes on.
    pub(crate) fn bind(&mut self, grant: &Value) {
        let strings = |key: &str| -> Option<Vec<String>> {
            grant[key].as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
        };
        let scopes = strings("scopes").unwrap_or_default();
        let untouched = ALL_SCOPES
            .iter()
            .all(|s| self.scopes.iter().any(|c| c == s));
        self.scopes.retain(|s| scopes.contains(s));
        if untouched && scopes.iter().any(|s| s == SPAWN_SCOPE) {
            self.scopes.push(SPAWN_SCOPE.into());
        }
        self.token = grant["token_id"].as_str().map(String::from);
        if let Some(l) = strings("actions") {
            self.actions = Some(match self.actions.take() {
                Some(prev) => prev.into_iter().filter(|a| l.contains(a)).collect(),
                None => l,
            });
        }
        for (slot, key) in [
            (&mut self.sessions, "sessions"),
            (&mut self.panes, "panes"),
            (&mut self.hosts, "hosts"),
            (&mut self.kube_contexts, "kube_contexts"),
            (&mut self.families, "families"),
        ] {
            if let Some(list) = strings(key) {
                Caller::narrow(slot, list);
            }
        }
    }

    fn denied(method: &str) -> ErrorBody {
        err(
            "denied",
            format!("This connection can't use {method} outside its permitted targets"),
        )
    }

    /// The way to ask, said only to a caller that may use it (`approval.request`): a limited
    /// agent cannot ask, so it is told only of the grant.
    fn approval_hint(&self) -> &'static str {
        if self.allows_action("approval.request") {
            "approve this one call (approval.request) or "
        } else {
            ""
        }
    }

    /// CONN-012: the grant does not name this host or context. Typed so a client can ask a person
    /// for exactly that target (`approval.request` with the same action and params).
    fn missing_target(&self, method: &str, kind: Kind, target: Option<&str>) -> ErrorBody {
        let (what, list) = match kind {
            Kube => ("kube context", &self.kube_contexts),
            _ => ("host", &self.hosts),
        };
        err(
            "missing_scope",
            format!(
                "{method}: this grant does not include {what} {}; it reaches {:?}. A person can {}issue a grant that names it",
                target.unwrap_or("(none given)"),
                list.as_deref().unwrap_or(&[]),
                self.approval_hint()
            ),
        )
    }

    /// CONN-012: a grant with a family list may only run the actions of those families on a host
    /// or Kubernetes context. One with no list is every family (older grants).
    fn family_check(&self, method: &str) -> Result<(), ErrorBody> {
        let Some(families) = &self.families else {
            return Ok(());
        };
        let targets_remote =
            schema(method).is_some_and(|d| d.iter().any(|(_, k)| matches!(k, Host | Kube)));
        if !targets_remote || OPEN.contains(&method) {
            return Ok(());
        }
        let held = |f: &str| families.iter().any(|x| x == f);
        let ok = match crate::policy::family_of(method) {
            Some(f) => held(f),
            None => {
                crate::policy::is_family_status(method) && families.iter().any(|f| f != "protected")
            }
        };
        if ok {
            return Ok(());
        }
        let needs = crate::policy::family_of(method)
            .unwrap_or("a grant with no family list (it is not a family action)");
        Err(err(
            "missing_scope",
            format!(
                "{method}: this grant's families are {families:?}; it needs {needs}. A person can {}issue a grant with that family",
                self.approval_hint()
            ),
        ))
    }

    /// Scope and target check for `method` with `params` (already known to exist as `scope`).
    pub fn authorize(&self, method: &str, scope: &str, params: &Value) -> Result<(), ErrorBody> {
        self.require_action(method)?;
        if !self.has(scope) {
            return Err(err("denied", format!("{method} needs scope {scope}")));
        }
        self.family_check(method)?;
        if !self.restricted() || OPEN.contains(&method) {
            return Ok(());
        }
        let Some(declared) = schema(method) else {
            return Err(Self::denied(method));
        };
        if widening(method).iter().any(|k| params[*k] == true) || BEYOND_TARGET.contains(&method) {
            return Err(Self::denied(method));
        }
        for (key, kind) in declared {
            let list = match kind {
                Session => &self.sessions,
                Pane => &self.panes,
                Host => &self.hosts,
                Kube => &self.kube_contexts,
            };
            let ok = matches!((list, params[*key].as_str()), (Some(l), Some(v)) if l.iter().any(|a| a == v));
            if !ok {
                if matches!(kind, Host | Kube) {
                    return Err(self.missing_target(method, *kind, params[*key].as_str()));
                }
                return Err(Self::denied(method));
            }
        }
        Ok(())
    }
}

thread_local! {
    static CALLER: RefCell<Option<Caller>> = const { RefCell::new(None) };
    static IMPLIED: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` where a grant's action allowlist also admits `method`: the one step an authorized
/// action takes on the caller's behalf (`gate.run` starting the command its gate stored). Scope,
/// targets and the grant that owns the work still apply; only the allowlist is lifted, for that
/// one action name and only inside `f`. Never for a command the caller itself chose.
pub fn with_implied_step<T>(method: &'static str, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<&'static str>);
    impl Drop for Reset {
        fn drop(&mut self) {
            IMPLIED.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(IMPLIED.with(|c| c.replace(Some(method))));
    f()
}

fn implied(method: &str) -> bool {
    IMPLIED.with(|c| c.get()) == Some(method)
}

/// Runs `f` as `caller`; restores the previous ambient caller afterwards.
pub fn with_caller<T>(caller: Option<Caller>, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Caller>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CALLER.with(|c| *c.borrow_mut() = self.0.take());
        }
    }
    let _reset = Reset(CALLER.with(|c| std::mem::replace(&mut *c.borrow_mut(), caller)));
    // A lifted step belongs to the caller that asked for it: a nested call as another caller
    // (or as the embedding application) never inherits it. Restored when `f` returns.
    with_implied_cleared(f)
}

fn with_implied_cleared<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(Option<&'static str>);
    impl Drop for Reset {
        fn drop(&mut self) {
            IMPLIED.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(IMPLIED.with(|c| c.replace(None)));
    f()
}

/// The caller of the request on this thread: `None` for an in-process call.
pub fn ambient() -> Option<Caller> {
    CALLER.with(|c| c.borrow().clone())
}

/// The ambient caller, or the embedding application for an in-process call.
pub fn current() -> Caller {
    ambient().unwrap_or_else(Caller::embedded)
}

/// Runs `f` as the embedding application, outside whatever caller is ambient. This is the only way
/// to drop a caller's restrictions, so each use is a reviewed decision (`tests/authz.rs` lists the
/// files allowed to use it): the runtime acting for itself on a step the caller's own authorized
/// request implies, never to run something the caller asked for.
pub fn as_embedding<T>(f: impl FnOnce() -> T) -> T {
    with_caller(None, f)
}

impl Caller {
    /// The identity under which one approved call runs: only the scope that action needs, and,
    /// when the action names targets, only the targets the person approved. No other scope or
    /// target, so work the action starts cannot reach beyond it, and it lasts no longer than the
    /// grant `requester` holds.
    pub(crate) fn approved(
        requester: &Caller,
        action: &str,
        scope: &str,
        params: &Value,
    ) -> Caller {
        let (mut sessions, mut panes, mut hosts, mut kube_contexts) = (None, None, None, None);
        for (param, kind) in target_params(action) {
            let v = params[param]
                .as_str()
                .map(|s| vec![s.to_string()])
                .unwrap_or_default();
            let slot = match kind {
                "session" => &mut sessions,
                "pane" => &mut panes,
                "kube_context" => &mut kube_contexts,
                _ => &mut hosts,
            };
            slot.get_or_insert_with(Vec::new).extend(v);
        }
        Caller {
            trust: Trust::Managed,
            scopes: vec![scope.to_string()],
            sessions,
            panes,
            hosts,
            kube_contexts,
            families: None,
            actions: None,
            token: None,
            approved_for: requester.grant().map(String::from),
            remote_grant: None,
        }
    }
}

/// Runs the pane steps (make it, focus it) of an action that opens a pane. A person's approval of
/// that action covers them, though the approved call names only its own targets; the scope and the
/// grant the work belongs to still apply. Every other caller is held to its own limits.
pub(crate) fn as_pane_opener<T>(f: impl FnOnce() -> T) -> T {
    let caller = current();
    if caller.approved_for.is_none() {
        return f();
    }
    let opener = Caller {
        sessions: None,
        panes: None,
        hosts: None,
        kube_contexts: None,
        ..caller
    };
    with_caller(Some(opener), f)
}

/// Actions that change a key binding. A binding runs with the window's own authority when its key is
/// pressed, so only a person (no token: the window, or the command line from a terminal) sets one
/// up. A token, even one with `control`, could otherwise run actions its own limits forbid. The gate
/// refuses them, so a bridged or stored call is refused too.
const KEY_CHANGES: &[&str] = &["keys.bind", "keys.unbind", "keys.reset", "keys.preset"];

/// The one predicate for "acts with the person's own authority": the embedding app, or a
/// connection holding every scope with no target or action limit and no grant (the window or the
/// CLI). MCP (a profile), plugins, grants and pane tokens do not. An approved call
/// ([`Caller::approved`]) does not either: the person decided that one call, with one scope and
/// the approved targets, which is not a standing authority for what else the caller asks. Every
/// place that treats a caller as "the person" (restore offers, remote limits, the host-wide
/// checks) asks this, never `unlimited()` directly.
pub(crate) fn acts_for_person(caller: &Caller) -> bool {
    caller.unlimited()
}

/// A personal note is local by default. Sharing it through an explicit pane-targeted grant
/// requires both the action and that pane, in addition to the normal target and scope gate.
pub(crate) fn objective_allowed(method: &str, pane: &str) -> bool {
    let caller = current();
    caller.remote_grant.is_none()
        && (acts_for_person(&caller)
            || (caller
                .actions
                .as_ref()
                .is_some_and(|actions| actions.iter().any(|s| s == method))
                && caller
                    .panes
                    .as_ref()
                    .is_some_and(|panes| panes.iter().any(|p| p == pane))))
}

/// Whether `method` is refused to `caller` whatever it names, because only a person may do it.
pub(crate) fn person_only(caller: &Caller, method: &str) -> bool {
    caller.is_grant() && KEY_CHANGES.contains(&method)
}

impl Runtime {
    /// Scope of an action, including application and active plugin actions.
    pub(crate) fn action_scope(&self, method: &str) -> Option<String> {
        crate::runtime::spec_of(method)
            .map(|a| a.scope.to_string())
            .or_else(|| {
                self.extension_action(method)
                    .map(|a| a.spec.scope.to_string())
            })
            .or_else(|| {
                self.packs
                    .action_scope(self, &crate::access::current(), method)
            })
    }

    /// The policy of any action this runtime serves: built-in, application extension or plugin.
    /// `None` for an unknown action and for a built-in without a declared effect (denied).
    pub fn policy_of(&self, method: &str) -> Option<crate::policy::Policy> {
        if let Some(spec) = crate::runtime::spec_of(method) {
            return crate::policy::of(spec);
        }
        if let Some(a) = self.extension_action(method) {
            return Some(crate::policy::Policy::dynamic(a.spec.scope));
        }
        let scope = self
            .packs
            .action_scope(self, &crate::access::current(), method)?;
        crate::policy::static_scope(&scope).map(crate::policy::Policy::dynamic)
    }

    /// The gate: unknown actions, unclassified actions, scopes, then targets. Pure: it changes
    /// nothing, so it runs before any effect and may run again in a nested call.
    pub fn gate(&self, caller: &Caller, method: &str, params: &Value) -> Result<(), ErrorBody> {
        let Some(scope) = self.action_scope(method) else {
            return Err(err("unknown_method", format!("no action {method}")));
        };
        if self.policy_of(method).is_none() {
            return Err(err(
                "denied",
                format!("{method}: no authorization policy is declared; denied by default"),
            ));
        }
        // A grant's allowlist comes first: the spawn gates below can only allow what it names.
        caller.require_action(method)?;
        if crate::profiles::programs_withheld(caller, method, params) {
            return Err(err(
                "denied",
                format!(
                    "{method}: this grant may start a registered agent kind by name, not a program of its own (argv or command); that needs a person or a grant that names the action pane.new"
                ),
            ));
        }
        if person_only(caller, method) {
            return Err(err(
                "denied",
                "key bindings run with your own authority when you press the key, so they can only be changed by you, not by a token or an agent: change them in the Seyal window, or run seyalctl from a terminal outside Seyal",
            ));
        }
        // The caller names a history item, not pane/session IDs it can substitute.
        // These handlers resolve every closed target and filter or refuse it before any effect.
        if matches!(
            method,
            "closed.list" | "closed.reopen" | "closed.reopen_last"
        ) {
            return if caller.has(&scope) {
                Ok(())
            } else {
                Err(err("denied", format!("{method} needs scope {scope}")))
            };
        }
        if let Some(denied) = self.route_input_gate(caller, method, params) {
            return Err(denied);
        }
        if let Some(decision) = self.pane_spawn_gate(caller, method, params) {
            return decision;
        }
        // A pane's own agent may start and look after agents below it (`agents::spawn`).
        if caller.restricted()
            && let Some(decision) = self.spawn_gate(caller, method, params)
        {
            return decision;
        }
        // A pane's agent may use browsers its own panes opened (the handler checks ownership
        // against the ambient caller and hides every other browser). Closing is `task` scope, but
        // a pane agent may end what it started itself, as with its own child agents.
        if method.starts_with("browser.") && caller.panes.as_ref().is_some_and(|p| !p.is_empty()) {
            let needed = if method == "browser.close" {
                "input"
            } else {
                scope.as_str()
            };
            return if caller.has(needed) {
                Ok(())
            } else {
                Err(err("denied", format!("{method} needs scope {needed}")))
            };
        }
        // A forward is targeted by the host it belongs to, not by what the caller says (HNC-08).
        if method == "forward.close" && caller.restricted() {
            let host = params["forward_id"].as_str().and_then(|id| {
                self.rx()
                    .fwd
                    .locked()
                    .items
                    .iter()
                    .find(|x| x.id == id)
                    .map(|x| x.host_id.clone())
            });
            let mut resolved = params.clone();
            resolved["host_id"] = host.map_or(Value::Null, Value::String);
            return caller.authorize(method, &scope, &resolved);
        }
        caller.authorize(method, &scope, params)
    }
}

/// The declared target parameters of `method` as `(param, kind)` pairs, empty when none.
pub fn target_params(method: &str) -> Vec<(&'static str, &'static str)> {
    schema(method)
        .unwrap_or(&[])
        .iter()
        .map(|(k, kind)| {
            (
                *k,
                match kind {
                    Session => "session",
                    Pane => "pane",
                    Host => "host",
                    Kube => "kube_context",
                },
            )
        })
        .collect()
}

/// How the gate treats `method` for a target-restricted caller: `open`, `targeted` or `untargeted`.
pub fn target_class(method: &str) -> &'static str {
    if OPEN.contains(&method) {
        "open"
    } else if has_target_schema(method) {
        "targeted"
    } else {
        "untargeted"
    }
}

/// What the service enforces against which kind of peer, stated so no client has to guess (F08).
/// Reported by `core.info`. Nothing here claims more than the operating system provides: a process
/// of the same user is not isolated from the service, whatever scopes its connection narrowed to.
pub fn isolation_status() -> Value {
    serde_json::json!({
        "cross_uid": {"status": "enforced", "by": "owner-only socket in a directory the user owns, and the peer uid must equal the service uid (SO_PEERCRED / getpeereid)"},
        "same_uid": {"status": "not_isolated", "note": "any process of this user can connect and holds every scope until it narrows itself; token scopes and targets limit well-behaved clients, not a hostile same-user process"},
        "managed_callers": "same_uid_not_isolated",
        "os_isolated_callers": "unsupported",
        "trust_classes": ["embedded", "managed", "os_isolated"],
    })
}

/// The clock for a `*.tick` action. The daemon's own clock for everyone; a `now_ms` is accepted
/// only from the in-process embedding application (tests and the user's own app) and refused
/// from any other caller, since a supplied time could fire approved work early, expire it, or
/// step over quiet hours.
pub(crate) fn tick_clock(p: &serde_json::Value) -> Result<u64, crate::proto::ErrorBody> {
    match p.get("now_ms") {
        None | Some(serde_json::Value::Null) => Ok(crate::platform::now_ms()),
        Some(v) if current().trust == Trust::Embedded => v.as_u64().ok_or_else(|| {
            crate::runtime::err("invalid_params", "now_ms must be a non-negative integer")
        }),
        Some(_) => Err(crate::runtime::err(
            "invalid_params",
            "now_ms is not accepted: the clock is the daemon's own (only the embedding application may set it)",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_lifted_step_is_not_inherited_by_a_nested_call_as_another_caller() {
        with_implied_step("job.start", || {
            assert!(implied("job.start"));
            with_caller(None, || assert!(!implied("job.start")));
            with_caller(Some(Caller::full()), || assert!(!implied("job.start")));
            assert!(implied("job.start"), "restored for the rest of the step");
        });
        assert!(!implied("job.start"));
    }

    #[test]
    fn an_approved_identity_holds_one_scope_and_only_the_approved_targets() {
        let mut asker = Caller::full();
        asker.token = Some("t7".into());
        let c = Caller::approved(
            &asker,
            "session.close",
            "control",
            &json!({"session": "s1", "pane": "p9"}),
        );
        assert_eq!(c.scopes, ["control"]);
        assert_eq!(c.sessions, Some(vec!["s1".to_string()]));
        // `pane` is not a declared target of session.close: it grants nothing.
        assert_eq!((&c.panes, &c.hosts), (&None, &None));
        assert_eq!(c.trust, Trust::Managed);
        // It lives as long as the asker's grant without being held to that token's own limits, and
        // so does an approval asked for from inside an approved call.
        assert_eq!((c.token.as_deref(), c.grant()), (None, Some("t7")));
        let again = Caller::approved(&c, "work.create", "control", &json!({}));
        assert_eq!(again.grant(), Some("t7"));
        // A targeted action whose target is missing from the params reaches nothing.
        let none = Caller::approved(&Caller::full(), "session.close", "control", &json!({}));
        assert_eq!(none.sessions, Some(vec![]));
        // An untargeted action keeps no target limit (the gate denies it to restricted callers).
        let free = Caller::approved(&Caller::full(), "work.create", "control", &json!({}));
        assert_eq!(free.grant(), None);
        assert!(!free.restricted());
        // FXR-08: an approved call is one decision, not the person's standing authority.
        assert!(acts_for_person(&Caller::full()));
        assert!(acts_for_person(&Caller::embedded()));
        assert!(!acts_for_person(&free));
        let mut granted = Caller::full();
        granted.token = Some("t1".into());
        assert!(!acts_for_person(&granted));
    }

    #[test]
    fn forward_close_is_targeted_by_the_forwards_own_host() {
        // HNC-08: a host-limited caller closes only forwards of its hosts, whatever host_id it names.
        let rt = Runtime::new();
        for (id, host) in [("f1", "h1"), ("f2", "h2")] {
            rt.rx()
                .fwd
                .locked()
                .items
                .push(crate::remote::forward::Fwd {
                    id: id.into(),
                    host_id: host.into(),
                    kind: "local",
                    spec: String::new(),
                    listen: String::new(),
                    target: String::new(),
                    exposed: false,
                    created: std::time::Instant::now(),
                    socket: None,
                    rule_id: None,
                    opened_by: "person".into(),
                });
        }
        let mut c = Caller::full();
        c.hosts = Some(vec!["h1".into()]);
        assert!(
            rt.gate(&c, "forward.close", &json!({"forward_id": "f1"}))
                .is_ok()
        );
        for p in [
            json!({"forward_id": "f2"}),
            json!({"forward_id": "f2", "host_id": "h1"}),
            json!({"forward_id": "nope"}),
        ] {
            // CONN-012: a host the grant does not name is the typed `missing_scope`.
            assert_eq!(
                rt.gate(&c, "forward.close", &p).unwrap_err().code,
                "missing_scope"
            );
        }
        assert!(
            rt.gate(
                &Caller::full(),
                "forward.close",
                &json!({"forward_id": "f2"})
            )
            .is_ok()
        );
    }

    #[test]
    fn core_health_gives_a_restricted_caller_no_panic_text() {
        // HND-01
        let rt = Runtime::new();
        crate::runtime::state::contain(&rt, "test place", || panic!("private repo text"));
        let person = rt.call("core.health", json!({})).unwrap();
        assert!(person.to_string().contains("private repo text"));
        let mut c = Caller::full();
        c.sessions = Some(vec![]);
        let seen = with_caller(Some(c), || rt.call("core.health", json!({}))).unwrap();
        assert!(!seen.to_string().contains("private repo text"), "{seen}");
        assert_eq!(seen["faults"].as_array().map(Vec::len), Some(1));
    }

    /// Unreleased builds stored `true` for "another machine's grant": one such row must not make
    /// the file it is in unreadable, and what it left behind must not run.
    #[test]
    fn a_stored_caller_that_names_no_grant_loads_and_never_stands() {
        let mut stored = serde_json::to_value(Caller::full()).unwrap();
        assert!(stored.get("remote_grant").is_none());
        let load = |v: &Value| serde_json::from_value::<Caller>(v.clone());
        stored["remote_grant"] = serde_json::json!(true);
        let c = load(&stored).unwrap();
        assert!(c.is_grant());
        assert!(!crate::runtime::Runtime::new().grant_alive(c.grant().unwrap()));
        stored["remote_grant"] = serde_json::json!(false);
        assert_eq!(load(&stored).unwrap(), Caller::full());
        stored["remote_grant"] = serde_json::json!("remote:x");
        assert_eq!(load(&stored).unwrap().grant(), Some("remote:x"));
        stored["remote_grant"] = serde_json::json!(7);
        assert!(load(&stored).is_err());
    }
}
