//! `kube.label_context`: the environment label of a Kubernetes context, set once from the
//! window (or by an agent that holds the `approve` scope) for every pane.
//!
//! A label lists its contexts in the `[environments.<label>] contexts` array of the person's
//! config file (`remote/environments.rs`). The change is ONE edit of the file as it is on disk at
//! that moment (`userconfig_edit::write_doc`, under its gate): it adds or removes this one string
//! and touches nothing else, so comments, order and the person's other edits stay byte for byte.
//! A context is on one label at most: naming another label moves it, in the same write. Nothing
//! is changed in memory until the write succeeded, so a failed write leaves the old protection.
//! A label's table that is invalid, or a file that is, is refused with the reason.
//!
//! Taking a protected label off a context, or moving it to one that does not protect, lowers
//! protection: that is a person's decision, so a grant (an agent, a token) never does it.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item};

use crate::{
    proto::ErrorBody,
    remote::environments as env,
    runtime::{CallResult, Runtime, err, params},
    workspace::config::Parsed,
};

use super::MAX_NAME;

/// The `contexts` array of `[environments.<label>]` in `doc`, when the table and the array are
/// there. `Err` when the key holds something else.
fn contexts_of<'a>(
    doc: &'a mut DocumentMut,
    label: &str,
) -> Result<Option<&'a mut Array>, ErrorBody> {
    let Some(table) = doc
        .get_mut(crate::userconfig::ENVIRONMENTS)
        .and_then(Item::as_table_like_mut)
        .and_then(|all| all.get_mut(label))
        .and_then(Item::as_table_like_mut)
    else {
        return Ok(None);
    };
    match table.get_mut("contexts") {
        None => Ok(None),
        Some(item) => item
            .as_array_mut()
            .filter(|a| a.iter().all(|v| v.as_str().is_some()))
            .map(Some)
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    format!("[environments.{label}] contexts must be a list of names; fix it in your config file first"),
                )
            }),
    }
}

/// Why `label`'s table cannot be edited: the reason the config reader gave for it, if it did.
fn invalid(parsed: &Parsed, label: &str) -> Option<ErrorBody> {
    let table = format!("{}.{label}", crate::userconfig::ENVIRONMENTS);
    parsed
        .problems
        .iter()
        .find(|p| {
            p.field == crate::userconfig::ENVIRONMENTS
                || p.field == table
                || p.field.starts_with(&format!("{table}."))
        })
        .map(|p| {
            err(
                "invalid_params",
                format!(
                    "your config file's [environments.{label}] has a problem (line {}: {} {}); fix it first, nothing was changed",
                    p.line, p.field, p.message
                ),
            )
        })
}

/// The layout a new entry takes: that of the array's last entry (one per line stays one per
/// line), without its comments.
fn push_like_last(list: &mut Array, context: &str) {
    let mut entry = toml_edit::Value::from(context);
    if let Some(last) = list.iter().last() {
        let prefix = last.decor().prefix().and_then(|p| p.as_str()).unwrap_or("");
        let layout = match prefix.rfind('\n') {
            Some(at) => format!("\n{}", &prefix[at + 1..]),
            None if prefix.is_empty() => " ".to_owned(),
            None => prefix.to_owned(),
        };
        entry.decor_mut().set_prefix(layout);
    }
    list.push_formatted(entry);
}

/// Puts `context` on `target` (or on none) in `doc`: this one string, nowhere else.
fn relabel(
    doc: &mut DocumentMut,
    parsed: &Parsed,
    context: &str,
    target: Option<&str>,
    by_grant: bool,
) -> Result<(), ErrorBody> {
    let labels = env::resolve(&parsed.environments);
    let tables: Vec<String> = doc
        .get(crate::userconfig::ENVIRONMENTS)
        .and_then(Item::as_table_like)
        .map(|all| all.iter().map(|(k, _)| k.to_owned()).collect())
        .unwrap_or_default();
    if let Some(name) = target {
        let known = labels.iter().any(|l| l.name == name) || tables.iter().any(|t| t == name);
        if !known {
            return Err(err("not_found", format!("no environment label {name}")));
        }
        if let Some(refusal) = invalid(parsed, name) {
            return Err(refusal);
        }
    }
    // The tables that list the context now, read from the file itself.
    let mut listing = Vec::new();
    for table in &tables {
        if let Some(list) = contexts_of(doc, table)?
            && list.iter().any(|v| v.as_str() == Some(context))
        {
            if let Some(refusal) = invalid(parsed, table) {
                return Err(refusal);
            }
            listing.push(table.clone());
        }
    }
    // Lowering protection is not for a grant.
    let protects = |name: Option<&str>| {
        name.and_then(|n| labels.iter().find(|l| l.name == n))
            .is_some_and(|l| l.protected)
    };
    let old = env::for_context(&labels, context);
    if by_grant && protects(old.as_deref()) && !protects(target) {
        return Err(err(
            "denied",
            format!(
                "{context} is labelled {}, a protected label; taking it off or moving it to one that does not protect is a person's decision, so a token or an agent cannot do it: use the Seyal window",
                old.unwrap_or_default()
            ),
        ));
    }
    for table in listing.iter().filter(|t| Some(t.as_str()) != target) {
        if let Some(list) = contexts_of(doc, table)? {
            list.retain(|v| v.as_str() != Some(context));
        }
    }
    let Some(name) = target else {
        return Ok(());
    };
    if listing.iter().any(|t| t == name) {
        return Ok(());
    }
    match contexts_of(doc, name)? {
        Some(list) => {
            if list.len() >= env::MAX_MEMBERS {
                return Err(err(
                    "too_large",
                    format!("the label {name} already lists {} contexts", list.len()),
                ));
            }
            push_like_last(list, context);
        }
        None => {
            if parsed.environments.len() >= env::MAX_LABELS
                && !parsed.environments.contains_key(name)
            {
                return Err(err(
                    "too_large",
                    format!("your config file already has {} labels", env::MAX_LABELS),
                ));
            }
            let list: Array = [context].into_iter().collect();
            crate::userconfig_edit::update_label(
                doc,
                name,
                "contexts",
                Some(toml_edit::value(list)),
            )?;
        }
    }
    Ok(())
}

impl Runtime {
    pub(super) fn kube_label_context(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Label {
            context: String,
            environment: Option<String>,
        }
        let a: Label = params(p)?;
        if a.context.is_empty() || a.context.len() > MAX_NAME || a.context.contains('\0') {
            return Err(err(
                "invalid_params",
                "context must name a context, at most 253 bytes",
            ));
        }
        let by_grant = crate::access::current().is_grant();
        let changed = {
            // The same gate a reload takes, so no reload applies an older file over this edit.
            let _gate = crate::userconfig_edit::gate();
            self.edit_environments(a.environment.is_some(), |doc, parsed| {
                relabel(doc, parsed, &a.context, a.environment.as_deref(), by_grant)
            })?
        };
        if changed {
            self.emit(
                "config.reloaded",
                json!({"source": "kube.label_context", "changed": [], "issues": 0}),
            );
        }
        let environment = env::for_context(&self.labels(), &a.context);
        Ok(json!({"context": a.context,
            "environment": environment.map(|name| self.label_view(&name)),
            "changed": changed}))
    }
}
