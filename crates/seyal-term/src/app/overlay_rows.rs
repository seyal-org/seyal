//! The rows of the Keymap and Search Panes overlays: what a binding is called and what Search
//! Panes lists before anything is typed.

use serde_json::{Value, json};

/// Every pane in layout order, shaped like a `session.search` pane result, for the empty query.
pub(super) fn all_pane_results(layout: &Value) -> Vec<Value> {
    let model = &layout["model"];
    let panes = model["panes"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = Vec::new();
    for workspace in model["workspaces"].as_array().into_iter().flatten() {
        for tab in workspace["tabs"].as_array().into_iter().flatten() {
            let mut ids = Vec::new();
            super::tabstrip::collect(&tab["root"], &mut ids);
            for id in ids {
                let Some(pane) = panes.iter().find(|p| p["id"] == id.as_str()) else {
                    continue;
                };
                let title = pane["title_override"]
                    .as_str()
                    .filter(|t| !t.trim().is_empty())
                    .or(pane["title"].as_str())
                    .unwrap_or("");
                out.push(json!({"kind": "pane", "pane": id, "title": title,
                    "tab": tab["id"], "tab_name": tab["name"],
                    "workspace": workspace["id"], "workspace_name": workspace["name"],
                    "cwd": pane["cwd"]}));
            }
        }
    }
    out
}

/// A binding's parameters as words after its title ("next", "right"), none for no parameters.
fn params_text(params: &Value) -> String {
    params
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, v)| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether every field of `preset` is in `params` with the same value.
fn covers(preset: &Value, params: &Value) -> bool {
    preset
        .as_object()
        .is_some_and(|p| !p.is_empty() && p.iter().all(|(k, v)| params[k] == *v))
}

/// Adds `title` (what the palette calls the action, with the binding's own parameter) and `detail`
/// (the parameter words, when the title does not already say them) to each binding. `actions` is
/// `actions.list` with presentation.
pub(super) fn name_bindings(bindings: &mut [Value], actions: &Value) {
    for binding in bindings {
        let id = binding["action"].as_str().unwrap_or("").to_owned();
        let params = binding["params"].clone();
        let shown = actions
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"] == id.as_str())
            .map_or(&Value::Null, |a| &a["presentation"]);
        let mut title = shown["title"].as_str().unwrap_or(&id).to_owned();
        let mut said = false;
        if id == "tab.select" {
            if let Some(index) = params["index"].as_u64() {
                title = format!("Go to Tab {}", index + 1);
                said = true;
            } else if params["last"] == true {
                title = "Go to Last Tab".to_owned();
                said = true;
            }
        } else if let Some(variant) = shown["variants"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| covers(&v["preset"], &params))
        {
            title = variant["title"].as_str().unwrap_or(&title).to_owned();
            said = true;
        }
        binding["title"] = json!(title);
        let detail = if said {
            String::new()
        } else {
            params_text(&params)
        };
        binding["detail"] = json!(detail);
    }
}

/// What a Keymap row says about a conflict (Core's `keys.conflicts`): a narrower context's binding
/// replaces the global one there, and the global binding does something else in that context.
pub(super) fn conflict_mark(binding: &Value, conflicts: &[Value]) -> Option<String> {
    let context = binding["context"].as_str().unwrap_or("global");
    let chord = &binding["chord"];
    let hit = conflicts
        .iter()
        .find(|c| &c["chord"] == chord && (context == "global" || c["context"] == context))?;
    let other = hit["context"].as_str().unwrap_or("another context");
    Some(if context == "global" {
        format!("conflict: does something else in {other}")
    } else {
        format!("conflict: replaces the global key in {other}")
    })
}

/// One line for a key binding that was asked for and not applied (`keys.conflicts` `problems`):
/// where it came from, which key, and why.
pub(super) fn key_problem_text(problem: &Value) -> String {
    let message = problem["message"].as_str().unwrap_or("not applied");
    match problem["source"].as_str() {
        Some("config") => {
            let field = problem["field"].as_str().unwrap_or("keys");
            match problem["line"].as_u64() {
                Some(line) => format!("config.toml line {line}, {field}: {message}"),
                None => format!("config.toml, {field}: {message}"),
            }
        }
        Some("setting") => format!(
            "{} {}: {message}",
            problem["field"].as_str().unwrap_or("setting"),
            problem["chord"].as_str().unwrap_or("")
        ),
        _ => match problem["chord"].as_str().filter(|c| !c.is_empty()) {
            Some(chord) => format!("Saved shortcut {chord}: {message}"),
            None => format!("Saved shortcuts: {message}"),
        },
    }
}

/// The Keymap footer: how many conflicts are marked and how many bindings were not applied, with
/// the first problem spelled out. None when there is neither.
pub(super) fn keymap_footer(conflicts: usize, problems: &[Value]) -> Option<String> {
    let mut parts = Vec::new();
    if conflicts > 0 {
        parts.push(format!(
            "{conflicts} {} (marked)",
            if conflicts == 1 {
                "conflict"
            } else {
                "conflicts"
            }
        ));
    }
    if let Some(first) = problems.first() {
        let more = match problems.len() {
            1 => String::new(),
            n => format!(" (+{} more)", n - 1),
        };
        parts.push(format!("Not applied: {}{more}", key_problem_text(first)));
    }
    (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_number_names_the_tab_and_a_variant_names_its_title() {
        let actions = json!([
            {"name":"tab.select","presentation":{"title":"Go to Tab by Number"}},
            {"name":"pane.split","presentation":{"title":"Split Pane","variants":[
                {"title":"Split Pane Down","preset":{"dir":"down"}}]}},
            {"name":"tab.navigate","presentation":{"title":"Switch Tab"}},
        ]);
        let mut rows = vec![
            json!({"action":"tab.select","params":{"index":0}}),
            json!({"action":"tab.select","params":{"last":true}}),
            json!({"action":"pane.split","params":{"dir":"down"}}),
            json!({"action":"pane.split","params":{"dir":"right"}}),
            json!({"action":"tab.navigate","params":{"direction":"next"}}),
            json!({"action":"mystery.act","params":null}),
        ];
        name_bindings(&mut rows, &actions);
        let got: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r["title"].as_str().unwrap(), r["detail"].as_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("Go to Tab 1", ""),
                ("Go to Last Tab", ""),
                ("Split Pane Down", ""),
                ("Split Pane", "right"),
                ("Switch Tab", "next"),
                ("mystery.act", ""),
            ]
        );
    }

    #[test]
    fn every_pane_is_listed_in_layout_order() {
        let layout = json!({"model":{
            "workspaces":[{"id":"w1","name":"seyal","tabs":[
                {"id":"t1","name":"dev","root":{"type":"split","a":{"pane":"p1"},"b":{"pane":"p2"}}}]}],
            "panes":[{"id":"p2","title":"ls"},{"id":"p1","title":"git","title_override":"main"}]}});
        let rows = all_pane_results(&layout);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "main");
        assert_eq!(rows[1]["pane"], "p2");
        assert_eq!(rows[1]["tab_name"], "dev");
    }

    /// Each kind of key problem reads as where it came from, then what is wrong (#145).
    #[test]
    fn each_key_problem_names_its_source() {
        let config =
            json!({"source":"config","line":4,"field":"keys.bogus","message":"no such command"});
        assert_eq!(
            key_problem_text(&config),
            "config.toml line 4, keys.bogus: no such command"
        );
        let saved = json!({"source":"keybindings","chord":"ctrl+alt+j","message":"the action no longer exists"});
        assert_eq!(
            key_problem_text(&saved),
            "Saved shortcut ctrl+alt+j: the action no longer exists"
        );
        let setting = json!({"source":"setting","field":"palette.favorite_key","context":"palette",
            "chord":"ctrl+d","message":"the palette's favorite key takes this chord, so pane.zoom_toggle never runs there"});
        assert_eq!(
            key_problem_text(&setting),
            "palette.favorite_key ctrl+d: the palette's favorite key takes this chord, so pane.zoom_toggle never runs there"
        );
    }
}
