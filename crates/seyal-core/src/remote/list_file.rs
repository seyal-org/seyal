//! A small versioned list in the Remote pack's directory, `{"version":N, <key>:[..]}`, written
//! whole (0600). Only a missing file means "none". One that cannot be read or was written by a
//! newer version is left as it is and not written; one that is not this format is set aside
//! whole. The owner checks each item again after a load.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::proto::ErrorBody;
use crate::runtime::err;

/// The list `kube::recent` keeps in the Remote pack's state: its file and raw items.
pub(crate) type Raw = (ListFile, Vec<Value>);

pub(crate) fn kube_recent(dir: Option<&Path>, handed_off: Option<&str>) -> Raw {
    ListFile::open(dir, "kube-recent.json", "items", 1, handed_off)
}

#[derive(Default)]
pub(crate) struct ListFile {
    path: Option<PathBuf>,
    name: &'static str,
    key: &'static str,
    version: u64,
    /// Why the file is not written, if it is not.
    frozen: Option<String>,
    /// Opened while it was a successor's: what was read then is read again once it is ours.
    handed_off: bool,
}

impl ListFile {
    /// Opens `name` in `dir` (`None`: kept in memory only) and returns its raw items.
    /// `handed_off` freezes it: the file belongs to a successor.
    pub(crate) fn open(
        dir: Option<&Path>,
        name: &'static str,
        key: &'static str,
        version: u64,
        handed_off: Option<&str>,
    ) -> (ListFile, Vec<Value>) {
        let mut file = ListFile {
            path: dir.map(|d| d.join(name)),
            name,
            key,
            version,
            // Frozen before it is read: a successor's file is never touched.
            frozen: handed_off.map(str::to_owned),
            handed_off: handed_off.is_some(),
        };
        let items = file.read();
        (file, items)
    }

    fn read(&mut self) -> Vec<Value> {
        let Some(path) = &self.path else {
            return Vec::new();
        };
        let name = self.name;
        let bytes = match crate::private::read_bounded(path, crate::private::MAX_STATE_BYTES) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => {
                self.frozen = Some(format!(
                    "{name} is unreadable ({:?}); left untouched",
                    e.kind()
                ));
                return Vec::new();
            }
        };
        let mut value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if value["version"].as_u64().is_some_and(|v| v > self.version) {
            self.frozen = Some(format!(
                "{name} was written by a newer version; left untouched"
            ));
            return Vec::new();
        }
        let current = value["version"] == self.version;
        match value.get_mut(self.key).map(Value::take) {
            Some(Value::Array(items)) if current => items,
            _ => {
                if self.frozen.is_none() && crate::private::set_aside(path, "corrupt").is_err() {
                    self.frozen = Some(format!("{name} is unreadable and could not be set aside"));
                }
                Vec::new()
            }
        }
    }

    pub(crate) fn frozen(&self) -> Option<&str> {
        self.frozen.as_deref()
    }

    pub(crate) fn freeze(&mut self, reason: &str) {
        self.frozen.get_or_insert_with(|| reason.into());
    }

    /// Lifts the freeze if `reason` is still why. A file that was opened frozen is read again,
    /// now that it is ours (one that is not this format is set aside), and its items returned:
    /// the caller holds those in place of what it had.
    pub(crate) fn thaw(&mut self, reason: &str) -> Option<Vec<Value>> {
        if self.frozen.as_deref() != Some(reason) {
            return None;
        }
        self.frozen = None;
        std::mem::take(&mut self.handed_off).then(|| self.read())
    }

    /// Writes `items` as the whole list. The caller holds them only once this succeeds.
    pub(crate) fn write<T: Serialize>(&self, items: &[T]) -> Result<(), ErrorBody> {
        crate::runtime::refuse_if_handed_off(&self.frozen)?;
        if let Some(why) = &self.frozen {
            return Err(err("io", why.clone()));
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        let items = serde_json::to_value(items).map_err(|e| err("io", e.to_string()))?;
        let mut file = serde_json::Map::new();
        file.insert("version".into(), self.version.into());
        file.insert(self.key.into(), items);
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| err("io", e.to_string()))?;
        crate::private::write_durable(path, &bytes).map_err(|e| {
            err(
                "io",
                format!("{} could not be written ({:?})", self.name, e.kind()),
            )
        })
    }
}
