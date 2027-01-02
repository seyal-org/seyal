//! Check the proposed save before its full parameters are shown to a person.
use super::{library, model};
use crate::{
    proto::ErrorBody,
    runtime::{Runtime, err},
};
use serde::Deserialize;
use serde_json::Value;
use toml_edit::Document;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal<'a> {
    id: &'a str,
    project: Option<&'a str>,
    source: &'a str,
    revision: Option<&'a str>,
}

impl Runtime {
    pub(crate) fn validate_workflow_save_approval(args: &Value) -> Result<(), ErrorBody> {
        let invalid = || {
            err(
                "invalid_params",
                "provide a workflow ID, a definition and an optional current revision",
            )
        };
        // Serde diagnostics can repeat the rejected input.
        let proposal = Proposal::deserialize(args).map_err(|_| invalid())?;
        if proposal.project.is_some() {
            return Err(err(
                "denied",
                "ask the person to save this definition in the project",
            ));
        }
        library::id(proposal.id)?;
        if proposal.revision.is_some_and(|revision| {
            revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err(invalid());
        }
        let document = Document::parse(proposal.source).map_err(|_| invalid())?;
        // The file reader preserves arbitrary metadata for hand edits. An approval displays the
        // entire proposal, so it accepts only definition fields, never attached prompt inputs.
        let only_definition = document.iter().all(|(key, _)| {
            matches!(
                key,
                "name" | "place" | "pinned" | "key" | "steps" | "prompts"
            )
        }) && [
            ("steps", &["command"][..]),
            ("prompts", &["name", "kind", "choices"][..]),
        ]
        .into_iter()
        .all(|(key, fields)| {
            document.get(key).is_none_or(|item| {
                item.as_array_of_tables().is_some_and(|tables| {
                    tables
                        .iter()
                        .all(|table| table.iter().all(|(key, _)| fields.contains(&key)))
                })
            })
        });
        if !only_definition || model::parse(proposal.source).is_err() {
            return Err(invalid());
        }
        Ok(())
    }
}
