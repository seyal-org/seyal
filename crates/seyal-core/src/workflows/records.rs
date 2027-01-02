//! Bounded, durable run records. Prompt answers live only in the in-memory engine.
use super::{
    actions::{Selector, failure, person},
    run::{Run, RunRecord, StepStatus},
    target::Target,
};
use crate::{
    access::{self, Caller},
    proto::ErrorBody,
    runtime::{Runtime, err},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) const RECORD_LIMIT: usize = 64;
const RECORDS_FILE: &str = "workflow-runs.json";
const RECORD_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    #[serde(flatten)]
    pub(super) step_run: RunRecord,
    pub(super) selector: Selector,
    pub(super) name: String,
    pub(super) target: Target,
    pub(super) cwd: PathBuf,
    pub(super) cwd_identity: (u64, u64),
    pub(super) shell: PathBuf,
    pub(super) owner: Option<String>,
    pub(super) created_ms: u64,
    /// The run goes in a pane of its own (a person asked for it); a rerun does too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) in_pane: bool,
    /// The pane the run used last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) pane: Option<String>,
}

pub(super) struct Entry {
    pub(super) record: Record,
    pub(super) run: Run,
    pub(super) active: bool,
    pub(super) worker: Option<String>,
    pub(super) has_answers: bool,
}

#[derive(Default)]
pub(super) struct Runs {
    loaded: bool,
    pub(super) entries: Vec<Entry>,
}

pub(super) fn run_view(entry: &Entry) -> Value {
    let mut value = json!(&entry.record.step_run);
    value["name"] = json!(entry.record.name);
    value["created_ms"] = json!(entry.record.created_ms);
    value["active"] = json!(entry.active);
    if let Some(pane) = &entry.record.pane {
        value["pane"] = json!(pane);
    }
    value["needs_answers"] =
        json!(!entry.has_answers && entry.record.step_run.steps.contains(&StepStatus::Failed));
    value
}

pub(super) fn owner(rt: &Runtime, caller: &Caller) -> Result<Option<String>, ErrorBody> {
    if person(rt, caller) {
        return Ok(None);
    }
    if let Some(grant) = caller.grant()
        && rt.gate(caller, "workflow.runs", &json!({})).is_ok()
    {
        return Ok(Some(grant.to_owned()));
    }
    Err(err(
        "denied",
        "start a workflow as the person or with a grant that can list its runs",
    ))
}

impl Entry {
    pub(super) fn visible(&self, rt: &Runtime) -> bool {
        let caller = access::current();
        person(rt, &caller)
            || caller
                .grant()
                .is_some_and(|id| self.record.owner.as_deref() == Some(id))
    }
}

impl Runs {
    pub(super) fn load(&mut self, dir: Option<&Path>) -> Result<(), ErrorBody> {
        if self.loaded {
            return Ok(());
        }
        if let Some(dir) = dir {
            let path = dir.join(RECORDS_FILE);
            match crate::private::read_owned_regular(&path, RECORD_BYTES as u64 + 1) {
                Ok(bytes) => {
                    if bytes.len() > RECORD_BYTES {
                        return Err(err("io", "workflow run records exceed their size limit"));
                    }
                    let records: Vec<Record> = serde_json::from_slice(&bytes)
                        .map_err(|_| err("io", "workflow run records are invalid"))?;
                    if records.len() > RECORD_LIMIT {
                        return Err(err("io", "too many saved workflow run records"));
                    }
                    let mut entries = Vec::new();
                    for mut record in records {
                        let run = Run::restore(record.step_run.clone()).map_err(failure)?;
                        record.step_run = run.record().clone();
                        entries.push(Entry {
                            record,
                            run,
                            active: false,
                            worker: None,
                            has_answers: false,
                        });
                    }
                    self.entries = entries;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io(error)),
            }
        }
        self.loaded = true;
        Ok(())
    }

    pub(super) fn persist(&self, rt: &Runtime) -> Result<(), ErrorBody> {
        let Some(dir) = &rt.st.dir else { return Ok(()) };
        crate::runs_io::exclusive(|| {
            if !rt.owns_state_dir() {
                return Err(err("busy", "this Core does not own its state directory"));
            }
            let rows: Vec<_> = self.entries.iter().map(|entry| &entry.record).collect();
            let bytes = serde_json::to_vec(&rows)
                .map_err(|_| err("io", "workflow run record could not be encoded"))?;
            if bytes.len() > RECORD_BYTES {
                return Err(err("io", "workflow run records exceed their size limit"));
            }
            crate::private::write_durable(&dir.join(RECORDS_FILE), &bytes).map_err(io)
        })
    }

    pub(super) fn find(&mut self, id: &str) -> Result<&mut Entry, ErrorBody> {
        self.entries
            .iter_mut()
            .find(|entry| entry.record.step_run.run_id == id)
            .ok_or_else(|| err("not_found", "no workflow run has that ID"))
    }
}

fn io(error: std::io::Error) -> ErrorBody {
    err("io", error.to_string())
}
