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
    fn a_private_agents_run_keeps_no_excerpt() {
        let rt = crate::runtime::Runtime::new();
        rt.call("settings.set", json!({"key":"runs.save_text","value":true}))
            .unwrap();
        let started = rt
            .call(
                "agent.start",
                json!({"name":"quiet","kind":"generic","argv":["/bin/cat"],"placement":"tab"}),
            )
            .unwrap();
        let run = started["run_id"].as_str().unwrap().to_owned();
        assert!(rt.run_excerpt(&run, Some("plain words")).is_some());
        rt.call("agent.label", json!({"agent":"quiet","private":true}))
            .unwrap();
        assert!(rt.run_excerpt(&run, Some("secret words")).is_none());
        let _ = rt.shutdown(Duration::from_secs(2));
    }

    #[test]
    fn a_private_agent_closed_with_a_task_keeps_no_title() {
        let rt = crate::runtime::Runtime::new();
        rt.call("settings.set", json!({"key":"runs.save_text","value":true}))
            .unwrap();
        rt.call(
            "agent.start",
            json!({"name":"hush","kind":"generic","argv":["/bin/cat"],"placement":"tab"}),
        )
        .unwrap();
        rt.call("agent.label", json!({"agent":"hush","private":true}))
            .unwrap();
        rt.call(
            "agent.task",
            json!({"title":"Secret plan","task":"Do it","access":"read","to":"hush"}),
        )
        .unwrap();
        rt.call("agent.close", json!({"agent":"hush","confirm":true}))
            .unwrap();
        assert!(
            rt.runs
                .locked()
                .rows
                .values()
                .all(|row| row.title.is_none()),
            "no title is kept for a private agent"
        );
        let _ = rt.shutdown(Duration::from_secs(2));
    }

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
        assert_eq!(
            probe.summary(60)["task_given"],
            true,
            "the worker has a receipt"
        );
        assert_eq!(probe.summary(60)["task_failed"], false);
        let id = probe.run_id.clone();
        probe.tasks.insert(
            "t98".into(),
            json!({"id":"t98","status":"undelivered","run_id":id}),
        );
        probe.tasks.insert(
            "t99".into(),
            json!({"id":"t99","status":"failed","run_id":"r-other"}),
        );
        assert_eq!(probe.summary(60)["task_failed"], true);
        probe.tasks.retain(|id, _| id != "t98");
        assert_eq!(
            probe.summary(60)["task_failed"],
            false,
            "a task of another run does not count"
        );
        let root = crate::test_support::unique_dir("titles-p17").join("runs");
        store::save(&root, &row).unwrap();
        let dir = root.join(&row.run_id);
        let record = fs::read_to_string(dir.join(store::FILE)).unwrap();
        assert!(
            !record.contains("Add refund"),
            "run.json stays as 1.0.0 reads it"
        );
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

    #[test]
    fn titles_p17_task_failed_is_the_newest_own_receipt_by_task_number() {
        let rt = crate::runtime::Runtime::new();
        rt.call("settings.set", json!({"key":"runs.save_text","value":true}))
            .unwrap();
        rt.call(
            "agent.task",
            json!({"title":"T","task":"x","access":"read",
                "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}}),
        )
        .unwrap();
        let mut row = rt
            .runs
            .locked()
            .rows
            .values()
            .find(|row| row.title.is_some())
            .cloned()
            .unwrap();
        let id = row.run_id.clone();
        let receipt = |n: &str, status: &str| json!({"id":n,"status":status,"run_id":id});
        row.tasks.clear();
        for (n, status) in [("t9", "failed"), ("t10", "done")] {
            row.tasks.insert(n.into(), receipt(n, status));
        }
        assert_eq!(
            row.summary(60)["task_failed"],
            false,
            "fail then done reads done"
        );
        row.tasks.clear();
        for (n, status) in [("t9", "done"), ("t10", "failed")] {
            row.tasks.insert(n.into(), receipt(n, status));
        }
        assert_eq!(
            row.summary(60)["task_failed"],
            true,
            "done then fail reads failed"
        );
        let _ = rt.shutdown(Duration::from_secs(2));
    }

    #[test]
    fn titles_p17_a_title_that_cannot_be_removed_stops_the_prune_and_an_orphan_is_cleared_at_restore()
     {
        let dir = crate::test_support::unique_dir("titles-p17-erase");
        let rt =
            crate::runtime::Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call("settings.set", json!({"key":"runs.save_text","value":true}))
            .unwrap();
        rt.call(
            "agent.task",
            json!({"title":"Secret title","task":"x","access":"read",
                "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}}),
        )
        .unwrap();
        let id = rt
            .runs
            .locked()
            .rows
            .values()
            .find(|row| row.title.is_some())
            .map(|row| row.run_id.clone())
            .unwrap();
        rt.flush_run(&id);
        let run_dir = dir.join("data/runs").join(&id);
        assert!(run_dir.join(store::FILE).exists(), "run.json saved");
        assert!(run_dir.join(super::FILE).exists(), "title saved");
        // A title that cannot be removed: the prune fails and the record stays with it.
        let record = rt.run_record(&id).unwrap();
        fs::remove_file(run_dir.join(super::FILE)).unwrap();
        fs::create_dir(run_dir.join(super::FILE)).unwrap();
        assert!(rt.erase_run_file(&record).is_err());
        assert!(
            run_dir.join(store::FILE).exists(),
            "run.json is not reported gone"
        );
        fs::remove_dir(run_dir.join(super::FILE)).unwrap();
        // A title file left without its run.json is removed at restore.
        let orphan = "d".repeat(32);
        let mut other = record.clone();
        other.run_id = orphan.clone();
        let orphan_dir = dir.join("data/runs").join(&orphan);
        crate::private::create_dir(&orphan_dir).unwrap();
        super::save(&orphan_dir, &other).unwrap();
        assert!(orphan_dir.join(super::FILE).exists());
        rt.restore_runs(false);
        assert!(
            !orphan_dir.join(super::FILE).exists(),
            "words of a gone run are removed"
        );
        let _ = rt.shutdown(Duration::from_secs(2));
    }
}
