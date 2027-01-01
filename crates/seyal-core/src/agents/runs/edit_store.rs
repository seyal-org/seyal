//! Private, versioned file evidence beside run.json. Run history is readable without it.

use std::{
    collections::{BTreeMap, VecDeque},
    fs, io,
    path::Path,
};

use serde::{Deserialize, Serialize};

use super::{
    edits::{Checkout, Edit, MAX_EDITS},
    record::Record,
    store::private_file,
};
use crate::private;

const FILE: &str = "file-evidence.json";
const VERSION: u16 = 1;
const MAX_BYTES: u64 = 128 << 10;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    pub revision: u64,
    pub checkouts: BTreeMap<String, Checkout>,
    pub edits: VecDeque<Edit>,
    pub incomplete: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sidecar<I, E> {
    version: u16,
    run_id: I,
    run_revision: u64,
    evidence: E,
}

pub(super) fn expected(dir: &Path, row: &Record) -> bool {
    // Closed pre-evidence history has neither a sidecar nor evidence events. A live run
    // without a sidecar (for example one carried over from 1.0.0), an unreadable sidecar
    // or a missing one after an evidence event leaves an incomplete record.
    !fs::symlink_metadata(dir.join(FILE)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        || row.is_live()
        || row
            .events
            .iter()
            .any(|event| matches!(event.kind.as_str(), "file_edit" | "checkout_verified"))
}

pub(super) fn read(dir: &Path, row: &mut Record) -> Option<u64> {
    let path = dir.join(FILE);
    private_file(&path, false).ok()?;
    let bytes = private::read_bounded(&path, MAX_BYTES).ok()?;
    let data: Sidecar<String, Evidence> = serde_json::from_slice(&bytes).ok()?;
    let evidence = data.evidence;
    if data.version != VERSION
        || data.run_id != row.run_id
        || data.run_revision != row.revision
        || evidence.revision == 0
        || evidence.revision > row.revision
        || row
            .events
            .iter()
            .rev()
            .find(|event| matches!(event.kind.as_str(), "file_edit" | "checkout_verified"))
            .is_some_and(|event| event.seq != evidence.revision)
        || evidence.checkouts.len() > super::super::places::MAX_REPOS
        || evidence.checkouts.iter().any(|(path, id)| {
            !row.repos.contains(path)
                || !id.valid()
                || !Path::new(path).is_absolute()
                || path.len() > super::git::MAX_PATH
                || path.chars().any(char::is_control)
        })
        || evidence.edits.len() > MAX_EDITS
        || (evidence.edits.len() == MAX_EDITS && !evidence.incomplete)
        || evidence
            .edits
            .iter()
            .any(|edit| !edit.valid(&row.repos, &evidence))
    {
        return None;
    }
    row.evidence = evidence;
    Some(bytes.len() as u64)
}

pub(super) fn save(dir: &Path, row: &Record) -> io::Result<()> {
    if row.evidence.revision == 0 {
        return Ok(());
    }
    let path = dir.join(FILE);
    private_file(&path, true)?;
    let bytes = serde_json::to_vec(&Sidecar {
        version: VERSION,
        run_id: &row.run_id,
        run_revision: row.revision,
        evidence: &row.evidence,
    })
    .map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if private::read_bounded(&path, MAX_BYTES).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    private::write_durable(&path, &bytes)
}

pub(super) fn remove(dir: &Path) -> io::Result<()> {
    let path = dir.join(FILE);
    match private_file(&path, false) {
        Ok(()) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) fn retained_bytes(row: &Record) -> usize {
    if row.evidence.revision == 0 {
        return 0;
    }
    super::record::encoded_size(&Sidecar {
        version: VERSION,
        run_id: &row.run_id,
        run_revision: row.revision,
        evidence: &row.evidence,
    })
}
