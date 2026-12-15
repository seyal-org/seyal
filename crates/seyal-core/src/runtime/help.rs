//! `help`: usage text generated from the action registry.

use crate::runtime::ACTIONS;
use crate::runtime::ActionSpec;
use serde_json::Value;
use serde_json::json;

/// Closest registered names, for "did you mean".
pub(crate) fn near(specs: &[ActionSpec], name: &str) -> Vec<&'static str> {
    let head = name.split('.').next().unwrap_or("");
    specs
        .iter()
        .map(|a| a.name)
        .filter(|n| n.starts_with(head) || n.contains(name))
        .take(6)
        .collect()
}

/// `seyalctl help [action]` data, shared by the CLI (offline) and the `help` action.
pub fn help_json(action: Option<&str>) -> Result<Value, (String, String)> {
    help_for_specs(&ACTIONS, action)
}

pub(crate) fn help_for_specs(
    specs: &[ActionSpec],
    action: Option<&str>,
) -> Result<Value, (String, String)> {
    let one = |a: &ActionSpec| {
        let tool = a.name.replace('.', "_");
        json!({"name": a.name, "description": a.description, "scope": a.scope, "params": a.params,
            "mcp_tool": tool, "example": format!("seyalctl {} '{}'", a.name, example_params(a.params))})
    };
    match action {
        None => Ok(json!(specs.iter().map(one).collect::<Vec<_>>())),
        Some(n) => specs.iter().find(|a| a.name == n).map(one).ok_or_else(|| {
            (
                "not_found".into(),
                format!("no action {n}; similar: {:?}", near(specs, n)),
            )
        }),
    }
}

/// `{a, b?}` -> `{"a":"<a>"}` : required keys only.
pub(crate) fn example_params(p: &str) -> String {
    let inner = p.trim().trim_start_matches('{').trim_end_matches('}');
    let mut m = serde_json::Map::new();
    for part in inner.split(',') {
        let k = part.trim().split([':', '?', '=', ' ']).next().unwrap_or("");
        if k.is_empty()
            || part.contains('?')
            || k.starts_with('.')
            || k.starts_with('|')
            || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        m.insert(k.into(), json!(format!("<{k}>")));
    }
    Value::Object(m).to_string()
}

pub fn help_text(a: &Value) -> String {
    format!(
        "{}  [scope: {}]\n  {}\n  params:  {}\n  example: {}\n  mcp tool: {}\n",
        a["name"].as_str().unwrap_or(""),
        a["scope"].as_str().unwrap_or(""),
        a["description"].as_str().unwrap_or(""),
        a["params"].as_str().unwrap_or(""),
        a["example"].as_str().unwrap_or(""),
        a["mcp_tool"].as_str().unwrap_or("")
    )
}
