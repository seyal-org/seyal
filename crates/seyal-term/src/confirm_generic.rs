//! The plain-language card for an action that needs confirmation and has no card of its own.
//!
//! It is derived from what Core's registry says about the action (description, parameters and
//! their types), never from a raw id: the title is verb-first ("Delete privacy?" from
//! `privacy.delete`), every parameter the person is about to send is listed, and Core's own
//! confirm value is read from the parameter's schema type: a flag (`true`) or the one word
//! Core accepts (`"delete"`). Typed confirmation (type the exact word shown) exists for two
//! cases only: deleting stored data, and removing a worktree that has uncommitted changes.

use serde_json::{Value, json};

use super::confirm::{Confirm, Rich, Typed};

/// What the registry offers for one action (an `actions.list` entry), if it was found.
pub(crate) fn entry<'a>(actions: &'a [Value], name: &str) -> Option<&'a Value> {
    actions.iter().find(|a| a["name"] == name)
}

/// What Core wants for `confirm`: a flag, one fixed word, or a value only the person can supply
/// (the digest a preview showed). A value is never guessed and never shown as a plain card.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Flag,
    Word(String),
    Value,
}

pub(crate) fn kind(entry: Option<&Value>) -> Kind {
    let declared = entry
        .and_then(|e| e["inputs"].as_array())
        .and_then(|inputs| inputs.iter().find(|a| a["name"] == "confirm"));
    let ty = declared.and_then(|a| a["type"].as_str()).map(str::trim);
    match confirm_value(entry) {
        Value::String(word) => Kind::Word(word),
        _ if declared.is_some_and(|a| a["required"] == true) && ty == Some("any") => Kind::Value,
        _ => Kind::Flag,
    }
}

/// Whether the entry lists a `confirm` parameter.
fn declares_confirm(entry: &Value) -> bool {
    // The typed schema says `inputs`; the registry listing (the fallback) says `args`.
    ["inputs", "args"].iter().any(|key| {
        entry[*key]
            .as_array()
            .is_some_and(|list| list.iter().any(|a| a["name"] == "confirm"))
    })
}

/// Text from outside, safe to show on a card (see `text_safe`).
pub(crate) fn clean(text: &str) -> String {
    super::text_safe::clean(text)
}

/// The value Core wants for `confirm`, read from the parameter's declared type in the typed
/// schema (`api.schema`): a quoted word (`'delete'`) means that one string, anything else is the
/// flag `true`.
pub(crate) fn confirm_value(entry: Option<&Value>) -> Value {
    let declared = entry
        .and_then(|e| e["inputs"].as_array())
        .and_then(|inputs| inputs.iter().find(|a| a["name"] == "confirm"))
        .and_then(|a| a["type"].as_str());
    match declared.map(str::trim) {
        Some(t)
            if t.len() > 2
                && t.starts_with('\'')
                && t.ends_with('\'')
                && !t[1..t.len() - 1].contains(['\'', '|']) =>
        {
            json!(&t[1..t.len() - 1])
        }
        Some(t)
            if t.len() > 2
                && t.starts_with('"')
                && t.ends_with('"')
                && !t[1..t.len() - 1].contains(['"', '|']) =>
        {
            json!(&t[1..t.len() - 1])
        }
        _ => json!(true),
    }
}

/// The values Core declares for an array parameter written `[a|b|c]` in its schema (empty when
/// it declares none): the one place the kinds of stored data come from.
pub(crate) fn declared_kinds(entry: Option<&Value>, param: &str) -> Vec<String> {
    entry
        .and_then(|e| e["inputs"].as_array())
        .and_then(|inputs| inputs.iter().find(|a| a["name"] == param))
        .and_then(|a| a["type"].as_str())
        .map(|t| {
            t.trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split('|')
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty() && k != "string")
                .collect()
        })
        .unwrap_or_default()
}

/// `privacy.delete` -> ("Delete", "privacy"); `pane.timeline_clear` -> ("Clear", "pane timeline").
fn verb_object(name: &str) -> (String, String) {
    let words: Vec<String> = name
        .split(['.', '_'])
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    let Some((last, rest)) = words.split_last() else {
        return ("Run".to_owned(), String::new());
    };
    let mut verb = last.clone();
    if let Some(first) = verb.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    (verb, rest.join(" "))
}

/// A verb-first title for an action with no display name yet: "Delete privacy?".
pub(crate) fn title(name: &str) -> String {
    let (verb, object) = verb_object(name);
    if object.is_empty() {
        format!("{verb}?")
    } else {
        format!("{verb} {object}?")
    }
}

/// The first sentence of a description, without the instructions to callers.
fn lead(description: &str) -> String {
    // Notes after a semicolon, and any sentence about `confirm`, are for programs, not people.
    let first = description
        .split(';')
        .next()
        .unwrap_or("")
        .split(". ")
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.to_ascii_lowercase().contains("confirm"))
        .unwrap_or("")
        .trim_end_matches('.');
    if first.is_empty() {
        String::new()
    } else {
        format!("{}.", clean(first))
    }
}

fn label(key: &str) -> String {
    let mut s = key.replace('_', " ");
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    s
}

fn show(value: &Value) -> String {
    match value {
        Value::String(s) => clean(s),
        Value::Bool(true) => "yes".to_owned(),
        Value::Bool(false) => "no".to_owned(),
        Value::Array(items) => items.iter().map(show).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Every parameter being sent, as rows. Nothing is dropped; `confirm` is the card's own answer.
fn rows(params: &Value) -> Vec<(String, String)> {
    params
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "confirm")
        .map(|(k, v)| (clean(&label(k)), show(v)))
        .collect()
}

/// The card for an action this client has no special words for.
pub(crate) fn generic(action: &str, params: &Value, entry: Option<&Value>) -> Confirm {
    let description = entry.and_then(|e| e["description"].as_str()).unwrap_or("");
    let value = confirm_value(entry);
    if action == "privacy.delete" {
        return delete_data(params, value, entry);
    }
    let mut title = title(action);
    let (verb, object) = verb_object(action);
    let mut button = if object.is_empty() {
        verb
    } else {
        format!("{verb} {object}")
    };
    if action == "git.trust" {
        // The same action turns trust on and off: the words follow what is being asked.
        let on = params["trusted"] != false;
        title = if on {
            "Trust this repository?"
        } else {
            "Stop trusting this repository?"
        }
        .into();
        button = if on { "Trust" } else { "Stop Trusting" }.into();
    }
    let mut lead = entry
        .and_then(|e| e["consequence"].as_str())
        .map(clean)
        .unwrap_or_else(|| lead(description));
    if lead.is_empty() {
        lead = "This action asks for confirmation before it runs.".to_owned();
    }
    Confirm {
        title,
        subject: String::new(),
        detail: lead.clone(),
        agents: None,
        action: action.to_owned(),
        params: params.clone(),
        label: button,
        focus: 0,
        remember: None,
        dont_ask: false,
        // An action with no `confirm` parameter takes none: the card itself is the question.
        confirm_value: entry.is_none_or(declares_confirm).then_some(value),
        rich: Some(Rich {
            lead,
            rows: rows(params),
            note: None,
            typed: None,
            review: None,
        }),
    }
}

fn data_label(what: &str) -> String {
    match what {
        "work_records" => "Work records".to_owned(),
        other => label(other),
    }
}

/// Deleting stored data: the person types the word Core asks for.
fn delete_data(params: &Value, value: Value, entry: Option<&Value>) -> Confirm {
    // Listed in the order Core declares its kinds; one it does not declare goes last, still shown.
    let declared = declared_kinds(entry, "what");
    let mut kinds: Vec<&str> = params["what"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    kinds.sort_by_key(|k| declared.iter().position(|d| d == k).unwrap_or(usize::MAX));
    let what: Vec<String> = kinds.into_iter().map(data_label).collect();
    let word = value.as_str().unwrap_or("delete").to_owned();
    let count = what.len();
    let button = format!(
        "Delete {count} {} of Data",
        if count == 1 { "Kind" } else { "Kinds" }
    );
    Confirm {
        title: "Delete stored data?".to_owned(),
        subject: String::new(),
        detail: "Permanently deletes this data from this Mac.".to_owned(),
        agents: None,
        action: "privacy.delete".to_owned(),
        params: params.clone(),
        label: button,
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: Some(value),
        rich: Some(Rich {
            lead: "Permanently deletes this data from this Mac.".to_owned(),
            rows: what.into_iter().map(|w| (w, String::new())).collect(),
            note: Some("This can\u{2019}t be undone and no copy is kept.".to_owned()),
            typed: Some(Typed::new(&word, format!("Type {word} to confirm"))),
            review: None,
        }),
    }
}

/// Removing a worktree whose checkout has changes that exist nowhere else. `changes` is Core's
/// own `git status --porcelain` text from the refusal, one change per line.
pub(crate) fn remove_worktree(params: &Value, changes: &str) -> Confirm {
    let name = clean(params["name"].as_str().unwrap_or("worktree"));
    let lines: Vec<&str> = changes.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut forced = params.clone();
    forced["force"] = json!(true);
    Confirm {
        title: format!("Remove worktree \u{201c}{name}\u{201d}?"),
        subject: String::new(),
        detail: "The worktree\u{2019}s checkout folder is deleted.".to_owned(),
        agents: None,
        action: "worktree.remove".to_owned(),
        params: forced,
        label: "Remove Worktree".to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: Some(Rich {
            lead: "The worktree\u{2019}s checkout folder is deleted.".to_owned(),
            rows: vec![],
            note: Some(format!(
                "{} {} changes that are not committed anywhere else:\n{}",
                lines.len(),
                if lines.len() == 1 {
                    "file has"
                } else {
                    "files have"
                },
                changed_lines(&lines)
            )),
            typed: Some(Typed::new(
                &name,
                format!("Type the worktree name {name} to confirm"),
            )),
            review: None,
        }),
    }
}

/// The change lines the card shows: the first few, then how many more.
fn changed_lines(lines: &[&str]) -> String {
    const SHOWN: usize = 5;
    let mut out: Vec<String> = lines
        .iter()
        .take(SHOWN)
        .map(|l| clean(l.trim_end()))
        .collect();
    if lines.len() > SHOWN {
        out.push(format!("and {} more", lines.len() - SHOWN));
    }
    out.join("\n")
}

/// The changed files in the text Core gives when it refuses to remove a dirty worktree:
/// everything after the first line.
pub(crate) fn dirty_files(message: &str) -> Option<String> {
    if !message.contains("uncommitted or untracked changes") {
        return None;
    }
    Some(
        message
            .split_once('\n')
            .map_or("", |(_, rest)| rest)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_with(confirm: Value) -> Value {
        json!({"name":"x.y","description":"Does a thing to the data. Needs confirm.",
               "inputs":[{"name":"what","type":"[string]"},confirm]})
    }

    #[test]
    fn the_confirm_value_follows_the_schema_type() {
        let word = entry_with(json!({"name":"confirm","type":"'delete'"}));
        assert_eq!(confirm_value(Some(&word)), json!("delete"));
        let flag = entry_with(json!({"name":"confirm","type":"true"}));
        assert_eq!(confirm_value(Some(&flag)), json!(true));
        let unknown = entry_with(json!({"name":"confirm","type":"any"}));
        assert_eq!(confirm_value(Some(&unknown)), json!(true));
        assert_eq!(confirm_value(None), json!(true));
    }

    #[test]
    fn titles_are_verb_first_and_never_the_raw_id() {
        assert_eq!(title("privacy.delete"), "Delete privacy?");
        assert_eq!(title("pane.timeline_clear"), "Clear pane timeline?");
        assert_eq!(title("reset"), "Reset?");
        assert!(!title("plugin.cleanup").contains('.'));
    }

    #[test]
    fn a_generic_card_lists_every_parameter_and_leads_with_the_description() {
        let e = json!({"name":"plugin.cleanup","description":"Delete the state directory of a plugin that is no longer linked; needs confirm:true",
            "inputs":[{"name":"name","type":"string"},{"name":"confirm","type":"true"}]});
        let card = generic(
            "plugin.cleanup",
            &json!({"name":"notes","keep":3,"dry":false}),
            Some(&e),
        );
        let rich = card.rich.as_ref().expect("rich");
        assert_eq!(card.title, "Cleanup plugin?");
        assert_eq!(
            rich.lead,
            "Delete the state directory of a plugin that is no longer linked."
        );
        assert_eq!(rich.rows.len(), 3, "nothing is dropped");
        assert!(rich.rows.contains(&("Name".to_owned(), "notes".to_owned())));
        assert!(rich.rows.contains(&("Dry".to_owned(), "no".to_owned())));
        assert!(rich.typed.is_none(), "typing is for two cases only");
        assert_eq!(card.accepted_params()["confirm"], json!(true));
    }

    #[test]
    fn deleting_stored_data_asks_for_the_word_and_sends_it() {
        let e = entry_with(json!({"name":"confirm","type":"'delete'"}));
        let card = generic(
            "privacy.delete",
            &json!({"what":["history","layout"]}),
            Some(&e),
        );
        let rich = card.rich.as_ref().expect("rich");
        let typed = rich.typed.as_ref().expect("typed");
        assert_eq!(typed.word, "delete");
        assert_eq!(card.label, "Delete 2 Kinds of Data");
        assert_eq!(rich.rows[0].0, "History");
        assert_eq!(card.accepted_params()["confirm"], json!("delete"));
        assert_eq!(card.accepted_params()["what"], json!(["history", "layout"]));
    }

    #[test]
    fn a_dirty_worktree_asks_for_its_name_and_removes_with_force() {
        let msg = "worktree has uncommitted or untracked changes (pass force to remove the checkout):\n M src/a.rs\n M src/b.rs\n?? todo.md";
        let changes = dirty_files(msg).expect("dirty");
        let card = remove_worktree(&json!({"repo":"/r","name":"api-fix"}), &changes);
        assert_eq!(card.title, "Remove worktree \u{201c}api-fix\u{201d}?");
        let rich = card.rich.as_ref().expect("rich");
        assert_eq!(rich.typed.as_ref().expect("typed").word, "api-fix");
        assert!(
            rich.note
                .as_ref()
                .expect("note")
                .starts_with("3 files have changes")
        );
        let params = card.accepted_params();
        assert_eq!(params["force"], json!(true));
        assert!(
            params.get("confirm").is_none(),
            "worktree.remove has no confirm"
        );
        assert!(dirty_files("no worktree api-fix").is_none());
    }
}
