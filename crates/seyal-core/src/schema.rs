//! Typed argument schemas for the action registry (ACT-001, ACT-002, ACT-004). Every action
//! declares its parameters once, in `ActionSpec::params`; this module reads that summary into
//! names, types, required-ness and choices, so the CLI, MCP, the palette and every client
//! validate and describe an action the same way.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Value, json};

use crate::runtime::ActionSpec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Int,
    Num,
    Bool,
    Array,
    Object,
    Any,
}

impl Ty {
    pub fn name(self) -> &'static str {
        match self {
            Ty::Str => "string",
            Ty::Int => "integer",
            Ty::Num => "number",
            Ty::Bool => "boolean",
            Ty::Array => "array",
            Ty::Object => "object",
            Ty::Any => "any",
        }
    }
    fn accepts(self, v: &Value) -> bool {
        match self {
            Ty::Str => v.is_string(),
            Ty::Int => v.is_i64() || v.is_u64(),
            Ty::Num => v.is_number(),
            Ty::Bool => v.is_boolean(),
            Ty::Array => v.is_array(),
            Ty::Object => v.is_object(),
            Ty::Any => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: String,
    pub required: bool,
    pub ty: Ty,
    pub choices: Vec<String>,
}

/// Keys every action accepts: transport and caller context, not action arguments.
const AMBIENT: &[&str] = &[
    "client",
    "token",
    "origin",
    "confirm",
    "expected_revision",
    "event",
    // Reaching an action on another host through the bridge.
    "forward_id",
    "host_id",
    "force",
    // How a client looks is its own business; the headless core ignores it.
    "dark",
    "theme",
    "appearance",
    "font_size",
    "scale",
];

/// What an argument is, by its name, when the summary gives no type.
fn infer(name: &str) -> Ty {
    match name {
        "ratio" | "x" | "y" | "w" | "h" | "width" => Ty::Num,
        "index" | "ttl_secs" | "listen_port" | "target_port" | "cols" | "rows" | "slot"
        | "percent" | "cells" | "available_cells" | "min_cells" | "limit" | "offset"
        | "gap_cells" | "timeout_ms" | "window_ms" | "now_ms" | "lines" | "count" | "min"
        | "max" | "version" | "port" | "pid" | "n" => Ty::Int,
        "on" | "selected" | "collapsed" | "replace" | "repeat" | "wrap" | "dry_run" | "last"
        | "unavailable" | "cancel" | "approve" | "write" | "all" | "takeover" | "deliver"
        | "case_sensitive" | "regex" | "include_ignored" => Ty::Bool,
        "argv" | "options" | "values" | "steps" | "files" | "scopes" | "tags" | "names" | "ids" => {
            Ty::Array
        }
        "params" | "schema" | "env" => Ty::Object,
        "pane" | "session" | "workspace" | "id" | "name" | "text" | "key" | "path" | "agent"
        | "job" | "task" | "title" | "host" | "action" | "chord" | "direction" | "dir" | "edge"
        | "scheme" | "mode" | "format" | "query" | "sha256" | "url" | "kind" | "reason"
        | "body" | "to" | "from" | "label" | "message" | "repo" | "branch" | "nonce"
        | "subject" | "method" | "remote_path" | "local_path" | "remote_socket" | "token_id"
        | "user" | "identity_file" | "proxy_jump" => Ty::Str,
        // Not known: the handler's own parsing decides.
        _ => Ty::Any,
    }
}

/// Splits `a, b:[x, y], c?` at top-level commas.
fn split_top(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut quote) = (0i32, 0usize, None::<char>);
    let mut out = Vec::new();
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '[' | '{' | '(') => depth += 1,
            (None, ']' | '}' | ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Reads a summary such as `{pane, dir:right|down, ratio?, argv?:[string]}`.
pub fn parse(summary: &str) -> Vec<Arg> {
    let inner = summary.trim().trim_start_matches('{').trim_end_matches('}');
    let mut out = Vec::new();
    for part in split_top(inner) {
        let part = part.trim();
        let name_end = part
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(part.len());
        let name = &part[..name_end];
        if name.is_empty() {
            continue; // `...` and prose
        }
        let rest = &part[name_end..];
        // `path|json` or `text?|path?`: alternatives, any of which may be given.
        let head = part.split([':', '=']).next().unwrap_or("");
        if head.contains('|')
            && head.split('|').all(|a| {
                a.trim()
                    .trim_end_matches('?')
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
        {
            // `path|json`: alternatives, any of which may be given.
            for alt in part.split('|') {
                let alt = alt.trim().trim_end_matches('?');
                if !alt.is_empty() && alt.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.push(Arg {
                        name: alt.into(),
                        required: false,
                        ty: infer(alt),
                        choices: Vec::new(),
                    });
                }
            }
            continue;
        }
        let required = !rest.starts_with('?');
        let after = rest.trim_start_matches('?');
        // `name:hint` states a type or choices; `name?='a'|'b'` a default and its choices.
        let hint = after.strip_prefix(':').map(str::trim).or_else(|| {
            after
                .strip_prefix('=')
                .map(str::trim)
                .filter(|v| v.contains('\''))
        });
        let (mut ty, mut choices) = (infer(name), Vec::new());
        if let Some(h) = hint {
            if h.starts_with('[') {
                ty = Ty::Array;
            } else if h.starts_with('{') {
                ty = Ty::Object;
            } else if h == "true" || h == "false" {
                ty = Ty::Bool;
            } else if h.contains('|') {
                choices = h
                    .split('|')
                    .map(|c| c.trim().trim_matches(['\'', '"']).to_string())
                    .collect();
                // `a|b` of plain words is a choice list; `string|number` style hints are types.
                if choices.iter().all(|c| {
                    matches!(
                        c.as_str(),
                        "string" | "number" | "integer" | "boolean" | "object" | "array"
                    )
                }) {
                    choices.clear();
                    ty = Ty::Any;
                } else {
                    ty = Ty::Str;
                }
            } else {
                ty = match h {
                    "string" | "text" | "path" => Ty::Str,
                    "number" => Ty::Num,
                    "boolean" => Ty::Bool,
                    "integer" | "int" => Ty::Int,
                    "bool" => Ty::Bool,
                    "object" => Ty::Object,
                    _ => ty,
                };
            }
        }
        // `confirm:true` is documented as a flag; a literal needs no choices.
        out.push(Arg {
            name: name.into(),
            required: required && hint != Some("true") && name != "confirm",
            ty,
            choices,
        });
    }
    out
}

/// Checks `params` against an action's summary: object, known names, required ones present,
/// right types and choices. Returns the first problem in words a person can act on.
static PARSED: LazyLock<HashMap<&'static str, Vec<Arg>>> = LazyLock::new(|| {
    crate::runtime::ACTIONS
        .iter()
        .map(|a| (a.name, parse(a.params)))
        .collect()
});

fn args_of(spec: &ActionSpec) -> std::borrow::Cow<'static, [Arg]> {
    match PARSED.get(spec.name) {
        Some(v) => std::borrow::Cow::Borrowed(v.as_slice()),
        None => std::borrow::Cow::Owned(parse(spec.params)),
    }
}

/// Validates a call by action name; unregistered names (plugins, shims) are not checked here.
pub fn validate_call(name: &str, params: &Value) -> Result<(), String> {
    match crate::runtime::spec_of(name) {
        Some(spec) => {
            validate(spec, params)?;
            validate_orchestration_values(name, params).map_err(|error| error.0)
        }
        None => Ok(()),
    }
}

/// Strict semantic checks for orchestration inputs run at the registered action boundary,
/// before pane-spawn admission, approval creation, or task bookkeeping can have effects.
struct InvalidOrchestrationInput(String);

fn validate_orchestration_values(
    name: &str,
    params: &Value,
) -> Result<(), InvalidOrchestrationInput> {
    if !matches!(
        name,
        "agent.task" | "agent.handover" | "agent.delegate" | "agent.await" | "agent.task_cancel"
    ) {
        return Ok(());
    }
    let Some(object) = params.as_object() else {
        return Ok(());
    };
    if matches!(name, "agent.task" | "agent.handover") {
        let selectors: &[&str] = if name == "agent.task" {
            &["to", "new", "thread"]
        } else {
            &["to", "new"]
        };
        let selected = selectors
            .iter()
            .filter(|key| object.get(**key).is_some_and(|v| !v.is_null()))
            .count();
        if selected != 1 {
            let choices = if name == "agent.task" {
                "to, new or thread"
            } else {
                "to or new"
            };
            return Err(InvalidOrchestrationInput(format!(
                "choose exactly one of {choices}"
            )));
        }
        if let Some(identity) = object
            .get("expected_target_identity")
            .filter(|v| !v.is_null())
        {
            let Some(items) = identity.as_array().filter(|items| items.len() == 2) else {
                return Err(InvalidOrchestrationInput(
                    "expected_target_identity must be [device, inode]".into(),
                ));
            };
            if items.iter().any(|item| item.as_u64().is_none()) {
                return Err(InvalidOrchestrationInput(
                    "expected_target_identity entries must be unsigned integers".into(),
                ));
            }
        }
        if let Some(new) = object.get("new").filter(|v| !v.is_null()) {
            let Some(new) = new.as_object() else {
                return Err(InvalidOrchestrationInput("new must be an object".into()));
            };
            for key in ["name", "kind", "cwd", "placement", "driver", "host"] {
                if new
                    .get(key)
                    .is_some_and(|v| !v.is_null() && v.as_str().is_none())
                {
                    return Err(InvalidOrchestrationInput(format!(
                        "new.{key} must be a string"
                    )));
                }
            }
            if let Some(argv) = new.get("argv").filter(|v| !v.is_null())
                && !argv
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
            {
                return Err(InvalidOrchestrationInput(
                    "new.argv must be an array of strings".into(),
                ));
            }
            if let Some(placement) = new.get("placement").and_then(Value::as_str)
                && !["tab", "split", "auto"].contains(&placement)
            {
                return Err(InvalidOrchestrationInput(
                    "new.placement must be tab, split or auto".into(),
                ));
            }
            if let Some(driver) = new.get("driver").and_then(Value::as_str)
                && !["pty", "acp", "auto"].contains(&driver)
            {
                return Err(InvalidOrchestrationInput(
                    "new.driver must be pty, acp or auto".into(),
                ));
            }
            if let Some(cwd) = new.get("cwd").and_then(Value::as_str)
                && !std::path::Path::new(cwd).is_absolute()
            {
                return Err(InvalidOrchestrationInput(
                    "new.cwd must be an absolute path".into(),
                ));
            }
            if let Some(worktree) = new.get("worktree").filter(|v| !v.is_null())
                && !(worktree.is_boolean() || worktree.is_string() || worktree.is_object())
            {
                return Err(InvalidOrchestrationInput(
                    "new.worktree must be a boolean, path or object".into(),
                ));
            }
            if let Some(repo) = new.get("worktree").and_then(|v| v.get("repo"))
                && !repo.is_null()
                && !repo.is_string()
            {
                return Err(InvalidOrchestrationInput(
                    "new.worktree.repo must be a path string".into(),
                ));
            }
            if let Some(repo) = new
                .get("worktree")
                .and_then(|v| v.get("repo"))
                .and_then(Value::as_str)
                && !std::path::Path::new(repo).is_absolute()
            {
                return Err(InvalidOrchestrationInput(
                    "new.worktree.repo must be an absolute path".into(),
                ));
            }
        }
    }
    let string = |key: &str, allow_empty: bool| -> Result<(), InvalidOrchestrationInput> {
        if let Some(value) = object.get(key).filter(|v| !v.is_null()) {
            let Some(value) = value.as_str() else {
                return Err(InvalidOrchestrationInput(format!("{key} must be a string")));
            };
            if !allow_empty && value.trim().is_empty() {
                return Err(InvalidOrchestrationInput(format!(
                    "{key} must not be blank"
                )));
            }
        }
        Ok(())
    };
    for key in ["request_id", "reply", "from", "to", "thread"] {
        string(key, false)?;
    }
    for key in [
        "holder",
        "preview_id",
        "name",
        "kind",
        "parent",
        "workspace",
        "role",
        "lifetime",
    ] {
        string(key, false)?;
    }
    if let Some(prompt) = object.get("prompt").filter(|v| !v.is_null())
        && prompt.as_str().is_none()
    {
        return Err(InvalidOrchestrationInput("prompt must be a string".into()));
    }
    if let Some(argv) = object.get("argv").filter(|v| !v.is_null())
        && !argv
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
    {
        return Err(InvalidOrchestrationInput(
            "argv must be an array of strings".into(),
        ));
    }
    if let Some(id) = object.get("request_id").and_then(Value::as_str)
        && (id.trim().len() > 128 || id.chars().any(char::is_control))
    {
        return Err(InvalidOrchestrationInput(
            "request_id must be at most 128 bytes and contain no control characters".into(),
        ));
    }
    for (key, value) in [
        ("after", object.get("after")),
        (
            "context.results",
            object.get("context").and_then(|v| v.get("results")),
        ),
        (
            "tasks",
            (name == "agent.await")
                .then(|| object.get("tasks"))
                .flatten(),
        ),
    ] {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(ids) = value.as_array() else {
            return Err(InvalidOrchestrationInput(format!("{key} must be an array")));
        };
        if ids.len() > 16 {
            return Err(InvalidOrchestrationInput(format!(
                "{key} takes at most 16 task IDs"
            )));
        }
        if ids
            .iter()
            .any(|id| id.as_str().is_none_or(|s| s.trim().is_empty()))
        {
            return Err(InvalidOrchestrationInput(format!(
                "every {key} entry must be a non-blank string"
            )));
        }
    }
    for key in [
        "timeout_ms",
        "deadline_secs",
        "delivery_timeout_secs",
        "wait_ms",
    ] {
        if let Some(value) = object.get(key).filter(|v| !v.is_null())
            && value.as_u64().is_none()
        {
            return Err(InvalidOrchestrationInput(format!(
                "{key} must be a non-negative integer"
            )));
        }
    }
    if let Some(value) = object.get("wake").filter(|v| !v.is_null())
        && !value.is_boolean()
    {
        return Err(InvalidOrchestrationInput("wake must be a boolean".into()));
    }
    for (key, allowed) in [
        ("reply", &["auto", "result", "turn"][..]),
        ("close", &["never", "when_clean"][..]),
        ("mode", &["any", "all"][..]),
    ] {
        if let Some(value) = object.get(key).filter(|v| !v.is_null())
            && value.as_str().is_none_or(|s| !allowed.contains(&s))
        {
            return Err(InvalidOrchestrationInput(format!(
                "{key} must be one of {}",
                allowed.join(", ")
            )));
        }
    }
    if let Some(verify) = object.get("verify").filter(|v| !v.is_null()) {
        if !verify.is_object() {
            return Err(InvalidOrchestrationInput("verify must be an object".into()));
        }
        if verify
            .get("command")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty() || s.trim().len() > 2048)
        {
            return Err(InvalidOrchestrationInput(
                "verify.command must be a non-blank string up to 2048 bytes".into(),
            ));
        }
        if let Some(timeout) = verify.get("timeout_secs").filter(|v| !v.is_null())
            && timeout.as_u64().is_none()
        {
            return Err(InvalidOrchestrationInput(
                "verify.timeout_secs must be a non-negative integer".into(),
            ));
        }
    }
    if let Some(context) = object.get("context").filter(|v| !v.is_null()) {
        if !context.is_object() {
            return Err(InvalidOrchestrationInput(
                "context must be an object".into(),
            ));
        }
        if let Some(files) = context.get("files").filter(|v| !v.is_null())
            && !(files.is_string()
                || files
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string)))
        {
            return Err(InvalidOrchestrationInput(
                "context.files must be a string or an array of strings".into(),
            ));
        }
        if context
            .get("notes")
            .is_some_and(|v| !v.is_null() && v.as_str().is_none())
        {
            return Err(InvalidOrchestrationInput(
                "context.notes must be a string".into(),
            ));
        }
        if context
            .get("recap")
            .is_some_and(|v| !v.is_null() && !v.is_boolean())
        {
            return Err(InvalidOrchestrationInput(
                "context.recap must be a boolean".into(),
            ));
        }
        if let Some(git) = context.get("git").filter(|v| !v.is_null())
            && !(git.is_boolean() || git.is_string())
        {
            return Err(InvalidOrchestrationInput(
                "context.git must be a path or boolean".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod orchestration_validation_tests {
    use super::validate_call;
    use serde_json::json;

    #[test]
    fn malformed_orchestration_values_fail_at_action_boundary() {
        for (action, params) in [
            (
                "agent.task",
                json!({"task":"x","to":"worker","after":["ok",991]}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","context":{"results":[false]}}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","request_id":7}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","request_id":"  "}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","deadline_secs":-1}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","wake":"false"}),
            ),
            ("agent.task", json!({"task":"x","to":"worker","reply":77})),
            (
                "agent.task",
                json!({"task":"x","to":"worker","new":{"cwd":7}}),
            ),
            (
                "agent.task",
                json!({"task":"x","new":{"kind":"fake","cwd":7}}),
            ),
            (
                "agent.task",
                json!({"task":"x","new":{"kind":"fake","name":8}}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","holder":true}),
            ),
            (
                "agent.task",
                json!({"task":"x","new":{"kind":"fake","placement":false}}),
            ),
            (
                "agent.task",
                json!({"task":"x","new":{"kind":"fake","argv":["/bin/sh",7]}}),
            ),
            (
                "agent.task",
                json!({"task":"x","new":{"kind":"fake"},"thread":"t1"}),
            ),
            (
                "agent.task",
                json!({"task":"x","new":{"kind":"fake"},"context":{"notes":false}}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","context":{"recap":{}}}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","context":{"recap":"yes"}}),
            ),
            (
                "agent.delegate",
                json!({"parent":"p","name":"n","kind":"fixture","prompt":7}),
            ),
            (
                "agent.task",
                json!({"task":"x","to":"worker","expected_target_identity":[1,-2]}),
            ),
            ("agent.await", json!({"tasks":["ok",{}]})),
            ("agent.await", json!({"tasks":["ok"],"timeout_ms":"2"})),
        ] {
            assert!(
                validate_call(action, &params).is_err(),
                "{action}: {params}"
            );
        }
        assert!(
            validate_call(
                "agent.task",
                &json!({"task":"x","to":"worker","after":["ok",991]})
            )
            .unwrap_err()
            .contains("after")
        );
        assert!(
            validate_call(
                "agent.task",
                &json!({"task":"x","to":"worker","request_id":7})
            )
            .unwrap_err()
            .contains("request_id")
        );
        assert!(
            validate_call(
                "agent.task",
                &json!({"task":"x","to":"worker","context":{"recap":"yes"}})
            )
            .unwrap_err()
            .contains("context.recap")
        );
        assert!(
            validate_call(
                "agent.handover",
                &json!({"task":"x","to":"worker","new":{}})
            )
            .unwrap_err()
            .contains("to or new")
        );
        assert!(
            validate_call(
                "agent.task",
                &json!({"task":"x","to":"worker","wake":false,"deadline_secs":0})
            )
            .is_ok()
        );
        assert!(validate_call("agent.await", &json!({"tasks":["x"],"timeout_ms":0})).is_ok());
        assert!(
            validate_call(
                "agent.task",
                &json!({"task":"x","to":"worker","context":{"recap":true,"notes":"ok"}})
            )
            .is_ok()
        );
        assert!(
            validate_call(
                "agent.delegate",
                &json!({"parent":"p","name":"n","kind":"fixture","prompt":"  "})
            )
            .is_ok()
        );
        assert!(
            validate_call(
                "agent.task",
                &json!({"task":"x","to":"worker","context":{"files":"README.md","git":false}})
            )
            .is_ok()
        );
    }
}

pub fn validate(spec: &ActionSpec, params: &Value) -> Result<(), String> {
    let map = match params {
        Value::Null => return check_required(spec, &serde_json::Map::new()),
        Value::Object(m) => m,
        _ => return Err("parameters must be an object".into()),
    };
    let args = args_of(spec);
    for (k, v) in map {
        if AMBIENT.contains(&k.as_str()) {
            continue;
        }
        let Some(a) = args.iter().find(|a| &a.name == k) else {
            // Version negotiation is the one call that must work across versions: a newer
            // client may add fields, and an older service still answers with what it speaks.
            if spec.name == "core.hello" {
                continue;
            }
            let names: Vec<&str> = args.iter().map(|a| a.name.as_str()).collect();
            return Err(format!(
                "{} has no parameter {k:?}; it takes {}",
                spec.name,
                if names.is_empty() {
                    "none".into()
                } else {
                    names.join(", ")
                }
            ));
        };
        // null stands for "not given" in JSON clients.
        if v.is_null() && !a.required {
            continue;
        }
        if !a.ty.accepts(v) {
            return Err(format!("{k} must be {}", a.ty.name()));
        }
        // Choices are checked by the action itself, which names its own error.
    }
    check_required(spec, map)
}

fn check_required(spec: &ActionSpec, map: &serde_json::Map<String, Value>) -> Result<(), String> {
    for a in args_of(spec).iter() {
        if a.required && map.get(&a.name).is_none_or(Value::is_null) {
            return Err(format!("{} needs {}", spec.name, a.name));
        }
    }
    Ok(())
}

/// A title for a palette row: `pane.split_auto` becomes "Pane: split auto".
pub fn title(name: &str) -> String {
    let (cat, rest) = name.split_once('.').unwrap_or(("", name));
    let rest = rest.replace(['_', '.'], " ");
    let mut c = cat.chars();
    let cat = c
        .next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default();
    if cat.is_empty() {
        rest
    } else {
        format!("{cat}: {rest}")
    }
}

/// The words of the action id: what a search may match besides the shown title and keywords. The
/// technical description's words are left out, since the person never sees that text.
pub fn name_keywords(spec: &ActionSpec) -> Vec<String> {
    spec.name.split(['.', '_']).map(str::to_lowercase).collect()
}

/// Words a person might type for an action: its name parts and the description's words.
pub fn keywords(spec: &ActionSpec) -> Vec<String> {
    let mut k = name_keywords(spec);
    for w in spec.description.split(|c: char| !c.is_alphanumeric()) {
        let w = w.to_lowercase();
        if w.len() > 3 && !k.contains(&w) && k.len() < 24 {
            k.push(w);
        }
    }
    k
}

/// Names that mean different things on different actions (`agent.rename {to}` is the new name,
/// `pane.split {pane, ...}` is the pane to split), so the action decides.
const BY_ACTION: [(&str, &str, &str); 17] = [
    ("agent.handover", "from", "agent"),
    ("agent.handover", "to", "agent"),
    ("agent.handover.preview", "agent", "agent"),
    ("agent.mail_send", "from", "agent"),
    ("agent.mail_send", "to", "agent"),
    ("agent.mail_grant", "from", "agent"),
    ("agent.start", "from", "agent"),
    ("agent.start", "parent", "agent"),
    ("agent.start_preset", "from", "agent"),
    ("agent.start_preset", "parent", "agent"),
    ("agent.delegate", "parent", "agent"),
    ("context.pack", "from", "agent"),
    ("context.pack", "to", "agent"),
    ("pane.retile", "target", "pane"),
    ("layout.template.load", "name", "layout"),
    ("layout.template.delete", "name", "layout"),
    ("layout.template.export", "name", "layout"),
];

/// What a string argument refers to, by its name, so a client can offer the right control: a
/// live pane, tab, workspace or session to choose from, a saved layout, or a folder to pick.
/// `None` is plain text.
pub fn reference_kind(action: &str, name: &str) -> Option<&'static str> {
    if name == "agent" && matches!(action, "hooks.install" | "hooks.uninstall") {
        return None;
    }
    if matches!(name, "from" | "to" | "parent" | "target" | "name") {
        return BY_ACTION
            .iter()
            .find(|(a, n, _)| *a == action && *n == name)
            .map(|(_, _, kind)| *kind);
    }
    if name == "repo" && action.starts_with("worktree.") {
        return Some("repository");
    }
    match name {
        "pane" | "anchor" => Some("pane"),
        "tab" => Some("tab"),
        "workspace" => Some("workspace"),
        "session" => Some("session"),
        "agent" => Some("agent"),
        "host_id" => Some("host"),
        "cwd" | "folder" | "directory" | "root" => Some("folder"),
        _ => None,
    }
}

/// The full description of an action (what `actions.list` and the palette return).
/// `keywords` holds the words of its name and their synonyms; search also reads the description,
/// which the row carries anyway.
pub fn describe(spec: &ActionSpec, origin: &str) -> Value {
    let args = parse(spec.params);
    json!({"name": spec.name, "id": spec.name, "title": title(spec.name),
        "category": spec.name.split('.').next().unwrap_or(""),
        "keywords": name_keywords(spec), "description": spec.description,
        "scope": spec.scope, "permissions": [spec.scope], "origin": origin,
        "params": spec.params,
        "args": args.iter().map(|a| describe_arg(spec.name, a)).collect::<Vec<_>>()})
}

/// One argument of a row. `kind` is left out when there is nothing to say: with hundreds of
/// actions, what every row repeats decides whether the whole list fits its frame.
fn describe_arg(action: &str, arg: &Arg) -> Value {
    let mut v = json!({"name": arg.name, "required": arg.required, "type": arg.ty.name(),
        "choices": arg.choices});
    if let Some(kind) = arg_kind(action, arg) {
        v["kind"] = json!(kind);
    }
    v
}

/// What an argument without explicit choices refers to.
fn arg_kind(action: &str, arg: &Arg) -> Option<&'static str> {
    if !arg.choices.is_empty() {
        return None;
    }
    reference_kind(action, &arg.name)
}

/// [`describe`] with the row's additive `presentation` object (omitting a description that is
/// the row's own).
pub fn describe_with(
    spec: &ActionSpec,
    origin: &str,
    shown: &crate::presentation::Presentation,
) -> Value {
    let mut row = describe(spec, origin);
    row["presentation"] = shown.to_json_for(Some(spec.description));
    row
}

/// Ranks a multi-word `query` whose every word starts a word of `text` ("close pane" finds
/// "Close Other Panes"); a single word is left to [`rank`]. Lower is better.
pub fn rank_words(text: &str, query: &str) -> Option<usize> {
    let words = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    let (t, q) = (words(text), words(query));
    (q.len() > 1
        && q.iter()
            .all(|w| t.iter().any(|x| x.starts_with(w.as_str()))))
    .then_some(3)
}

/// Lowercases a search text and drops what is only decoration: an ellipsis (`...` or `…`) and
/// trailing punctuation, so "settings..." finds "Settings…" and the title match is exact.
pub fn normalize_query(text: &str) -> String {
    let t = text.to_lowercase().replace("...", "\u{2026}");
    t.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '\u{2026}' | '.' | ',' | ':' | ';' | '!' | '?')
    })
    .to_owned()
}

/// Ranks `query` against `text`: exact, prefix, word start, substring, then in-order letters.
/// Lower is better; None when it does not match.
pub fn rank(text: &str, query: &str) -> Option<usize> {
    let (t, q) = (normalize_query(text), normalize_query(query));
    if q.is_empty() {
        return Some(0);
    }
    if t == q {
        return Some(0);
    }
    if t.starts_with(&q) {
        return Some(1);
    }
    if let Some(i) = t.find(&q) {
        let at_word = i == 0 || !t[..i].chars().last().is_some_and(char::is_alphanumeric);
        return Some(if at_word { 2 } else { 10 + i });
    }
    let mut it = t.chars();
    q.chars()
        .all(|c| it.any(|x| x == c))
        .then_some(1000 + t.len())
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_argument_with_its_own_choices_gets_no_kind_and_host_actions_take_local_folders() {
        let kind = |action: &str, arg: &str| -> Value {
            let spec = crate::runtime::ACTIONS
                .iter()
                .find(|a| a.name == action)
                .unwrap();
            describe(spec, "core")["args"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["name"] == arg)
                .unwrap()["kind"]
                .clone()
        };
        // A hook installer takes a manifest kind as plain text.
        assert!(kind("hooks.install", "agent").is_null());
        assert!(kind("hooks.uninstall", "agent").is_null());
        // The only actions with both `host` and `cwd` accept the local host alone, so their folder
        // is a local one and keeps the folder picker. A new one fails here: decide whether its
        // folder is on another host (then it needs no local picker) before adding it.
        let with_host_and_folder: Vec<&str> = crate::runtime::ACTIONS
            .iter()
            .filter(|s| {
                let args = parse(s.params);
                args.iter().any(|a| a.name == "host") && args.iter().any(|a| a.name == "cwd")
            })
            .map(|s| s.name)
            .collect();
        assert_eq!(with_host_and_folder, ["agent.start_preset", "script.exec"]);
        for action in &with_host_and_folder {
            assert_eq!(kind(action, "cwd"), "folder", "{action}");
        }
        assert_eq!(kind("pane.split", "cwd"), "folder");
        // Every `agent` argument that lists choices has no agent kind.
        for spec in crate::runtime::ACTIONS.iter() {
            for a in describe(spec, "core")["args"].as_array().unwrap() {
                if a["name"] == "agent" && !a["choices"].as_array().unwrap().is_empty() {
                    assert!(a["kind"].is_null(), "{} agent", spec.name);
                }
            }
        }
    }

    #[test]
    fn from_and_to_are_agents_only_where_the_action_says_so() {
        // agent.rename's `to` is the new name: text, not a second agent picker.
        assert_eq!(reference_kind("agent.rename", "to"), None);
        assert_eq!(reference_kind("agent.rename", "agent"), Some("agent"));
        for (action, name) in [
            ("agent.handover", "from"),
            ("agent.handover", "to"),
            ("agent.handover.preview", "agent"),
            ("agent.mail_send", "to"),
            ("agent.mail_grant", "from"),
        ] {
            assert_eq!(
                reference_kind(action, name),
                Some("agent"),
                "{action} {name}"
            );
        }
        // Every table entry names a real parameter of a real action.
        for (action, name, kind) in BY_ACTION {
            let spec = crate::runtime::ACTIONS
                .iter()
                .find(|a| a.name == action)
                .unwrap_or_else(|| panic!("{action} is not an action"));
            assert!(
                parse(spec.params).iter().any(|a| a.name == name),
                "{action} has no {name}"
            );
            assert_eq!(reference_kind(action, name), Some(kind));
        }
        // An unlisted `from`, `to`, `parent` or `target` is plain text or data.
        let receipt = crate::runtime::ACTIONS
            .iter()
            .find(|a| a.name == "receipt.start")
            .unwrap();
        assert!(parse(receipt.params).iter().any(|a| a.name == "target"));
        assert_eq!(reference_kind("receipt.start", "target"), None);
        assert_eq!(reference_kind("agent.list", "parent"), None);
    }

    #[test]
    fn a_saved_layout_name_is_a_layout_reference_only_where_it_names_an_existing_one() {
        for action in [
            "layout.template.load",
            "layout.template.delete",
            "layout.template.export",
        ] {
            assert_eq!(reference_kind(action, "name"), Some("layout"), "{action}");
        }
        // Saving names a new layout and any other `name` stays text.
        assert_eq!(reference_kind("layout.template.save", "name"), None);
        assert_eq!(reference_kind("workspace.create", "name"), None);
        assert_eq!(reference_kind("layout.template.load", "tab"), Some("tab"));
        let load = crate::runtime::ACTIONS
            .iter()
            .find(|a| a.name == "layout.template.load")
            .unwrap();
        let args = describe(load, "core")["args"].clone();
        let name = args
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "name")
            .unwrap();
        assert_eq!(name["kind"], "layout");
    }

    use super::*;

    fn spec(params: &'static str) -> ActionSpec {
        ActionSpec {
            name: "x.y",
            description: "d",
            scope: "read",
            params,
        }
    }

    #[test]
    fn summaries_become_typed_arguments() {
        let a = parse("{pane, dir:right|down, ratio?, argv?:[string], confirm:true}");
        let by = |n: &str| a.iter().find(|x| x.name == n).unwrap();
        assert!(by("pane").required && by("pane").ty == Ty::Str);
        assert_eq!(by("dir").choices, ["right", "down"]);
        assert!(!by("ratio").required && by("ratio").ty == Ty::Num);
        assert!(by("argv").ty == Ty::Array && !by("argv").required);
        assert!(!by("confirm").required && by("confirm").ty == Ty::Bool);
    }

    #[test]
    fn validation_rejects_unknown_missing_and_mistyped_inputs() {
        let s = spec("{pane, dir:right|down, ratio?, argv?:[string]}");
        assert!(validate(&s, &json!({"pane": "p1", "dir": "right", "ratio": 0.5})).is_ok());
        assert!(validate(&s, &json!({"pane": "p1", "dir": "right", "argv": null})).is_ok());
        // Choices are the action's own to check.
        assert!(validate(&s, &json!({"pane": "p1", "dir": "up"})).is_ok());
        assert!(
            validate(&s, &json!({"pane": 1, "dir": "right"}))
                .unwrap_err()
                .contains("string")
        );
        assert!(
            validate(&s, &json!({"dir": "right"}))
                .unwrap_err()
                .contains("needs pane")
        );
        assert!(
            validate(&s, &json!({"pane": "p", "dir": "down", "zzz": 1}))
                .unwrap_err()
                .contains("no parameter")
        );
        assert!(
            validate(&s, &json!({"pane": "p", "dir": "down", "argv": "ls"}))
                .unwrap_err()
                .contains("array")
        );
        assert!(validate(&s, &json!(["p"])).unwrap_err().contains("object"));
        assert!(validate(&spec("{}"), &json!({})).is_ok());
        // F19: an action that declares nothing accepts nothing (it used to ignore extras).
        assert!(
            validate(&spec("{}"), &json!({"a": 1}))
                .unwrap_err()
                .contains("no parameter")
        );
        assert!(validate(&spec("{}"), &json!({"client": "x"})).is_ok());
        assert!(validate(&spec("{x?}"), &json!({"a": 1})).is_err());
        assert!(
            validate(&s, &json!({"pane": "p", "dir": "down", "ratio": "x"}))
                .unwrap_err()
                .contains("number")
        );
        assert!(
            validate(&spec("{index?}"), &json!({"index": 1.5}))
                .unwrap_err()
                .contains("integer")
        );
    }

    #[test]
    fn ranking_prefers_prefixes_then_words_then_scattered_letters() {
        assert_eq!(rank("Tab: create", "tab"), Some(1));
        assert!(rank("Pane: split auto", "auto") < rank("Pane: split auto", "sa"));
        assert!(rank("zoom", "zx").is_none());
        assert_eq!(title("pane.split_auto"), "Pane: split auto");
    }

    #[test]
    fn a_whole_title_match_ranks_first_and_dots_are_decoration() {
        let exact = rank("Settings\u{2026}", "settings");
        assert_eq!(exact, Some(0));
        assert!(exact < rank("Reset Settings\u{2026}", "settings"));
        assert_eq!(rank("Settings\u{2026}", "settings..."), Some(0));
        assert_eq!(rank("Settings\u{2026}", "settings\u{2026}"), Some(0));
        assert_eq!(rank("Settings\u{2026}", "settings. "), Some(0));
        assert!(rank("Close Tab", "settings").is_none());
    }
}
