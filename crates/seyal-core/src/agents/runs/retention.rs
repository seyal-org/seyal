//! Retention considers metadata bytes and age in addition to count. It never executes a
//! command from a run record, and never removes a user's branch or working tree.

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;

use super::{
    actions::require_id,
    record::{Record, encoded_size},
    store,
};
use crate::{
    platform::now_ms,
    proto::ErrorBody,
    runs_io,
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    run_id: String,
    pinned: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Prune {
    all: Option<bool>,
    run_id: Option<String>,
    digest: Option<String>,
}

struct Limits {
    count: usize,
    age_ms: u64,
    bytes: usize,
}

impl Runtime {
    pub(super) fn pin_run(&self, p: &Value) -> CallResult {
        let a: Pin = params(p.clone())?;
        require_id(&a.run_id)?;
        let changed = {
            let mut book = self.runs.locked();
            let row = book
                .rows
                .get_mut(&a.run_id)
                .ok_or_else(|| err("not_found", "no retained run with that id"))?;
            if row.pruning {
                return Err(err("conflict", "run cleanup is in progress"));
            }
            if row.pending_git.is_some() {
                return Err(err(
                    "conflict",
                    "run Git evidence needs recovery before it can be pinned",
                ));
            }
            if row.pinned != a.pinned {
                row.pinned = a.pinned;
                row.append(
                    super::record::Source::Seyal,
                    "pin",
                    json!({"pinned":a.pinned}),
                );
                true
            } else {
                false
            }
        };
        if changed {
            self.queue_run_update(&a.run_id);
        }
        self.flush_run(&a.run_id);
        let row = self.run_record(&a.run_id)?;
        if row.problem.is_some() {
            return Err(err("persistence_unavailable", "run pin could not be saved"));
        }
        Ok(json!({"run_id":row.run_id,"pinned":row.pinned,"persistent":row.persistent}))
    }

    fn retention_limits(&self) -> Limits {
        Limits {
            count: self.setting_u64("runs.max_records", 256) as usize,
            age_ms: self
                .setting_u64("runs.max_age_days", 30)
                .saturating_mul(86_400_000),
            bytes: self.setting_u64("runs.max_bytes", 33554432) as usize,
        }
    }

    pub(super) fn prune_runs(&self, p: &Value) -> CallResult {
        let a: Prune = params(p.clone())?;
        if let Some(id) = &a.run_id {
            require_id(id)?;
            if a.all == Some(true) {
                return Err(err("invalid_params", "choose all or run_id"));
            }
        }
        self.flush_runs();
        let limits = self.retention_limits();
        let (ids, digest, bytes, protected, remaining) = {
            let mut book = self.runs.locked();
            if let Some(id) = &a.run_id
                && !book.rows.contains_key(id)
            {
                return Err(err("not_found", "no retained run with that id"));
            }
            let mut rows = book
                .rows
                .values()
                .filter(|r| !r.is_live() && !r.pinned)
                .collect::<Vec<_>>();
            rows.sort_unstable_by_key(|r| (std::cmp::Reverse(r.ended_ms), &r.run_id));
            let mut ids = Vec::new();
            // Limits apply to the complete archive. Protected rows consume capacity
            // but can never be selected, even if they alone exceed both limits.
            let protected_count = book.rows.len() - rows.len();
            let protected_bytes = book
                .rows
                .values()
                .filter(|r| r.is_live() || r.pinned)
                .map(|row| encoded_size(row) + super::edit_store::retained_bytes(row))
                .sum::<usize>();
            let mut total = protected_bytes;
            let mut bytes = 0;
            let mut hash = Sha256::new();
            hash.update(b"seyal-run-prune-v1");
            hash.update(
                serde_json::to_vec(&(
                    a.all,
                    a.run_id.as_deref(),
                    limits.count,
                    limits.age_ms,
                    limits.bytes,
                ))
                .map_err(|_| err("internal", "cannot encode retention limits"))?,
            );
            let now = now_ms();
            for (index, row) in rows.iter().enumerate() {
                let len = encoded_size(*row) + super::edit_store::retained_bytes(row);
                total += len;
                let selected = if let Some(id) = &a.run_id {
                    row.run_id == *id
                } else {
                    a.all.unwrap_or(false)
                        || protected_count + index >= limits.count
                        || total > limits.bytes
                        || now.saturating_sub(row.ended_ms.unwrap_or(now)) > limits.age_ms
                };
                if !selected {
                    continue;
                }
                if row.pruning
                    || row.pending_git.is_some()
                    || row.dirty
                    || row.problem.is_some()
                    || row.git_scan.try_lock().is_err()
                {
                    return Err(err(
                        "conflict",
                        "run data changed or could not be saved. Preview cleanup again",
                    ));
                }
                hash.update(row.run_id.as_bytes());
                hash.update(row.revision.to_le_bytes());
                hash.update(
                    serde_json::to_vec(row)
                        .map_err(|_| err("internal", "could not calculate cleanup identity"))?,
                );
                hash.update((len as u64).to_le_bytes());
                ids.push(row.run_id.clone());
                bytes += len;
            }
            let digest = format!("{:x}", hash.finalize());
            if let Some(given) = &a.digest {
                if given != &digest {
                    return Err(err(
                        "stale_plan",
                        "run cleanup plan changed. Preview it again",
                    ));
                }
                for id in &ids {
                    if let Some(r) = book.rows.get_mut(id) {
                        r.pruning = true;
                    }
                }
            }
            let records_left = book.rows.len() - ids.len();
            let bytes_left = total - bytes;
            (
                ids,
                digest,
                bytes,
                json!({"records":protected_count,"bytes":protected_bytes}),
                (records_left, bytes_left),
            )
        };
        if a.digest.is_some() {
            let result = ids.iter().try_for_each(|id| self.erase_run(id));
            let mut book = self.runs.locked();
            for id in &ids {
                if let Some(r) = book.rows.get_mut(id) {
                    r.pruning = false;
                }
            }
            result?;
            book.capacity_reached = false;
            drop(book);
            for id in &ids {
                self.queue_run_update(id);
            }
        }
        Ok(
            json!({"run_ids":ids,"digest":digest,"applied":a.digest.is_some(),"bytes":bytes,
            "protected":protected, "remaining":{"records":remaining.0,"bytes":remaining.1},
            "over_limit_after":remaining.0>limits.count || remaining.1>limits.bytes,
            "keeps":"live and pinned runs, all worktrees and all branches"}),
        )
    }

    fn erase_run(&self, id: &str) -> Result<(), ErrorBody> {
        runs_io::exclusive(|| {
            let record = self.run_record(id)?;
            if !record.pruning || record.pinned || record.is_live() {
                return Err(err("stale_plan", "run changed during cleanup"));
            }
            if record.persistent {
                if !self.owns_state_dir() {
                    return Err(err(
                        "denied",
                        "run state directory belongs to another service",
                    ));
                }
                self.erase_run_file(&record)?;
            }
            self.runs.locked().rows.remove(id);
            Ok(())
        })
    }

    pub(super) fn erase_run_file(&self, r: &Record) -> Result<(), ErrorBody> {
        let root = self
            .run_dir()
            .ok_or_else(|| err("io", "run state is unavailable"))?;
        let path = store::record_path(&root, &r.run_id, false)
            .map_err(|_| err("io", "the run record is missing or no longer private"))?;
        // A changed file (including a future format) is not part of this plan. An id alone
        // cannot authorize removal. Never recurse into a directory that contains other files.
        let bytes = crate::private::read_bounded(&path, super::record::MAX_FILE_BYTES as u64)
            .map_err(|_| err("io", "cannot read the run record"))?;
        if serde_json::to_vec(r).ok().as_deref() != Some(bytes.as_slice()) {
            return Err(err("stale_plan", "run file changed since the preview"));
        }
        if let Err(error) = super::git_journal::prepare_delete(&root, r) {
            if crate::private::written_not_durable(&error)
                && let Some(current) = self.runs.locked().rows.get_mut(&r.run_id)
            {
                current.pending_git = Some(Vec::new());
                current.problem = Some("Git cleanup journal durability is uncertain".into());
            }
            return Err(err(
                "persistence_unavailable",
                "could not journal run cleanup",
            ));
        }
        if let Some(current) = self.runs.locked().rows.get_mut(&r.run_id) {
            current.pending_git = Some(Vec::new());
            current.problem = None;
        }
        super::git_journal::delete_refs(r)
            .map_err(|_| err("stale_plan", "private Git refs changed or need recovery"))?;
        // The title holds words of the task: it goes first, and a file that stays is an error,
        // so a prune or a privacy delete never reports complete with words left on disk.
        if let Some(dir) = path.parent() {
            super::title_store::remove(dir)
                .map_err(|_| err("io", "could not remove the run's saved title"))?;
            super::edit_store::remove(dir)
                .map_err(|_| err("io", "could not remove the run file evidence"))?;
        }
        fs::remove_file(&path).map_err(|_| err("io", "could not remove the run record"))?;
        if let Some(dir) = path.parent() {
            fs::File::open(dir)
                .and_then(|file| file.sync_all())
                .map_err(|_| err("io", "run cleanup directory durability is uncertain"))?;
            if fs::remove_dir(dir).is_ok() {
                fs::File::open(&root)
                    .and_then(|file| file.sync_all())
                    .map_err(|_| err("io", "run cleanup directory durability is uncertain"))?;
            }
        }
        Ok(())
    }
}
