//! The `more/` stores: one versioned file per owner (see docs/core-more.md, "Per-owner files").
//!
//! Each owner has its own file, schema envelope, data lock, save ticket, write lock, freeze flag
//! and status. The mechanics are those the single file had: a snapshot is taken under the data
//! lock together with a ticket, written under the leaf write lock, and dropped when a newer
//! snapshot is already on disk or the store is frozen (poisoned lock, rollback, newer file).
//!
//! A file body is `{"version", "store_id", "shared": {..}, "local": {..}, ...}`. `shared` holds
//! settings a person could carry to another machine; `local` holds what only makes sense here
//! (absolute paths, local ids, timestamps of local events). Nothing syncs; the split only keeps
//! the two apart. Keys this build does not know are kept and written back, so a build that lacks
//! a field never drops it.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, atomic::AtomicU64},
};

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{
    lockrank::{Ranked, rank},
    private,
    proto::ErrorBody,
    runtime::{HANDED_OFF, err, refuse_if_handed_off},
    store_schema::{self, StoreStatus},
    sync::LockExt,
};

/// Envelope schema of every per-owner file.
pub const PACK_SCHEMA: u32 = 1;
/// Schema of `more.json` once it is the layout marker (1 was the single shared file). An older
/// build reads this as a newer store and leaves everything alone.
pub const MARKER_SCHEMA: u32 = 2;
/// Content version carried inside each per-owner file.
pub const FILE_VERSION: u32 = 1;
pub const MARKER_FILE: &str = "more.json";
/// The exact bytes of the single file as it was before the split; `state.rollback` restores it.
pub const PRE_SPLIT_FILE: &str = "more.json.pre-split";

/// What became of a save.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Saved {
    /// The file covers the change, or the disk refused it (`write_error` says so and the retry
    /// timer writes it again), or there is no file.
    Done,
    /// The file is frozen: the change is in memory only.
    Dropped,
}

/// One owner's file: its name, and the field paths (inside the owner's data) that are local to
/// this machine.
pub struct Spec {
    pub name: &'static str,
    pub file: &'static str,
    pub local: &'static [&'static [&'static str]],
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Body {
    version: u32,
    store_id: String,
    shared: Map<String, Value>,
    local: Map<String, Value>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// A decoded file: the owner's data plus what has to be written back with it.
struct Loaded<T> {
    data: T,
    version: u32,
    store_id: String,
    extra: Map<String, Value>,
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Loaded<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Body {
            version,
            store_id,
            shared,
            local,
            extra,
        } = Body::deserialize(d)?;
        let data = serde_json::from_value(Value::Object(merge(shared, local)))
            .map_err(serde::de::Error::custom)?;
        Ok(Loaded {
            data,
            version,
            store_id,
            extra,
        })
    }
}

fn take(m: &mut Map<String, Value>, path: &[&str]) -> Option<Value> {
    match path {
        [] => None,
        [k] => m.remove(*k),
        [k, rest @ ..] => take(m.get_mut(*k)?.as_object_mut()?, rest),
    }
}

fn put(m: &mut Map<String, Value>, path: &[&str], v: Value) {
    match path {
        [] => {}
        [k] => {
            m.insert((*k).into(), v);
        }
        [k, rest @ ..] => {
            let e = m
                .entry((*k).to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(o) = e.as_object_mut() {
                put(o, rest, v);
            }
        }
    }
}

/// `local` laid over `shared`, object by object.
fn merge(mut shared: Map<String, Value>, local: Map<String, Value>) -> Map<String, Value> {
    for (k, v) in local {
        match (shared.remove(&k), v) {
            (Some(Value::Object(a)), Value::Object(b)) => {
                shared.insert(k, Value::Object(merge(a, b)));
            }
            (_, v) => {
                shared.insert(k, v);
            }
        }
    }
    shared
}

/// The body to write for `data`: its fields placed in `shared` or `local` by `spec`.
fn encode<T: Serialize>(
    spec: &Spec,
    data: &T,
    store_id: &str,
    extra: &Map<String, Value>,
) -> serde_json::Result<Value> {
    let Value::Object(mut shared) = serde_json::to_value(data)? else {
        return Err(serde::ser::Error::custom("owner data is not an object"));
    };
    let mut local = Map::new();
    for path in spec.local {
        if let Some(v) = take(&mut shared, path) {
            put(&mut local, path, v);
        }
    }
    let mut body = extra.clone();
    body.insert("version".into(), json!(FILE_VERSION));
    body.insert("store_id".into(), json!(store_id));
    body.insert("shared".into(), Value::Object(shared));
    body.insert("local".into(), Value::Object(local));
    Ok(Value::Object(body))
}

fn fresh_id() -> String {
    private::random_hex(16).unwrap_or_else(|_| {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("{ns:032x}")
    })
}

/// The `store_id` an existing file carries, if it can be read.
fn stored_id(file: &Path) -> Option<String> {
    let bytes = private::read_bounded(file, store_schema::MAX_STATE_BYTES).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let id = v["data"]["store_id"].as_str()?;
    (!id.is_empty()).then(|| id.to_string())
}

/// What a store file needs from outside its owner: the freeze, status and write lock the
/// runtime reads for health, drop reports and rollback.
pub(crate) trait StoreFile: Send + Sync {
    fn name(&self) -> &'static str;
    fn store_status(&self) -> &Mutex<StoreStatus>;
    fn write_lock(&self) -> &Ranked<u64>;
    fn poisoned(&self) -> bool;
    fn path(&self) -> Option<&Path>;
    fn save(&self);
    /// Writes again after a failed save (a full disk): memory holds what the disk does not.
    fn retry(&self) {
        if self.store_status().locked().write_error.is_some() {
            self.save();
        }
    }
}

pub struct Pack<T> {
    spec: &'static Spec,
    file: Option<PathBuf>,
    /// Versioned-file status of this file.
    pub(crate) store: Mutex<StoreStatus>,
    pub(crate) d: Mutex<T>,
    store_id: String,
    /// Keys at the top of the file this build does not know.
    extra: Map<String, Value>,
    /// Orders snapshots (taken under `d`); see `save`.
    save_ticket: AtomicU64,
    /// Highest ticket written; held only around the file write (a leaf lock).
    save_written: Ranked<u64>,
}

impl<T: Serialize + DeserializeOwned + Default> Pack<T> {
    fn build(
        spec: &'static Spec,
        file: Option<PathBuf>,
        data: T,
        store_id: String,
        extra: Map<String, Value>,
        status: StoreStatus,
    ) -> Pack<T> {
        Pack {
            spec,
            file,
            store: Mutex::new(status),
            d: Mutex::new(data),
            store_id,
            extra,
            save_ticket: AtomicU64::new(0),
            save_written: Ranked::new(rank::MORE_SAVE_WRITTEN, "more.save_written", 0),
        }
    }

    /// No state directory: memory only.
    pub fn memory(spec: &'static Spec) -> Pack<T> {
        Pack::build(
            spec,
            None,
            T::default(),
            fresh_id(),
            Map::new(),
            StoreStatus::default(),
        )
    }

    /// The file could not be used as a whole (the layout marker is newer or unreadable): empty and
    /// frozen, so it is never written.
    pub fn frozen(spec: &'static Spec, dir: &Path, why: &str) -> Pack<T> {
        let status = StoreStatus {
            schema: PACK_SCHEMA,
            frozen: Some(why.into()),
            ..Default::default()
        };
        Pack::build(
            spec,
            Some(dir.join(spec.file)),
            T::default(),
            fresh_id(),
            Map::new(),
            status,
        )
    }

    /// Opens `dir/<file>`: a missing file is an empty store; a corrupt one is set aside; a newer
    /// one is left untouched and read-only (see `store_schema`).
    pub fn open(spec: &'static Spec, dir: &Path) -> Pack<T> {
        let file = dir.join(spec.file);
        let (loaded, mut status) =
            store_schema::open_as::<Loaded<T>>(&file, PACK_SCHEMA, &|_, p| Some(p));
        let Some(l) = loaded else {
            return Pack::build(
                spec,
                Some(file),
                T::default(),
                fresh_id(),
                Map::new(),
                status,
            );
        };
        if l.version > FILE_VERSION {
            status.frozen = Some(format!(
                "{} is version {}, newer than this build supports ({FILE_VERSION}); left untouched",
                file.display(),
                l.version
            ));
            return Pack::build(
                spec,
                Some(file),
                T::default(),
                fresh_id(),
                Map::new(),
                status,
            );
        }
        let id = if l.store_id.is_empty() {
            fresh_id()
        } else {
            l.store_id
        };
        Pack::build(spec, Some(file), l.data, id, l.extra, status)
    }

    /// Writes `data` as this owner's file (used by the split, before anything reads the file).
    pub fn write_new(spec: &'static Spec, dir: &Path, data: &T) -> std::io::Result<()> {
        let file = dir.join(spec.file);
        let id = stored_id(&file).unwrap_or_else(fresh_id);
        let v = encode(spec, data, &id, &Map::new()).map_err(std::io::Error::other)?;
        store_schema::write(&file, PACK_SCHEMA, &v)
    }

    #[cfg(test)]
    pub(crate) fn write_lock_for_test(&self) -> crate::lockrank::RankGuard<'_, u64> {
        self.save_written.locked()
    }

    /// The data, to change it on request: refused once the file belongs to a successor, like a
    /// settings or work change. Follow it with [`Pack::commit`]. Background records take `d` and
    /// `save` instead (dropped while handed off, written if the state comes back).
    pub(crate) fn edit(&self) -> Result<MutexGuard<'_, T>, ErrorBody> {
        let d = self.d.locked();
        refuse_if_handed_off(&self.store.locked().frozen)?;
        Ok(d)
    }

    /// Persists a requested change before it is acknowledged. A change that a handoff dropped
    /// (it landed between `edit` and the write) is never acknowledged: memory holds it, and it is
    /// written only if the state comes back.
    pub(crate) fn commit(&self) -> Result<(), ErrorBody> {
        // The second try covers a handoff that was taken back in between.
        for _ in 0..2 {
            if self.write() == Saved::Done || !self.handed_off() {
                return Ok(());
            }
        }
        Err(err(
            "outcome_uncertain",
            "the change was not written; it may or may not be applied if the daemon continues: check before retrying",
        ))
    }

    /// Whether the file belongs to a successor now.
    pub(crate) fn handed_off(&self) -> bool {
        self.store.locked().frozen.as_deref() == Some(HANDED_OFF)
    }

    /// Persists after a mutation. Failure is not fatal: state stays in memory.
    pub fn save(&self) {
        self.write();
    }

    fn write(&self) -> Saved {
        use std::sync::atomic::Ordering::SeqCst;
        let Some(file) = &self.file else {
            return Saved::Done;
        };
        {
            let mut st = self.store.locked();
            if st.frozen.is_some() {
                st.note_dropped();
                return Saved::Dropped;
            }
        }
        // Copy under the data lock, write after releasing it; a ticket taken under the lock
        // drops a snapshot older than the one already on disk. Whether a panic poisoned the lock
        // is read under it too: a check before taking it could pass while another thread is
        // half-way through a change that then panics.
        let (snap, ticket, poisoned) = {
            let d = self.d.locked();
            (
                encode(self.spec, &*d, &self.store_id, &self.extra),
                self.save_ticket.fetch_add(1, SeqCst) + 1,
                self.d.is_poisoned(),
            )
        };
        if poisoned {
            // The data may be half-changed: never written (see `runtime::POISONED`).
            let mut st = self.store.locked();
            st.frozen
                .get_or_insert_with(|| crate::runtime::POISONED.into());
            st.note_dropped();
            return Saved::Dropped;
        }
        let Ok(v) = snap else { return Saved::Done };
        let mut written = self.save_written.locked();
        if ticket <= *written {
            return Saved::Done;
        }
        // Checked under the write lock, which `rollback` and a handoff take while freezing.
        {
            let mut st = self.store.locked();
            if st.frozen.is_some() {
                st.note_dropped();
                return Saved::Dropped;
            }
        }
        *written = ticket;
        let r = store_schema::write(file, PACK_SCHEMA, &v);
        self.store.locked().note_write(&r);
        Saved::Done
    }
}

impl<T: Serialize + DeserializeOwned + Default + Send + 'static> StoreFile for Pack<T> {
    fn name(&self) -> &'static str {
        self.spec.name
    }
    fn store_status(&self) -> &Mutex<StoreStatus> {
        &self.store
    }
    fn write_lock(&self) -> &Ranked<u64> {
        &self.save_written
    }
    fn poisoned(&self) -> bool {
        self.d.is_poisoned()
    }
    fn path(&self) -> Option<&Path> {
        self.file.as_deref()
    }
    fn save(&self) {
        Pack::save(self);
    }
}

/// What `more.json` is on disk.
pub enum Probe {
    /// No usable file (missing, or corrupt and set aside; the status says which).
    Absent(StoreStatus),
    /// The layout marker of this build.
    Split(StoreStatus),
    /// The single shared file of an older build (schema 0 or 1): to be split.
    Legacy,
    /// Not touched and not read: unreadable, or newer than this build.
    Frozen(StoreStatus),
}

pub fn probe(file: &Path) -> Probe {
    let mut st = StoreStatus {
        schema: MARKER_SCHEMA,
        ..Default::default()
    };
    private::sweep_temps(file);
    let bytes = match private::read_bounded(file, store_schema::MAX_STATE_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Probe::Absent(st),
        Err(e) => {
            st.frozen = Some(format!(
                "{} is unreadable ({:?}); left untouched",
                file.display(),
                e.kind()
            ));
            return Probe::Frozen(st);
        }
    };
    let v: Option<Value> = serde_json::from_slice(&bytes).ok();
    let schema = v
        .as_ref()
        .and_then(|v| v.get(store_schema::KEY))
        .and_then(Value::as_u64)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    match (&v, schema) {
        (Some(_), None | Some(0 | 1)) => Probe::Legacy,
        (Some(v), Some(MARKER_SCHEMA)) if v.get("data").is_some() => {
            st.found = Some(MARKER_SCHEMA);
            Probe::Split(st)
        }
        (Some(_), Some(n)) if n > MARKER_SCHEMA => {
            st.found = Some(n);
            st.frozen = Some(format!(
                "{} is schema {n}, newer than this build supports ({MARKER_SCHEMA}); left untouched",
                file.display()
            ));
            Probe::Frozen(st)
        }
        _ => {
            match private::set_aside(file, "corrupt") {
                Ok(to) => st.quarantined = Some(to),
                Err(_) => {
                    st.frozen = Some("unreadable file could not be set aside".into());
                    return Probe::Frozen(st);
                }
            }
            Probe::Absent(st)
        }
    }
}

/// Writes the layout marker: `more.json` as schema [`MARKER_SCHEMA`], which older builds treat as
/// a newer store. `pre_split` names the kept copy of the single file, when there was one.
pub fn write_marker(file: &Path, files: &[&str], pre_split: bool) -> std::io::Result<()> {
    let mut data = json!({"layout": "per-owner", "version": FILE_VERSION, "files": files});
    if pre_split {
        data["pre_split"] = json!(PRE_SPLIT_FILE);
    }
    store_schema::write(file, MARKER_SCHEMA, &data)
}

/// Keeps the exact bytes of the single file before the split, durably.
pub fn keep_pre_split(dir: &Path) -> std::io::Result<()> {
    let bytes = private::read_bounded(&dir.join(MARKER_FILE), store_schema::MAX_STATE_BYTES)?;
    private::write_durable(&dir.join(PRE_SPLIT_FILE), &bytes)
}

/// Puts the single file back as `more.json`; the layout stays on disk, set aside. The caller has
/// frozen every owner file first.
pub fn restore_pre_split(dir: &Path, files: &[&Path]) -> std::io::Result<PathBuf> {
    let pre = dir.join(PRE_SPLIT_FILE);
    let bytes = private::read_bounded(&pre, store_schema::MAX_STATE_BYTES)?;
    // Durable: after the `restart_required` reply a power loss must not bring the marker back.
    private::write_durable(&dir.join(MARKER_FILE), &bytes)?;
    // The per-owner files are kept, under a new name, so the changes made since the split can
    // still be read by hand; the next start of this build splits the restored file again.
    for f in files {
        if f.exists() {
            let _ = private::set_aside(f, "rolled-back");
        }
    }
    Ok(pre)
}
