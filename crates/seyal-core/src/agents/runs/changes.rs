//! Review immutable Git objects only. A name, branch or replacement directory cannot
//! silently change a historical comparison. Redact fragments before retaining or returning.
use super::{git::Anchor, record::encoded_size};
use crate::{
    runtime::{CallResult, Runtime, err, params},
    vcs::{self, run_refs},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;

const FILES: usize = 64;
const COMMITS: usize = 32;
const SUMMARY_BYTES: usize = 14 << 10;
const PATCH_BYTES: usize = 192 << 10;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Summary {
    pub files: Vec<Value>,
    pub commits: Vec<Value>,
    pub truncated: bool,
}
impl Summary {
    pub(super) fn valid(&self) -> bool {
        self.files.len() <= FILES
            && self.commits.len() <= COMMITS
            && encoded_size(self) <= SUMMARY_BYTES
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Get {
    run_id: String,
    worktree: Option<usize>,
}

impl Runtime {
    pub(super) fn summarize_changes(&self, a: &Anchor) -> io::Result<Summary> {
        let mut result = Summary::default();
        if a.base != a.head {
            let range = format!("{}..{}", a.base, a.head);
            let rows = vcs::git(
                &a.common,
                &["log", "--max-count=33", "--format=%H%x09%s", &range, "--"],
                None,
            )
            .map_err(io::Error::other)?;
            for line in rows.lines() {
                let Some((id, subject)) = line.split_once('\t').filter(|(id, _)| run_refs::oid(id))
                else {
                    result.truncated = true;
                    continue;
                };
                result.commits.push(json!({"id":id,"subject":crate::agents::sanitize(&self.scrub_text(subject),160,false)}));
                if !result.valid() {
                    result.commits.pop();
                    result.truncated = true;
                    break;
                }
            }
        }
        if a.initial != a.end {
            let files = vcs::git(
                &a.common,
                &[
                    "diff",
                    "--no-renames",
                    "--numstat",
                    "-z",
                    &a.initial,
                    &a.end,
                    "--",
                ],
                None,
            )
            .map_err(io::Error::other)?;
            for entry in files.split_terminator('\0') {
                let mut fields = entry.splitn(3, '\t');
                let added = fields.next().and_then(|s| s.parse::<u64>().ok());
                let deleted = fields.next().and_then(|s| s.parse::<u64>().ok());
                let Some(path) = fields.next() else {
                    result.truncated = true;
                    continue;
                };
                let clean = crate::agents::sanitize(&self.scrub_text(path), 512, false);
                if clean != path {
                    result.truncated = true;
                }
                result.files.push(json!({"path":clean,"added":added,"deleted":deleted,"binary":added.is_none()||deleted.is_none()}));
                if !result.valid() {
                    result.files.pop();
                    result.truncated = true;
                    break;
                }
            }
        }
        Ok(result)
    }

    pub(super) fn run_changes(&self, p: &Value) -> CallResult {
        let get: Get = params(p.clone())?;
        let row = self.run_record(&get.run_id)?;
        if row.pending_git.is_some() {
            return Err(err(
                "evidence_unavailable",
                "this run has an unresolved Git transaction",
            ));
        }
        super::git_journal::verify(&row).map_err(|_| {
            err(
                "evidence_unavailable",
                "the run's private Git references are missing or have changed",
            )
        })?;
        let index = get.worktree.unwrap_or_default();
        let link = row
            .worktrees
            .get(index)
            .ok_or_else(|| err("not_found", "no such linked checkout for this run"))?;
        let a = link.anchor.as_ref().ok_or_else(|| {
            err(
                "evidence_unavailable",
                "this path has no verified checkout baseline",
            )
        })?;
        if !a.validate() || a.verify_common().is_err() {
            return Err(err(
                "evidence_unavailable",
                "the original Git object directory is unavailable or has changed",
            ));
        }
        let mut result = link.view(&row.run_id, index);
        result["run_id"] = json!(row.run_id);
        result["revision"] = json!(row.revision);
        result["final"] = json!(row.git_final);
        let raw = vcs::git(
            &a.common,
            &[
                "diff",
                "--no-renames",
                "--no-color",
                &a.initial,
                &a.end,
                "--",
            ],
            None,
        )
        .map_err(|_| {
            err(
                "evidence_unavailable",
                "the original pinned Git objects cannot be compared",
            )
        })?;
        let clean = self.scrub_text(&raw);
        let mut patch = crate::agents::sanitize(&clean, PATCH_BYTES, true);
        let mut truncated = patch.len() < clean.len();
        // Escaping changes the frame cost. Bound the serialized form as well as raw text.
        while encoded_size(&patch) > (384 << 10) {
            patch.truncate(patch.floor_char_boundary(patch.len() / 2));
            truncated = true;
        }
        result["diff"] = json!(patch);
        result["truncated"] = json!(truncated || a.changes.truncated);
        Ok(self.redact_value(&result))
    }
}
