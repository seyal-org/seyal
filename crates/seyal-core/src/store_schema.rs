//! Versioned envelope for the small JSON stores (settings, tokens, work, resume rules; STATE-019).
//! A file is `{"store_schema": N, "saved_by": "...", "data": ...}`. Files written before
//! versioning hold the bare payload and count as schema 0: opening one migrates it after keeping
//! `<file>.v0.bak`. A file from a newer build is never read or overwritten (the store runs empty
//! and read-only, fail closed). A corrupt file is set aside, not deleted. `rollback` puts the
//! backup back for the older build.

use std::path::{Path, PathBuf};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::private::{self, Healthy, Inject};

pub use crate::private::MAX_STATE_BYTES;

/// Schema number of the layout/state file this build writes (`persistence::persist` owns the
/// format; the number lives here so lower layers can report it).
pub const LAYOUT_SCHEMA: u32 = 3;

pub const KEY: &str = "store_schema";

#[derive(Default, Debug, Clone, Serialize)]
pub struct StoreStatus {
    pub schema: u32,
    /// Schema found on disk (None: no file).
    pub found: Option<u32>,
    pub migrated_from: Option<u32>,
    pub backup: Option<PathBuf>,
    /// Saving is disabled (newer file, or rolled back); the reason.
    pub frozen: Option<String>,
    pub quarantined: Option<PathBuf>,
    /// The last save failed (error kind, no path or content); cleared by the next good save.
    /// Memory holds state the disk does not.
    pub write_error: Option<String>,
    /// A change was dropped because the store is frozen (set by the first one).
    pub change_dropped: bool,
    /// The one-time `store.frozen_change_dropped` event for it has been raised.
    pub drop_reported: bool,
}

impl StoreStatus {
    /// Records that a change was not saved because the store is frozen.
    pub fn note_dropped(&mut self) {
        if self.frozen.is_some() {
            self.change_dropped = true;
        }
    }

    /// The freeze reason, once, if a change was dropped and not yet reported.
    pub fn take_drop_report(&mut self) -> Option<String> {
        if self.change_dropped && !self.drop_reported {
            self.drop_reported = true;
            return self.frozen.clone();
        }
        None
    }

    /// Records the outcome of a save so `core.health` can show it.
    pub fn note_write(&mut self, r: &std::io::Result<()>) {
        self.write_error = r.as_ref().err().map(|e| format!("{:?}", e.kind()));
    }
}

pub fn backup_path(file: &Path, schema: u32) -> PathBuf {
    let mut n = file.as_os_str().to_owned();
    n.push(format!(".v{schema}.bak"));
    PathBuf::from(n)
}

/// Reads `file` as schema `current`. `migrate(from, payload)` upgrades an older payload (None
/// rejects it as unreadable). Returns the payload to use, if any, and what happened. A file that
/// cannot be read (not "missing") or is too large freezes the store untouched: an empty store that
/// later saved would destroy it.
pub fn open(
    file: &Path,
    current: u32,
    migrate: &dyn Fn(u32, Value) -> Option<Value>,
) -> (Option<Value>, StoreStatus) {
    open_with(file, current, migrate, &Healthy)
}

/// [`open`] with the fault seam for the backup write.
pub fn open_with(
    file: &Path,
    current: u32,
    migrate: &dyn Fn(u32, Value) -> Option<Value>,
    inject: &dyn Inject,
) -> (Option<Value>, StoreStatus) {
    let mut st = StoreStatus {
        schema: current,
        ..Default::default()
    };
    private::sweep_temps(file);
    let bytes = match private::read_bounded(file, MAX_STATE_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, st),
        Err(e) => {
            st.frozen = Some(format!(
                "{} is unreadable ({:?}); left untouched",
                file.display(),
                e.kind()
            ));
            return (None, st);
        }
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        aside(file, &mut st);
        return (None, st);
    };
    // A schema number too large for u32 is newer than anything this build knows, never truncated.
    let found_schema = v
        .get(KEY)
        .and_then(Value::as_u64)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let (from, payload) = match found_schema {
        Some(n) if n == current => {
            st.found = Some(current);
            return match v.get("data") {
                Some(d) => (Some(d.clone()), st),
                None => {
                    aside(file, &mut st);
                    (None, st)
                }
            };
        }
        Some(n) if n > current => {
            st.found = Some(n);
            st.frozen = Some(format!(
                "{} is schema {n}, newer than this build supports ({current}); left untouched",
                file.display()
            ));
            return (None, st);
        }
        Some(n) => (n, v.get("data").cloned().unwrap_or(Value::Null)),
        None => (0, v),
    };
    st.found = Some(from);
    let bak = backup_path(file, from);
    // The first backup is the oldest and is kept, if it is whole; a torn one (from a build that
    // did not write atomically) is replaced.
    let kept = private::read_bounded(&bak, MAX_STATE_BYTES)
        .is_ok_and(|b| serde_json::from_slice::<Value>(&b).is_ok());
    if !kept && private::write_injected(&bak, &bytes, true, inject).is_err() {
        st.frozen = Some("could not back up the old file".into());
        return (None, st);
    }
    match migrate(from, payload) {
        Some(p) => {
            st.migrated_from = Some(from);
            st.backup = Some(bak);
            (Some(p), st)
        }
        None => {
            aside(file, &mut st);
            (None, st)
        }
    }
}

/// Sets an unusable file aside (never deleted, never overwriting an earlier one); if that fails
/// the store freezes so the file is not overwritten.
fn aside(file: &Path, st: &mut StoreStatus) {
    match private::set_aside(file, "corrupt") {
        Ok(to) => st.quarantined = Some(to),
        Err(_) => st.frozen = Some("unreadable file could not be set aside".into()),
    }
}

/// [`open`], then decodes the payload as `T`. A payload that is valid JSON but not a `T` is
/// set aside like a corrupt file (the caller gets `None` and starts empty), so the empty start
/// cannot overwrite it on the next save.
pub fn open_as<T: DeserializeOwned>(
    file: &Path,
    current: u32,
    migrate: &dyn Fn(u32, Value) -> Option<Value>,
) -> (Option<T>, StoreStatus) {
    let (payload, mut st) = open(file, current, migrate);
    let Some(p) = payload else {
        return (None, st);
    };
    match serde_json::from_value::<T>(p) {
        Ok(t) => (Some(t), st),
        Err(_) => {
            st.migrated_from = None;
            aside(file, &mut st);
            (None, st)
        }
    }
}

/// Reads a versioned store without migrating, sweeping temporary files, making backups, or
/// quarantining malformed data. Schema 0 is passed through the same migration function so callers
/// can preview legacy data while leaving the original files untouched.
pub fn read_only_as<T: DeserializeOwned>(
    file: &Path,
    current: u32,
    migrate: &dyn Fn(u32, Value) -> Option<Value>,
) -> Option<T> {
    let bytes = private::read_bounded(file, MAX_STATE_BYTES).ok()?;
    let value = serde_json::from_slice::<Value>(&bytes).ok()?;
    let found = value
        .get(KEY)
        .and_then(Value::as_u64)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let payload = match found {
        Some(n) if n == current => value.get("data")?.clone(),
        Some(n) if n < current => migrate(n, value.get("data").cloned().unwrap_or(Value::Null))?,
        Some(_) => return None,
        None => migrate(0, value)?,
    };
    serde_json::from_value(payload).ok()
}

/// Atomic, durable, owner-only write of the enveloped payload.
pub fn write(file: &Path, current: u32, payload: &Value) -> std::io::Result<()> {
    write_with(file, current, payload, &Healthy)
}

/// [`write`] with the fault seam.
pub fn write_with(
    file: &Path,
    current: u32,
    payload: &Value,
    inject: &dyn Inject,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(
        &json!({KEY: current, "saved_by": env!("CARGO_PKG_VERSION"), "data": payload}),
    )
    .map_err(std::io::Error::other)?;
    private::check_state_size(body.len())?;
    private::write_injected(file, &body, true, inject)
}

/// The bytes [`write`] would put in the file for the typed `value`, encoded straight from it (no
/// intermediate `Value`), for a store that writes later and outside its lock.
pub fn encode<T: Serialize>(current: u32, value: &T) -> std::io::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Envelope<'a, T> {
        store_schema: u32,
        saved_by: &'a str,
        data: &'a T,
    }
    let buf = serde_json::to_vec(&Envelope {
        store_schema: current,
        saved_by: env!("CARGO_PKG_VERSION"),
        data: value,
    })
    .map_err(std::io::Error::other)?;
    // Refuse a body the loader could not read back, so the store writer keeps the previous,
    // readable file instead of persisting one that loads empty and frozen (silent data loss).
    private::check_state_size(buf.len())?;
    Ok(buf)
}

/// Serializes `value` and writes it, for stores that hold a typed struct.
pub fn write_value<T: Serialize>(file: &Path, current: u32, value: &T) -> std::io::Result<()> {
    let v = serde_json::to_value(value).map_err(std::io::Error::other)?;
    write(file, current, &v)
}

/// Puts the schema-0 backup back as the file, ready for the older build.
pub fn rollback(file: &Path) -> Result<PathBuf, String> {
    let bak = backup_path(file, 0);
    let bytes = private::read_bounded(&bak, MAX_STATE_BYTES)
        .map_err(|_| format!("no backup at {}", bak.display()))?;
    // Durable: after the `restart_required` reply a power loss must not bring the newer file back.
    crate::private::write_durable(file, &bytes).map_err(|e| e.to_string())?;
    Ok(bak)
}

/// A fixed reason code for a frozen store. `core.health` is readable by every caller, including
/// target-restricted ones, so it never carries the stored text (which may name a file path).
pub fn frozen_reason_code(why: &str) -> &'static str {
    let w = why.to_lowercase();
    if w.starts_with("rolled back") {
        "rolled_back"
    } else if w.starts_with("discarded") {
        "discarded"
    } else if w.starts_with("deleted") {
        "deleted"
    } else if w.starts_with("handed off") {
        "handed_off"
    } else if w.starts_with("poisoned") {
        "poisoned_lock"
    } else if w.contains("newer than") {
        "newer_format"
    } else if w.contains("unreadable") {
        "unreadable"
    } else if w.contains("back up") {
        "backup_failed"
    } else {
        "frozen"
    }
}

#[cfg(all(test, feature = "runtime"))]
mod size_cap_tests {
    use super::*;

    /// A store body the loader would reject (over `MAX_STATE_BYTES`) is refused on the WRITE, so
    /// the previous, readable file is kept and the next start loads the last good data instead of
    /// an empty, frozen store (durability: no silent data loss).
    #[test]
    fn an_oversized_store_write_is_refused_and_the_readable_file_is_kept() {
        let d = crate::test_support::unique_dir("store-size-cap");
        let file = d.join("store.json");
        // A small, readable store is on disk first.
        write(&file, 1, &json!({"n": 1})).unwrap();
        let before = std::fs::read(&file).unwrap();

        // A payload whose envelope exceeds the loader's cap is refused before any write.
        let huge = json!({ "blob": "x".repeat(MAX_STATE_BYTES as usize) });
        let e = write(&file, 1, &huge).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        // `encode` (the off-lock path) refuses it too.
        assert_eq!(
            encode(1, &huge).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );

        // The file still holds the previous, readable data: the next start is not frozen or empty.
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let (loaded, st) = open(&file, 1, &|_, p| Some(p));
        assert!(st.frozen.is_none(), "store must not be frozen: {st:?}");
        assert_eq!(loaded.unwrap(), json!({"n": 1}));
    }
}
