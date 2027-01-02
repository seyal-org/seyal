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
        // `keys.unbind` takes a chord and acts on the global context: only those are offered, so
        // the one chosen is the one removed.
        .filter(|b| b["source"] == "user" && b["context"].as_str().is_none_or(|c| c == "global"))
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
    // A restore point's id is `label-milliseconds`: its label and when it was made, newest first.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut made: Vec<(u64, Choice)> = items(&fetched["checkpoints"])
        .filter_map(|id| {
            let id = id.as_str().or_else(|| id["id"].as_str())?;
            let (label, at) = match id.rsplit_once('-') {
                Some((label, ms)) if ms.chars().all(|c| c.is_ascii_digit()) && !ms.is_empty() => {
                    (label, ms.parse::<u64>().ok()?)
                }
                _ => (id, 0),
            };
            let mut c = Choice::new(id, crate::app::panels::plain(label, 80));
            c.detail = Some(if at == 0 {
                "Restore point".to_owned()
            } else {
                age(now.saturating_sub(at))
            });
            Some((at, c))
        })
        .collect();
    made.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let checkpoints: Vec<Choice> = made.into_iter().map(|(_, c)| c).collect();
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

/// How long ago, in words.
fn age(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => "Made just now".into(),
        1 => "Made 1 minute ago".into(),
        2..60 => format!("Made {minutes} minutes ago"),
        60..120 => "Made 1 hour ago".into(),
        120..1440 => format!("Made {} hours ago", minutes / 60),
        1440..2880 => "Made yesterday".into(),
        _ => format!("Made {} days ago", minutes / 1440),
    }
}

/// Fields a form gets besides the ones Core declares: the typed way round a list, so what 1.0.0
/// took by typing (a restore point of another folder) still can be typed.
pub(in crate::app) fn extend(action: &str, form: &mut super::Form) {
    let (target, label, help) = match action {
        "checkpoint.restore" => (
            "id",
            "Or type a restore point id",
            "The list is for the folder above as it was when this opened. For another folder, type the id.",
        ),
        "diff.view" => (
            "file",
            "Or type a file path",
            "The list is the changed files of the folder above as it was when this opened.",
        ),
        "keys.bind" => (
            "action",
            "Or type a command id",
            "Any command Seyal has, such as pane.zoom, even if it is not in the list.",
        ),
        _ => return,
    };
    let Some(at) = form
        .fields
        .iter()
        .position(|f| f.key == target && matches!(f.control, Control::Pick(_)))
    else {
        return;
    };
    let mut typed = Field::new(&format!("{target}_typed"), label, Control::Text);
    typed.optional = true;
    typed.typed_into = Some(target.to_owned());
    typed.help = Some(help.into());
    form.fields.insert(at + 1, typed);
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
    fn only_global_shortcuts_are_offered_and_restore_points_are_told_apart_newest_first() {
        let mut ctx = Context::default();
        fill(
            &json!({
                "bindings": {"bindings": [
                    {"chord": "ctrl+shift+d", "context": "palette", "action": "x", "source": "user"},
                    {"chord": "ctrl+b d", "context": "global", "action": "y", "source": "user"}]},
                "checkpoints": ["before-refactor-1000", "before-refactor-9000", "other-5000"]
            }),
            &mut ctx,
        );
        let unbind = field("keys.unbind", "chord", &ctx).unwrap();
        let chords: Vec<&str> = unbind.options().iter().map(|c| c.value.as_str()).collect();
        assert_eq!(chords, ["ctrl+b d"], "the chosen one is the one removed");
        let points = field("checkpoint.restore", "id", &ctx).unwrap();
        let labels: Vec<(&str, &str)> = points
            .options()
            .iter()
            .map(|c| (c.label.as_str(), c.value.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                ("before-refactor", "before-refactor-9000"),
                ("other", "other-5000"),
                ("before-refactor", "before-refactor-1000"),
            ],
            "newest first, the whole label, the full id"
        );
    }

    #[test]
    fn an_id_can_still_be_typed_beside_the_list() {
        let mut ctx = Context::default();
        fill(&json!({"checkpoints": ["a-1000"]}), &mut ctx);
        let mut form = crate::app::form::Form::new(
            "checkpoint.restore",
            "Go Back",
            "Go Back",
            vec![field("checkpoint.restore", "id", &ctx).unwrap()],
        );
        extend("checkpoint.restore", &mut form);
        assert_eq!(form.fields.len(), 2);
        assert!(!form.validate(), "nothing chosen and nothing typed");
        form.fields[1].text = "other-77".into();
        form.field_changed(1);
        assert!(form.validate(), "a typed id stands in for the choice");
        assert_eq!(form.values()["id"], "other-77");
        assert!(!form.values().contains_key("id_typed"));
        // Typing cleared the choice; choosing again clears what was typed.
        assert!(form.fields[0].picked().is_none());
        assert!(form.select(0, 0));
        assert!(form.fields[1].text.is_empty());
        assert_eq!(form.values()["id"], "a-1000");
        // Typing once more: only the typed id is sent.
        form.fields[1].text = "x-1".into();
        form.field_changed(1);
        assert_eq!(form.values()["id"], "x-1");
    }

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
