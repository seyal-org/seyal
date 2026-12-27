//! What a grant reaches on saved hosts and Kubernetes contexts, as `token.list` says it: asked of
//! [`Caller::authorize`], the check every call goes through, for the caller the grant makes. No
//! rule is written a second time here.

use std::sync::LazyLock;

use serde_json::{Value, json};

use crate::access::{Caller, target_params};
use crate::runtime::{ACTIONS, ActionSpec};

/// The actions on a host (`false`) or a Kubernetes context (`true`), with their parameters.
type Targeted = (&'static ActionSpec, bool, Vec<(&'static str, &'static str)>);

static TARGETED: LazyLock<Vec<Targeted>> = LazyLock::new(|| {
    ACTIONS
        .iter()
        .filter_map(|spec| {
            let params = target_params(spec.name);
            let kube = params.iter().find_map(|(_, kind)| match *kind {
                "host" => Some(false),
                "kube_context" => Some(true),
                _ => None,
            })?;
            Some((spec, kube, params))
        })
        .collect()
});

/// What does more to a host or its connection than look, and belongs to no family: a grant with
/// no family on hosts may still do these.
const CONNECTION: &[&str] = &[
    "forward.close",
    "host.check",
    "host.connect",
    "host.disconnect",
];

/// Whether `caller` may call the action with its own first listed targets, or, with `other`, on a
/// host or context no list names.
fn passes(caller: &Caller, (spec, _, params): &Targeted, other: bool) -> bool {
    // Longer than any list entry may be.
    let unlisted = || "u".repeat(129);
    let mut asked = json!({});
    for (param, kind) in params {
        let (list, reached) = match *kind {
            "host" => (&caller.hosts, true),
            "kube_context" => (&caller.kube_contexts, true),
            "pane" => (&caller.panes, false),
            _ => (&caller.sessions, false),
        };
        let first = list.as_ref().and_then(|l| l.first());
        asked[*param] = json!(match first {
            Some(first) if !(other && reached) => first.clone(),
            _ => unlisted(),
        });
    }
    caller.authorize(spec.name, spec.scope, &asked).is_ok()
}

/// The `remote` field of the grant view `grant`: for hosts and for contexts, whether it reaches
/// `all`, the `listed` ones or `none`, and the families it has at least one action of.
pub(crate) fn of(grant: &Value) -> Value {
    let mut reach = [(false, false), (false, false)];
    let mut families: [Vec<&str>; 2] = Default::default();
    let mut connects = false;
    // An ended grant authenticates no one, so it reaches nothing.
    if grant["active"] == true {
        let mut caller = Caller::full();
        caller.bind(grant);
        for action in TARGETED.iter() {
            let (spec, kube, _) = action;
            let at = usize::from(*kube);
            let (other, listed) = (
                passes(&caller, action, true),
                passes(&caller, action, false),
            );
            reach[at].0 |= other;
            reach[at].1 |= listed;
            if other || listed {
                connects |= CONNECTION.contains(&spec.name);
                if let Some(family) = crate::policy::family_of(spec.name)
                    && !families[at].contains(&family)
                {
                    families[at].push(family);
                }
            }
        }
    }
    // In the order the families are declared, whatever order the actions are in.
    for list in &mut families {
        list.sort_by_key(|family| crate::policy::FAMILY_NAMES.iter().position(|n| n == family));
    }
    let word = |(all, listed): (bool, bool)| match (all, listed) {
        (true, _) => "all",
        (false, true) => "listed",
        _ => "none",
    };
    let [hosts, contexts] = reach;
    let [host_families, kube_families] = families;
    json!({"hosts": word(hosts), "kube_contexts": word(contexts),
        "host_families": host_families, "kube_families": kube_families,
        "host_connects": connects})
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::security::token::{Grant, Origin};

    /// Action lists, pane credentials and grants of another revision cannot all be issued over
    /// the actions, so they are made here.
    fn grant(extra: Value) -> Value {
        let mut grant = json!({"token_id": "t1", "scopes": ["read", "input", "control"],
            "active": true});
        for (key, value) in extra.as_object().expect("object") {
            grant[key] = value.clone();
        }
        grant
    }

    fn none() -> Value {
        json!({"hosts": "none", "kube_contexts": "none", "host_families": [],
            "kube_families": [], "host_connects": false})
    }

    #[test]
    fn a_grant_of_one_action_reaches_what_that_action_is_let_to() {
        assert!(TARGETED.len() > 20, "{}", TARGETED.len());
        for (spec, kube, _) in TARGETED.iter() {
            if spec.scope == "approve" {
                assert_eq!(
                    of(&grant(json!({"actions": [spec.name]}))),
                    none(),
                    "{}",
                    spec.name
                );
                continue;
            }
            let said = of(&grant(
                json!({"actions": [spec.name], "scopes": [spec.scope]}),
            ));
            // A pane parameter is met by no list: these two reach every host too.
            let (mine, theirs) = if *kube {
                ("kube_contexts", "hosts")
            } else {
                ("hosts", "kube_contexts")
            };
            assert_eq!(said[mine], "all", "{}: {said}", spec.name);
            assert_eq!(said[theirs], "none", "{}: {said}", spec.name);
            let family = if *kube {
                "kube_families"
            } else {
                "host_families"
            };
            let expected: Vec<&str> = crate::policy::family_of(spec.name).into_iter().collect();
            assert_eq!(said[family], json!(expected), "{}: {said}", spec.name);
            assert_eq!(
                said["host_connects"],
                CONNECTION.contains(&spec.name),
                "{}",
                spec.name
            );
        }
    }

    #[test]
    fn a_pane_credential_and_an_unusable_grant_reach_no_host() {
        let tokens = &mut crate::security::token::Tokens::load(None);
        let pane = |tokens: &mut crate::security::token::Tokens| {
            let targets = (
                Some(vec!["s1".to_owned()]),
                Some(vec!["p1".to_owned()]),
                None,
            );
            tokens
                .issue_pane(
                    "pane",
                    "pane:s1",
                    vec!["read".into(), "input".into(), "spawn".into()],
                    targets,
                    60,
                    "s1",
                )
                .expect("issued");
            tokens.items.last().expect("there").clone()
        };
        let held: Grant = pane(tokens);
        assert!(matches!(held.origin, Some(Origin::Pane(_))));
        assert_eq!(of(&held.view()), none());
        // Unlimited, but issued under another revision of the rules.
        let mut old = held;
        (old.sessions, old.panes, old.origin) = (None, None, Some(Origin::User));
        assert_ne!(of(&old.view())["hosts"], "none");
        old.policy_revision = Some(crate::policy::POLICY_REVISION - 1);
        assert_eq!(of(&old.view()), none());
        old.policy_revision = None;
        old.expires = 0;
        assert_eq!(of(&old.view()), none());
    }
}
