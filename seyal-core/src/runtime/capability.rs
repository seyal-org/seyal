//! Capability registry (WORK-008): one queryable record per operation across the API, CLI and
//! MCP surfaces, derived from the action registry so it cannot drift from what runs.
//!
//! Declared: name, description, parameters (parsed from the declared parameter summary),
//! required scope, the parameters that name targets, side-effect class. Observed: the JSON type
//! of the last successful result. Result *shapes* are not declared anywhere in the registry, so
//! none is claimed; `result.observed` stays null for an action that has not run yet.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::runtime::str_arg;
use crate::{
    access,
    runtime::{ACTIONS, ActionSpec, CallResult, Runtime, err},
};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "capability.list",
        description: "Operations across API, CLI and MCP with parameters, scope, target parameters, side effects and the observed result type. Filter by scope, effect (read|write) or text",
        scope: "read",
        params: "{scope?, effect?, query?, limit?}",
    },
    ActionSpec {
        name: "capability.get",
        description: "One operation's registry record",
        scope: "read",
        params: "{name}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| match m {
        "capability.get" => {
            let n = str_arg(&p, "name")?;
            ACTIONS
                .iter()
                .find(|a| a.name == n)
                .map(|a| record(rt, a))
                .ok_or_else(|| err("not_found", format!("no action {n}")))
        }
        _ => list(rt, &p),
    })
}

/// Splits a parameter summary such as `{a, b?, c:[string], d?:x|y}` at top-level commas.
fn parse_params(summary: &str) -> Vec<Value> {
    let inner = summary.trim().trim_start_matches('{').trim_end_matches('}');
    let (mut parts, mut depth, mut cur) = (vec![], 0i32, String::new());
    for c in inner.chars() {
        match c {
            '[' | '{' | '(' => depth += 1,
            ']' | '}' | ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    parts.push(cur);
    parts
        .iter()
        .filter_map(|p| {
            let p = p.trim();
            let name: String = p
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() {
                return None;
            }
            let rest = &p[name.len()..];
            let required = !rest.starts_with('?');
            let ty = rest.trim_start_matches('?').trim_start_matches(':').trim();
            Some(
                json!({"name": name, "required": required, "type": (!ty.is_empty()).then_some(ty)}),
            )
        })
        .collect()
}

fn effect(scope: &str) -> (&'static str, &'static str) {
    match scope {
        "read" => ("read", "observes state; changes nothing"),
        "input" => ("write", "sends input to a terminal or agent"),
        "task" => ("write", "starts or controls background work"),
        "control" => ("write", "changes layout, sessions or records"),
        "admin" => ("write", "changes daemon state, privacy or configuration"),
        _ => ("write", "privileged or irreversible: approval scope"),
    }
}

fn record(rt: &Arc<Runtime>, a: &ActionSpec) -> Value {
    let (class, detail) = effect(a.scope);
    let targets: Vec<Value> = access::target_params(a.name)
        .into_iter()
        .map(|(k, kind)| json!({"param": k, "kind": kind}))
        .collect();
    let observed = rt
        .more
        .observed
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(a.name)
        .copied();
    json!({"name": a.name, "description": a.description,
        "surfaces": {"api": a.name, "cli": format!("seyalctl {} '<json>'", a.name), "mcp": a.name.replace('.', "_")},
        "params": parse_params(a.params), "params_summary": a.params,
        "permissions": {"scope": a.scope, "targets": targets, "open_to_restricted": access::OPEN.contains(&a.name),
            "classified": access::is_classified(a.name)},
        "side_effects": {"class": class, "detail": detail},
        "result": {"observed": observed, "declared": null,
            "note": "result shapes are not declared; observed is the JSON type of the last successful call"}})
}

fn list(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let scope = p["scope"].as_str();
    let eff = p["effect"].as_str();
    if eff.is_some_and(|e| e != "read" && e != "write") {
        return Err(err("invalid_params", "effect is read or write"));
    }
    let q = p["query"].as_str().map(str::to_lowercase);
    let limit = p["limit"].as_u64().unwrap_or(500).min(2000) as usize;
    let items: Vec<Value> = ACTIONS
        .iter()
        .filter(|a| scope.is_none_or(|s| a.scope == s))
        .filter(|a| eff.is_none_or(|e| effect(a.scope).0 == e))
        .filter(|a| {
            q.as_ref().is_none_or(|q| {
                a.name.to_lowercase().contains(q) || a.description.to_lowercase().contains(q)
            })
        })
        .take(limit)
        .map(|a| record(rt, a))
        .collect();
    Ok(json!({"count": items.len(), "capabilities": items}))
}

/// JSON type name of a result, for the observed record.
pub(crate) fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::parse_params;

    #[test]
    fn parameter_summaries_parse_with_nesting() {
        let p = parse_params("{session, text?, argv:[string], target?:{a?, b}, mode?:x|y}");
        let names: Vec<&str> = p.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["session", "text", "argv", "target", "mode"]);
        assert_eq!(p[0]["required"], true);
        assert_eq!(p[1]["required"], false);
        assert_eq!(p[2]["type"], "[string]");
        assert_eq!(p[4]["type"], "x|y");
        assert!(parse_params("{}").is_empty());
    }
}
