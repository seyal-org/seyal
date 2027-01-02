//! Machine-readable API schema (SCRIPT-003): every registered action with typed inputs, scope,
//! target declaration and error codes, plus a revision that changes whenever any of it does.
//! Derived from the registry (ADR-0002), so a new action cannot exist without a schema.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    access,
    runtime::{ACTIONS, ActionSpec},
};

/// Error codes an action may return (`ErrorBody::code`). A test keeps this list in step with the
/// codes the source can produce.
pub const ERROR_CODES: &[&str] = &[
    "command_changed",
    "command_unavailable",
    "forbidden",
    "layout_preview_expired",
    "layout_unavailable",
    "namespaces_forbidden",
    "write_failed",
    "task_text_gone",
    "not_ready",
    "would_deadlock",
    "unsupported_driver",
    "adapter_error",
    "adapter_timeout",
    "checkout_changed",
    "cross_workspace_disabled",
    "dependency_failed",
    "evidence_unavailable",
    "invalid_profile",
    "partial_effect",
    "persistence_unavailable",
    "request_capacity",
    "request_conflict",
    "shared_writer",
    "stale_submission",
    "target_changed",
    "unsupported_capability",
    "orphaned",
    "protected_target",
    "report_changed",
    "hook_profile_changed",
    "screen_changed",
    "foreground_changed",
    "turn_replaced",
    "duplicate_chunk",
    "incomplete",
    "missing_chunk",
    "replay",
    "no_image",
    "image_too_large",
    "timeout",
    "browser_closed",
    "browser_failed",
    "browser_unavailable",
    "navigation_failed",
    "not_clickable",
    "not_fillable",
    "script_error",
    "stale_ref",
    "transport_error",
    "excluded_overwrite",
    "not_made_by_seyal",
    "checkpoint_root_mismatch",
    "checkpoint_root_unproven",
    "nothing_to_verify",
    "untrusted_ownership",
    "not_a_repository",
    "handoff_failed",
    "pack_disabled",
    "stale_preview",
    "unavailable",
    "persist_failed",
    "store_frozen",
    "migration_failed",
    "auth_failed",
    "bad_token",
    "busy",
    "cancelled",
    "commit_failed",
    "confirm_required",
    "conflict",
    "edit_conflict",
    "copy_failed",
    "denied",
    "disabled",
    "expired",
    "git_failed",
    "hash_mismatch",
    "internal",
    "incompatible",
    "locked",
    "incompatible_protocol",
    "foreign_channel",
    "state_channel_mismatch",
    "missing_feature",
    "policy",
    "quota",
    "verification",
    "host_key",
    "network",
    "connection_dropped",
    "connect_failed",
    "ref_unresolved",
    "panic",
    "integrity_failed",
    "revision_changed",
    "invalid_index",
    "invalid_manifest",
    "invalid_params",
    "invalid_config_path",
    "invalid_reply",
    "invalid_state",
    "invalid_view",
    "io",
    "io_failed",
    "limit",
    "no_remote",
    "no_rule",
    "not_active",
    "not_approved",
    "not_blocked",
    "not_configured",
    "not_found",
    "nothing_to_commit",
    "plugin_failed",
    "pr_failed",
    "private",
    "refused",
    "remote_failed",
    "resize_failed",
    "restore_failed",
    "secret_unavailable",
    "spawn_failed",
    "stale_plan",
    "task_stopped",
    "too_large",
    "unknown_method",
    "unsupported",
    // Codes the source raises in rustfmt's split form `err(\n "code"`, which the completeness
    // scan in tests/fr_a.rs did not see before F13; listed here as the contract.
    "active_writer",
    "agent_replaced",
    "already_done",
    "ambiguous",
    "approval_required",
    "approval_pending",
    "bad_nonce",
    "base_mismatch",
    "blocked",
    "confirmation_mismatch",
    "confirmation_required",
    "conflicts",
    "depth",
    "dirty_base",
    "fetch_failed",
    "forward_failed",
    "gate_not_satisfied",
    "gh_unavailable",
    "human_active",
    "person_draft",
    "in_progress",
    "limit_depth",
    "limit_fanout",
    "mailbox_full",
    "missing_scope",
    "merge_failed",
    "mutated",
    "no_grant",
    "no_keys",
    "no_responder",
    "not_at_turn_boundary",
    "not_connected",
    "not_fast_forward",
    "not_installed",
    "not_pushed",
    "not_resumable",
    "nothing_to_send",
    "outcome_uncertain",
    "port_in_use",
    "protected",
    "push_failed",
    "reserved_key",
    "resize_denied",
    "review_required",
    "shutting_down",
    "review_recipient_changed",
    "stale",
    "stale_prompt",
    "already_decided",
    "taken_over",
    "tool_error",
    "unsupported_flag",
    "unsupported_option",
    "unsupported_version",
    "untrusted_repository",
    "version",
    "weakens_approvals",
    "nested_worktree",
];

/// Splits at top-level commas, ignoring commas inside brackets, braces and quotes.
fn split_top(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quote) = (vec![], String::new(), 0i32, None::<char>);
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '[' | '{' | '(') => depth += 1,
            (None, ']' | '}' | ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

/// Inputs from a params summary such as `{session, text?, mode?:'a'|'b', n?=3}`. Every named
/// parameter becomes `{name, required, type, default?}`; the type is the declared hint, else `any`.
pub fn parse_inputs(params: &str) -> Vec<Value> {
    let t = params.trim();
    let inner = t.strip_prefix('{').unwrap_or(t);
    let inner = inner.strip_suffix('}').unwrap_or(inner);
    let mut out = vec![];
    for item in split_top(inner) {
        // `a?|b?` lists alternatives; each is optional on its own.
        let alts = item.split('|').collect::<Vec<_>>();
        let alt = alts.len() > 1 && alts.iter().all(|a| a.trim().ends_with('?'));
        let item = if alt { alts[0] } else { item.as_str() };
        let item = item.trim();
        let name: String = item
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let rest = &item[name.len()..];
        let required = !rest.starts_with('?');
        let rest = rest.trim_start_matches('?');
        let (ty, default) = match rest.split_once('=') {
            Some((a, d)) => (a.trim_start_matches(':'), Some(d.trim())),
            None => (rest.trim_start_matches(':'), None),
        };
        let ty = if ty.trim().is_empty() {
            "any"
        } else {
            ty.trim()
        };
        let mut v = json!({"name": name, "required": required, "type": ty});
        if let Some(d) = default {
            v["default"] = json!(d);
        }
        out.push(v);
        if alt {
            for a in &alts[1..] {
                let n: String = a
                    .trim()
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !n.is_empty() {
                    out.push(json!({"name": n, "required": false, "type": "any"}));
                }
            }
        }
    }
    out
}

fn descriptor_params(a: &ActionSpec) -> &str {
    // These four method strings are frozen client descriptors. The registry keeps typed hints
    // for validation and invocation; only this compatibility projection retains the old spelling.
    match a.name {
        "agent.handover" => {
            "{from?, to?, new?:{kind?, argv?, name?, placement?, cwd?, worktree?}, task, preview_id?, holder?, access?:read|write, worktree?:boolean, share?:boolean, context?:{notes?, files?:[path], git?:path|true, recap?}, delivery_timeout_secs?}"
        }
        "agent.task" => {
            "{to?, new?, thread?, task, title?, request_id?, expected_target_identity?:[device,inode], access?:read|write, worktree?:boolean, share?:boolean, driver?:pty|acp|auto, context?:{notes?, files?, git?, recap?, results?:[task]}, after?:[task], reply?, verify?:{command, timeout_secs?}, close?, deadline_secs?, delivery_timeout_secs?, wake?, from?}"
        }
        "agent.await" => "{tasks:[task], mode?, timeout_ms?, from?}",
        "agent.task_cancel" => "{task, tree?}",
        _ => a.params,
    }
}

fn method(a: &ActionSpec) -> Value {
    let targets: Vec<Value> = access::target_params(a.name)
        .into_iter()
        .map(|(p, k)| json!({"param": p, "kind": k}))
        .collect();
    let policy = crate::policy::of(a)
        .map(|p| crate::policy::describe(a.name, &p))
        .unwrap_or_else(|| json!({"effect": null, "denied": "no policy declared"}));
    let params = descriptor_params(a);
    json!({
        "name": a.name, "scope": a.scope, "description": a.description, "policy": policy,
        "params": params, "inputs": parse_inputs(params),
        "target": {"class": access::target_class(a.name), "params": targets},
        "mutating": a.scope != "read",
        // The contract, by decision (docs/security.md, #27): results are not typed per action.
        "result": {"type": "json"},
    })
}

/// The schema of `specs`. `revision` is a hash of every method's contract, so any change to an
/// action's name, scope, parameters or targets changes it.
pub fn build(specs: &[ActionSpec]) -> Value {
    let mut methods: Vec<Value> = specs.iter().map(method).collect();
    methods.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let canon: Vec<Value> = methods
        .iter()
        .map(|m| json!([m["name"], m["scope"], m["params"], m["target"], m["policy"]]))
        .collect();
    let mut h = Sha256::new();
    h.update(
        json!([
            crate::proto::VERSION,
            canon,
            ERROR_CODES,
            crate::policy::POLICY_REVISION
        ])
        .to_string(),
    );
    let revision: String = h
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    json!({
        "schema": "seyal.api", "protocol": crate::proto::VERSION, "revision": revision,
        "policy_revision": crate::policy::POLICY_REVISION,
        "envelope": {"request": {"id": "u64", "method": "string", "params": "object"},
            "response": {"id": "u64 (echoes the request id)", "ok": "bool", "result": "json", "error": {"code": "string", "message": "string"}}},
        "errors": ERROR_CODES, "methods": methods,
    })
}

/// The MCP tool name of an action (`seyal_<action with underscores>`).
pub(crate) fn tool_name(action: &str) -> String {
    format!("seyal_{}", action.replace('.', "_"))
}

pub(crate) fn action_name(tool: &str) -> Option<&'static str> {
    static NAMES: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
        let mut names = HashMap::new();
        for action in ACTIONS.iter() {
            names
                .entry(action.name.replace('.', "_"))
                .or_insert(action.name);
        }
        names
    });
    NAMES
        .get(tool.strip_prefix("seyal_").unwrap_or(tool))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::{ERROR_CODES, descriptor_params};
    use serde_json::{Value, json};

    #[test]
    fn cross_folder_preview_lock_and_staleness_are_in_the_wire_schema() {
        assert!(ERROR_CODES.contains(&"pack_disabled"));
        assert!(ERROR_CODES.contains(&"stale_preview"));
    }

    #[test]
    fn orchestration_schema_uses_frozen_descriptors_without_changing_typed_specs() {
        let schema = super::build(&crate::runtime::ACTIONS);
        for action in [
            "agent.task",
            "agent.await",
            "agent.task_cancel",
            "agent.handover",
        ] {
            let spec = crate::runtime::ACTIONS
                .iter()
                .find(|spec| spec.name == action)
                .unwrap();
            let method = schema["methods"]
                .as_array()
                .unwrap()
                .iter()
                .find(|method| method["name"] == action)
                .unwrap();
            assert_eq!(method["params"], descriptor_params(spec));
            assert_eq!(
                method["inputs"],
                json!(super::parse_inputs(descriptor_params(spec)))
            );
            let signature = |inputs: Vec<Value>| {
                inputs
                    .iter()
                    .map(|input| {
                        (
                            input["name"].as_str().unwrap().to_owned(),
                            input["required"].as_bool().unwrap(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                signature(super::parse_inputs(descriptor_params(spec))),
                signature(super::parse_inputs(spec.params)),
                "published and typed descriptors retain the same fields for {action}"
            );
            assert_ne!(
                spec.params,
                descriptor_params(spec),
                "typed registry remains distinct for {action}"
            );
        }
        assert!(
            crate::runtime::ACTIONS
                .iter()
                .find(|s| s.name == "agent.task")
                .unwrap()
                .params
                .contains("task:string")
        );
        assert!(
            crate::runtime::ACTIONS
                .iter()
                .find(|s| s.name == "agent.await")
                .unwrap()
                .params
                .contains("timeout_ms?:integer")
        );
        let task = crate::runtime::ACTIONS
            .iter()
            .find(|s| s.name == "agent.task")
            .unwrap();
        assert!(task.params.contains("request_id?:string"));
        assert!(
            task.params
                .contains("expected_target_identity?:[integer,integer]")
        );
        let handover = crate::runtime::ACTIONS
            .iter()
            .find(|s| s.name == "agent.handover")
            .unwrap();
        assert!(handover.params.contains("preview_id?:string"));
        assert!(handover.params.contains("holder?:string"));
    }
}
