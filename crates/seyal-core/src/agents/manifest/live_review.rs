//! Compare installed rules and incoming changes before activation.

use super::*;

/// Explicit rules retain priority within each state. Shared rules they replace or drop are
/// omitted, and the remaining defaults follow them.
pub(super) fn merge_rules(active: &[Rule], incoming: &[Rule], drop: &[String]) -> Vec<Rule> {
    let mut out = incoming.to_vec();
    if !drop.iter().any(|id| id == "*") {
        out.extend(
            active
                .iter()
                .filter(|rule| {
                    !drop.contains(&rule.id) && !incoming.iter().any(|new| new.id == rule.id)
                })
                .cloned(),
        );
    }
    out
}

/// Whether `after` answers prompts of `kind` in a way `before` does not: with other keys, or the
/// same keys on another screen or ahead of a rule that came first. A person who picks deny would
/// send whatever the first matching rule holds.
fn answers_differ(before: &Manifest, after: &Manifest, kind: &str) -> bool {
    let answering = |m: &Manifest| -> Vec<Rule> {
        m.rules_for(kind)
            .filter(|(_, r)| !(r.approve_keys.is_empty() && r.deny_keys.is_empty()))
            .map(|(_, r)| r.clone())
            .collect()
    };
    let mut old = answering(before).into_iter();
    answering(after).iter().any(|new| {
        !old.any(|r| {
            r.state == new.state
                && r.contains == new.contains
                && r.last_line == new.last_line
                && r.tail == new.tail
                && r.selected == new.selected
                && r.selected_rows == new.selected_rows
                && r.approve_keys == new.approve_keys
                && r.deny_keys == new.deny_keys
                && r.auto == new.auto
        })
    })
}

/// Losing an effective blocked rule can let automation type into an approval prompt, and a weaker
/// input profile can let it type over a person's draft. Compare both
/// manifests' kinds because removing an entry can also remove its own blocked rules. A change of
/// what an answer types counts as well.
pub(super) fn weakened_blocking(before: &Manifest, after: &Manifest) -> Vec<String> {
    let mut kinds: Vec<_> = before.kinds.keys().chain(after.kinds.keys()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
        .into_iter()
        .filter(|kind| {
            if answers_differ(before, after, kind) {
                return true;
            }
            if after.settles_on_composer(kind)
                && (!before.settles_on_composer(kind)
                    || before
                        .rules_for(kind)
                        .filter(|(_, rule)| rule.state == "working")
                        .any(|(_, old)| !after.rules_for(kind).any(|(_, new)| new == old)))
            {
                return true;
            }
            // Fewer marks or borders, or a new placeholder, hides a person's draft from the guard.
            let (was, now) = (before.input_for(kind), after.input_for(kind));
            if was.marks.iter().any(|m| !now.marks.contains(m))
                || was.borders.iter().any(|b| !now.borders.contains(b))
                || (now.styled.is_some() && now.styled != was.styled)
                || (now.painted_suggestion.is_some()
                    && now.painted_suggestion != was.painted_suggestion)
                || now
                    .placeholders
                    .iter()
                    .any(|p| !was.placeholders.contains(p))
            {
                return true;
            }
            let next: Vec<_> = after
                .rules_for(kind)
                .filter(|(_, rule)| rule.state == "blocked")
                .collect();
            before
                .rules_for(kind)
                .filter(|(_, rule)| rule.state == "blocked")
                .any(|(_, old)| {
                    !next.iter().any(|(_, new)| {
                        old.id == new.id
                            && old.contains == new.contains
                            && old.last_line == new.last_line
                            && old.tail == new.tail
                    })
                })
        })
        .cloned()
        .collect()
}

/// True when the entries run, install or read differently.
fn exec_differs(a: &KindManifest, b: &KindManifest) -> bool {
    let perms = |k: &KindManifest| {
        k.permissions
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    p.args.clone(),
                    p.verified_fallbacks.clone(),
                    p.weakens,
                )
            })
            .collect::<Vec<_>>()
    };
    a.command != b.command
        || a.resume != b.resume
        || a.private_server_flag != b.private_server_flag
        || a.model_args != b.model_args
        || a.effort_args != b.effort_args
        || a.mcp_list != b.mcp_list
        || a.mcp_add != b.mcp_add
        || a.mcp_remove != b.mcp_remove
        || a.mcp_remove_config != b.mcp_remove_config
        || a.pane_env != b.pane_env
        || a.default_permission != b.default_permission
        || perms(a) != perms(b)
        || a.hooks != b.hooks
        || a.legacy_hooks != b.legacy_hooks
        || a.transcript != b.transcript
        || a.screen_reply != b.screen_reply
        || a.instructions != b.instructions
}

/// Kinds in `next` that would run, install or read differently from `current`; a kind `current`
/// lacks is compared with an empty entry.
pub(super) fn exec_changed(
    current: &Manifest,
    next: &HashMap<String, KindManifest>,
) -> Vec<String> {
    let none = KindManifest::default();
    let mut out: Vec<String> = next
        .iter()
        .filter(|(k, new)| exec_differs(current.kinds.get(*k).unwrap_or(&none), new))
        .map(|(k, _)| k.clone())
        .collect();
    out.sort();
    out
}
