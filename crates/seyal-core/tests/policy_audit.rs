//! F08/F09 residual: a mechanical audit of every action's policy row (scope, effect, sensitivity,
//! targets, Authority/Secret results), not a sample.
//!
//! The row of each built-in action is derived from the registry (`policy::of`, the target schema,
//! the parameter schema and the description) and reviewed against rules about what the action can
//! DO: start a process, reach another host, write a file, handle a secret, change who may do what.
//! The capabilities are inferred from the action's own declaration (parameter names and
//! description words), so a new action is caught by its words. A rule that an action breaks needs a
//! reviewed entry below with its reason; an entry that no longer matches is itself a failure, so
//! the lists cannot rot. `SEYAL_POLICY_AUDIT_OUT=<file>` writes the derived table (one TSV row per
//! action) for review.
mod common;

use std::collections::{BTreeMap, BTreeSet};

type Reviewed = &'static [(&'static str, &'static [&'static str])];

use seyal_core::{
    access,
    policy::{self, Effect, Idempotency, Sensitivity},
    runtime::ACTIONS,
    schema,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cap {
    /// Starts a process the caller names (argv, command, exe) or a pane, agent or session process.
    Spawns,
    /// Reaches another host (ssh, a forward, a URL) or the network.
    Remote,
    /// Writes, creates, copies or deletes files.
    Writes,
    /// Takes or returns a credential: token, secret, nonce, password.
    Credential,
    /// Changes who may do what: grants, policies, trust, plugins, hooks.
    Authz,
}

struct Row {
    name: &'static str,
    scope: &'static str,
    effect: Effect,
    sens: Sensitivity,
    idem: Idempotency,
    class: &'static str,
    targets: Vec<(&'static str, &'static str)>,
    approvable: bool,
    schedulable: bool,
    caps: BTreeSet<Cap>,
}

fn words(s: &str) -> BTreeSet<String> {
    s.to_lowercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// Actions that start a process or pane program although their words and parameters do not say so
/// (found by reading the handler): an MCP server, the notification provider, a pager pane.
const SPAWNS_KNOWN: &[&str] = &[
    "tool.discover",
    "notify.test",
    "run.resume",
    "run.changes",
    "run.scan",
    "run.prune",
    "privacy.delete",
    "diff.view",
    "agent.handover",
    "workspace.activate_slot",
    "workflow.resume",
];

fn infer(name: &str, params: &str, description: &str) -> BTreeSet<Cap> {
    let keys: BTreeSet<String> = schema::parse(params).into_iter().map(|a| a.name).collect();
    let has = |ks: &[&str]| ks.iter().any(|k| keys.contains(*k));
    let desc = words(description);
    let d = |ws: &[&str]| ws.iter().any(|w| desc.contains(*w));
    let mut caps = BTreeSet::new();
    if has(&["argv", "command", "exe", "cmd", "shell"])
        || SPAWNS_KNOWN.contains(&name)
        || d(&[
            "run", "runs", "start", "starts", "spawn", "launch", "execute", "executes", "probed",
            "probe", "probes", "ps", "lsof", "ss",
        ])
        || name.ends_with(".exec")
    {
        caps.insert(Cap::Spawns);
    }
    if has(&[
        "host",
        "host_id",
        "hosts",
        "remote_host",
        "forward_id",
        "remote",
    ]) || ["host.", "remote.", "forward."]
        .iter()
        .any(|p| name.starts_with(p))
        || d(&[
            "ssh", "https", "http", "url", "tailnet", "network", "push", "remote",
        ])
    {
        caps.insert(Cap::Remote);
    }
    if has(&["local_path", "dir", "file"])
        || d(&[
            "write",
            "writes",
            "save",
            "saves",
            "store",
            "stores",
            "install",
            "copy",
            "delete",
            "deletes",
            "remove",
            "removes",
            "create",
            "creates",
            "export",
            "overwrites",
        ])
    {
        caps.insert(Cap::Writes);
    }
    if has(&[
        "token",
        "secret",
        "secrets",
        "password",
        "passphrase",
        "nonce",
    ]) || ["secret.", "token."].iter().any(|p| name.starts_with(p))
        || d(&[
            "secret",
            "secrets",
            "credential",
            "credentials",
            "nonce",
            "password",
        ])
    {
        caps.insert(Cap::Credential);
    }
    if [
        "token.",
        "secret.",
        "plugin.",
        "hooks.",
        "approval.",
        "market.",
    ]
    .iter()
    .any(|p| name.starts_with(p))
        || d(&[
            "grant",
            "grants",
            "trust",
            "policy",
            "allowlist",
            "approve",
            "approval",
        ])
    {
        caps.insert(Cap::Authz);
    }
    caps
}

fn rows() -> Vec<Row> {
    ACTIONS
        .iter()
        .map(|a| {
            let p = policy::of(a).unwrap_or_else(|| panic!("{} has no policy", a.name));
            Row {
                name: a.name,
                scope: a.scope,
                effect: p.effect,
                sens: p.sensitivity,
                idem: p.idempotency,
                class: p.target_class,
                targets: access::target_params(a.name),
                approvable: p.approvable,
                schedulable: p.schedulable,
                caps: infer(a.name, a.params, a.description),
            }
        })
        .collect()
}

fn names(table: &[(&'static str, &[&'static str])]) -> BTreeMap<&'static str, &'static str> {
    let mut m = BTreeMap::new();
    for (reason, list) in table {
        for n in *list {
            assert!(m.insert(*n, *reason).is_none(), "{n} listed twice");
        }
    }
    m
}

/// Rule 1. An action that can start a process, reach another host, write a file, take or return a
/// credential or change authorization is not an observation unless it is reviewed here. Every one
/// is a read-scope action; moving it off `read` would break read-only clients, so the owner decides
/// (PR notes) whether any should require `control`. None takes a program from the caller.
const OBSERVE_REVIEWED: Reviewed = &[
    (
        "run names an occupancy. These actions read stored state only. Export returns a redacted value to the caller without writing a file",
        &["run.list", "run.get", "run.export"],
    ),
    (
        "shell selects quoting for a local preview; the handler reads definition and target metadata without launching the shell or contacting a target",
        &["workflow.check"],
    ),
    (
        "run refers to stored run status; the handler filters local records by caller and starts no process",
        &["workflow.runs"],
    ),
    (
        "agent.reply reads only the settled task result under the same exact task-giver authorization as agent.await; run.reply is owner-only and reads one exact successful live or retained turn",
        &["agent.reply", "run.reply"],
    ),
    (
        "agent.guide previews declared launch metadata and worker eligibility without starting a worker or consuming an approval",
        &["agent.guide"],
    ),
    (
        "reads local Git objects using fixed read-only commands against the recorded repository and private refs",
        &["run.changes"],
    ),
    (
        "reads a bound provider session through a fixed owner-configured exporter in a verified local checkout, with a cleaned environment and bounded output and runtime. The provider command can connect using its own sign-in",
        &["thread.transcript"],
    ),
    (
        "panel and activity views read the current state of agents, background jobs and their runs",
        &["panel.state", "activity.state"],
    ),
    (
        "fixed system probe (ps, ss, lsof, tailscale, sandbox-exec); no caller argv, nothing written",
        &[
            "integration.inventory",
            "isolation.capabilities",
            "port.discover",
            "power.report",
            "resource.sessions",
            "host.discover",
            "git.status",
        ],
    ),
    (
        "host.status: probe a saved host over its own ssh connection with a host_id the gate checks as a target; read-only on the remote (host.status also drops the forward records of a connection the OS reports dead: reconciliation with observed state, nothing a caller chose)",
        &["host.status"],
    ),
    (
        "reads inside an authorized root; with host_id (or hosts/forward_id) the read goes through host.api, which the gate checks again as the caller (needs control) and which is untargeted, so a host-restricted caller is denied",
        &[
            "agent.list",
            "files.list",
            "files.preview",
            "files.select",
            "inbox.list",
        ],
    ),
    (
        "kube.pods: one `kubectl get pods` for a context the caller names, only when called, bounded and names only; it touches no saved host (it targets its context, so a grant needs that context and the `kube.read` family) and a protected context needs a protected grant",
        &["kube.pods"],
    ),
    (
        "control scope, not read: reads a file on a host over ssh (no authorized roots exist on a remote), nothing is written there",
        &["remote.read_file"],
    ),
    (
        "publish.status: has no host_id; with verify_remote:true (approve scope) it runs `git ls-remote` against the repository's own remote, a network read; nothing is written",
        &["publish.status"],
    ),
    (
        "update.check: touches no saved host; with a manifest it verifies the signature by starting ssh-keygen on temp files it writes and removes (security/secure.rs); without one it is the design text",
        &["update.check"],
    ),
    (
        "the local record of remote activity (remote/audit.rs): reads remote-activity.jsonl on this computer and contacts nothing; it names hosts, grants and the masked command text, never a credential value; export returns text, writes no file; untargeted, so a host- or pane-limited grant is denied",
        &["activity.remote_export", "activity.remote_list"],
    ),
    (
        "sshkey.list: reads the public key files in remote.ssh_key_dir and asks only local tools (ssh-keygen -l, ssh-keygen -y with its output dropped, ssh-add -l, ssh -G) about them; it contacts no host, opens no private key and writes nothing; untargeted",
        &["sshkey.list"],
    ),
    (
        "sshkey.public_key: reads the .pub file beside a private key sshkey.list lists (one line, at most 16 KiB) and asks ssh-keygen -l for its fingerprint; opens no private key, contacts nothing and writes nothing; untargeted",
        &["sshkey.public_key"],
    ),
    (
        "host.known_hosts_path: runs the local ssh -G for one saved host and returns the first userknownhostsfile path; it contacts no machine (a `Match exec` line in the person's ssh config still runs, as for sshkey.list) and reads no file; limited by the host target",
        &["host.known_hosts_path"],
    ),
    (
        "host.read_address: reads back a line the caller gives; runs no program, reads no file and contacts nothing; it can say which saved host the line names (as host.list could), and refuses a password without repeating it; untargeted",
        &["host.read_address"],
    ),
    (
        "palette.scopes: returns the scope words held in memory from the config file; its description names SSH, but it reaches no host, runs no program, reads no file and changes nothing",
        &["palette.scopes"],
    ),
    (
        "host.typed_list: reads typed-hosts.json on this computer (the user, host, port, jump host and key or config paths of an ssh the person typed); runs no program and contacts nothing; untargeted, so a host- or pane-limited grant is denied",
        &["host.typed_list"],
    ),
    (
        "local records only: names a host, forward or link but contacts nothing",
        &[
            "forward.list",
            "forward.rule_list",
            "host.list",
            "link.validate",
            "receipt.list",
            "session.link_at",
        ],
    ),
    (
        "lists credential names, grants or exported data without a value (token and secret names, redacted export); already Secret, which keeps them out of every profile",
        &["secret.list", "token.list", "privacy.export"],
    ),
    (
        "word match only: the description says what the action does NOT do (never runs, never writes) or names a policy, plugin or approval it merely reports",
        &[
            "agent.blocked",
            "agent.read",
            "alert.config",
            "alert.list",
            "approval.status",
            "attribution.changes",
            "background.detail",
            "capability.list",
            "changes.get",
            "compat.read",
            "dispatch.status",
            "gate.status",
            "layout.template.export",
            "market.list",
            "pane.split_preview",
            "plugin.info",
            "plugin.list",
            "plugin.logs",
            "plugin.resolve_link",
            "repo.identity",
            "schedule.list",
            "script.args",
            "server.modes",
            "tape.parse",
            "task.next",
            "workspace.list",
            "worktree.list",
        ],
    ),
    (
        "agent browser reads: url, title, page events and the accessibility tree of a browser the caller owns (a pane agent sees only its own); nothing is fetched by the read itself, and no file is written",
        &[
            "browser.list",
            "browser.wait",
            "browser.events",
            "browser.snapshot",
        ],
    ),
    (
        "browser.screenshot writes one PNG into the runtime's private browser directory (0700, pruned to the newest 50) and returns its path; the caller names no path",
        &["browser.screenshot"],
    ),
];

/// Rule 2. A mutating, destroying, executing or authority action needs `control` or above unless it
/// is confined to what its lower scope is for: `input` (the terminal view and input of a session or
/// agent the caller may already type into) or `task` (the caller's own jobs, schedules and claims).
const LOW_SCOPE_REVIEWED: Reviewed = &[
    (
        "input scope: only the agent in that session's pane, proven by the pane's own credential, and only the resolved mark of comments review.send gave it; it writes no text and cannot reopen",
        &["review.fixed"],
    ),
    (
        "input scope: this one-use secret challenge is returned only to the directly launched process proven by the local socket peer and records no public state",
        &["agent.screen_reply_challenge"],
    ),
    (
        "input scope: terminal view, selection, copy mode, buffers and recording of a session the caller may type into; clipboard.write, clipboard.request and pane.multi_copy also write the OS clipboard (policy-gated), the one effect outside the session",
        &[
            "session.select",
            "session.select_drag",
            "session.select_end",
            "session.prompt_jump",
            "session.scroll",
            "session.theme",
            "copymode.enter",
            "copymode.move",
            "copymode.select",
            "copymode.swap_ends",
            "copymode.search",
            "copymode.yank",
            "buffer.set",
            "buffer.get",
            "buffer.delete",
            "tape.record_start",
            "tape.record_pause",
            "tape.record_stop",
            "tape.run",
            "session.run",
            "pane.multi_copy",
            "clipboard.write",
            "clipboard.request",
        ],
    ),
    (
        "input scope: a claim or message about the caller's own pane or agent (labelled claimed, never state)",
        &[
            "pane.report",
            "pane.subagent",
            "agent.result",
            "agent.delegation_result",
            "agent.cancel",
            "agent.mail_send",
        ],
    ),
    (
        "input scope: marks named messages of a mailbox as seen, which agent.mail_read (read) used to do by itself",
        &["agent.mail_ack"],
    ),
    (
        "task scope: starts and ends the caller's own bounded work (jobs, scripts, schedules, flows, tools) under its own approval and depth limits; never an Authority action",
        &[
            "job.cancel",
            "job.purge",
            "script.invoke",
            "script.after",
            "script.every",
            "script.cancel",
            "script.subscribe",
            "script.unsubscribe",
            "schedule.add",
            "schedule.remove",
            "flow.run",
            "tool.call",
            "tool.discover",
            "approval.run",
            "dispatch.offer",
            "dispatch.provider_limit",
            "dispatch.report_outcome",
        ],
    ),
    (
        "task scope: records a claim (labelled claimed or reported, bound to the current revision) about work the caller does",
        &[
            "adapter.negotiate",
            "thread.append",
            "context.report",
            "context.pack",
            "gate.record",
            "resume.report",
            "resume.plan",
        ],
    ),
    (
        "creates a request for a person; grants nothing until a person with approve scope answers",
        &["approval.request"],
    ),
    (
        "authority only in the narrowing direction (cannot widen) or presents the caller's own token",
        &["core.restrict", "core.auth"],
    ),
    (
        "agent browser at input scope: browser.open starts the browser the runtime discovers (setting, SEYAL_BROWSER or PATH; never caller argv) with a fresh private profile, capped by browser.max_instances and owned by the caller's pane; navigate loads a URL whose scheme browser.allowed_schemes allows; eval runs script inside that page only; close is task scope, and a pane agent may close only its own",
        &[
            "browser.open",
            "browser.navigate",
            "browser.eval",
            "browser.close",
        ],
    ),
];

/// Rule 4. `Authority` normally needs `admin` or `approve`. These are `control` and why.
const AUTHORITY_AT_CONTROL: Reviewed = &[
    (
        "stages or removes a plugin or marketplace entry; nothing runs until a person with approve scope answers the staged request",
        &[
            "plugin.stage",
            "plugin.activate",
            "plugin.link",
            "plugin.install",
            "plugin.unlink",
            "plugin.disable",
            "market.install",
        ],
    ),
    (
        "an agent's own mailbox rules, between agents of the same user",
        &["agent.mail_policy", "agent.mail_grant"],
    ),
    (
        "starts a job with named secrets injected, only for an executable that has its own grant (secret.job), never approvable",
        &["secret.job"],
    ),
];

/// Rule 3. An action that starts a process but is not `Execute` or `Authority`: reviewed.
const SPAWN_NOT_EXECUTE: Reviewed = &[
    (
        "pin only changes retention metadata for a stored run",
        &["run.pin"],
    ),
    (
        "fixed local Git operations for private run snapshots and refs. A scan can add evidence, while pruning and privacy deletion need the reviewed removal digest",
        &["run.scan", "run.prune", "privacy.delete"],
    ),
    (
        "host.copy_cancel: sets the stop flag of a running copy in this process; it runs no process and contacts no host (the copy call it stops is the one that does)",
        &["host.copy_cancel"],
    ),
    (
        "word match: describes a start directory, a review start, ending or detaching a process, a selection mode, a recorded or planned argv; nothing is started",
        &[
            "changes.begin",
            "workspace.create",
            "workspace.defaults",
            "core.stop",
            "capture.prune",
            "tape.record_start",
            "copymode.select",
            "history.restore",
            "pane.subagent",
            "resume.report",
            "resume.plan",
        ],
    ),
    (
        "stores a command that a person's key press runs in a client, bound by an admin-reviewed action; the daemon starts nothing here",
        &["keys.bind"],
    ),
    (
        "shim verb translated into the same input actions, each with its own gate (the ceiling is the input tier)",
        &["compat.input"],
    ),
];

/// Rule 5. A credential (token, nonce, secret) in an argument or result must be `Secret`, unless the
/// value is the caller's own identity token or a name, never echoed back.
const CREDENTIAL_NOT_SECRET: Reviewed = &[
    (
        "activity.remote_list: its description says credential-shaped text in recorded commands is masked; entries hold no credential value",
        &["activity.remote_list"],
    ),
    (
        "takes the caller's own agent or pane identity token as proof of who it is; the result never contains it",
        &["agent.result", "agent.delegation_result", "agent.mail_send"],
    ),
    (
        "takes the single-use approval nonce the person's approval was bound to; the nonce is spent by this call and never echoed",
        &["approval.run"],
    ),
    (
        "word match only: names a credential-related prompt, auth failure or recorded-input rule; handles no value",
        &[
            "agent.read",
            "background.detail",
            "files.preview",
            "host.connect",
            "tape.record_pause",
            "resume.agent",
            "context.pack",
            "agent.handover",
            "capture.start",
            "ship.preview",
        ],
    ),
];

/// Rule 6: every action whose result or argument is a credential, exactly.
const SECRET_ACTIONS: &[&str] = &[
    "approval.request",
    "agent.screen_reply_challenge",
    "connection.list",
    "core.auth",
    "privacy.export",
    "secret.job",
    "secret.list",
    "secret.remove",
    "secret.set",
    "token.issue",
    "token.list",
    "token.revoke",
    "token.revoke_subject",
    // Check also masks malformed or stale prompt arguments that may contain secrets.
    "workflow.check",
    "workflow.resume",
    "workflow.run",
];

/// Parameters that name a host but are not target-checked. `session.paste_image.remote_host` is
/// accepted for wire compatibility and never read.
const HOST_PARAM_UNCHECKED: Reviewed = &[(
    "accepted and ignored (the handler pastes the given path as text; no host is contacted)",
    &["session.paste_image"],
)];

#[test]
fn derives_a_row_for_every_action_and_can_write_the_table() {
    let rows = rows();
    assert_eq!(rows.len(), ACTIONS.len());
    if let Some(out) = std::env::var_os("SEYAL_POLICY_AUDIT_OUT") {
        let mut s = String::from(
            "action\tscope\teffect\tsensitivity\tidempotency\tclass\ttargets\tapprovable\tschedulable\tcaps\n",
        );
        for r in &rows {
            let targets: Vec<String> = r.targets.iter().map(|(p, k)| format!("{p}:{k}")).collect();
            s += &format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\n",
                r.name,
                r.scope,
                r.effect.name(),
                r.sens.name(),
                r.idem.name(),
                r.class,
                targets.join(","),
                r.approvable,
                r.schedulable,
                r.caps
            );
        }
        std::fs::write(out, s).unwrap();
    }
}

#[test]
fn every_action_row_obeys_the_effect_and_sensitivity_rules() {
    let rows = rows();
    let by: BTreeMap<&str, &Row> = rows.iter().map(|r| (r.name, r)).collect();
    let mut bad: Vec<String> = Vec::new();
    // A reviewed list may only name actions the rule still applies to, so entries cannot rot.
    let mut check = |rule: &str, table: Reviewed, applies: &dyn Fn(&Row) -> bool| {
        let listed = names(table);
        for (n, why) in &listed {
            match by.get(n) {
                None => bad.push(format!("{rule}: reviewed entry {n} is not an action")),
                Some(r) if !applies(r) => bad.push(format!(
                    "{rule}: reviewed entry {n} no longer needs review ({why})"
                )),
                _ => {}
            }
        }
        for r in &rows {
            if applies(r) && !listed.contains_key(r.name) {
                bad.push(format!(
                    "{rule}: {} scope={} effect={} sens={} caps={:?}",
                    r.name,
                    r.scope,
                    r.effect.name(),
                    r.sens.name(),
                    r.caps
                ));
            }
        }
    };
    let observe = |r: &Row| r.effect == Effect::Observe || r.idem == Idempotency::Safe;
    check(
        "R1 observation that spawns, reaches a host, writes, handles a credential or changes authorization",
        OBSERVE_REVIEWED,
        &|r| observe(r) && !r.caps.is_empty(),
    );
    check(
        "R2 mutating action below control",
        LOW_SCOPE_REVIEWED,
        &|r| {
            !observe(r)
                && !matches!(r.effect, Effect::Input)
                && matches!(r.scope, "read" | "input" | "task")
        },
    );
    check(
        "R3 starts a process but is not Execute",
        SPAWN_NOT_EXECUTE,
        &|r| {
            r.caps.contains(&Cap::Spawns)
                && !observe(r)
                && !matches!(r.effect, Effect::Execute | Effect::Authority)
        },
    );
    check(
        "R4 Authority below admin or approve",
        AUTHORITY_AT_CONTROL,
        &|r| {
            r.effect == Effect::Authority
                && !matches!(r.scope, "admin" | "approve")
                && r.name != "core.restrict"
                && r.name != "core.auth"
                && r.name != "approval.request"
        },
    );
    check(
        "R5 credential handling that is not Secret",
        CREDENTIAL_NOT_SECRET,
        &|r| r.caps.contains(&Cap::Credential) && r.sens != Sensitivity::Secret,
    );
    check(
        "R7 host parameter that the gate does not check",
        HOST_PARAM_UNCHECKED,
        &|r| {
            let p = ACTIONS.iter().find(|a| a.name == r.name).unwrap().params;
            let keys: Vec<String> = schema::parse(p).into_iter().map(|a| a.name).collect();
            r.class == "targeted"
                && keys
                    .iter()
                    .any(|k| k == "remote_host" || k == "host" || k == "host_id")
                && !r.targets.iter().any(|(_, k)| *k == "host")
        },
    );
    // R6: the credential set is exactly the reviewed one.
    let secret: BTreeSet<&str> = rows
        .iter()
        .filter(|r| r.sens == Sensitivity::Secret)
        .map(|r| r.name)
        .collect();
    let want: BTreeSet<&str> = SECRET_ACTIONS.iter().copied().collect();
    if secret != want {
        bad.push(format!(
            "R6 Secret set differs: extra {:?}, missing {:?}",
            secret.difference(&want).collect::<Vec<_>>(),
            want.difference(&secret).collect::<Vec<_>>()
        ));
    }
    // R8: authority and credential actions are never carried by an approval; only the reviewed
    // brokered action may be scheduled.
    for r in &rows {
        if (r.effect == Effect::Authority || (r.sens == Sensitivity::Secret && !observe(r)))
            && (r.approvable || (r.schedulable && r.name != "secret.job"))
        {
            bad.push(format!("R8 {} is delegable", r.name));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ---- structural check: where processes are started ------------------------------------------------

/// One source file that starts a process (`.spawn()`, `new_session*`, `spawn_session*`): the
/// actions that start one there (each must be `Execute` or `Authority`), and for the files that
/// dispatch by action name (`complete`), every other action the file names, reviewed as not
/// starting anything. A new spawn site, or a new action arm in a listed dispatch file, fails until
/// it is reviewed here, whatever its description says.
struct Site {
    file: &'static str,
    spawns: &'static [&'static str],
    /// `Some(others)`: the file must name exactly `spawns` + `others` as action literals.
    complete: Option<&'static [&'static str]>,
    why: &'static str,
}

const SITES: &[Site] = &[
    Site {
        file: "session/tests/ssh_recovery.rs",
        spawns: &[],
        complete: Some(&[]),
        why: "loopback-only SSH recovery tests spawn fixture processes; no production action reaches them",
    },
    Site {
        file: "runtime/sessions_tests.rs",
        spawns: &[
            "pane.new",
            "session.create",
            "tab.create",
            "pane.split",
            "pane.split_auto",
            "pane.restore",
            "workspace.activate_slot",
        ],
        complete: Some(&[
            "capture.start",
            "copymode.enter",
            "pane.attach",
            "pane.close",
            "pane.detach",
            "pane.reopen",
            "pane.split",
            "pane.terminate",
            "session.close",
            "session.list",
            "session.resume",
            "session.screen",
            "session.send_text",
            "session.type_text",
            "session.wait",
            "settings.set",
            "tab.close",
            "tape.record_start",
            "tape.record_stop",
            "token.issue",
            "token.list",
            "workspace.close",
        ]),
        why: "unit tests exercise the session lifecycle entry points and direct replacement helper; runtime authority is reviewed at the production callers",
    },
    // Not listed because the spawn is outside this crate: browser.open (Execute) starts the
    // browser through the seyal-browser crate (`launch.rs` there), reached only from `browser.rs`.
    Site {
        file: "runtime/call.rs",
        spawns: &["session.create", "remote.session"],
        complete: None,
        why: "a session with a program the caller names, or an ssh session",
    },
    Site {
        file: "runtime/closed_restore.rs",
        spawns: &[
            "closed.reopen",
            "closed.reopen_last",
            "edit.undo",
            "agent.start",
        ],
        complete: None,
        why: "reopening an ended pane can start a fresh shell, a saved-host connection, or the held pane of a resumed conversation",
    },
    Site {
        file: "runtime/layout_call/pane_edit.rs",
        spawns: &["pane.split", "pane.split_auto", "pane.restore"],
        complete: Some(&[
            "pane.balance",
            "pane.broadcast_text",
            "pane.close",
            "pane.close_others",
            "pane.move",
            "pane.reopen",
            "pane.reorder",
            "pane.resize",
            "pane.resize_cells",
            "pane.resize_percent",
            "pane.retile",
            "pane.rotate_split",
            "pane.split_preselect",
            "pane.swap",
            "pane.terminate",
        ]),
        why: "a new pane runs a new session; the others only move, resize, close or reopen panes",
    },
    Site {
        file: "runtime/reopen_pane.rs",
        spawns: &["remote.reopen_session"],
        complete: None,
        why: "Reconnect: the saved host's ssh again, in the pane where it ended",
    },
    Site {
        file: "runtime/layout_call/ws_tab.rs",
        spawns: &["tab.create", "workspace.activate_slot"],
        complete: Some(&[
            "tab.activate",
            "tab.close",
            "tab.close_others",
            "tab.history",
            "tab.move",
            "tab.navigate",
            "tab.rename",
            "tab.reorder",
            "tab.select",
            "tab.set_gap",
            "workspace.activate",
            "workspace.close",
            "workspace.collapse",
            "workspace.create",
            "workspace.slot",
        ]),
        why: "a new tab, or an empty quick slot (create:true), starts a shell; the others do not",
    },
    Site {
        file: "agents/acp/managed.rs",
        spawns: &["agent.start", "agent.task", "agent.handover", "run.resume"],
        complete: None,
        why: "start or resume the profile's configured local ACP adapter, including for a new task recipient",
    },
    Site {
        file: "agents/acp/mod.rs",
        spawns: &["agent.start", "agent.task", "agent.handover", "run.resume"],
        complete: None,
        why: "the managed ACP driver starts the configured adapter process for these actions",
    },
    Site {
        file: "agents/lifecycle.rs",
        spawns: &[
            "agent.start",
            "agent.start_preset",
            "agent.task",
            "run.takeover",
            "agent.delegate",
            "agent.handover",
            "fan.start",
        ],
        complete: None,
        why: "an agent is a program in its own session",
    },
    Site {
        file: "jobs.rs",
        spawns: &[
            "job.start",
            "secret.job",
            "isolation.run",
            "gate.run",
            "script.exec",
            "fan.verify",
            "task.verify",
        ],
        complete: None,
        why: "a job runs argv the caller (or the configured command) names",
    },
    Site {
        file: "persistence/lifecycle.rs",
        spawns: &["session.resume", "resume.run", "resume.agent"],
        complete: None,
        why: "a restored pane is restarted with the caller's argv (and the cold restore at start)",
    },
    Site {
        file: "persistence/live.rs",
        spawns: &["handoff.live"],
        complete: None,
        why: "starts the successor daemon",
    },
    Site {
        file: "events/notify.rs",
        spawns: &["notify.test"],
        complete: Some(&["notify.config", "notify.log"]),
        why: "the notification provider command",
    },
    Site {
        file: "power.rs",
        spawns: &["power.keep_awake"],
        complete: Some(&["power.status"]),
        why: "the system sleep-hold program, run with fixed arguments",
    },
    Site {
        file: "work/tools.rs",
        spawns: &["tool.call", "tool.discover"],
        complete: None,
        why: "a declared cli tool or MCP server",
    },
    Site {
        file: "plugins/directory.rs",
        spawns: &[],
        complete: None,
        why: "plugin actions and hooks: registered at run time with Policy::dynamic, which is Execute",
    },
    Site {
        file: "security/secure.rs",
        spawns: &["isolation.run", "secret.job"],
        complete: None,
        why: "isolated children and secret jobs; also the fixed ssh-keygen of update.check and the sandbox probe (reviewed observations above)",
    },
    Site {
        file: "service_managed.rs",
        spawns: &[],
        complete: None,
        why: "the generated unit starts its own daemon process through the seyald CLI",
    },
    Site {
        file: "daemon.rs",
        spawns: &[],
        complete: None,
        why: "starts the daemon process itself for a client, not an action",
    },
    Site {
        file: "integrations.rs",
        spawns: &[],
        complete: None,
        why: "the MCP adapter's own child processes, not an action",
    },
    Site {
        file: "childenv.rs",
        spawns: &[],
        complete: None,
        why: "helper that runs a fixed program with a bounded output",
    },
    Site {
        file: "pane_peer.rs",
        spawns: &[],
        complete: None,
        why: "reads one process with a fixed `ps` when a socket client connects; no action reaches it",
    },
    Site {
        file: "workflows/child.rs",
        spawns: &["workflow.run", "workflow.resume"],
        complete: None,
        why: "the run or resume worker launches an authorized workflow step in its own process group",
    },
    Site {
        file: "workflows/tests_p27.rs",
        spawns: &[],
        complete: None,
        why: "the stalled-launch test starts a separate outside peer to exercise socket peer classification",
    },
    Site {
        file: "gitsafe/runner.rs",
        spawns: &[],
        complete: None,
        why: "fixed git invocations (the helper the checkpoint, ship and publish actions use)",
    },
    Site {
        file: "remote.rs",
        spawns: &["remote.exec", "remote.write_file"],
        complete: None,
        why: "ssh with a command the caller names",
    },
    Site {
        file: "remote/conn.rs",
        spawns: &["host.connect"],
        complete: None,
        why: "the ssh master connection",
    },
];

fn spawn_tokens(body: &str) -> bool {
    // A call of one of these, not a longer name that ends in it (`check_spawn_session(`).
    let called = |name: &str| {
        body.match_indices(name).any(|(i, _)| {
            body[..i]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        })
    };
    body.contains(".spawn()")
        || [
            "new_session(",
            "new_session_in_pane(",
            "new_session_for_with_meta(",
            "new_session_replacing(",
            "new_session_with(",
            "new_session_in(",
            "spawn_session(",
            "spawn_session_for(",
            "spawn_session_for_with_meta(",
            "spawn_session_in(",
            "spawn_session_env(",
        ]
        .iter()
        .any(|t| called(t))
}

fn production_source(path: &std::path::Path) -> String {
    if path.file_name().is_some_and(|name| name == "tests.rs") {
        return String::new();
    }
    let t = std::fs::read_to_string(path).unwrap();
    // Inline test-only imports/helpers can appear before the actual test module. Exclude only
    // that module so production calls (for example a spawn after a cfg(test) helper) stay audited.
    let lines: Vec<_> = t.split_inclusive('\n').collect();
    let mut offset = 0;
    for (index, line) in lines.iter().enumerate() {
        if line.trim() != "#[cfg(test)]" {
            offset += line.len();
            continue;
        }
        let mut next = index + 1;
        while next < lines.len()
            && (lines[next].trim().is_empty() || lines[next].trim_start().starts_with("#["))
        {
            next += 1;
        }
        if next < lines.len() && lines[next].trim_start().starts_with("mod ") {
            return t[..offset].to_string();
        }
        offset += line.len();
    }
    t
}

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn every_source_file_that_starts_a_process_is_reviewed_and_its_actions_are_execute() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    rust_files(&src, &mut files);
    let mut bad: Vec<String> = vec![];
    let listed: BTreeMap<&str, &Site> = SITES.iter().map(|s| (s.file, s)).collect();
    for f in &files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        // `runtime/sessions.rs` defines the spawn helpers; the helpers' callers are what is reviewed.
        if rel == "runtime/sessions.rs" {
            continue;
        }
        if spawn_tokens(&production_source(f)) && !listed.contains_key(rel.as_str()) {
            bad.push(format!(
                "{rel}: starts a process (spawn or new_session) and is not in SITES; review which actions reach it"
            ));
        }
    }
    let rows: BTreeMap<&str, Row> = rows().into_iter().map(|r| (r.name, r)).collect();
    for site in SITES {
        let path = src.join(site.file);
        if !path.exists() {
            bad.push(format!("{}: listed in SITES but gone", site.file));
            continue;
        }
        let body = production_source(&path);
        if !spawn_tokens(&body) {
            bad.push(format!(
                "{}: listed in SITES but starts nothing any more",
                site.file
            ));
        }
        for a in site.spawns {
            match rows.get(a) {
                None => bad.push(format!("{}: {a} is not an action", site.file)),
                Some(r) if !matches!(r.effect, Effect::Execute | Effect::Authority) => {
                    bad.push(format!(
                        "{}: {a} starts a process ({}) but is {}",
                        site.file,
                        site.why,
                        r.effect.name()
                    ))
                }
                _ => {}
            }
        }
        if let Some(others) = site.complete {
            let named: BTreeSet<&str> = rows
                .keys()
                .copied()
                .filter(|n| body.contains(&format!("\"{n}\"")))
                .collect();
            let want: BTreeSet<&str> = site.spawns.iter().chain(others.iter()).copied().collect();
            for n in named.difference(&want) {
                bad.push(format!(
                    "{}: names action {n}, which is not reviewed as spawning or not",
                    site.file
                ));
            }
            for n in want.difference(&named) {
                bad.push(format!(
                    "{}: reviewed action {n} is no longer named there",
                    site.file
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
