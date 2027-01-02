//! P20 I5.1: forms that asked for an id or a typed word now offer what Seyal knows. The lists
//! are read from Core when the form opens (`fetch`), kept in the form's context (`fill`) and
//! become a field (`field`). A list Core could not give leaves the typed field it was.

use serde_json::{Value, json};

use super::{Choice, Context, Control, Field};
use crate::app::dispatch::ServiceWorker;

const REQUESTS: &str = "request.answer.id";
const GROUPS: &str = "host.rename_group.from";
const BINDINGS: &str = "keys.unbind.chord";

/// Reads, on the service worker, what `ask` needs to offer.
pub(in crate::app) fn fetch(worker: &mut ServiceWorker, ask: &str, out: &mut Value) {
    match ask {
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
    for (key, list) in [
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
        assert!(
            field("keys.unbind", "chord", &Context::default()).is_none(),
            "nothing known: typed"
        );
    }
}
