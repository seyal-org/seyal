//! The title of the task a run was given, kept beside run.json in its own small versioned file.
//! It is not part of run.json, so an earlier release that reads the run folder still accepts the
//! record. A missing or damaged file means the run has no title.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use super::{record::Record, store::private_file};
use crate::private;

const FILE: &str = "title.json";
const VERSION: u16 = 1;
const MAX_BYTES: u64 = 2 << 10;
const MAX_CHARS: usize = 120;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sidecar {
    version: u16,
    run_id: String,
    title: String,
}

pub(super) fn read(dir: &Path, row: &mut Record) {
    let path = dir.join(FILE);
    if private_file(&path, false).is_err() {
        return;
    }
    let Ok(bytes) = private::read_bounded(&path, MAX_BYTES) else {
        return;
    };
    if let Ok(side) = serde_json::from_slice::<Sidecar>(&bytes)
        && side.version == VERSION
        && side.run_id == row.run_id
        && !side.title.is_empty()
        && side.title.chars().count() <= MAX_CHARS
        && !side.title.chars().any(char::is_control)
    {
        row.title = Some(side.title);
    }
}

pub(super) fn save(dir: &Path, row: &Record) -> io::Result<()> {
    let Some(title) = &row.title else {
        return Ok(());
    };
    let path = dir.join(FILE);
    private_file(&path, true)?;
    let bytes = serde_json::to_vec(&Sidecar {
        version: VERSION,
        run_id: row.run_id.clone(),
        title: title.chars().take(MAX_CHARS).collect(),
    })
    .map_err(io::Error::other)?;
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

#[cfg(test)]
mod tests {
    use super::super::store;
    use crate::sync::LockExt;
    use serde_json::json;
    use std::{fs, time::Duration};

    #[test]
    fn titles_p17_the_title_lives_beside_run_json_and_a_damaged_file_means_no_title() {
        let rt = crate::runtime::Runtime::new();
        rt.call("settings.set", json!({"key":"runs.save_text","value":true}))
            .unwrap();
        rt.call(
            "agent.task",
            json!({"title":"Add refund endpoint","task":"Implement it","access":"read",
                "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}}),
        )
        .unwrap();
        let row = rt
            .runs
            .locked()
            .rows
            .values()
            .find(|row| row.title.is_some())
            .cloned()
            .expect("a run with a title");
        let mut probe = row.clone();
        assert_eq!(probe.summary(60)["task_given"], true, "the worker has a receipt");
        assert_eq!(probe.summary(60)["task_failed"], false);
        let id = probe.run_id.clone();
        probe.tasks.insert(
            "t-x".into(),
            json!({"id":"t-x","status":"undelivered","run_id":id}),
        );
        probe
            .tasks
            .insert("t-y".into(), json!({"id":"t-y","status":"failed","run_id":"r-other"}));
        assert_eq!(probe.summary(60)["task_failed"], true);
        probe.tasks.retain(|id, _| id != "t-x");
        assert_eq!(
            probe.summary(60)["task_failed"],
            false,
            "a task of another run does not count"
        );
        let root = crate::test_support::unique_dir("titles-p17").join("runs");
        store::save(&root, &row).unwrap();
        let dir = root.join(&row.run_id);
        let record = fs::read_to_string(dir.join(store::FILE)).unwrap();
        assert!(!record.contains("Add refund"), "run.json stays as 1.0.0 reads it");
        assert!(!record.contains("\"title\""), "{record}");
        assert!(dir.join(super::FILE).exists());
        let (back, _) = store::read_for_test(&root, &row.run_id).unwrap();
        assert_eq!(back.title.as_deref(), Some("Add refund endpoint"));
        fs::write(dir.join(super::FILE), b"{not json").unwrap();
        let (back, _) = store::read_for_test(&root, &row.run_id).unwrap();
        assert_eq!(back.title, None, "damaged means no title, the run stays");
        fs::remove_file(dir.join(super::FILE)).unwrap();
        let (back, _) = store::read_for_test(&root, &row.run_id).unwrap();
        assert_eq!(back.title, None);
        let _ = rt.shutdown(Duration::from_secs(2));
    }
}
