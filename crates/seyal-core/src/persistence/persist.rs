//! Versioned layout state (STATE-019). Schema 1 was the bare layout model; schema 2 wraps it with
//! the schema number and the layout revision. Schema 3 keeps all panes in the split tree.
//! Opening an old file keeps a backup before migrating it. Files from newer builds are read-only.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::layout::{Dir, Model, Node};

pub use crate::store_schema::LAYOUT_SCHEMA as SCHEMA;

#[derive(Default, Debug, Clone)]
pub struct Status {
    /// Schema found on disk (None: no file).
    pub found: Option<u32>,
    /// Old schema that was migrated this start, and where its backup lives.
    pub migrated_from: Option<u32>,
    pub backup: Option<PathBuf>,
    /// Saving is disabled: the file is from a newer build, or was rolled back.
    pub frozen: Option<String>,
    /// A corrupt file was set aside here instead of being loaded.
    pub quarantined: Option<PathBuf>,
    /// The main file was corrupt and the last good snapshot (`.prev`) was used instead.
    pub recovered_from: Option<PathBuf>,
    /// The last save failed (error kind only); cleared by the next good save. Memory holds a
    /// layout the disk does not.
    pub write_error: Option<String>,
    /// A change was dropped because the layout is frozen (set by the first one).
    pub change_dropped: bool,
    /// The one-time `store.frozen_change_dropped` event for it has been raised.
    pub drop_reported: bool,
}

impl Status {
    /// Records that a change was not saved because the layout is frozen.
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
}

pub struct Loaded {
    pub model: Model,
    pub revision: u64,
    pub status: Status,
}

pub fn backup_path(file: &Path, schema: u32) -> PathBuf {
    let mut n = file.as_os_str().to_owned();
    n.push(format!(".v{schema}.bak"));
    PathBuf::from(n)
}

pub fn prev_path(file: &Path) -> PathBuf {
    let mut n = file.as_os_str().to_owned();
    n.push(".prev");
    PathBuf::from(n)
}

fn decode(v: Value, schema: u32) -> Option<(Model, u64)> {
    let (mut model, revision) = if schema == 1 {
        (v, 0)
    } else {
        let revision = v["revision"].as_u64().unwrap_or(0);
        let mut v = v;
        (v.get_mut("model")?.take(), revision)
    };
    if schema < SCHEMA {
        migrate_layout(&mut model)?;
    }
    Some((serde_json::from_value(model).ok()?, revision))
}

fn schema(v: &Value) -> Option<u32> {
    match v.get("schema") {
        Some(n) => n.as_u64().map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        None => v.get("workspaces").map(|_| 1),
    }
}

/// Decode an older tab's pane membership before discarding its overlay-only state.
fn migrate_layout(model: &mut Value) -> Option<()> {
    for workspace in model.get_mut("workspaces")?.as_array_mut()? {
        for tab in workspace.get_mut("tabs")?.as_array_mut()? {
            let tab = tab.as_object_mut()?;
            let free_float = tab.get("layout_mode").and_then(Value::as_str) == Some("free_float");
            let floats = tab.remove("floats").unwrap_or_else(|| json!([]));
            let floats = floats.as_array()?;
            if floats.is_empty() && !free_float {
                continue;
            }
            let mut root: Option<Node> =
                serde_json::from_value(tab.remove("root").unwrap_or(Value::Null)).ok()?;
            let mut tiled = Vec::new();
            if let Some(root) = &root {
                root.panes(&mut tiled);
            }
            let mut seen: HashSet<_> = tiled.iter().cloned().collect();
            let mut extra = Vec::new();
            for record in floats {
                let pane = record.get("pane")?.as_str()?;
                if seen.insert(pane.into()) {
                    extra.push(pane.to_owned());
                }
            }
            if free_float && root.is_none() {
                // Reuse the saved arrangement only for panes that still belong to this tab.
                let previous: Option<Node> =
                    serde_json::from_value(tab.remove("previous_root").unwrap_or(Value::Null))
                        .ok()?;
                if let Some(previous) = previous.and_then(|node| node.retained(&seen)) {
                    let mut restored = Vec::new();
                    previous.panes(&mut restored);
                    let restored: HashSet<_> = restored.into_iter().collect();
                    extra.retain(|id| !restored.contains(id));
                    root = Some(previous);
                }
            }
            if let Some(extra) = tile_group(&extra) {
                root = Some(match root {
                    Some(current) => Node::Split {
                        dir: Dir::Right,
                        ratio: 0.5,
                        a: Box::new(current),
                        b: Box::new(extra),
                    },
                    None => extra,
                });
            }
            if let Some(root) = &mut root {
                root.equalize_area();
            }
            tab.insert("root".into(), serde_json::to_value(root).ok()?);
            tab.insert("layout_mode".into(), json!("bsp"));
            tab.insert("scroll_offset".into(), json!(0));
            for old in ["previous_root", "zoomed", "zoomed_by"] {
                tab.remove(old);
            }
        }
    }
    Some(())
}

/// Keep large groups shallow when adding them to the old split tree.
fn tile_group(ids: &[String]) -> Option<Node> {
    match ids {
        [] => None,
        [pane] => Some(Node::Pane { pane: pane.clone() }),
        _ => {
            let (a, b) = ids.split_at(ids.len() / 2);
            Some(Node::Split {
                dir: Dir::Right,
                ratio: 0.5,
                a: Box::new(tile_group(a)?),
                b: Box::new(tile_group(b)?),
            })
        }
    }
}

/// The last good snapshot, including one written before an upgrade.
fn read_prev(file: &Path, status: &mut Status) -> Option<(Model, u64)> {
    let bytes =
        crate::private::read_bounded(&prev_path(file), crate::private::MAX_STATE_BYTES).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let schema = schema(&v)?;
    (1..=SCHEMA).contains(&schema).then_some(())?;
    let decoded = decode(v, schema)?;
    back_up_migration(file, status, schema, &bytes);
    Some(decoded)
}

fn back_up_migration(file: &Path, status: &mut Status, schema: u32, bytes: &[u8]) {
    if schema < SCHEMA {
        let bak = backup_path(file, schema);
        let whole = crate::private::read_bounded(&bak, crate::private::MAX_STATE_BYTES)
            .is_ok_and(|b| serde_json::from_slice::<Value>(&b).is_ok());
        if !whole && crate::private::write_durable(&bak, bytes).is_err() {
            status.frozen = Some(format!("could not back up schema {schema} state"));
        } else {
            status.migrated_from = Some(schema);
            status.backup = Some(bak);
        }
    }
}

pub fn load(file: Option<&Path>) -> Loaded {
    if let Some(f) = file {
        // Leftovers from a crash while writing: never read, always removed (this build's temp
        // names, and the fixed one an older build used).
        crate::private::sweep_temps(f);
        // The last-good snapshot is written through the same temp scheme (FLT-06).
        crate::private::sweep_temps(&prev_path(f));
        let _ = fs::remove_file(f.with_extension("tmp"));
    }
    let mut l = load_main(file);
    if l.status.quarantined.is_some()
        && let Some(f) = file
        && let Some((model, revision)) = read_prev(f, &mut l.status)
    {
        l.model = model;
        l.revision = revision;
        l.status.recovered_from = Some(prev_path(f));
    }
    l.model.clamp_text();
    l.model.heal_floats();
    l
}

fn load_main(file: Option<&Path>) -> Loaded {
    let mut status = Status::default();
    let none = |status| Loaded {
        model: Model::default(),
        revision: 0,
        status,
    };
    let Some(file) = file else {
        return none(status);
    };
    let bytes = match crate::private::read_bounded(file, crate::private::MAX_STATE_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return none(status),
        Err(e) => {
            // Present but unreadable (permission, I/O error, too large): an empty layout that
            // later saved would destroy it, so leave it alone and freeze saving.
            status.frozen = Some(format!(
                "state file is unreadable ({:?}); left untouched",
                e.kind()
            ));
            return none(status);
        }
    };
    let aside = |status: &mut Status, why: &str| match crate::private::set_aside(file, "corrupt") {
        Ok(to) => status.quarantined = Some(to),
        Err(_) => {
            status.frozen = Some(format!("unreadable state ({why}) could not be set aside"));
        }
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        aside(&mut status, "not json");
        return none(status);
    };
    let Some(found) = schema(&v) else {
        aside(&mut status, "unknown format");
        return none(status);
    };
    status.found = Some(found);
    if found > SCHEMA {
        status.frozen = Some(format!(
            "state file schema {found} is newer than this build supports ({SCHEMA}); left untouched"
        ));
        return none(status);
    }
    let Some((model, revision)) = decode(v, found) else {
        aside(&mut status, "bad model");
        return none(status);
    };
    back_up_migration(file, &mut status, found, &bytes);
    Loaded {
        model,
        revision,
        status,
    }
}

/// Write-then-rename so a crash never leaves a torn file; owner-only.
pub fn write(file: &Path, model: &Model, revision: u64) -> std::io::Result<()> {
    write_with(file, model, revision, &crate::private::Healthy)
}

/// [`write`] with the fault seam. The file being replaced is first kept as the last good
/// snapshot (`.prev`, itself written atomically, and only when it parses, so a damaged file never
/// replaces a good snapshot, nor does a save of what is already there); then the new file is written
/// durably.
pub fn write_with(
    file: &Path,
    model: &Model,
    revision: u64,
    inject: &dyn crate::private::Inject,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(
        &json!({"schema": SCHEMA, "saved_by": env!("CARGO_PKG_VERSION"),
        "revision": revision, "model": model}),
    )
    .map_err(std::io::Error::other)?;
    // Refuse a layout the loader could not read back (over MAX_STATE_BYTES): keep the previous,
    // readable file rather than write one that loads empty and frozen at the next start.
    crate::private::check_state_size(body.len())?;
    if let Ok(old) = crate::private::read_bounded(file, crate::private::MAX_STATE_BYTES)
        && old != body
        && serde_json::from_slice::<Value>(&old).is_ok()
    {
        // Best effort: a failed rotation keeps the previous snapshot; the new write goes ahead.
        let _ = crate::private::write_durable(&prev_path(file), &old);
    }
    crate::private::write_injected(file, &body, true, inject)
}

/// Restores the most recent schema backup, ready for the older build.
pub fn rollback(file: &Path) -> Result<PathBuf, String> {
    let bak = (1..SCHEMA)
        .rev()
        .map(|schema| backup_path(file, schema))
        .find(|backup| backup.exists())
        .unwrap_or_else(|| backup_path(file, SCHEMA - 1));
    let bytes = crate::private::read_bounded(&bak, crate::private::MAX_STATE_BYTES)
        .map_err(|_| format!("no backup at {}", bak.display()))?;
    // Durable: after the `restart_required` reply a power loss must not bring the newer file back.
    crate::private::write_durable(file, &bytes).map_err(|e| e.to_string())?;
    Ok(bak)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FLT-06: a crash while writing the last-good snapshot leaves a temp that the next load sweeps.
    /// FLT-10: a layout file that is a link is not read.
    #[test]
    fn the_snapshot_temp_is_swept_and_a_linked_store_file_is_not_read() {
        let d = crate::test_support::unique_dir("flt06");
        let f = d.join("layout.json");
        let stale = d.join(".layout.json.prev.tmp-999999999-1-a");
        std::fs::write(&stale, "x").unwrap();
        let _ = load(Some(&f));
        assert!(!stale.exists(), "snapshot temp not swept");

        let real = d.join("elsewhere.json");
        std::fs::write(&real, b"{\"schema\":1,\"workspaces\":[]}").unwrap();
        std::os::unix::fs::symlink(&real, &f).unwrap();
        let l = load(Some(&f));
        assert!(
            l.status.frozen.is_some(),
            "a linked store file freezes saving instead of being followed"
        );
    }
}
