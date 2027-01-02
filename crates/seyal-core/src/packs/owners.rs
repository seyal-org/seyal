//! The owner table: which actions belong to core and which to a pack. Declarative and ordered:
//! an exact action name wins over a prefix, and the longest prefix wins over a shorter one. A
//! prefix `p` matches `p.<anything>`. One table, so adding or moving an action is one line here
//! and no action spec changes.

/// Who owns an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Core,
    /// A pack id from [`super::PACKS`].
    Pack(&'static str),
}

use Owner::{Core, Pack};

/// Exact names, checked first. These split a prefix between owners.
pub(super) const EXACT: &[(&str, Owner)] = &[
    ("agent.approvals", Pack("teamwork")),
    ("agent.grant", Pack("teamwork")),
    ("agent.task", Pack("teamwork")),
    ("agent.await", Pack("teamwork")),
    ("agent.reply", Pack("teamwork")),
    ("agent.task_cancel", Pack("teamwork")),
    ("agent.task_start_now", Pack("teamwork")),
    ("agent.task_retry", Pack("teamwork")),
    ("agent.guide", Pack("teamwork")),
    ("agent.delegate", Pack("teamwork")),
    ("agent.delegation", Pack("teamwork")),
    ("agent.delegation_result", Pack("teamwork")),
    ("agent.handover", Pack("teamwork")),
    ("agent.handover.preview", Pack("teamwork")),
    ("agent.handovers", Pack("teamwork")),
    ("agent.result", Pack("teamwork")),
    ("agent.children", Pack("teamwork")),
    ("agent.rollup", Pack("teamwork")),
    ("agent.queue_reply", Pack("teamwork")),
    ("agent.queue_list", Pack("teamwork")),
    ("agent.queue_messages", Pack("teamwork")),
    ("agent.queue_edit", Pack("teamwork")),
    ("agent.queue_remove", Pack("teamwork")),
    ("agent.queue_send_now", Pack("teamwork")),
    ("agent.mail_send", Pack("teamwork")),
    ("agent.mail_read", Pack("teamwork")),
    ("agent.mail_ack", Pack("teamwork")),
    ("agent.mail_policy", Pack("teamwork")),
    ("agent.mail_grant", Pack("teamwork")),
    ("secret.job", Pack("automation")),
    // The record of what ran on other machines belongs with the hosts it names.
    ("activity.remote_list", Pack("remote")),
    ("activity.remote_export", Pack("remote")),
    ("help", Core),
    ("help.keys", Core),
];

/// Prefixes, longest match wins.
pub(super) const PREFIXES: &[(&str, Owner)] = &[
    // Core
    ("session", Core),
    ("pane", Core),
    ("closed", Core),
    ("edit", Core),
    ("tab", Core),
    ("workspace", Core),
    ("layout", Core),
    ("copymode", Core),
    ("buffer", Core),
    ("workflow", Core),
    ("screen", Core),
    ("sidebar", Core),
    ("panel", Core),
    ("font", Core),
    ("theme", Core),
    ("keys", Core),
    ("target", Core),
    ("link", Core),
    ("notice", Core),
    ("bulk", Core),
    ("events", Core),
    ("alert", Core),
    ("notify", Core),
    ("attention", Core),
    ("window", Core),
    ("request", Core),
    ("approval", Core),
    ("token", Core),
    ("core", Core),
    ("config", Core),
    ("settings", Core),
    ("state", Core),
    ("privacy", Core),
    ("api", Core),
    ("actions", Core),
    ("palette", Core),
    ("inbox", Core),
    ("capability", Core),
    ("connection", Core),
    ("power", Core),
    ("diagnostics", Core),
    ("update", Core),
    ("resource", Core),
    ("history", Core),
    ("resume", Core),
    ("restore", Core),
    ("handoff", Core),
    ("activity", Core),
    ("clipboard", Core),
    ("files", Core),
    ("secret", Core),
    ("agents", Core),
    ("agent", Core),
    ("run", Core),
    ("hooks", Core),
    ("integration", Core),
    ("adapter", Core),
    ("packs", Core),
    ("policy", Core),
    // Review
    ("work", Pack("review")),
    ("receipt", Pack("review")),
    ("artifact", Pack("review")),
    ("attachment", Pack("review")),
    ("verify", Pack("review")),
    ("review", Pack("review")),
    ("ship", Pack("review")),
    ("publish", Pack("review")),
    ("worktree", Pack("review")),
    ("changes", Pack("review")),
    ("checkpoint", Pack("review")),
    ("diff", Pack("review")),
    ("git", Pack("review")),
    ("gate", Pack("review")),
    ("attribution", Pack("review")),
    ("repo", Pack("review")),
    // Remote
    ("host", Pack("remote")),
    ("remote", Pack("remote")),
    ("forward", Pack("remote")),
    ("port", Pack("remote")),
    ("compose", Pack("remote")),
    ("service", Pack("remote")),
    ("server", Pack("remote")),
    ("sshkey", Pack("remote")),
    ("kube", Pack("remote")),
    // Environment labels of saved hosts and Kubernetes contexts (CONN-004).
    ("connections", Pack("remote")),
    // Plugins (also every registered `plugin.<name>.<action>`)
    ("plugin", Pack("plugins")),
    ("market", Pack("plugins")),
    ("skill", Pack("plugins")),
    ("bridge", Pack("plugins")),
    ("compat", Pack("plugins")),
    ("block", Pack("plugins")),
    ("view", Pack("plugins")),
    // Teamwork
    ("fan", Pack("teamwork")),
    ("dispatch", Pack("teamwork")),
    ("task", Pack("teamwork")),
    ("thread", Pack("teamwork")),
    ("federation", Pack("teamwork")),
    ("context", Pack("teamwork")),
    // The usage ledger (usage/ module), owned by the Teamwork pack.
    ("usage", Pack("teamwork")),
    // Automation
    ("job", Pack("automation")),
    ("schedule", Pack("automation")),
    ("script", Pack("automation")),
    ("tape", Pack("automation")),
    ("capture", Pack("automation")),
    ("background", Pack("automation")),
    ("flow", Pack("automation")),
    ("isolation", Pack("automation")),
    ("tool", Pack("automation")),
    // Browser
    ("browser", Pack("browser")),
];

fn under(prefix: &str, name: &str) -> bool {
    name.len() > prefix.len() && name.starts_with(prefix) && name.as_bytes()[prefix.len()] == b'.'
}

/// The owner of `name`, or `None` for a name no rule covers (an embedder's own action).
pub fn owner_of(name: &str) -> Option<Owner> {
    if let Some((_, o)) = EXACT.iter().find(|(n, _)| *n == name) {
        return Some(*o);
    }
    PREFIXES
        .iter()
        .filter(|(p, _)| under(p, name))
        .max_by_key(|(p, _)| p.len())
        .map(|(_, o)| *o)
}

/// Problems with the owner table against the registered action names: an action no rule owns, a
/// rule that matches nothing (stale), a rule listed twice, an owner that is not a pack in the
/// table.
pub(super) fn problems<'a>(names: impl IntoIterator<Item = &'a str> + Clone) -> Vec<String> {
    let mut out = Vec::new();
    for n in names.clone() {
        if owner_of(n).is_none() {
            out.push(format!("{n}: no owner (add a rule in packs/owners.rs)"));
        }
    }
    let mut keys = std::collections::HashSet::new();
    for (k, o) in EXACT.iter().chain(PREFIXES.iter()) {
        if !keys.insert(*k) {
            out.push(format!("owner rule {k}: listed twice"));
        }
        if let Pack(id) = o
            && super::pack(id).is_none()
        {
            out.push(format!("owner rule {k}: {id} is not a pack"));
        }
    }
    for (k, _) in EXACT {
        if !names.clone().into_iter().any(|n| n == *k) {
            out.push(format!("owner rule {k}: matches no action (stale)"));
        }
    }
    for (k, _) in PREFIXES {
        if !names.clone().into_iter().any(|n| under(k, n)) {
            out.push(format!("owner rule {k}: matches no action (stale)"));
        }
    }
    out
}
