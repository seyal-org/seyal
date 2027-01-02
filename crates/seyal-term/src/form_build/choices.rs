//! P20 I5.1: forms that asked for an id or a typed word now offer what Seyal knows. The lists
//! are read from Core when the form opens (`fetch`), kept in the form's context (`fill`) and
//! become a field (`field`). A list Core could not give leaves the typed field it was.

use serde_json::{Value, json};

use super::{Choice, Context, Control, Field};
use crate::app::dispatch::ServiceWorker;

const REQUESTS: &str = "request.answer.id";
const GROUPS: &str = "host.rename_group.from";
const BINDINGS: &str = "keys.unbind.chord";
const KINDS: &str = "agent.kind";
const CHECKPOINTS: &str = "checkpoint.restore.id";
const FILES: &str = "diff.view.file";
const COMMANDS: &str = "keys.bind.action";

/// Whether the form of `action` is given lists by [`fetch`].
pub(in crate::app) fn reads_choices(action: &str) -> bool {
    matches!(
        action,
        "request.answer"
            | "host.rename_group"
            | "keys.unbind"
            | "keys.bind"
            | "hooks.install"
            | "hooks.uninstall"
            | "resume.recovery"
            | "checkpoint.restore"
            | "diff.view"
    )
}

/// Reads, on the service worker, what `ask` needs to offer.
pub(in crate::app) fn fetch(
    worker: &mut ServiceWorker,
    ask: &str,
    cwd: Option<&str>,
    out: &mut Value,
) {
    match ask {
        "hooks.install" | "hooks.uninstall" | "resume.recovery" => {
            out["kinds"] = worker
                .call("agent.presets", json!({}))
                .unwrap_or(Value::Null)
        }
        "checkpoint.restore" if cwd.is_some() => {
            out["checkpoints"] = worker
                .call("checkpoint.list", json!({"path": cwd}))
                .unwrap_or(Value::Null)
        }
        "diff.view" if cwd.is_some() => {
            out["changes"] = worker
                .call("changes.get", json!({"path": cwd}))
                .unwrap_or(Value::Null)
        }
        "keys.bind" => {
            let mut all = Vec::new();
            for offset in [0, 100, 200, 300] {
                let page = worker
                    .call(
                        "actions.search",
                        json!({"query":"","visibility":["primary","advanced"],"catalogued":true,
                            "limit":100,"offset":offset}),
                    )
                    .unwrap_or(Value::Null);
                all.extend(page["results"].as_array().cloned().unwrap_or_default());
            }
            out["commands"] = Value::Array(all);
        }
        "request.answer" => {
            out["requests"] = worker
                .call("request.list", json!({"status": "pending"}))
                .unwrap_or(Value::Null)
        }
        "host.rename_group" => {
            out["hosts"] = worker.call("host.list", json!({})).unwrap_or(Value::Null)
        }
        "keys.unbind" => {
            out["bindings"] = worker.call("keys.list", json!({})).unwrap_or(Value::Null)
        }
        _ => {}
    }
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value
        .as_array()
        .or_else(|| value["items"].as_array())
        .into_iter()
        .flatten()
}

/// Turns what `fetch` read into choices.
pub(in crate::app) fn fill(fetched: &Value, ctx: &mut Context) {
    let requests: Vec<Choice> = items(&fetched["requests"])
        .filter_map(|r| {
            let mut c = Choice::new(
                r["id"].as_str()?,
                crate::app::panels::plain(r["title"].as_str()?, 80),
            );
            c.detail = r["agent"].as_str().map(|agent| format!("From {agent}"));
            Some(c)
        })
        .collect();
    let mut groups: Vec<String> = items(&fetched["hosts"])
        .filter_map(|h| {
            h["group"]
                .as_str()
                .filter(|g| !g.is_empty())
                .map(str::to_owned)
        })
        .collect();
    groups.sort();
    groups.dedup();
    let bindings: Vec<Choice> = items(&fetched["bindings"]["bindings"])
        .filter(|b| b["source"] == "user")
        .filter_map(|b| {
            let chord = b["chord"].as_str()?;
            let mut c = Choice::new(chord, chord);
            c.detail = b["action"].as_str().map(str::to_owned);
            Some(c)
        })
        .collect();
    let kinds: Vec<Choice> = items(&fetched["kinds"])
        .filter_map(|k| {
            let kind = k["kind"].as_str()?;
            let mut c = Choice::new(kind, kind);
            if k["installed"] == false {
                c.badge = Some("Not installed".into());
            }
            Some(c)
        })
        .collect();
    // Newest first, as git lists them; the id is what Core takes and the words are Seyal's.
    let checkpoints: Vec<Choice> = items(&fetched["checkpoints"])
        .filter_map(|id| {
            let id = id.as_str().or_else(|| id["id"].as_str())?;
            let short: String = id.chars().take(12).collect();
            let mut c = Choice::new(id, short);
            c.detail = Some("Restore point".into());
            Some(c)
        })
        .collect();
    let files: Vec<Choice> = items(&fetched["changes"]["files"])
        .filter_map(|f| {
            let path = f["path"].as_str()?;
            let mut c = Choice::new(path, crate::app::panels::plain(path, 120));
            c.detail = f["status"].as_str().map(str::to_owned);
            Some(c)
        })
        .collect();
    let mut commands: Vec<Choice> = items(&fetched["commands"])
        .filter_map(|r| {
            let title = r["title"].as_str()?.trim_end_matches('\u{2026}');
            Some(Choice::new(
                r["id"].as_str().or_else(|| r["name"].as_str())?,
                title,
            ))
        })
        .collect();
    commands.sort_by(|a, b| a.label.cmp(&b.label));
    commands.dedup_by(|a, b| a.value == b.value);
    for (key, list) in [
        (KINDS, kinds),
        (CHECKPOINTS, checkpoints),
        (FILES, files),
        (COMMANDS, commands),
        (REQUESTS, requests),
        (
            GROUPS,
            groups
                .iter()
                .map(|g| Choice::new(g.as_str(), g.as_str()))
                .collect(),
        ),
        (BINDINGS, bindings),
    ] {
        ctx.extra.insert(key.to_owned(), list);
    }
}

/// The field for `name` of `action`, when Seyal can offer its answers.
pub(in crate::app) fn field(action: &str, name: &str, ctx: &Context) -> Option<Field> {
    let (label, key) = match (action, name) {
        ("request.answer", "id") => ("Request", REQUESTS),
        ("host.rename_group", "from") => ("Group", GROUPS),
        ("keys.unbind", "chord") => ("Shortcut", BINDINGS),
        ("hooks.install" | "hooks.uninstall", "agent") => ("Agent", KINDS),
        ("resume.recovery", "kind") => ("Agent Type", KINDS),
        ("checkpoint.restore", "id") => ("Restore point", CHECKPOINTS),
        ("diff.view", "file") => ("Changed file", FILES),
        ("keys.bind", "action") => ("Command", COMMANDS),
        ("checkpoint.create", "path") => {
            let mut field = Field::new(name, "Folder", Control::Folder);
            field.kind = Some("folder".into());
            field.text = ctx.cwd.clone().unwrap_or_default();
            return Some(field);
        }
        ("bridge.install", "path") => {
            let mut field = Field::new(name, "Descriptor file", Control::Folder);
            field.kind = Some("file".into());
            field.placeholder = Some("Choose a file or enter its path".into());
            return Some(field);
        }
        ("pane.attach", "dir") => {
            let mut field = Field::new(
                name,
                "Direction",
                Control::Choice(vec![
                    Choice::new("right", "Right"),
                    Choice::new("down", "Down"),
                ]),
            );
            field.optional = true;
            return Some(field);
        }
        _ => return None,
    };
    let list = ctx.extra.get(key).filter(|list| !list.is_empty())?;
    let mut field = Field::new(name, label, Control::Pick(list.clone()));
    field.unset = true;
    Some(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_a_group_and_a_shortcut_are_chosen_not_typed() {
        let mut ctx = Context::default();
        fill(
            &json!({
                "requests": [{"id": "r1", "title": "Allow it?", "agent": "claude"}],
                "hosts": [{"group": "prod"}, {"group": "prod"}, {"group": ""}],
                "bindings": {"bindings": [
                    {"chord": "cmd+j", "action": "x", "source": "user"},
                    {"chord": "cmd+k", "action": "y", "source": "default"}]}
            }),
            &mut ctx,
        );
        for (action, name, expect) in [
            ("request.answer", "id", 1),
            ("host.rename_group", "from", 1),
            ("keys.unbind", "chord", 1),
        ] {
            let field = field(action, name, &ctx).expect(action);
            assert!(matches!(field.control, Control::Pick(_)), "{action}");
            assert_eq!(field.options().len(), expect, "{action}");
        }
        assert!(field("pane.attach", "dir", &ctx).is_some());
        let mut ctx = Context::default();
        fill(
            &json!({
                "kinds": [{"kind": "claude", "installed": true}, {"kind": "codex", "installed": false}],
                "checkpoints": ["0123456789abcdef", "fedcba9876543210"],
                "changes": {"files": [{"path": "src/a.rs", "status": "M"}]},
                "commands": [{"id": "pane.split", "title": "Split Pane"}]
            }),
            &mut ctx,
        );
        for (action, name, expect) in [
            ("hooks.install", "agent", 2),
            ("hooks.uninstall", "agent", 2),
            ("resume.recovery", "kind", 2),
            ("checkpoint.restore", "id", 2),
            ("diff.view", "file", 1),
            ("keys.bind", "action", 1),
        ] {
            let field = field(action, name, &ctx).expect(action);
            assert_eq!(field.options().len(), expect, "{action}");
        }
        for (action, name) in [("checkpoint.create", "path"), ("bridge.install", "path")] {
            let field = field(action, name, &ctx).expect(action);
            assert_eq!(
                field.control,
                Control::Folder,
                "{action}: the folder chooser"
            );
        }
        assert!(
            field("keys.unbind", "chord", &Context::default()).is_none(),
            "nothing known: typed"
        );
    }
}
