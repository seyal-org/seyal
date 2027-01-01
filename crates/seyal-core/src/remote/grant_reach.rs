//! What a grant reaches on saved hosts, ssh destinations and Kubernetes contexts, as `token.list`
//! says it. Each word stands for actions, and is said when a call of one of them would be let
//! through: asked of [`Caller::authorize`], the check every call goes through, for the action and
//! for the steps it composes, and of the handler's own rule where it has one. No rule is written a
//! second time here.

use serde_json::{Value, json};

use crate::access::{Caller, target_params};
use crate::remote::machine::names;
use crate::remote::{opens_saved_host, profile::Profile, valid_host};
use crate::security::token::Grant;

/// The steps a Kubernetes pane action makes besides its own, each authorized against the same
/// caller: the pane is a split of the focused one or a tab, and is then focused. `token.list`
/// asks the gate about the same three.
pub(crate) const PANE_SPLIT: &str = "pane.split";
pub(crate) const PANE_TAB: &str = "tab.create";
pub(crate) const PANE_FOCUS: &str = "pane.focus";

/// A word of the answer and the actions it stands for.
type Word = (&'static str, &'static [&'static str]);

/// On a saved host.
const HOST: &[Word] = &[
    ("exec", &["host.exec", "host.api"]),
    ("open_pane", &["remote.open_session"]),
    ("forward", &["forward.open", "forward.socket"]),
    ("copy", &["host.copy_to", "host.copy_from"]),
    ("connect", &["host.connect", "host.check"]),
    ("edit", &["host.edit", "host.remove"]),
];
/// On a Kubernetes context.
const KUBE: &[Word] = &[
    ("pods", &["kube.pods"]),
    ("namespaces", &["kube.namespaces"]),
    ("logs", &["kube.logs_pane"]),
    ("exec", &["kube.exec_pane"]),
    ("port_forward", &["kube.port_forward"]),
    ("open_pane", &["kube.open_pane"]),
];
/// On an ssh destination that the grant names as it is, not as a saved host.
const DESTINATION: &[Word] = &[
    ("exec", &["remote.exec"]),
    ("open_pane", &["remote.session"]),
    ("files", &["remote.read_file", "remote.write_file"]),
];

/// Which entry of a target list a call names.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// The first one the grant lists (any, where it lists none).
    Listed,
    /// One that no list names.
    Other,
}

/// Longer than any list entry may be.
fn unlisted() -> String {
    "u".repeat(129)
}

/// The gate's answer for `action` on `target`, from the grant's first pane.
fn authorized(caller: &Caller, action: &str, target: Target) -> bool {
    let Some(spec) = crate::runtime::ACTIONS.iter().find(|a| a.name == action) else {
        return false;
    };
    let mut asked = json!({});
    for (param, kind) in target_params(spec.name) {
        let (list, reached) = match kind {
            "host" => (&caller.hosts, true),
            "kube_context" => (&caller.kube_contexts, true),
            "pane" => (&caller.panes, false),
            _ => (&caller.sessions, false),
        };
        let first = list.as_ref().and_then(|l| l.first());
        asked[param] = json!(match first {
            Some(first) if !(reached && target == Target::Other) => first.clone(),
            _ => unlisted(),
        });
    }
    caller.authorize(spec.name, spec.scope, &asked).is_ok()
}

/// Whether the pane a Kubernetes action opens can be made and focused (see [`PANE_FOCUS`]).
fn makes_a_pane(caller: &Caller) -> bool {
    let new = || json!({"pane": unlisted()});
    let may = |action: &str, params: Value| {
        let scope = crate::runtime::ACTIONS.iter().find(|a| a.name == action);
        scope.is_some_and(|a| caller.authorize(a.name, a.scope, &params).is_ok())
    };
    may(PANE_FOCUS, new())
        && (authorized(caller, PANE_SPLIT, Target::Listed) || may(PANE_TAB, json!({})))
}

/// Whether a call of `action` on `target` would be let through.
fn lets(grant: &Grant, caller: &Caller, action: &str, target: Target) -> bool {
    authorized(caller, action, target)
        && match action {
            "remote.open_session" => {
                let first = |l: &Option<Vec<String>>| l.as_ref().and_then(|l| l.first().cloned());
                let host = match target {
                    Target::Listed => first(&grant.hosts),
                    Target::Other => None,
                };
                opens_saved_host(
                    grant,
                    &host.unwrap_or_else(unlisted),
                    &first(&grant.panes).unwrap_or_else(unlisted),
                )
            }
            "kube.open_pane" | "kube.logs_pane" | "kube.exec_pane" | "kube.port_forward" => {
                makes_a_pane(caller)
            }
            _ => true,
        }
}

/// A saved host's id as `host.add` makes it: an entry of that shape that is no saved host is one
/// that was removed, not a destination.
fn host_id_shaped(entry: &str) -> bool {
    entry
        .strip_prefix('h')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The `remote` field of `grant`'s view. `hosts` and `kube_contexts` are whether it reaches `all`,
/// the `listed` ones or `none`, if only to look; `host_can`, `kube_can` and `destination_can` are
/// what it can do there; `destinations` are the entries of its host list that are ssh destinations, each with the
/// saved hosts on its machine, those of them it names as they are saved, and whether it is
/// protected now (`protected`, the gate's own question). An entry shaped like a saved host's id
/// that the grant may use as an ssh name is there too, marked `literal`, with `host_ids`,
/// `own_ids` and `protected` left out where empty or false.
pub(crate) fn of(grant: &Grant, saved: &[Profile], protected: impl Fn(&str) -> bool) -> Value {
    let view = grant.view();
    let mut caller = Caller::full();
    // An ended grant authenticates no one, so it reaches nothing.
    let active = view["active"] == true;
    if active {
        caller.bind(&view);
    }
    // Every action on a host or a context, looking included: whether it reaches them at all.
    let reach = |kind: &str, listed: bool| {
        let (mut all, mut some) = (false, false);
        for spec in crate::runtime::ACTIONS.iter() {
            if !target_params(spec.name).iter().any(|(_, k)| *k == kind) {
                continue;
            }
            let on = |target| active && lets(grant, &caller, spec.name, target);
            all |= on(Target::Other);
            some |= listed && on(Target::Listed);
        }
        (all, some)
    };
    let entries: &[String] = caller.hosts.as_deref().unwrap_or_default();
    let is_saved = |entry: &str| saved.iter().any(|p| p.id == entry);
    let destinations: Vec<&String> = entries
        .iter()
        .filter(|e| !is_saved(e) && !host_id_shaped(e) && valid_host(e))
        .collect();
    let has_saved = entries.iter().any(|e| is_saved(e) || host_id_shaped(e));
    // An entry shaped like a saved host's id is also a name ssh can be given, and the gate
    // lets it be used as one: the saved (or removed) host is one meaning, this is the other.
    let literals: Vec<&String> = entries
        .iter()
        .filter(|e| host_id_shaped(e) && valid_host(e))
        .collect();
    let contexts = caller.kube_contexts.as_ref().is_some_and(|l| !l.is_empty());
    // The words said for a listed target, or for every one.
    let can = |table: &[Word], listed: bool| -> Vec<&str> {
        table
            .iter()
            .filter(|(_, actions)| {
                let on = |target| active && actions.iter().any(|a| lets(grant, &caller, a, target));
                on(Target::Other) || listed && on(Target::Listed)
            })
            .map(|(word, _)| *word)
            .collect()
    };
    let host_can = can(HOST, has_saved);
    let destination_can = can(
        DESTINATION,
        !destinations.is_empty() || !literals.is_empty(),
    );
    let literals = if destination_can.is_empty() {
        Vec::new()
    } else {
        literals
    };
    let kube_can = can(KUBE, contexts);
    let (host_all, host_some) = reach("host", !entries.is_empty());
    let (kube_all, kube_some) = reach("kube_context", contexts);
    let word = |all: bool, listed: bool| match (all, listed) {
        (true, _) => "all",
        (false, true) => "listed",
        _ => "none",
    };
    let destinations: Vec<Value> = destinations
        .into_iter()
        .map(|to| (to, false))
        .chain(literals.into_iter().map(|to| (to, true)))
        .map(|(to, literal)| {
            let (user, host) = match to.rsplit_once('@') {
                Some((user, host)) => (Some(user), host),
                None => (None, to.as_str()),
            };
            // Every saved host on the machine it names, as protection goes.
            let (mut on, mut own) = (Vec::new(), Vec::new());
            for p in saved.iter().filter(|p| names(p, host)) {
                on.push(p.id.as_str());
                let as_saved = p.ssh_alias.as_deref() == Some(host) || p.host == host;
                if as_saved && user.is_none_or(|u| p.user.as_deref() == Some(u)) {
                    own.push(p.id.as_str());
                }
            }
            let protected = protected(to);
            // A grant made before passwords were refused may hold one: it is not shown.
            let to = crate::redact::mask_user_info(to);
            if !literal {
                return json!({"to": to, "host_ids": on, "own_ids": own, "protected": protected});
            }
            // Short, so that grants of many ids still fit one reply: what is empty is left out.
            let mut entry = json!({"to": to, "literal": true});
            if !on.is_empty() {
                entry["host_ids"] = json!(on);
                entry["own_ids"] = json!(own);
            }
            if protected {
                entry["protected"] = json!(true);
            }
            entry
        })
        .collect();
    json!({"hosts": word(host_all, host_some),
        "kube_contexts": word(kube_all, kube_some),
        "host_can": host_can, "kube_can": kube_can, "destination_can": destination_can,
        "destinations": destinations})
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::security::token::Origin;

    fn profile(id: &str) -> Profile {
        Profile {
            id: id.into(),
            host: "one.example".into(),
            user: Some("ops".into()),
            ..Profile::default()
        }
    }

    /// Action lists, pane credentials and grants of another revision cannot all be issued over
    /// the actions, so they are made here.
    fn grant(change: impl FnOnce(&mut Grant)) -> Grant {
        let tokens = &mut crate::security::token::Tokens::load(None);
        let targets = (None, None, None);
        tokens
            .issue_pane("g", "g", vec!["read".into()], targets, 60, "s1")
            .expect("issued");
        let mut grant = tokens.items.pop().expect("there");
        grant.origin = Some(Origin::User);
        grant.scopes = vec!["read".into(), "input".into(), "control".into()];
        change(&mut grant);
        grant
    }

    fn none() -> Value {
        json!({"hosts": "none", "kube_contexts": "none", "host_can": [], "kube_can": [],
            "destination_can": [], "destinations": []})
    }

    #[test]
    fn a_grant_of_one_action_says_that_word_only() {
        for (table, field) in [
            (HOST, "host_can"),
            (KUBE, "kube_can"),
            (DESTINATION, "destination_can"),
        ] {
            for (word, actions) in table {
                for action in *actions {
                    let held = grant(|g| g.actions = Some(vec![(*action).into()]));
                    let said = of(&held, &[profile("h1")], |_| false);
                    // A handler rule or a composed step the list does not name refuses these.
                    let refused = *action == "remote.open_session"
                        || table == KUBE && !matches!(*action, "kube.pods" | "kube.namespaces");
                    let approve = crate::runtime::ACTIONS
                        .iter()
                        .any(|a| a.name == *action && a.scope == "approve");
                    let want: Vec<&str> = if refused || approve {
                        vec![]
                    } else {
                        vec![word]
                    };
                    assert_eq!(said[field], json!(want), "{action}: {said}");
                }
            }
        }
    }

    #[test]
    fn every_action_the_words_stand_for_is_in_the_registry() {
        let steps = [PANE_SPLIT, PANE_TAB, PANE_FOCUS];
        for action in [HOST, KUBE, DESTINATION]
            .concat()
            .iter()
            .flat_map(|(_, actions)| actions.iter())
            .chain(&steps)
        {
            assert!(
                crate::runtime::ACTIONS.iter().any(|a| a.name == *action),
                "{action}"
            );
        }
    }

    #[test]
    fn a_namespaces_only_grant_says_what_it_can_list() {
        let held = grant(|g| {
            g.actions = Some(vec!["kube.namespaces".into()]);
            g.kube_contexts = Some(vec!["dev".into()]);
        });
        let said = of(&held, &[], |_| false);
        assert_eq!(said["kube_contexts"], "listed");
        assert_eq!(said["kube_can"], json!(["namespaces"]));
    }

    #[test]
    fn a_pane_credential_and_an_unusable_grant_reach_nothing() {
        let tokens = &mut crate::security::token::Tokens::load(None);
        let targets = (
            Some(vec!["s1".to_owned()]),
            Some(vec!["p1".to_owned()]),
            None,
        );
        let scopes = vec!["read".into(), "input".into(), "spawn".into()];
        tokens
            .issue_pane("pane", "pane:s1", scopes, targets, 60, "s1")
            .expect("issued");
        let held = tokens.items.pop().expect("there");
        assert!(matches!(held.origin, Some(Origin::Pane(_))));
        assert_eq!(of(&held, &[], |_| false), none());
        // Unlimited, but issued under another revision of the rules.
        let mut old = grant(|_| {});
        assert_ne!(of(&old, &[], |_| false)["hosts"], "none");
        old.policy_revision = Some(crate::policy::POLICY_REVISION - 1);
        assert_eq!(of(&old, &[], |_| false), none());
        old.policy_revision = None;
        old.expires = 0;
        assert_eq!(of(&old, &[], |_| false), none());
    }

    #[test]
    fn destinations_are_told_from_saved_and_removed_hosts() {
        let saved = [profile("h1")];
        let held = grant(|g| {
            g.hosts = Some(
                [
                    "h1",
                    "h9",
                    "ops@ONE.example.",
                    "OPS@one.example",
                    "ops@db.example",
                ]
                .map(str::to_owned)
                .into(),
            );
        });
        assert_eq!(
            of(&held, &saved, |to| to == "ops@db.example")["destinations"],
            json!([
                {"to": "ops@ONE.example.", "host_ids": ["h1"], "own_ids": [], "protected": false},
                {"to": "OPS@one.example", "host_ids": ["h1"], "own_ids": [], "protected": false},
                {"to": "ops@db.example", "host_ids": [], "own_ids": [], "protected": true},
                {"to": "h1", "literal": true},
                {"to": "h9", "literal": true}])
        );
    }
}
