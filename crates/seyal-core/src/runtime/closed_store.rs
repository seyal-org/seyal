//! Only metadata belongs in this store. A close queues an in-memory change; the supervisor
//! writes a snapshot without holding the data lock or making the close wait for the filesystem.

use std::{
    collections::{HashSet, VecDeque},
    io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{layout::Node, sync::LockExt};

pub(super) const FILE: &str = "closed-items.json";
const MAX_RECORDS: usize = 128;
const MAX_BYTES: u64 = 512 * 1024;
pub(super) const KEEP_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct PaneInfo {
    pub id: String,
    #[serde(default)]
    pub session: Option<String>,
    pub title: String,
    pub cwd: Option<String>,
    pub agent_name: Option<String>,
    pub agent_kind: Option<String>,
    pub provider_session: Option<String>,
    pub saved_host_id: Option<String>,
    pub saved_host_label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub id: u64,
    pub closed_at_ms: u64,
    pub expires_at_ms: u64,
    pub kind: String,
    pub workspace: Option<String>,
    pub workspace_name: Option<String>,
    pub tab: String,
    pub tab_name: String,
    #[serde(default)]
    pub tab_index: Option<usize>,
    pub layout: Option<Node>,
    pub closed_panes: Vec<String>,
    pub panes: Vec<PaneInfo>,
}

impl Record {
    pub(super) fn closed(&self) -> impl Iterator<Item = &PaneInfo> {
        self.panes
            .iter()
            .filter(|pane| self.closed_panes.contains(&pane.id))
    }

    fn expiry(&self) -> u64 {
        self.expires_at_ms
            .min(self.closed_at_ms.saturating_add(KEEP_MS))
    }
}

#[derive(Serialize, Deserialize, Default)]
struct FileData<T = Record> {
    next_id: u64,
    records: Vec<T>,
}

#[derive(Default)]
struct Data {
    next_id: u64,
    records: VecDeque<(Record, usize)>,
    dirty: bool,
    reopening: HashSet<u64>,
    frozen: bool,
    handed_off: bool,
    warned: bool,
    notice: Option<String>,
}

impl Data {
    fn trim(&mut self) {
        let mut bytes = self.records.iter().map(|(_, len)| len).sum::<usize>();
        while self.records.len() > MAX_RECORDS || bytes > MAX_BYTES as usize - 128 {
            if let Some((_, len)) = self.records.pop_front() {
                bytes -= len;
            }
            self.dirty = true;
        }
    }

    fn expire(&mut self, now: u64) {
        let before = self.records.len();
        self.records.retain(|(record, _)| record.expiry() > now);
        self.dirty |= self.records.len() != before;
    }

    fn write_failed(&mut self, why: StoreError) {
        if !self.warned {
            self.warned = true;
            self.notice = Some(why.to_string());
        }
    }
}

#[derive(Debug)]
pub(super) enum StoreError {
    Missing,
    Limit,
    IdExhausted,
    Encode(serde_json::Error),
    Write(io::Error),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str(
                "This closed item expired or has already been reopened. Refresh Recently Closed.",
            ),
            Self::Limit => {
                f.write_str("This item exceeds the Recently Closed limit and could not be kept.")
            }
            Self::IdExhausted => f.write_str(
                "Recently Closed ran out of item IDs. Contact support to recover its history.",
            ),
            Self::Encode(why) => write!(
                f,
                "Recently Closed could not encode its history. Contact support. ({why})"
            ),
            Self::Write(why) => write!(
                f,
                "Recently Closed could not save its history. Check that the state directory is writable. ({why})"
            ),
        }
    }
}

pub(crate) struct Store {
    path: Option<PathBuf>,
    data: Mutex<Data>,
    writer: Mutex<()>,
}

pub(super) fn timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn now_ms() -> u64 {
    timestamp_ms()
}

fn charged_size(record: &Record) -> Result<usize, StoreError> {
    // Include a comma and the maximum extra digits when assigning an ID.
    let size = serde_json::to_vec(record)
        .map_err(StoreError::Encode)?
        .len()
        + 21;
    if size > MAX_BYTES as usize - 128 {
        return Err(StoreError::Limit);
    }
    Ok(size)
}

fn load(path: &Path) -> Data {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Data::default(),
        _ => return frozen_store(),
    }
    crate::private::sweep_temps(path);
    let bad = match crate::private::read_bounded(path, MAX_BYTES) {
        Ok(bytes) => match serde_json::from_slice::<FileData>(&bytes) {
            Ok(file) => {
                let mut data = Data {
                    next_id: file.next_id,
                    ..Data::default()
                };
                for record in file.records {
                    data.next_id = data.next_id.max(record.id.saturating_add(1));
                    if let Ok(size) = charged_size(&record) {
                        data.records.push_back((record, size));
                    } else {
                        data.dirty = true;
                    }
                }
                data.expire(now_ms());
                data.trim();
                return data;
            }
            Err(_) => true,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Data::default(),
        Err(e) => e.kind() == io::ErrorKind::InvalidData,
    };
    if bad && crate::private::set_aside(path, "corrupt").is_ok() {
        Data {
            notice: Some("Recently Closed was damaged. Seyal saved a copy beside the history file and started a new list.".into()),
            ..Data::default()
        }
    } else {
        frozen_store()
    }
}

fn frozen_store() -> Data {
    Data {
        frozen: true,
        notice: Some("Recently Closed could not read or set aside its history. Check the state directory and restart Seyal to save new entries.".into()),
        ..Data::default()
    }
}

impl Store {
    pub(crate) fn open(state_file: Option<&Path>) -> Self {
        let path = state_file.map(|p| p.with_file_name(FILE));
        let data = path.as_deref().map(load).unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
            writer: Mutex::new(()),
        }
    }

    pub(super) fn list(&self) -> Vec<Record> {
        let mut data = self.data.locked();
        data.expire(now_ms());
        data.records
            .iter()
            .rev()
            .filter(|(record, _)| !data.reopening.contains(&record.id))
            .map(|(record, _)| record.clone())
            .collect()
    }

    pub(super) fn add(&self, mut record: Record) -> Result<u64, StoreError> {
        let size = charged_size(&record);
        let mut data = self.data.locked();
        let size = match size {
            Ok(size) => size,
            Err(error) => {
                data.write_failed(error);
                return Err(StoreError::Limit);
            }
        };
        data.expire(now_ms());
        record.id = data.next_id.max(1);
        let id = record.id;
        let Some(next_id) = id.checked_add(1) else {
            data.write_failed(StoreError::IdExhausted);
            return Err(StoreError::IdExhausted);
        };
        data.next_id = next_id;
        data.records.push_back((record, size));
        data.trim();
        data.dirty = true;
        Ok(id)
    }

    pub(super) fn take(&self, id: u64) -> Result<Record, StoreError> {
        let mut data = self.data.locked();
        data.expire(now_ms());
        let at = data
            .records
            .iter()
            .position(|(r, _)| r.id == id)
            .ok_or(StoreError::Missing)?;
        let (record, _) = data.records.remove(at).ok_or(StoreError::Missing)?;
        data.dirty = true;
        Ok(record)
    }

    pub(super) fn claim(&self, id: u64) -> Result<Record, StoreError> {
        let mut data = self.data.locked();
        data.expire(now_ms());
        let record = data
            .records
            .iter()
            .find(|(record, _)| record.id == id)
            .map(|(record, _)| record.clone())
            .ok_or(StoreError::Missing)?;
        if !data.reopening.insert(id) {
            return Err(StoreError::Missing);
        }
        Ok(record)
    }

    pub(super) fn finish_reopen(&self, id: u64, success: bool) {
        let mut data = self.data.locked();
        data.reopening.remove(&id);
        if success {
            data.records.retain(|(record, _)| record.id != id);
            data.dirty = true;
        }
    }

    pub(super) fn flush(&self) {
        let Some(path) = &self.path else { return };
        let _writer = self.writer.locked();
        let snapshot = {
            let mut data = self.data.locked();
            data.expire(now_ms());
            if data.frozen || data.handed_off || !std::mem::take(&mut data.dirty) {
                return;
            }
            FileData {
                next_id: data.next_id,
                records: data
                    .records
                    .iter()
                    .map(|(record, _)| record.clone())
                    .collect(),
            }
        };
        let result = serde_json::to_vec(&snapshot)
            .map_err(StoreError::Encode)
            .and_then(|bytes| {
                crate::private::write_durable(path, &bytes).map_err(StoreError::Write)
            });
        if let Err(why) = result {
            let mut data = self.data.locked();
            data.dirty = true;
            data.write_failed(why);
        }
    }

    /// Privacy: forget every record in memory and remove the file, its backups and its
    /// set-aside `corrupt-*` copies. Later closes are recorded again as usual.
    pub(crate) fn erase(&self) -> std::io::Result<()> {
        let _writer = self.writer.locked();
        {
            let mut data = self.data.locked();
            data.records.clear();
            data.dirty = false;
            data.notice = None;
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        crate::private::remove_copies(path).map(|_| ())
    }

    pub(super) fn set_handed_off(&self, handed_off: bool) {
        let _writer = self.writer.locked();
        self.data.locked().handed_off = handed_off;
    }

    pub(super) fn take_notice(&self) -> Option<String> {
        self.data.locked().notice.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path() -> PathBuf {
        crate::test_support::unique_dir("closed-store").join("terminal-runtime.json")
    }

    fn record(title: &str) -> Record {
        Record {
            id: 0,
            closed_at_ms: now_ms(),
            expires_at_ms: now_ms() + KEEP_MS,
            kind: "pane".into(),
            workspace: Some("w1".into()),
            workspace_name: Some("work".into()),
            tab_index: None,
            tab: "t1".into(),
            tab_name: title.into(),
            layout: None,
            closed_panes: vec!["p1".into()],
            panes: vec![PaneInfo {
                id: "p1".into(),
                session: None,
                title: "shell".into(),
                cwd: Some("/work".into()),
                agent_name: None,
                agent_kind: None,
                provider_session: Some("conversation-1".into()),
                saved_host_id: None,
                saved_host_label: None,
            }],
        }
    }

    #[test]
    fn records_survive_reopen_with_owner_only_permissions_and_no_command_data() {
        use std::os::unix::fs::PermissionsExt;
        let state = path();
        let store = Store::open(Some(&state));
        store.add(record("npm run dev")).unwrap();
        store.flush();
        drop(store);
        let file = state.with_file_name(FILE);
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let bytes = std::fs::read_to_string(&file).unwrap();
        assert!(!bytes.contains("command"));
        assert!(!bytes.contains("environment"));
        assert!(Store::open(Some(&state)).list()[0].tab_name == "npm run dev");
    }

    #[test]
    fn corrupt_store_is_set_aside_and_never_overwritten() {
        let state = path();
        let file = state.with_file_name(FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"{broken").unwrap();
        assert!(Store::open(Some(&state)).list().is_empty());
        assert!(!file.exists());
        let backup = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("closed-items.json.corrupt-")
            })
            .expect("quarantined recently closed store");
        assert_eq!(std::fs::read(backup.path()).unwrap(), b"{broken");
    }

    #[test]
    fn expired_records_are_filtered_on_load_and_count_is_bounded() {
        let state = path();
        let store = Store::open(Some(&state));
        for i in 0..=MAX_RECORDS {
            store.add(record(&i.to_string())).unwrap();
        }
        assert_eq!(store.list().len(), MAX_RECORDS);
        store.flush();
        let mut data: FileData =
            serde_json::from_slice(&std::fs::read(state.with_file_name(FILE)).unwrap()).unwrap();
        data.records[0].closed_at_ms = 1;
        data.records[0].expires_at_ms = 1;
        crate::private::write_durable(
            &state.with_file_name(FILE),
            &serde_json::to_vec(&data).unwrap(),
        )
        .unwrap();
        let reopened = Store::open(Some(&state));
        assert_eq!(reopened.list().len(), MAX_RECORDS - 1);
        reopened.flush();
        let persisted: FileData =
            serde_json::from_slice(&std::fs::read(state.with_file_name(FILE)).unwrap()).unwrap();
        assert_eq!(persisted.records.len(), MAX_RECORDS - 1);
    }

    #[test]
    fn oversized_write_keeps_the_previous_store_and_in_memory_list() {
        let state = path();
        let store = Store::open(Some(&state));
        store.add(record("kept item")).unwrap();
        let file = state.with_file_name(FILE);
        store.flush();
        let before = std::fs::read(&file).unwrap();
        let mut oversized = record("oversized");
        oversized.tab_name = "x".repeat(MAX_BYTES as usize);
        assert!(store.add(oversized).is_err());
        assert_eq!(std::fs::read(file).unwrap(), before);
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].tab_name, "kept item");
    }
}
