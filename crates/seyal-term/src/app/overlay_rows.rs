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
}
