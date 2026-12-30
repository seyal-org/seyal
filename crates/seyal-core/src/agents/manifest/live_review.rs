//! Compare installed rules and incoming changes before activation.

use super::*;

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
        || a.hook_launcher_scripts != b.hook_launcher_scripts
        || a.hook_relaunch_env != b.hook_relaunch_env
        || a.hook_native_relaunch != b.hook_native_relaunch
        || a.model_args != b.model_args
        || a.effort_args != b.effort_args
        || a.mcp_list != b.mcp_list
        || a.mcp_add != b.mcp_add
        || a.mcp_remove != b.mcp_remove
        || a.mcp_remove_config != b.mcp_remove_config
        || a.mcp_ownership != b.mcp_ownership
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
                && r.last_line_contains == new.last_line_contains
                && r.footer_count == new.footer_count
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
            let boxed = |profile: &InputProfile| {
                profile
                    .rendered_cursor
                    .as_ref()?
                    .boxed
                    .as_ref()
                    .map(|frame| (frame.faint_hint, frame.resting_rail_fill))
            };
            let (old_hint, old_fill) = boxed(&was).unwrap_or_default();
            let (new_hint, new_fill) = boxed(&now).unwrap_or_default();
            if (new_hint && !old_hint)
                || new_fill < old_fill
                || (was.working_frame.is_some() && was.working_frame != now.working_frame)
                || (was.boxed_activity.is_some() && was.boxed_activity != now.boxed_activity)
                || was.marks.iter().any(|m| !now.marks.contains(m))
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
                            && old.last_line_contains == new.last_line_contains
                            && old.footer_count == new.footer_count
                            && old.tail == new.tail
                    })
                })
        })
        .cloned()
        .collect()
}

/// The capability fields added after the first manifest release. An entry that omits one keeps
/// what the kind already has; an entry that names it (an empty list, `null`) replaces it.
const CAPABILITY_FIELDS: [&str; 10] = [
    "resume",
    "pane_env",
    "mcp_list",
    "mcp_ownership",
    "mcp_add",
    "mcp_remove",
    "hooks",
    "legacy_hooks",
    "transcript",
    "screen_reply",
];

impl Store {
    /// Parses `text` and, for each built-in kind it overrides, keeps the active entry's capability
    /// fields (resume, MCP registration, hook profiles, transcript) that the text leaves out. A
    /// manifest written before they existed would otherwise replace the whole record and silently
    /// drop them after an upgrade. A field the text does name, even emptied, is taken as written.
    /// MCP registration is kept only for an entry that has a launch command, which it needs.
    pub(super) fn parse_incoming(&self, text: &str) -> Result<Manifest, IncomingError> {
        // JSON is a manifest; anything else must be one TOML agent profile (`profile.rs`).
        let (mut incoming, named): (Manifest, Named) = if text.trim_start().starts_with('{') {
            let incoming: Manifest = serde_json::from_str(text).map_err(IncomingError::Json)?;
            let raw: Value = serde_json::from_str(text).map_err(IncomingError::Json)?;
            (
                incoming,
                Box::new(move |name, field| raw["kinds"][name].get(field).is_some()),
            )
        } else {
            let p = crate::agents::profile::parse(text).map_err(IncomingError::Profile)?;
            let n = p.named;
            let incoming = Manifest {
                version: 1,
                kinds: HashMap::from([(p.id, p.kind)]),
                wrappers: p.wrappers,
                interpreters: p.interpreters,
                launchers: p.launchers,
            };
            (
                incoming,
                Box::new(move |_, field| match field {
                    "hook_launcher_scripts" => n.hook_launcher_scripts,
                    "hook_relaunch_env" => n.hook_relaunch_env,
                    "hook_native_relaunch" => n.hook_native_relaunch,
                    "resume" => n.resume,
                    "pane_env" => n.pane_env,
                    "mcp_list" | "mcp_add" | "mcp_manual_remove" | "mcp_ownership" => n.mcp,
                    // Tracked apart: an `[mcp]` table written before `remove` keeps it.
                    "mcp_remove" | "mcp_remove_config" => n.mcp_remove,
                    "hooks" => n.hooks,
                    "legacy_hooks" => n.legacy_hooks,
                    "transcript" => n.transcript,
                    "screen_reply" => n.screen_reply,
                    _ => false,
                }),
            )
        };
        let stock = Manifest::builtin();
        for (name, kind) in incoming.kinds.iter_mut() {
            let Some(active) = stock
                .kinds
                .contains_key(name)
                .then(|| self.active.manifest.kinds.get(name))
                .flatten()
            else {
                continue;
            };
            let named = |field: &str| named(name.as_str(), field);
            if !named("hook_launcher_scripts") {
                kind.hook_launcher_scripts = active.hook_launcher_scripts.clone();
            }
            if !named("hook_relaunch_env") {
                kind.hook_relaunch_env = active.hook_relaunch_env.clone();
            }
            if !named("hook_native_relaunch") {
                kind.hook_native_relaunch = active.hook_native_relaunch.clone();
            }
            let [
                resume,
                pane_env,
                mcp_list,
                mcp_ownership,
                mcp_add,
                mcp_remove,
                hooks,
                legacy_hooks,
                transcript,
                screen_reply,
            ] = CAPABILITY_FIELDS;
            if !named(resume) {
                kind.resume = active.resume.clone();
            }
            if !named(pane_env) {
                kind.pane_env = active.pane_env.clone();
            }
            if !kind.command.is_empty() {
                if !named(mcp_list) {
                    kind.mcp_list = active.mcp_list.clone();
                }
                if !named(mcp_add) {
                    kind.mcp_add = active.mcp_add.clone();
                }
                if !named("mcp_manual_remove") {
                    kind.mcp_manual_remove = active.mcp_manual_remove.clone();
                }
                // An entry that emptied its listing opted out; a remove form needs the listing.
                if !named(mcp_remove) && !named("mcp_remove_config") && !kind.mcp_list.is_empty() {
                    kind.mcp_remove = active.mcp_remove.clone();
                    if kind.command.first() == active.command.first()
                        && kind.mcp_add == active.mcp_add
                    {
                        kind.mcp_remove_config = active.mcp_remove_config.clone();
                    }
                }
                if !named(mcp_ownership)
                    && kind.command.first() == active.command.first()
                    && kind.mcp_add == active.mcp_add
                    && kind.mcp_list == active.mcp_list
                    && kind.mcp_remove == active.mcp_remove
                {
                    kind.mcp_ownership = active.mcp_ownership.clone();
                }
            }
            if !named(hooks) {
                kind.hooks = active.hooks.clone();
            }
            if !named(legacy_hooks) {
                kind.legacy_hooks = active.legacy_hooks.clone();
            }
            if !named(transcript) {
                kind.transcript = active.transcript.clone().filter(|profile| {
                    profile.command.is_empty() || profile.command.first() == kind.command.first()
                });
                if let Some(transcript) = &mut kind.transcript
                    && let Some(outcome) = &transcript.outcome
                    && !supports_transcript_outcome(kind.hooks.as_ref(), outcome)
                {
                    transcript.outcome = None;
                    if kind
                        .hooks
                        .as_ref()
                        .is_none_or(|hooks| hooks.session_field.is_none())
                    {
                        transcript.session_path = None;
                    }
                }
            }
            if !named(screen_reply) {
                kind.screen_reply = active.screen_reply.clone();
            }
            if name == GENERIC {
                kind.rules = merge_rules(&active.rules, &kind.rules, &kind.drop_rules);
            }
        }
        Ok(incoming)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_profiles_inherit_hook_launcher_metadata() {
        let store = Store::default();
        let json = r#"{"version":1,"kinds":{
            "copilot":{"process_names":["copilot"]},
            "gemini":{"process_names":["gemini"]},
            "opencode":{"process_names":["opencode"]}
        }}"#;
        let incoming = store.parse_incoming(json).unwrap();
        assert_eq!(
            incoming.kinds["copilot"].hook_launcher_scripts,
            ["npm-loader.js"]
        );
        assert_eq!(
            incoming.kinds["gemini"].hook_relaunch_env.as_deref(),
            Some("GEMINI_CLI_NO_RELAUNCH"),
        );
        assert_eq!(
            incoming.kinds["opencode"].hook_native_relaunch,
            store.active.manifest.kinds["opencode"].hook_native_relaunch,
        );

        let toml =
            "id = 'copilot'\nversion = '1'\nengine = 1\n[detect]\nprocess_names = ['copilot']\n";
        let incoming = store.parse_incoming(toml).unwrap();
        assert_eq!(
            incoming.kinds["copilot"].hook_launcher_scripts,
            ["npm-loader.js"]
        );
        let explicit = format!("{toml}hook_launcher_scripts = []\n");
        let incoming = store.parse_incoming(&explicit).unwrap();
        assert!(incoming.kinds["copilot"].hook_launcher_scripts.is_empty());
    }
}
