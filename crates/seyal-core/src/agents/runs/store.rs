//! One writer for the agent part of the existing private runs directory. The common I/O
//! serialization also covers the handoff boundary. No registry lock is held over file I/O.

use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

use super::{
    record::{Disposition, MAX_FILE_BYTES, MAX_RECORDS, Record},
    valid_id,
};
use crate::{platform, private, runs_io, runtime::Runtime, sync::LockExt};

pub(super) const FILE: &str = "run.json";
const RESTORE_BYTES: u64 = 128 << 20;

fn require_dir(path: &Path, create: bool) -> io::Result<()> {
    if create && fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        private::create_dir(path)?;
    }
    if !platform::private_dir_ok(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(super) fn private_file(path: &Path, create: bool) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if meta.is_file()
                && meta.uid() == platform::sys::uid()
                && meta.mode() & 0o077 == 0
                && meta.nlink() == 1 =>
        {
            Ok(())
        }
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

pub(super) fn record_path(root: &Path, id: &str, create: bool) -> io::Result<PathBuf> {
    if !valid_id(id) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    require_dir(root, create)?;
    let dir = root.join(id);
    let new_dir = create && !dir.exists();
    require_dir(&dir, create)?;
    if new_dir {
        fs::File::open(root)?.sync_all()?;
    }
    let path = dir.join(FILE);
    private_file(&path, create)?;
    Ok(path)
}

fn read(root: &Path, id: &str) -> io::Result<(Record, u64)> {
    let path = record_path(root, id, false)?;
    let bytes = private::read_bounded(&path, MAX_FILE_BYTES as u64)?;
    let mut row: Record = match serde_json::from_slice(&bytes) {
        Ok(row) => row,
        Err(original) => {
            // The pre-release format put its evidence inline. Discard only those fields
            // and apply the normal strict schema to the rest of the run.
            let mut old: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            let fields = old
                .as_object_mut()
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
            let old_repos = fields.remove("verified_repos");
            let old_edits = fields.remove("edits");
            if old_repos.is_none() && old_edits.is_none() {
                return Err(io::Error::other(original));
            }
            let mut row: Record = serde_json::from_value(old).map_err(io::Error::other)?;
            row.dirty = true;
            row
        }
    };
    if !row.validate(id) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    row.persistent = true;
    if let Some(dir) = path.parent() {
        super::title_store::read(dir, &mut row);
    }
    let evidence_bytes = path
        .parent()
        .and_then(|dir| super::edit_store::read(dir, &mut row));
    if evidence_bytes.is_none()
        && let Some(dir) = path.parent()
    {
        row.evidence.incomplete = super::edit_store::expected(dir, &row);
    }
    Ok((row, bytes.len() as u64 + evidence_bytes.unwrap_or_default()))
}

#[cfg(test)]
pub(super) fn read_for_test(root: &Path, id: &str) -> io::Result<(Record, u64)> {
    read(root, id)
}

pub(super) fn save(root: &Path, row: &Record) -> io::Result<()> {
    let path = record_path(root, &row.run_id, true)?;
    let bytes = serde_json::to_vec(row).map_err(io::Error::other)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Save evidence first. If the files disagree after an interrupted write, the
    // revision check drops the evidence and the history record remains usable.
    if let Some(dir) = path.parent() {
        let _ = super::edit_store::save(dir, row);
    }
    private::write_durable(&path, &bytes)?;
    // A title that cannot be saved only loses the title, never the run.
    if let Some(dir) = path.parent() {
        let _ = super::title_store::save(dir, row);
    }
    Ok(())
}

impl Runtime {
    pub(super) fn run_dir(&self) -> Option<PathBuf> {
        self.st.dir.as_ref().map(|p| p.join("runs"))
    }

    pub(crate) fn restore_runs(&self, defer_adoption: bool) {
        let Some(root) = self.run_dir() else {
            return;
        };
        if !self.owns_state_dir() {
            return;
        }
        let mut book = super::Book::default();
        if root.try_exists().unwrap_or(true) {
            if !platform::private_dir_ok(&root) {
                book.unreadable = 1;
            } else if let Ok(entries) = fs::read_dir(&root) {
                let mut total = 0;
                for entry in entries.take(MAX_RECORDS + 32) {
                    let Ok(entry) = entry else {
                        book.unreadable += 1;
                        continue;
                    };
                    let Some(id) = entry
                        .file_name()
                        .to_str()
                        .filter(|id| valid_id(id))
                        .map(str::to_owned)
                    else {
                        continue;
                    };
                    if book.rows.len() >= MAX_RECORDS || total >= RESTORE_BYTES {
                        book.capacity_reached = true;
                        break;
                    }
                    match read(&root, &id) {
                        Ok((record, bytes)) => {
                            total += bytes;
                            book.rows.insert(id, record);
                        }
                        Err(error) => {
                            // A title without its run.json is words of a run that is gone.
                            if error.kind() == io::ErrorKind::NotFound {
                                let _ = super::title_store::remove(&root.join(&id));
                                let _ = super::edit_store::remove(&root.join(&id));
                            }
                            book.unreadable += 1;
                        }
                    }
                }
            } else {
                book.unreadable = 1;
            }
        }
        self.reconcile_run_task_restarts(&mut book);
        let migrated: Vec<_> = book.restart_writes.keys().cloned().collect();
        *self.runs.locked() = book;
        if !defer_adoption {
            self.reconcile_restored_runs();
            for run in migrated {
                self.flush_run(&run);
            }
        }
    }

    /// A tentative successor must leave the predecessor's history untouched. On commit, retain
    /// only the validated live occupancies. All others are history with unknown outcome.
    pub(crate) fn reconcile_restored_runs(&self) {
        self.recover_pending_runs();
        let agents = self.agents.locked();
        let mut book = self.runs.locked();
        for row in book.rows.values_mut().filter(|r| r.is_live()) {
            if agents
                .values()
                .any(|ag| ag.run.id == row.run_id && ag.session == row.session)
            {
                continue;
            }
            row.finish(Disposition::Orphaned, "service_restarted");
        }
    }

    pub(crate) fn flush_runs(&self) {
        if self.st.dir.is_none() || self.adoption_pending.load(Ordering::Acquire) {
            return;
        }
        let ids = self
            .runs
            .locked()
            .rows
            .values()
            .filter(|r| r.dirty && r.pending_git.is_none())
            .map(|r| r.run_id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            self.flush_run(&id);
        }
    }

    pub(crate) fn flush_run(&self, id: &str) {
        let Some(root) = self.run_dir() else {
            return;
        };
        if self.adoption_pending.load(Ordering::Acquire) {
            return;
        }
        runs_io::exclusive(|| {
            if !self.owns_state_dir() {
                return;
            }
            let Some(record) = self
                .runs
                .locked()
                .rows
                .get(id)
                .filter(|r| r.dirty && r.persistent && r.pending_git.is_none())
                .cloned()
            else {
                return;
            };
            let result = save(&root, &record);

            let mut book = self.runs.locked();
            if let Some(row) = book.rows.get_mut(id) {
                match result {
                    Ok(()) => {
                        row.dirty = row.revision != record.revision;
                        row.problem = None;
                        book.restart_writes.remove(id);
                    }
                    Err(e) => row.problem = Some(e.kind().to_string()),
                }
            }
        });
    }
}
