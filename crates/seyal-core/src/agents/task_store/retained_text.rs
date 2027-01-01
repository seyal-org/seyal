//! A metadata-only write can carry forward text that is already durable for the same receipt.

use serde_json::Value;

pub(super) fn preserve(previous: &Value, current: &mut Value) {
    if ["id", "created_ms", "kind"]
        .into_iter()
        .any(|key| previous[key] != current[key])
    {
        return;
    }
    if current["summary"] == "" && previous["summary"].is_string() {
        current["summary"] = previous["summary"].clone();
    }
    if ["child_session", "run_id", "submission"]
        .into_iter()
        .any(|key| previous[key] != current[key])
    {
        return;
    }
    for key in ["result", "inferred"] {
        let old = &previous[key];
        let new = &current[key];
        if new["text"].is_null()
            && old["text"].is_string()
            && old["at_ms"].is_u64()
            && old["at_ms"] == new["at_ms"]
            && old["source"] == new["source"]
        {
            current[key]["text"] = old["text"].clone();
        }
    }
}

pub(super) fn previous_row(bytes: &[u8], id: &str) -> Option<Value> {
    bytes.rsplit(|byte| *byte == b'\n').find_map(|line| {
        let row = serde_json::from_slice::<Value>(line).ok()?;
        (row["id"] == id).then_some(row)
    })
}

#[cfg(test)]
mod tests {
    use super::super::Runtime;
    use serde_json::{Value, json};

    #[test]
    fn p04d_append_preserves_a_complete_final_row_and_repairs_a_partial_row() {
        for (updated, partial) in [("t1", false), ("t2", false), ("t1", true)] {
            let dir = crate::test_support::unique_dir("p04d-journal-tail");
            let path = dir.join("state.json");
            let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
            let first = json!({"id":"t1","kind":"task","status":"done","created_ms":1,
                "child_session":"worker-session","summary":"saved summary","result":{"text":"saved reply","at_ms":2}});
            let next = json!({"id":"t2","kind":"task","status":"done","created_ms":3});
            let file = rt.tasks_file().unwrap();
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let mut journal = format!("{next}\n{first}");
            if partial {
                journal.push_str("\n{\"id\":\"t3\"");
            }
            std::fs::write(&file, journal).unwrap();
            drop(rt);

            let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
            assert!(!rt.run_setting("runs.save_text"));
            // Either the same receipt or an unrelated receipt can trigger the tail repair.
            rt.persist_task_checked(updated).unwrap();
            let journal = std::fs::read_to_string(&file).unwrap();
            assert!(journal.ends_with('\n'));
            assert!(journal.contains("saved reply"));
            assert!(
                journal
                    .lines()
                    .all(|line| serde_json::from_str::<Value>(line).is_ok())
            );
            drop(rt);

            let rt = Runtime::try_with_state(Some(path)).unwrap();
            let reply = rt.call("agent.reply", json!({"task":"t1"})).unwrap();
            assert_eq!(reply["text"], "saved reply");
            assert_eq!(
                rt.x_team(|team| team.tasks["t1"].summary.clone()),
                "saved summary"
            );
            drop(rt);
            crate::test_support::remove_own(dir).unwrap();
        }
    }
}
