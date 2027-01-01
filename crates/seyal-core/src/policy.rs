//! The typed authorization registry (F08): what each action *is*, declared once.
//!
//! `ActionSpec` names an action and its scope and parameters; this module adds the rest of the
//! contract the gate and the clients rely on: effect, sensitivity, idempotency, cancellation,
//! target declaration and whether an approval or a schedule may carry the action. The data lives in
//! `policy_table.rs` and `policy_retry.rs`; everything else (the gate, `api.schema`, approvals, schedules, the
//! compatibility snapshot) reads it through [`Policy`], so there is one place to look.
//!
//! Fail closed: an action with no effect row has no policy, and [`Runtime::gate`] denies it (see
//! `access.rs`). Actions registered at run time (application extensions, plugin actions) get
//! [`Policy::dynamic`], which is as conservative as their scope allows and is never delegable.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::LazyLock,
};

use serde::Serialize;

use crate::{access, policy_retry, policy_table, runtime::ActionSpec};

/// Bumped by hand on every security-relevant registry change (an action added, removed or changed
/// in scope, targets, effect, sensitivity, idempotency, cancellation or delegation). A test compares
/// the registry with `tests/fixtures/policy-snapshot.json` and fails on a change that did not bump
/// it, so clients can rely on `api.schema.policy_revision` to detect such changes.
pub const POLICY_REVISION: u32 = 35;

/// What an action does to the world, coarsest first. A caller's scope bounds the effect it may
/// request; the effect also says what an approval or schedule would be authorizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Changes nothing.
    Observe,
    /// Changes runtime, workspace or configuration state.
    Mutate,
    /// Sends bytes, keys or text to a process on a terminal.
    Input,
    /// Starts a process, command, agent, script or remote operation.
    Execute,
    /// Closes, terminates, removes or deletes something.
    Destroy,
    /// Changes who may do what: tokens, secrets, grants, policies, plugins, hooks, trust.
    Authority,
}

impl Effect {
    pub fn name(self) -> &'static str {
        match self {
            Effect::Observe => "observe",
            Effect::Mutate => "mutate",
            Effect::Input => "input",
            Effect::Execute => "execute",
            Effect::Destroy => "destroy",
            Effect::Authority => "authority",
        }
    }
}

/// How much a result or argument can leak.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Normal,
    /// Terminal, job, agent or mail content; may hold anything the user typed or a program printed.
    Content,
    /// Credentials, tokens, secrets.
    Secret,
}

impl Sensitivity {
    pub fn name(self) -> &'static str {
        match self {
            Sensitivity::Normal => "normal",
            Sensitivity::Content => "content",
            Sensitivity::Secret => "secret",
        }
    }
}

/// Whether a retry is safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Idempotency {
    /// Changes nothing.
    Safe,
    /// Sets a state; repeating it leaves the same state and announces nothing, so it may be sent
    /// again after a lost reply. The state is what repeats, not the answer: when the first call did
    /// its work, the second may say there was nothing left to do (`not_found`, `conflict`).
    Repeatable,
    /// Each call may repeat its effect: a client must not retry it blindly after an uncertain outcome.
    Once,
}

impl Idempotency {
    pub fn name(self) -> &'static str {
        match self {
            Idempotency::Safe => "safe",
            Idempotency::Repeatable => "repeatable",
            Idempotency::Once => "once",
        }
    }
}

/// How an admitted call ends early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cancellation {
    /// Runs to completion once admitted.
    None,
    /// The call, its wait or the delivery it arranges ends at its own time limit parameter.
    Deadline,
    /// Leaves work running that a named later action stops (`policy_retry::STOPPED_BY`).
    Cancellable,
}

impl Cancellation {
    pub fn name(self) -> &'static str {
        match self {
            Cancellation::None => "none",
            Cancellation::Deadline => "deadline",
            Cancellation::Cancellable => "cancellable",
        }
    }
}

/// The complete authorization contract of one action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub scope: &'static str,
    pub effect: Effect,
    pub sensitivity: Sensitivity,
    pub idempotency: Idempotency,
    pub cancellation: Cancellation,
    /// `open`, `targeted` or `untargeted` (see `access::target_class`).
    pub target_class: &'static str,
    /// May one person's approval (`approval.run`) carry it.
    pub approvable: bool,
    /// May a schedule, subscription or flow run it unattended.
    pub schedulable: bool,
    /// Registered at run time: not part of the checked-in registry.
    pub dynamic: bool,
}

/// Approval and schedule rules, in one place: admin and approve actions, the approval actions
/// themselves, and anything that schedules or scripts other actions can never be delegated.
fn delegation(name: &str, scope: &str, effect: Effect) -> (bool, bool) {
    // An action that changes who may do what (tokens, grants, plugins, trust) is never carried by
    // one approval or run unattended, whatever its scope.
    let privileged = matches!(scope, "admin" | "approve") || effect == Effect::Authority;
    // Reviewed exception: `secret.job` takes stored secrets by name only (never values) and its
    // schedule needs its own approval bound to the exact action and params digest.
    let brokered = name == "secret.job";
    // These actions belong to the connection that opened the transfer or proved the local
    // process peer: a later approval or schedule has no such connection, so it can carry neither.
    let owned_by_connection = matches!(
        name,
        "bulk.transfer" | "agent.screen_reply_challenge" | "agent.handover.preview"
    );
    // Recovery consumes a single-writer claim before launching the next adapter or PTY.
    // Neither a schedule nor a delegated approval may exercise the owner's claim.
    let owner_recovery = matches!(name, "run.takeover" | "run.resume");
    let special_dispatch = matches!(
        name,
        "remote.open_session" | "remote.open_typed" | "remote.reopen_session" | "connections.show"
    );
    // Opens a pane for a person to type a password in: nobody would be there for a schedule.
    let person_present = name == "host.install_key";
    let personal_history = matches!(name, "edit.history" | "edit.undo" | "edit.redo");
    // The newest closed item can change before redemption, so approval must name a single item.
    // Either reopen can connect to a host, which needs the person to be present.
    let reopen = matches!(name, "closed.reopen" | "closed.reopen_last");
    // Workflow requests can carry private prompt answers and must never be stored in
    // a generic approval, schedule, or subscription. An explicitly approved save carries
    // only its definition, which is what the person sees and approves.
    let workflow = name.starts_with("workflow.");
    let approvable = !privileged
        && (!workflow || name == "workflow.save")
        && !name.starts_with("approval.")
        && !owned_by_connection
        && !special_dispatch
        && !owner_recovery
        && !personal_history
        && name != "closed.reopen_last";
    let schedulable = (!privileged || brokered)
        && !workflow
        && !name.starts_with("schedule.")
        && !name.starts_with("script.")
        && !name.starts_with("flow.")
        && !owned_by_connection
        && !special_dispatch
        && !owner_recovery
        && !personal_history
        && !reopen
        && !person_present
        && name != "core.stop";
    (approvable, schedulable)
}

impl Policy {
    /// The policy of an action registered at run time: effect bounded by scope, content-sensitive,
    /// not retryable, not delegable to an approval. Callers still pass the ordinary scope and
    /// target gate (an untargeted action is denied to a target-restricted caller).
    pub fn dynamic(scope: &'static str) -> Policy {
        // A plugin action runs the plugin's own program and an extension action is application
        // code: whatever the declared scope, treat it as executing, not retryable, not delegable.
        Policy {
            scope,
            effect: Effect::Execute,
            sensitivity: Sensitivity::Content,
            idempotency: Idempotency::Once,
            cancellation: Cancellation::None,
            target_class: "untargeted",
            approvable: false,
            schedulable: false,
            dynamic: true,
        }
    }

    /// Short stable line per action for the compatibility snapshot.
    pub fn digest(&self, name: &str) -> String {
        let targets: Vec<String> = access::target_params(name)
            .into_iter()
            .map(|(p, k)| format!("{p}:{k}"))
            .collect();
        format!(
            "scope={} effect={} sens={} idem={} cancel={} class={} targets=[{}] approvable={} schedulable={} family={}",
            self.scope,
            self.effect.name(),
            self.sensitivity.name(),
            self.idempotency.name(),
            self.cancellation.name(),
            self.target_class,
            targets.join(","),
            self.approvable,
            self.schedulable,
            family_of(name).unwrap_or(if is_family_status(name) {
                "status"
            } else {
                "-"
            })
        )
    }
}

struct Declared {
    effect: Effect,
    sensitivity: Sensitivity,
    idempotency: Idempotency,
    cancellation: Cancellation,
}

fn invert<T: Copy>(table: &[(T, &[&'static str])]) -> HashMap<&'static str, T> {
    let mut m = HashMap::new();
    for (v, names) in table {
        for n in *names {
            m.insert(*n, *v);
        }
    }
    m
}

static DECLARED: LazyLock<HashMap<&'static str, Declared>> = LazyLock::new(|| {
    let sens = invert(policy_table::SENSITIVITY);
    let idem = invert(policy_retry::IDEMPOTENCY);
    let mut canc = HashMap::new();
    canc.extend(
        policy_retry::DEADLINE
            .iter()
            .map(|n| (*n, Cancellation::Deadline)),
    );
    for (_, started) in policy_retry::STOPPED_BY {
        canc.extend(started.iter().map(|n| (*n, Cancellation::Cancellable)));
    }
    invert(policy_table::EFFECTS)
        .into_iter()
        .map(|(name, effect)| {
            (
                name,
                Declared {
                    effect,
                    sensitivity: sens.get(name).copied().unwrap_or(Sensitivity::Normal),
                    idempotency: idem.get(name).copied().unwrap_or(Idempotency::Once),
                    cancellation: canc.get(name).copied().unwrap_or(Cancellation::None),
                },
            )
        })
        .collect()
});

/// The policy of a built-in action, `None` when it has no effect row (and so is denied).
pub fn of(spec: &ActionSpec) -> Option<Policy> {
    let d = DECLARED.get(spec.name)?;
    let (approvable, schedulable) = delegation(spec.name, spec.scope, d.effect);
    Some(Policy {
        scope: spec.scope,
        effect: d.effect,
        sensitivity: d.sensitivity,
        idempotency: d.idempotency,
        cancellation: d.cancellation,
        target_class: access::target_class(spec.name),
        approvable,
        schedulable,
        dynamic: false,
    })
}

/// Policy of a built-in action by name.
pub fn of_name(name: &str) -> Option<Policy> {
    crate::runtime::ACTIONS
        .iter()
        .find(|a| a.name == name)
        .and_then(of)
}

/// A scope string as the `'static` registry value, `None` when it is not a scope.
pub fn static_scope(scope: &str) -> Option<&'static str> {
    access::ALL_SCOPES
        .iter()
        .chain([&access::SPAWN_SCOPE])
        .find(|s| **s == scope)
        .copied()
}

/// Parameter names that name a session, pane or host, whatever the action. An action that takes one
/// must declare it in its target schema, or be untargeted (denied to every target-restricted caller).
const TARGET_NAMES: &[&str] = &[
    "session", "pane", "host", "host_id", "from", "other", "with", "source",
];

/// A second target parameter an action checks inside its handler instead of in the schema (the
/// parameter is optional, which the schema cannot express). Reviewed, each with its test.
const CHECKED_IN_HANDLER: &[(&str, &str)] = &[("history.restore", "from")];

/// Parameters that share a target's name but are plain data: `host.edit`'s `host` is the profile's
/// hostname field (the target is `host_id`). Reviewed exceptions, each with its reason.
const NOT_TARGETS: &[(&str, &str)] = &[("host.edit", "host")];

/// Authority-effect actions that need less than admin or approve, with the reason each is as it is
/// (reviewed once; a new entry needs the same). No profile resolves to an Authority action, so none
/// of these reaches a granted adapter.
const AUTHORITY_BELOW_APPROVE: &[(&str, &str)] = &[
    ("core.restrict", "only narrows the caller's own connection"),
    (
        "core.auth",
        "presents a token; only narrows, and a pane cap holds",
    ),
    (
        "approval.request",
        "asks a person; nothing runs until the person approves",
    ),
    (
        "plugin.stage",
        "stages files; activation is a person's approved request",
    ),
    ("plugin.install", "installs under an approved request"),
    (
        "plugin.link",
        "pins a folder; activation is a person's approved request",
    ),
    ("plugin.unlink", "removes a link, giving up authority"),
    (
        "plugin.activate",
        "needs the person's approved request showing every entry",
    ),
    ("plugin.disable", "removes authority"),
    ("market.install", "installs under an approved request"),
    (
        "agent.mail_policy",
        "sets mail wake mode between agents of one person",
    ),
    (
        "agent.mail_grant",
        "lets one agent mail another; bounded by the same person's agents",
    ),
    (
        "secret.job",
        "takes stored secrets by name only, bound to an approval digest",
    ),
];

/// Targeted actions with a tab, direction or others parameter that reach only the pane they name.
///
/// The `kube.*` pane actions take a `tab` flag that only chooses where the one new pane they
/// create is placed (a new tab or beside the anchor); they change no existing pane, tab or focus,
/// and the context they act on is the declared target.
const REACHES_ONLY_TARGET: &[&str] = &[
    "kube.open_pane",
    "kube.exec_pane",
    "kube.logs_pane",
    "kube.port_forward",
];

/// A parameter that bounds how long a call or its wait takes.
fn is_time_limit(param: &str) -> bool {
    param == "wait_ms" || param.ends_with("timeout_ms") || param.ends_with("timeout_secs")
}

static IDEMPOTENCY_LISTED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    policy_retry::IDEMPOTENCY
        .iter()
        .flat_map(|(_, n)| n.iter().copied())
        .collect()
});

static CANCELLATION_LISTED: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| cancellation_rows().into_iter().collect());

fn cancellation_rows() -> Vec<&'static str> {
    policy_retry::STOPPED_BY
        .iter()
        .flat_map(|(_, n)| n.iter())
        .chain(policy_retry::DEADLINE)
        .chain(policy_retry::RUNS_TO_END)
        .copied()
        .collect()
}

/// Everything wrong with the registry; empty when it is consistent. Run by CI (`tests/authz.rs`)
/// and at the first `Runtime::new`, which refuses to start on a non-empty result.
pub fn problems(specs: &[ActionSpec]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for s in specs {
        *seen.entry(s.name).or_default() += 1;
    }
    for (n, c) in &seen {
        if *c > 1 {
            out.push(format!("{n}: registered {c} times"));
        }
    }
    for s in specs {
        let n = s.name;
        if static_scope(s.scope).is_none() {
            out.push(format!("{n}: unknown scope {:?}", s.scope));
        }
        if s.description.trim().is_empty() {
            out.push(format!("{n}: no description"));
        }
        if s.params.trim().is_empty() {
            out.push(format!("{n}: no parameter schema"));
        }
        let open = access::OPEN.contains(&n);
        let listed = [
            open,
            access::has_target_schema(n),
            crate::untargeted::UNTARGETED.contains(&n),
        ];
        if listed.iter().filter(|b| **b).count() != 1 {
            out.push(format!(
                "{n}: must be exactly one of open, targeted, untargeted (is {listed:?})"
            ));
        }
        if !IDEMPOTENCY_LISTED.contains(n) {
            out.push(format!("{n}: no idempotency declared in policy_retry.rs"));
        }
        let Some(p) = of(s) else {
            out.push(format!("{n}: no effect declared in policy_table.rs"));
            continue;
        };
        match (s.scope, p.effect) {
            ("read", Effect::Observe) => {}
            ("read", _) if open => {}
            ("read", e) => out.push(format!(
                "{n}: scope read cannot carry the {} effect",
                e.name()
            )),
            (_, Effect::Observe) => {} // reading something only a higher scope may see
            _ => {}
        }
        let once = p.effect == Effect::Observe && p.idempotency == Idempotency::Once;
        if once != policy_retry::OBSERVES_ONCE.contains(&n)
            || (p.effect == Effect::Observe && p.idempotency == Idempotency::Repeatable)
        {
            out.push(format!(
                "{n}: an observation is idempotency safe, or once with its reason in OBSERVES_ONCE"
            ));
        }
        if p.effect != Effect::Observe && p.idempotency == Idempotency::Safe {
            out.push(format!("{n}: only an observation may be idempotency safe"));
        }
        if p.effect != Effect::Observe && !CANCELLATION_LISTED.contains(n) {
            out.push(format!("{n}: no cancellation declared in policy_retry.rs"));
        }
        let limited = crate::schema::parse(s.params)
            .iter()
            .any(|a| is_time_limit(&a.name));
        if limited
            && p.cancellation == Cancellation::None
            && !policy_retry::STORED_LIMIT.contains(&n)
        {
            out.push(format!(
                "{n}: takes a time limit but declares no deadline or stop action"
            ));
        }
        if !limited && p.cancellation == Cancellation::Deadline {
            out.push(format!("{n}: declares a deadline but takes no time limit"));
        }
        if p.effect == Effect::Authority
            && !matches!(s.scope, "admin" | "approve")
            && !AUTHORITY_BELOW_APPROVE.iter().any(|(a, _)| *a == n)
        {
            out.push(format!(
                "{n}: changes who may do what but needs only scope {}; require admin or approve, or review it into AUTHORITY_BELOW_APPROVE",
                s.scope
            ));
        }
        if open && p.effect == Effect::Execute {
            out.push(format!("{n}: an open action cannot execute"));
        }
        let declared: Vec<&str> = access::target_params(n).iter().map(|(p, _)| *p).collect();
        let args = crate::schema::parse(s.params);
        if access::has_target_schema(n) {
            for a in &args {
                if TARGET_NAMES.contains(&a.name.as_str())
                    && !declared.contains(&a.name.as_str())
                    && !NOT_TARGETS.contains(&(n, a.name.as_str()))
                    && !CHECKED_IN_HANDLER.contains(&(n, a.name.as_str()))
                {
                    out.push(format!(
                        "{n}: parameter {} names a target but is not in the declared target schema {declared:?}",
                        a.name
                    ));
                }
            }
        }
        // An effect beyond the declared target: a targeted action that takes another tab or
        // "others" acts on more than the pane it names.
        if access::has_target_schema(n)
            && args
                .iter()
                .any(|a| matches!(a.name.as_str(), "tab" | "others" | "all_but"))
            && !access::BEYOND_TARGET.contains(&n)
            && !REACHES_ONLY_TARGET.contains(&n)
        {
            out.push(format!(
                "{n}: takes a tab or others but is neither in access::BEYOND_TARGET nor reviewed in REACHES_ONLY_TARGET"
            ));
        }
        for d in &declared {
            if !args.iter().any(|a| a.name == *d) {
                out.push(format!(
                    "{n}: declared target {d} is not a parameter of the action"
                ));
            }
        }
    }
    let known: HashSet<&str> = specs.iter().map(|s| s.name).collect();
    let tables: [(&str, Vec<&str>); 7] = [
        (
            "effect",
            policy_table::EFFECTS
                .iter()
                .flat_map(|(_, n)| n.iter().copied())
                .collect(),
        ),
        (
            "sensitivity",
            policy_table::SENSITIVITY
                .iter()
                .flat_map(|(_, n)| n.iter().copied())
                .collect(),
        ),
        (
            "idempotency",
            policy_retry::IDEMPOTENCY
                .iter()
                .flat_map(|(_, n)| n.iter().copied())
                .collect(),
        ),
        ("cancellation", cancellation_rows()),
        (
            "stop action",
            policy_retry::STOPPED_BY.iter().map(|(s, _)| *s).collect(),
        ),
        ("stored limit", policy_retry::STORED_LIMIT.to_vec()),
        ("once observation", policy_retry::OBSERVES_ONCE.to_vec()),
    ];
    for (table, names) in tables {
        let mut once = HashSet::new();
        for n in names {
            if !known.contains(n) {
                out.push(format!(
                    "{n}: {table} row for an action that is not registered"
                ));
            }
            if !once.insert(n) {
                out.push(format!("{n}: listed twice in the {table} table"));
            }
        }
    }
    out
}

/// The registry problems of the built-in actions, computed once.
static REGISTRY_PROBLEMS: LazyLock<Vec<String>> =
    LazyLock::new(|| problems(&crate::runtime::ACTIONS));

/// Panics when the built-in registry is inconsistent: a runtime that cannot say what an action does
/// must not serve it. Cheap after the first call.
pub(crate) fn assert_registry_valid() {
    assert!(
        REGISTRY_PROBLEMS.is_empty(),
        "invalid action registry:\n{}",
        REGISTRY_PROBLEMS.join("\n")
    );
}

/// The names a grant's `families` list may hold.
pub const FAMILY_NAMES: &[&str] = policy_table::FAMILY_NAMES;

/// The action family (`exec`, `open_pane`, ...) of an action on a host or context target, if any.
pub fn family_of(method: &str) -> Option<&'static str> {
    policy_table::FAMILIES
        .iter()
        .find(|(_, actions)| actions.contains(&method))
        .map(|(family, _)| *family)
}

/// Whether the action only looks at a target or its connection (any family allows it).
pub fn is_family_status(method: &str) -> bool {
    policy_table::FAMILY_STATUS.contains(&method)
}

/// One line per built-in action: the data a client compares across versions.
pub fn snapshot() -> BTreeMap<String, String> {
    crate::runtime::ACTIONS
        .iter()
        .filter_map(|s| of(s).map(|p| (s.name.to_string(), p.digest(s.name))))
        .collect()
}

/// How a registry change affects an existing client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Compat {
    /// A new action: existing clients never call it, and the gate treats it like any other.
    Added,
    /// An action removed: calls fail `unknown_method`.
    Removed,
    /// Scope, targets, effect, sensitivity, idempotency, cancellation or delegation changed.
    Changed,
}

/// Differences between two snapshots, by action. Every difference is security-relevant and needs a
/// `POLICY_REVISION` bump; `Compat` says whether an existing client keeps working (`Added`) or must
/// re-read the schema (`Removed`, `Changed`).
pub fn diff(
    old: &BTreeMap<String, String>,
    new: &BTreeMap<String, String>,
) -> Vec<(String, Compat)> {
    let mut out = Vec::new();
    for (k, v) in new {
        match old.get(k) {
            None => out.push((k.clone(), Compat::Added)),
            Some(o) if o != v => out.push((k.clone(), Compat::Changed)),
            _ => {}
        }
    }
    for k in old.keys().filter(|k| !new.contains_key(*k)) {
        out.push((k.clone(), Compat::Removed));
    }
    out
}

/// The policy of `name` as a JSON object for `api.schema` and `actions.describe`.
pub fn describe(name: &str, p: &Policy) -> serde_json::Value {
    serde_json::json!({
        "effect": p.effect.name(), "sensitivity": p.sensitivity.name(),
        "idempotency": p.idempotency.name(), "cancellation": p.cancellation.name(),
        "approvable": p.approvable, "schedulable": p.schedulable, "dynamic": p.dynamic,
        "targets": access::target_params(name).iter()
            .map(|(param, kind)| serde_json::json!({"param": param, "kind": kind})).collect::<Vec<_>>(),
    })
}
