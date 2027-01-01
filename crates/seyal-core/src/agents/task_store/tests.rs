use super::*;

fn projected_task_view(rt: &Arc<Runtime>, id: &str) -> Value {
    let mut budget = super::super::task_view::AwaitChangesBudget::new(
        std::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    rt.task_view(id, &mut budget).unwrap()
}

#[test]
fn compaction_keeps_every_unfinished_record_and_the_newest_finished_within_a_bound() {
    let dir = std::env::temp_dir().join(format!("tasks-compact-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tasks.jsonl");
    let big = "x".repeat(8000);
    let mut body = String::new();
    for n in 1..=300u32 {
        let status = if n == 3 || n == 7 { "running" } else { "done" };
        body.push_str(&format!(
            "{}\n",
            json!({"id": format!("t{n}"), "status": status, "result": {"text": big, "at_ms": 1}})
        ));
    }
    // An older record of the same task is superseded, not kept.
    body.push_str(&format!(
        "{}\n",
        json!({"id": "t3", "status": "running", "summary": "newer"})
    ));
    body.push_str(&format!(
            "{}\n",
            json!({"id":"t301", "status":"cancelled", "delivery":"delivered", "writer_held":true, "cancel":{"confirmed":false}, "result":{"text":big,"at_ms":1}})
        ));
    body.push_str(&format!(
            "{}\n",
            json!({"id":"t302", "status":"cancelled", "delivery":"delivered", "result":{"text":big,"at_ms":1}})
        ));
    std::fs::write(&file, body).unwrap();
    Runtime::new().compact_tasks(&file).unwrap();
    let kept = Runtime::read_task_records(&file);
    let ids: Vec<&str> = kept.iter().filter_map(|r| r["id"].as_str()).collect();
    assert!(
        ids.contains(&"t3") && ids.contains(&"t7"),
        "unfinished records are never dropped: {ids:?}"
    );
    assert!(ids.contains(&"t300"), "the newest finished is kept");
    assert!(
        ids.contains(&"t301"),
        "an unresolved terminal writer is kept"
    );
    assert!(
        ids.contains(&"t302"),
        "legacy terminal writer state is unknown and kept"
    );
    assert!(!ids.contains(&"t1"), "the oldest finished went");
    assert!(std::fs::metadata(&file).unwrap().len() <= MAX_TASK_FILE / 2 + 16 * 1024);
    assert_eq!(kept.iter().filter(|r| r["id"] == "t3").count(), 1);
    let _ = crate::test_support::remove_own(&dir);
}

fn put_task(rt: &Arc<Runtime>, id: &str, status: &str) {
    rt.x_team(|i| {
        if let Some(number) = id
            .strip_prefix('t')
            .and_then(|digits| digits.parse::<u64>().ok())
        {
            i.next_task = i.next_task.max(number);
        }
        i.tasks.insert(
            id.into(),
            Task {
                parent: "boss".into(),
                child: "w".into(),
                parent_session: String::new(),
                child_session: String::new(),
                depth: 1,
                status: status.into(),
                result: None,
                created_ms: 1,
                summary: id.into(),
                delivery: "queued".into(),
                kind: "task",
                ext: Some(Box::default()),
            },
        );
    });
}

#[test]
fn a_runtime_that_lost_the_directory_in_a_handoff_never_writes_tasks_and_a_retake_catches_up() {
    let dir = crate::test_support::unique_dir("tasks-lost");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    let file = dir.join("runs").join("tasks.jsonl");
    put_task(&rt, "t1", "running");
    rt.persist_task("t1");
    let first = std::fs::read_to_string(&file).unwrap();
    assert_eq!(first.lines().count(), 2);
    let rows = first
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows.iter().filter(|row| row["id"] == "t1").count(), 1);
    assert_eq!(
        rows.iter()
            .find(|row| row["kind"] == "task_sequence")
            .unwrap()["high_water"],
        1
    );
    // A handoff starts, a successor takes the directory and writes its own record.
    rt.release_state_lock();
    let claim = crate::statelock::acquire(&dir).unwrap();
    std::fs::write(&file, "{\"id\":\"t9\",\"status\":\"running\"}\n").unwrap();
    let theirs = std::fs::read_to_string(&file).unwrap();
    rt.retake_state_lock();
    assert!(!rt.owns_state_dir(), "the lost directory is not ours");
    put_task(&rt, "t2", "running");
    rt.persist_task("t1");
    rt.persist_task("t2");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        theirs,
        "the successor's file is untouched"
    );
    // Free again: the retake writes what changed meanwhile.
    drop(claim);
    rt.retake_state_lock();
    assert!(rt.owns_state_dir());
    let ids: Vec<String> = Runtime::read_task_records(&file)
        .iter()
        .filter_map(|r| r["id"].as_str().map(String::from))
        .collect();
    assert!(
        ids.contains(&"t1".into()) && ids.contains(&"t2".into()),
        "{ids:?}"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn restart_preserves_unconfirmed_writer_hold_and_cancel_receipt() {
    let dir = crate::test_support::unique_dir("tasks-writer-restore");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "cancelled");
    rt.x_team(|i| {
        let task = i.tasks.get_mut("t1").unwrap();
        task.delivery = "delivered".into();
        task.child_session = "historical-session".into();
        let ext = task.ext.as_mut().unwrap();
        ext.writer_held = Some(true);
        ext.cancel = Some(json!({"confirmed":false,"submission":4}));
        ext.run_id = Some("0123456789abcdef0123456789abcdef".into());
        ext.submission = Some(4);
        ext.directory_identity = Some((12, 34));
        ext.folder_identity = Some((12, 56));
    });
    rt.persist_task("t1");
    drop(rt);

    let restored = Runtime::try_with_state(Some(state.clone())).unwrap();
    restored.restore_tasks();
    restored.x_team(|i| {
        let task = &i.tasks["t1"];
        let ext = task.ext.as_ref().unwrap();
        assert!(super::super::task_table::writer_held("t1", task));
        assert_eq!(ext.cancel.as_ref().unwrap()["confirmed"], false);
        assert_eq!(
            ext.run_id.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(ext.submission, Some(4));
        assert_eq!(task.child_session, "historical-session");
        assert_eq!(ext.directory_identity, Some((12, 34)));
        assert_eq!(ext.folder_identity, Some((12, 56)));
        assert!(ext.finished, "restore may finish notification work only");
    });
    drop(restored);

    let stopped = Runtime::try_with_state(Some(state.clone())).unwrap();
    stopped.restore_tasks();
    stopped.x_team(|i| i.agent_cancelled("historical-session", "t1", true));
    stopped.persist_task("t1");
    drop(stopped);

    let settled = Runtime::try_with_state(Some(state)).unwrap();
    settled.restore_tasks();
    settled.x_team(|i| {
        let task = &i.tasks["t1"];
        assert!(!super::super::task_table::writer_held("t1", task));
        let receipt = &task.ext.as_ref().unwrap().cancel;
        assert_eq!(receipt.as_ref().unwrap()["confirmed"], true);
        assert_eq!(receipt.as_ref().unwrap()["session"], "historical-session");
    });
    drop(settled);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn confirmed_launch_cleanup_projects_writer_release_before_clearing_the_fence() {
    let dir = crate::test_support::unique_dir("tasks-launch-release");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "cancelled");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.delivery = "uncertain".into();
        let ext = task.ext.as_mut().unwrap();
        ext.launch_claimed = true;
        ext.admission_pending = true;
        ext.writer_held = Some(true);
        ext.cancel = Some(json!({"confirmed":false}));
    });
    assert!(rt.persist_cancelled_launch_release("t1").is_ok());
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        let ext = task.ext.as_ref().unwrap();
        assert_eq!(task.delivery, "not_sent");
        assert!(!ext.launch_claimed);
        assert!(!ext.admission_pending);
        assert_eq!(ext.writer_held, Some(false));
        assert_eq!(ext.cancel.as_ref().unwrap()["confirmed"], true);
    });
    let file = rt.tasks_file().unwrap();
    let record = Runtime::read_task_records(&file)
        .into_iter()
        .find(|record| record["id"] == "t1")
        .unwrap();
    assert_eq!(record["writer_held"], false);
    assert!(record.get("launch_claimed").is_none());
    drop(rt);

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        let task = &team.tasks["t1"];
        assert!(!super::super::task_table::writer_held("t1", task));
    });
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn failed_launch_release_persistence_keeps_the_in_memory_writer_fence() {
    let dir = crate::test_support::unique_dir("tasks-launch-release-fail");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    put_task(&rt, "t1", "cancelled");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.delivery = "uncertain".into();
        let ext = task.ext.as_mut().unwrap();
        ext.launch_claimed = true;
        ext.admission_pending = true;
        ext.writer_held = Some(true);
        ext.cancel = Some(json!({"confirmed":false}));
    });
    let file = rt.tasks_file().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let target = dir.join("target.jsonl");
    std::fs::write(&target, "").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert!(rt.persist_cancelled_launch_release("t1").is_err());
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        let ext = task.ext.as_ref().unwrap();
        assert!(ext.launch_claimed);
        assert!(ext.admission_pending);
        assert_eq!(ext.writer_held, Some(true));
        assert!(super::super::task_table::writer_held("t1", task));
        assert_eq!(ext.cancel.as_ref().unwrap()["confirmed"], false);
    });
    drop(rt);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn terminal_done_records_normalize_stale_legacy_writer_bits_only_without_pending_admission() {
    let done = json!({"id":"t1","status":"done","delivery":"delivered","writer_held":true,"admission_pending":false});
    let failed = json!({"id":"t2","status":"dependency_failed","delivery":"not_sent","writer_held":true,"admission_pending":false});
    let pending = json!({"id":"t3","status":"done","delivery":"delivered","writer_held":true,"admission_pending":true});
    let uncertain = json!({"id":"t4","status":"done","delivery":"uncertain","writer_held":true,"admission_pending":false});
    assert!(!record_holds_writer(&done));
    assert!(!record_holds_writer(&failed));
    assert!(record_holds_writer(&pending));
    assert!(record_holds_writer(&uncertain));
}

#[test]
fn ordinary_done_snapshot_uses_live_writer_rule_in_journal_and_restore() {
    let dir = crate::test_support::unique_dir("tasks-done-writer");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "done");
    rt.x_team(|team| {
        team.tasks
            .get_mut("t1")
            .unwrap()
            .ext
            .as_mut()
            .unwrap()
            .writer_held = Some(true)
    });
    assert!(!rt.x_team(|team| super::super::task_table::writer_held("t1", &team.tasks["t1"])));
    rt.persist_task("t1");
    let row = Runtime::read_task_records(&rt.tasks_file().unwrap())
        .into_iter()
        .find(|row| row["id"] == "t1")
        .unwrap();
    assert_eq!(row["writer_held"], false);
    drop(rt);

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    assert!(
        !restored.x_team(|team| super::super::task_table::writer_held("t1", &team.tasks["t1"]))
    );
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn exact_provider_stop_releases_failed_writer_without_rewriting_its_status() {
    let dir = crate::test_support::unique_dir("tasks-provider-stop");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "failed");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child_session = "session-1".into();
        let ext = task.ext.as_mut().unwrap();
        ext.run_id = Some("run-1".into());
        ext.submission = Some(9);
        ext.writer_held = Some(true);
    });
    rt.persist_task("t1");
    let teamwork_on = rt.pack_state("teamwork") == crate::packs::PackState::On;
    assert!(!rt.release_task_writer_after_provider_stop("t1", "session-old", "run-1", 9));
    assert!(rt.release_task_writer_after_provider_stop("t1", "session-1", "run-1", 9));
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        let ext = task.ext.as_ref().unwrap();
        assert_eq!(task.status, "failed");
        if teamwork_on {
            assert_eq!(ext.writer_held, Some(false));
            assert_eq!(ext.writer_release.as_ref().unwrap()["session"], "session-1");
            assert!(!super::super::task_table::writer_held("t1", task));
        } else {
            assert!(ext.writer_stop_pending.is_some());
            assert!(super::super::task_table::writer_held("t1", task));
        }
    });
    drop(rt);
    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        let task = &team.tasks["t1"];
        assert_eq!(task.status, "failed");
        assert_eq!(
            super::super::task_table::writer_held("t1", task),
            !teamwork_on
        );
    });
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn provider_stop_before_submission_registration_is_durable_and_reconciled_exactly() {
    let dir = crate::test_support::unique_dir("provider-stop-before-generation");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    let teamwork_on = rt.pack_state("teamwork") == crate::packs::PackState::On;
    for (id, child, run) in [("t1", "session-1", "run-1"), ("t2", "session-2", "run-2")] {
        put_task(&rt, id, "running");
        rt.x_team(|team| {
            let task = team.tasks.get_mut(id).unwrap();
            task.child_session = child.into();
            task.delivery = "delivered".into();
            let ext = task.ext.as_mut().unwrap();
            ext.run_id = Some(run.into());
            ext.writer_held = Some(true);
        });
        rt.persist_task(id);
    }

    assert!(rt.release_task_writer_after_provider_stop("t1", "session-1", "run-1", 9));
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert!(super::super::task_table::writer_held("t1", task));
        assert_eq!(
            task.ext
                .as_ref()
                .unwrap()
                .writer_stop_pending
                .as_ref()
                .unwrap()["submission"],
            9
        );
    });
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.ext.as_mut().unwrap().submission = Some(9);
    });
    rt.persist_task_checked("t1").unwrap();
    assert_eq!(rt.reconcile_pending_provider_stop("t1"), teamwork_on);
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert_eq!(task.status, "running");
        assert_eq!(
            super::super::task_table::writer_held("t1", task),
            !teamwork_on
        );
        if teamwork_on {
            assert!(task.ext.as_ref().unwrap().writer_stop_pending.is_none());
            assert_eq!(
                task.ext.as_ref().unwrap().writer_release.as_ref().unwrap()["submission"],
                9
            );
        } else {
            assert_eq!(
                task.ext
                    .as_ref()
                    .unwrap()
                    .writer_stop_pending
                    .as_ref()
                    .unwrap()["submission"],
                9
            );
        }
    });

    assert!(rt.release_task_writer_after_provider_stop("t2", "session-2", "run-2", 9));
    rt.x_team(|team| {
        team.tasks
            .get_mut("t2")
            .unwrap()
            .ext
            .as_mut()
            .unwrap()
            .submission = Some(10)
    });
    rt.persist_task_checked("t2").unwrap();
    assert!(!rt.reconcile_pending_provider_stop("t2"));
    rt.x_team(|team| {
        let task = &team.tasks["t2"];
        assert!(super::super::task_table::writer_held("t2", task));
        assert_eq!(
            task.ext
                .as_ref()
                .unwrap()
                .writer_stop_pending
                .as_ref()
                .unwrap()["submission"],
            9
        );
    });

    drop(rt);
    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        assert_eq!(
            super::super::task_table::writer_held("t1", &team.tasks["t1"]),
            !teamwork_on
        );
        assert!(super::super::task_table::writer_held(
            "t2",
            &team.tasks["t2"]
        ));
    });
    let _ = restored.shutdown(std::time::Duration::from_secs(2));
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn failed_exact_provider_stop_persistence_keeps_failed_writer_held() {
    let dir = crate::test_support::unique_dir("tasks-provider-stop-fail");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    put_task(&rt, "t1", "failed");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child_session = "session-1".into();
        let ext = task.ext.as_mut().unwrap();
        ext.run_id = Some("run-1".into());
        ext.submission = Some(9);
        ext.writer_held = Some(true);
    });
    let file = rt.tasks_file().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let target = dir.join("target.jsonl");
    std::fs::write(&target, "").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert!(!rt.release_task_writer_after_provider_stop("t1", "session-1", "run-1", 9));
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert_eq!(task.status, "failed");
        assert_eq!(task.ext.as_ref().unwrap().writer_release, None);
        assert!(super::super::task_table::writer_held("t1", task));
    });
    drop(rt);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn exact_child_close_persists_terminal_writer_settlement() {
    let dir = crate::test_support::unique_dir("tasks-terminal-close");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "cancelled");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.delivery = "delivered".into();
        task.child = "reused-worker".into();
        task.child_session = "old-session".into();
        let ext = task.ext.as_mut().unwrap();
        ext.writer_held = Some(true);
        ext.run_id = Some("0123456789abcdef0123456789abcdef".into());
        ext.cancel = Some(json!({"confirmed":false,"submission":7}));
    });
    rt.persist_task("t1");
    let ended = rt.x_team(|team| team.agent_closed("reused-worker", "old-session"));
    assert!(ended.persist_tasks.iter().any(|id| id == "t1"));
    for id in &ended.persist_tasks {
        assert!(rt.finalize_agent_closed_task(id, "old-session"));
    }
    drop(rt);

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        let task = &team.tasks["t1"];
        assert!(super::super::task_table::writer_held("t1", task));
        assert_eq!(
            task.ext.as_ref().unwrap().cancel.as_ref().unwrap()["confirmed"],
            false
        );
        assert_eq!(
            task.ext.as_ref().unwrap().close_receipt.as_ref().unwrap()["session"],
            "old-session"
        );
        assert_eq!(task.child_session, "old-session");
    });
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn queued_close_is_not_terminal_or_released_until_its_receipt_is_durable() {
    let dir = crate::test_support::unique_dir("tasks-queued-close");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child = "worker".into();
        task.child_session = "session-1".into();
        task.delivery = "queued".into();
        task.ext.as_mut().unwrap().writer_held = Some(true);
    });
    let closed = rt.x_team(|team| team.agent_closed("worker", "session-1"));
    assert_eq!(rt.x_team(|team| team.tasks["t1"].status.clone()), "running");
    assert!(rt.x_team(|team| super::super::task_table::writer_held("t1", &team.tasks["t1"])));
    assert_eq!(projected_task_view(&rt, "t1")["status"], "closing");
    assert!(closed.persist_tasks.contains(&"t1".into()));
    assert!(rt.finalize_agent_closed_task("t1", "session-1"));
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert_eq!(task.status, "orphaned");
        assert_eq!(task.delivery, "agent_gone");
        assert!(!super::super::task_table::writer_held("t1", task));
    });
    let raw = Runtime::read_task_records(&rt.tasks_file().unwrap())
        .into_iter()
        .find(|row| row["id"] == "t1")
        .unwrap();
    assert_eq!(raw["status"], "orphaned");
    assert_eq!(raw["delivery"], "agent_gone");
    drop(rt);
    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    assert!(
        !restored.x_team(|team| super::super::task_table::writer_held("t1", &team.tasks["t1"]))
    );
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn persisted_pending_close_is_reconciled_after_restart() {
    let dir = crate::test_support::unique_dir("tasks-pending-close-restart");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child = "worker".into();
        task.child_session = "child-1".into();
        task.parent_session = "parent-1".into();
        task.delivery = "queued".into();
        task.ext.as_mut().unwrap().writer_held = Some(true);
    });
    rt.persist_task("t1");
    let closed = rt.x_team(|team| team.agent_closed("worker", "child-1"));
    assert!(closed.persist_tasks.contains(&"t1".into()));
    rt.persist_task("t1"); // Persist the staged receipt, simulating a crash before finalization.
    drop(rt);

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        let task = &team.tasks["t1"];
        assert_eq!(task.status, "orphaned");
        assert_eq!(task.delivery, "agent_gone");
        assert!(task.ext.as_ref().unwrap().close_pending.is_none());
        assert_eq!(
            task.ext.as_ref().unwrap().close_receipt.as_ref().unwrap()["session"],
            "child-1"
        );
        assert!(!super::super::task_table::writer_held("t1", task));
    });
    let _ = restored.shutdown(std::time::Duration::from_secs(2));
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn parent_close_refuses_queued_prompt_but_uncertain_suspended_writer_stays_held() {
    let rt = Runtime::new();
    put_task(&rt, "t1", "running");
    put_task(&rt, "t2", "suspended");
    rt.x_team(|team| {
        let parent_closed = team.tasks.get_mut("t1").unwrap();
        parent_closed.parent_session = "parent-1".into();
        parent_closed.child_session = "child-1".into();
        parent_closed.delivery = "queued".into();
        parent_closed.ext.as_mut().unwrap().writer_held = Some(true);

        let suspended = team.tasks.get_mut("t2").unwrap();
        suspended.parent_session = "parent-2".into();
        suspended.child_session = "child-2".into();
        suspended.delivery = "delivered".into();
        suspended.ext.as_mut().unwrap().writer_held = Some(true);
    });
    for (id, session) in [("t1", "parent-1"), ("t2", "parent-2")] {
        rt.x_team(|team| {
            team.agent_closed("parent", session);
        });
        assert!(rt.finalize_agent_closed_task(id, session));
    }
    rt.x_team(|team| {
        let queued = &team.tasks["t1"];
        assert_eq!(queued.status, "orphaned");
        assert_eq!(queued.delivery, "refused");
        assert!(!super::super::task_table::writer_held("t1", queued));

        let suspended = &team.tasks["t2"];
        assert_eq!(suspended.status, "orphaned");
        assert_eq!(suspended.delivery, "delivered");
        assert!(super::super::task_table::writer_held("t2", suspended));
    });
}

#[test]
fn concurrent_close_finalizers_are_idempotent_and_release_only_confirmed_child_stop() {
    let rt = Runtime::new();
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child = "worker".into();
        task.child_session = "child-1".into();
        task.delivery = "delivered".into();
        let ext = task.ext.as_mut().unwrap();
        ext.run_id = Some("run-1".into());
        ext.submission = Some(9);
        ext.writer_held = Some(true);
    });
    let teamwork_on = rt.pack_state("teamwork") == crate::packs::PackState::On;
    let ended = rt.x_team(|team| team.agent_closed("worker", "child-1"));
    assert!(ended.persist_tasks.contains(&"t1".into()));
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| rt.finalize_agent_closed_task("t1", "child-1"));
        let second = scope.spawn(|| rt.finalize_agent_closed_task("t1", "child-1"));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert!(first && second, "same exact close receipt is idempotent");
    assert!(rt.x_team(|team| super::super::task_table::writer_held("t1", &team.tasks["t1"])));
    assert!(rt.confirm_closed_agent_tasks_stopped("child-1").is_empty());
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert_eq!(task.status, "orphaned");
        assert!(
            super::super::task_table::writer_held("t1", task) == !teamwork_on,
            "only an enabled Teamwork release can publish confirmed stop"
        );
        let receipt = task.ext.as_ref().unwrap().close_receipt.as_ref().unwrap();
        assert_eq!(receipt["role"], "child");
        assert_eq!(receipt["confirmed_stop"], teamwork_on);
    });
}

#[test]
fn overlapping_parent_and_child_closes_keep_both_intents_and_generic_close_keeps_writer_held() {
    let rt = Arc::new(Runtime::new());
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.parent = "lead".into();
        task.parent_session = "lead-session".into();
        task.child = "worker".into();
        task.child_session = "worker-session".into();
        task.delivery = "delivered".into();
        task.ext.as_mut().unwrap().writer_held = Some(true);
        team.agent_closed("worker", "worker-session");
        team.agent_closed("lead", "lead-session");
        let intents = super::close_items(
            team.tasks["t1"]
                .ext
                .as_ref()
                .unwrap()
                .close_pending
                .as_ref()
                .unwrap(),
        );
        assert_eq!(intents.len(), 2);
    });

    assert!(rt.finalize_pending_task_close("t1"));
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert!(task.ext.as_ref().unwrap().close_pending.is_none());
        assert!(super::super::task_table::writer_held("t1", task));
        assert_eq!(
            super::close_items(task.ext.as_ref().unwrap().close_receipt.as_ref().unwrap()).len(),
            2
        );
    });
}

#[test]
#[cfg(unix)]
fn restore_drains_both_staged_closes_and_failed_dual_close_retries() {
    let dir = crate::test_support::unique_dir("tasks-dual-close-restore");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.parent = "lead".into();
        task.parent_session = "lead-session".into();
        task.child = "worker".into();
        task.child_session = "worker-session".into();
        task.delivery = "delivered".into();
        team.agent_closed("worker", "worker-session");
        team.agent_closed("lead", "lead-session");
    });
    rt.persist_task("t1");
    let file = rt.tasks_file().unwrap();
    let original = std::fs::read(&file).unwrap();
    let blocker = dir.join("blocked.jsonl");
    std::fs::write(&blocker, &original).unwrap();
    std::fs::remove_file(&file).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&blocker, &file).unwrap();
    drop(rt);

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    assert_eq!(
        restored.x_team(|team| super::close_items(
            team.tasks["t1"]
                .ext
                .as_ref()
                .unwrap()
                .close_pending
                .as_ref()
                .unwrap()
        )
        .len()),
        2
    );
    let _ = crate::test_support::remove_own(&file);
    std::fs::write(&file, original).unwrap();
    let _ = restored.x_await(&json!({"tasks":["t1"],"timeout_ms":0,"mode":"all"}));
    restored.x_team(|team| {
        let task = &team.tasks["t1"];
        assert!(task.ext.as_ref().unwrap().close_pending.is_none());
        let receipts =
            super::close_items(task.ext.as_ref().unwrap().close_receipt.as_ref().unwrap());
        assert_eq!(receipts.len(), 2);
        assert!(
            receipts
                .iter()
                .any(|receipt| receipt["session"] == "lead-session")
        );
        assert!(
            receipts
                .iter()
                .any(|receipt| receipt["session"] == "worker-session")
        );
        assert!(super::super::task_table::writer_held("t1", task));
    });
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
#[cfg(unix)]
fn privacy_erase_reconciles_restored_no_effect_closes_only_after_explicit_request() {
    let dir = crate::test_support::unique_dir("tasks-dual-close-erase");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "queued");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.parent = "lead".into();
        task.parent_session = "lead-session".into();
        task.child = "worker".into();
        task.child_session = "worker-session".into();
        task.delivery = "queued".into();
        team.agent_closed("worker", "worker-session");
        team.agent_closed("lead", "lead-session");
    });
    rt.persist_task("t1");
    let file = rt.tasks_file().unwrap();
    let original = std::fs::read(&file).unwrap();
    let backup = dir.join("backup.jsonl");
    std::fs::write(&backup, original).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&backup, &file).unwrap();
    drop(rt);

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    assert!(restored.x_team(|team| {
        team.tasks["t1"]
            .ext
            .as_ref()
            .unwrap()
            .close_pending
            .is_some()
    }));
    let _ = crate::test_support::remove_own(&file);
    std::fs::copy(&backup, &file).unwrap();
    assert!(restored.erase_task_bodies_preserving_requests().is_ok());
    assert!(restored.x_team(|team| {
        team.tasks
            .get("t1")
            .is_none_or(|task| task.result.is_none())
    }));
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn explicit_await_reconciles_pending_close_before_publication() {
    let rt = Runtime::new();
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child_session = "child-1".into();
        task.ext.as_mut().unwrap().close_pending =
            Some(json!({"role":"child","session":"child-1"}));
    });
    rt.complete("t1", "done", "result");
    rt.set_status("t1", "failed", Some("raced completion"));
    assert_eq!(rt.x_team(|team| team.tasks["t1"].status.clone()), "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.status = "done".into();
        task.result = Some(("unsettled result".into(), 1));
    });

    let request = json!({"tasks":["t1"],"timeout_ms":0,"mode":"all"});
    let response = rt.x_await(&request).unwrap();
    assert_eq!(response["done"][0]["task"], "t1");
    assert!(response["pending"].as_array().unwrap().is_empty());
}

#[test]
fn failed_close_receipt_persistence_keeps_status_nonterminal_and_writer_held() {
    let dir = crate::test_support::unique_dir("tasks-close-fail");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    put_task(&rt, "t1", "running");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.child = "worker".into();
        task.child_session = "session-1".into();
        task.delivery = "delivered".into();
        task.ext.as_mut().unwrap().writer_held = Some(true);
    });
    rt.persist_task("t1");
    rt.x_team(|team| {
        team.agent_closed("worker", "session-1");
    });
    let file = rt.tasks_file().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let target = dir.join("target.jsonl");
    std::fs::write(&target, "").unwrap();
    std::fs::remove_file(&file).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert!(!rt.finalize_agent_closed_task("t1", "session-1"));
    assert_eq!(projected_task_view(&rt, "t1")["status"], "closing");
    rt.x_team(|team| {
        let task = &team.tasks["t1"];
        assert!(task.ext.as_ref().unwrap().close_pending.is_some());
        assert!(super::super::task_table::writer_held("t1", task));
        assert_eq!(task.status, "running");
    });
    drop(rt);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn request_tombstones_outlive_over_a_thousand_compacted_task_bodies() {
    let dir = crate::test_support::unique_dir("request-tombstones");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    let file = dir.join("runs/tasks.jsonl");
    let scope = format!("v2:{}", "a".repeat(64));
    let fingerprint = "b".repeat(64);
    let mut rows = String::new();
    for n in 1..=1200 {
        let record = json!({
            "id":format!("t{n}"),
            "status":"done",
            "delivery":"delivered",
            "request_id":format!("request-{n:04}"),
            "request_scope":scope,
            "request_fingerprint":fingerprint,
            "summary":format!("task body {n}")
        });
        rows.push_str(&format!("{record}\n"));
        rows.push_str(&format!(
            "{}\n",
            Runtime::task_request_tombstone(&record).unwrap()
        ));
    }
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, rows).unwrap();
    rt.compact_tasks(&file).unwrap();
    let compacted = std::fs::read_to_string(&file).unwrap();
    assert_eq!(Runtime::request_tombstones(&file).unwrap().len(), 1200);
    assert!(!compacted.contains("request-0001"));
    let _ = rt.shutdown(std::time::Duration::from_secs(2));
    drop(rt);

    let restarted = Runtime::try_with_state(Some(state)).unwrap();
    restarted.restore_tasks();
    restarted.x_team(|team| {
        assert_eq!(team.request_receipts.len(), 1200);
        let key = task_request_key(&scope, "request-0001");
        assert_eq!(team.request_receipts[&key].task_id, "t1");
        assert_eq!(team.request_receipts[&key].outcome, "reserved");
        assert_eq!(team.tasks.len(), 128);
    });
    drop(restarted);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn privacy_erase_rewrites_task_journal_to_opaque_receipts() {
    let dir = crate::test_support::unique_dir("task-erase");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    put_task(&rt, "t1", "done");
    let key = "a".repeat(64);
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.summary = "private task body".into();
        let ext = task.ext.as_mut().unwrap();
        ext.request_id = Some("private request key".into());
        ext.request_scope = Some(format!("v2:{}", "b".repeat(64)));
        ext.request_fingerprint = Some("c".repeat(64));
        team.request_receipts.insert(
            key.clone(),
            RequestReceipt {
                fingerprint: "c".repeat(64),
                task_id: "t1".into(),
                outcome: "reserved".into(),
                erased: false,
            },
        );
    });
    rt.persist_task("t1");
    rt.erase_task_bodies_preserving_requests().unwrap();
    let file = dir.join("runs/tasks.jsonl");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("\"erased\":true"));
    assert!(!saved.contains("private task body"));
    assert!(!saved.contains("private request key"));
    drop(rt);
    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        let receipt = team.request_receipts.get(&key).unwrap();
        assert!(receipt.erased);
        assert_eq!(receipt.task_id, "t1");
        assert!(!team.tasks.contains_key("t1"));
    });
    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn damaged_task_journal_marks_request_store_untrusted() {
    let dir = crate::test_support::unique_dir("task-journal-damaged");
    let state = dir.join("state.json");
    let tasks = dir.join("runs/tasks.jsonl");
    std::fs::create_dir_all(tasks.parent().unwrap()).unwrap();
    std::fs::write(&tasks, "{torn tail\n").unwrap();
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    rt.restore_tasks();
    assert!(rt.x_team(|team| team.request_store_untrusted));
    drop(rt);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn malformed_or_exhausted_task_sequence_fails_closed_after_restart() {
    for (name, record) in [
        (
            "malformed",
            r#"{"kind":"task_sequence","high_water":"four"}"#,
        ),
        (
            "exhausted",
            r#"{"kind":"task_sequence","high_water":18446744073709551615}"#,
        ),
    ] {
        let dir = crate::test_support::unique_dir(&format!("task-sequence-{name}"));
        let state = dir.join("state.json");
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        std::fs::write(dir.join("runs/tasks.jsonl"), format!("{record}\n")).unwrap();
        let rt = Runtime::try_with_state(Some(state)).unwrap();
        rt.restore_tasks();
        rt.x_team(|team| {
            assert!(team.task_sequence_untrusted);
            assert_eq!(team.next_task, 0);
        });
        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }
}

#[test]
fn explicitly_unclaimed_with_state_keeps_task_receipts_in_memory_only() {
    let dir = crate::test_support::unique_dir("tasks-unclaimed-state");
    let state = dir.join("state.json");
    let rt = Runtime::with_state(Some(state));
    put_task(&rt, "t1", "queued");
    assert!(!rt.task_store_required);
    rt.persist_task_checked("t1").unwrap();
    rt.run_task_receipt(&rt.task_record("t1").unwrap());
    assert!(!dir.join("runs/tasks.jsonl").exists());
    drop(rt);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn restore_reconciles_a_single_transient_overfull_task_row() {
    let dir = crate::test_support::unique_dir("tasks-overfull-restore");
    std::fs::create_dir_all(dir.join("runs")).unwrap();
    let state = dir.join("state.json");
    let max = super::super::orch::MAX_TASKS;
    let mut journal = String::new();
    for n in 1..=max + 1 {
        journal.push_str(&format!(
            "{}\n",
            json!({"id":format!("t{n}"),"status":"done","delivery":"delivered","created_ms":n})
        ));
    }
    journal.push_str(&format!(
        "{}\n",
        Runtime::task_sequence_record((max + 1) as u64)
    ));
    std::fs::write(dir.join("runs/tasks.jsonl"), journal).unwrap();

    let restored = Runtime::try_with_state(Some(state)).unwrap();
    restored.restore_tasks();
    restored.x_team(|team| {
        assert_eq!(team.tasks.len(), max);
        assert!(!team.tasks.contains_key("t1"));
        assert!(team.tasks.contains_key(&format!("t{}", max + 1)));
    });

    drop(restored);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn task_projection_recovers_restart_cause_from_release_journal_before_and_after_rewrite() {
    let dir = crate::test_support::unique_dir("tasks-release-journal");
    let state = dir.join("state.json");
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    let file = first.tasks_file().unwrap();
    drop(first);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // v1.0.0's task journal has no cause field. A restart appends an orphaned row with
    // restored delivery and clears the parent session, but keeps its other identities.
    let inflight = |id| {
        json!({"id":id,"kind":"handover","status":"running","delivery":"delivered",
            "created_ms":1,"child":"worker","child_session":"worker-session",
            "parent":"lead","parent_session":"lead-session","run_id":"worker-run","submission":3})
    };
    let restored = |mut record: Value| {
        record["status"] = json!("orphaned");
        record["delivery"] = json!("restored");
        record["parent_session"] = json!("");
        record
    };
    let mut closed = inflight("t3");
    closed["status"] = json!("orphaned");
    closed["close_receipt"] = json!({"role":"child","session":"worker-session",
        "run_id":"worker-run","submission":3,"no_effect":false,"confirmed_stop":false});
    let records = [
        inflight("t1"),
        inflight("t2"),
        restored(inflight("t2")),
        inflight("t3"),
        closed.clone(),
        restored(closed),
        restored(inflight("t4")),
    ];
    let body = records.iter().map(|r| format!("{r}\n")).collect::<String>();
    std::fs::write(&file, body).unwrap();

    for _ in 0..2 {
        let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
        for (id, word) in [
            ("t1", "Lost"),
            ("t2", "Lost"),
            ("t3", "Failed"),
            ("t4", "Failed"),
        ] {
            let row = projected_task_view(&rt, id);
            assert_eq!(row["status"], "orphaned", "{id}");
            assert_eq!(row["state_word"], word, "{id}");
            let handover = rt.call("agent.handovers", json!({"task":id})).unwrap();
            assert_eq!(handover["status"], "orphaned", "{id}");
            assert_eq!(handover["state_word"], word, "{id}");
        }
        let journal = std::fs::read_to_string(&file).unwrap();
        for id in ["t1", "t2"] {
            assert!(
                journal
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .any(|row| row["id"] == id && row["terminal_cause"] == "restart"),
                "recovery persists the cause for {id}",
            );
        }
        // Compaction drops the historical predecessor, so the next runtime must rely
        // on the new additive field in the retained row.
        rt.compact_tasks(&file).unwrap();
    }
    let latest = Runtime::read_task_records(&file);
    for row in latest {
        assert_eq!(
            row["terminal_cause"] == "restart",
            row["id"] == "t1" || row["id"] == "t2"
        );
    }
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn task_projection_reads_proven_loss_in_a_retained_run_receipt() {
    let dir = crate::test_support::unique_dir("tasks-retained-run-restart");
    let state = dir.join("state.json");
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    let started = first
        .call(
            "agent.start",
            json!({"name":"worker","kind":"generic","argv":["/bin/sh","-c","read line"]}),
        )
        .unwrap();
    let run_id = started["run_id"].as_str().unwrap();
    let running = json!({
        "id":"t1","kind":"handover","status":"running","delivery":"delivered","created_ms":1,
        "child":"worker","child_session":started["session"],"parent":"lead",
        "parent_session":"lead-session","run_id":run_id,"submission":3,"access_read":true
    });
    // The archived run is written separately and may lag a newer journal recovery.
    first.run_task_receipt(&running);
    first.flush_run(run_id);
    let file = first.tasks_file().unwrap();
    drop(first);
    let mut recovered = running.clone();
    recovered["status"] = json!("orphaned");
    recovered["delivery"] = json!("restored");
    recovered["parent_session"] = json!("");
    let mut journal = format!("{running}\n{recovered}\n");
    for number in 2..10 {
        let active =
            json!({"id":format!("t{number}"),"status":"running","summary":"x".repeat(150_000)});
        journal.push_str(&format!("{active}\n"));
    }
    std::fs::write(&file, journal).unwrap();

    {
        let tentative = Runtime::try_with_state_for_adoption(Some(state.clone())).unwrap();
        tentative.compact_tasks(&file).unwrap();
        assert!(
            Runtime::read_task_records(&file)
                .iter()
                .any(|row| row["id"] == "t1"),
            "the journal must retain restart evidence while the archive cannot write"
        );
    }
    for boot in 0..2 {
        let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
        if boot == 0 {
            rt.compact_tasks(&file).unwrap();
            assert!(
                Runtime::read_task_records(&file)
                    .iter()
                    .all(|row| row["id"] != "t1"),
                "after the migrated archive is durable the journal may drop the old record"
            );
        }
        rt.x_team(|team| {
            team.tasks.remove("t1");
        });
        let run = rt.call("run.get", json!({"run_id":run_id})).unwrap();
        let export = rt.call("run.export", json!({"run_id":run_id})).unwrap();
        let page = rt
            .call("run.export", json!({"run_id":run_id,"limit":1}))
            .unwrap();
        for row in [
            &run["tasks"]["t1"],
            &export["runs"][0]["tasks"]["t1"],
            &page["runs"][0]["tasks"]["t1"],
        ] {
            assert_eq!(row["status"], "running");
            assert_eq!(row["state_word"], "Lost");
            assert_eq!(row["state_priority"], 0);
        }
        let historical = export["runs"][0]["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|event| event["kind"] == "task")
            .unwrap();
        assert_eq!(historical["data"]["state_word"], "Working");
        std::fs::remove_file(&file).ok();
    }
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn p04_task_text_and_reply_follow_save_text() {
    const PROMPT: &str = "Inspect the synthetic purple lantern";
    const REPLY: &str = "The synthetic turquoise compass was found";
    for save in [false, true] {
        let dir = crate::test_support::unique_dir("p04-task-text");
        let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
        assert!(!rt.run_setting("runs.save_text"));
        if save {
            rt.call(
                "settings.set",
                json!({"key":"runs.save_text","value":true,"confirm":true}),
            )
            .unwrap();
        }
        let request = rt.call("agent.task", json!({
            "task": PROMPT, "access":"read",
            "new":{"name":"worker","kind":"generic","placement":"tab","cwd":dir,
                "argv":["/bin/sh","-c","stty -echo; printf '> '; while IFS= read -r line; do :; done"]}
        })).unwrap();
        let id = request["task"].as_str().unwrap();
        rt.call(
            "agent.report",
            json!({"agent":"worker","state":"idle","seq":1}),
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let observed = rt.team_wait_generation();
            if rt.x_team(|team| team.tasks[id].delivery == "delivered") {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "task was never delivered"
            );
            rt.wait_team_change(observed, std::time::Duration::from_millis(100));
        }
        // Use the normal result action for the exact task receiver.
        let token = rt.x_inner(|i| i.per["worker"].token.clone());
        let reply = rt
            .call(
                "agent.result",
                json!({"task":id,"result":REPLY,"token":token}),
            )
            .unwrap();
        assert_eq!(reply["accepted"], true, "{reply}");
        assert!(rt.x_team(|team| {
            team.tasks[id]
                .result
                .as_ref()
                .is_some_and(|(text, _)| text == REPLY)
        }));
        rt.persist_task_checked(id).unwrap();
        let file = rt.tasks_file().unwrap();
        assert!(file.is_file());
        let _ = rt.shutdown(std::time::Duration::from_secs(2));
        assert_eq!(state_contains(&dir, PROMPT), save, "task text");
        assert_eq!(state_contains(&dir, REPLY), save, "reply text");
        drop(rt);
        crate::test_support::remove_own(&dir).unwrap();
    }
}

fn state_contains(dir: &std::path::Path, text: &str) -> bool {
    std::fs::read_dir(dir).unwrap().any(|entry| {
        let entry = entry.unwrap();
        match entry.file_type().unwrap() {
            kind if kind.is_dir() => state_contains(&entry.path(), text),
            kind if kind.is_file() => std::fs::read(entry.path())
                .unwrap()
                .windows(text.len())
                .any(|bytes| bytes == text.as_bytes()),
            _ => false,
        }
    })
}

#[test]
fn p04_correlated_hook_exports_only_a_fingerprint_of_typed_text() {
    const TYPED: &str = "The synthetic amber telescope points west";
    let dir = crate::test_support::unique_dir("p04-hook-privacy");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    assert!(!rt.run_setting("runs.save_text"));
    let started = rt
        .call(
            "agent.start",
            json!({
                "name":"fixture","kind":"claude","argv":["/bin/cat"],"placement":"tab","cwd":dir
            }),
        )
        .unwrap();
    let mut sent = Vec::new();
    let reply = crate::hooks::send_hook_report(
        started["pane"].as_str().unwrap(),
        "claude",
        "UserPromptSubmit",
        &json!({"session_id":"synthetic-session","prompt":TYPED}),
        &mut |request| {
            sent.push(request.clone());
            rt.call("pane.report", request)
                .map_err(crate::client::ClientError::Service)
        },
        &|| true,
    )
    .unwrap();
    assert_eq!(reply["applied"], true, "{reply}");
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1]["hook"]["fields"]["prompt"],
        crate::work::sha256_hex(TYPED.as_bytes())
    );
    assert!(!json!(sent).to_string().contains(TYPED));
    for (method, args) in [
        ("agent.get", json!({"agent":"fixture"})),
        ("agent.list", json!({})),
        ("events.poll", json!({"after":0,"timeout_ms":0})),
        ("panel.state", json!({"processes":false})),
        ("session.read", json!({"session":started["session"]})),
    ] {
        let reply = rt.call(method, args).unwrap();
        assert!(!reply.to_string().contains(TYPED), "{method}");
    }
    let _ = rt.shutdown(std::time::Duration::from_secs(2));
    assert!(!state_contains(&dir, TYPED));
    drop(rt);
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn task_projection_recovers_a_prelaunch_receipt_for_the_original_parent() {
    let dir = crate::test_support::unique_dir("tasks-prelaunch-restart");
    let state = dir.join("state.json");
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    let start = first
        .call(
            "agent.start",
            json!({
                "name":"lead","kind":"generic","argv":["/bin/sh","-c","read line"]
            }),
        )
        .unwrap();
    let run_id = start["run_id"].as_str().unwrap();
    let reserved = json!({
        "id":"t1","kind":"task","status":"reserving","delivery":"queued",
        "parent":"lead","parent_session":start["session"],"access_read":true
    });
    let mut progressed = reserved.clone();
    progressed["id"] = json!("t2");
    first.run_task_receipt(&reserved);
    first.run_task_receipt(&progressed);
    let mut legacy = progressed.clone();
    legacy["id"] = json!("t3");
    let mut explicit = progressed.clone();
    explicit["id"] = json!("t4");
    first.run_task_receipt(&legacy);
    first.run_task_receipt(&explicit);
    first.flush_run(run_id);

    let other = first
        .call(
            "agent.start",
            json!({
                "name":"other","kind":"generic","argv":["/bin/sh","-c","read line"]
            }),
        )
        .unwrap();
    let other_run = other["run_id"].as_str().unwrap();
    let mut unrelated = reserved.clone();
    unrelated["parent"] = json!("other");
    unrelated["parent_session"] = other["session"].clone();
    first.run_task_receipt(&unrelated);
    first.flush_run(other_run);

    let file = first.tasks_file().unwrap();
    drop(first);
    let mut launched = progressed.clone();
    launched["status"] = json!("running");
    launched["run_id"] = json!("0123456789abcdef0123456789abcdef");
    launched["submission"] = json!(7);
    let mut journal = format!("{reserved}\n{progressed}\n{launched}\n");
    for (id, explicit_cause) in [("t3", false), ("t4", true)] {
        launched["id"] = json!(id);
        let mut recovered = launched.clone();
        recovered["status"] = json!("orphaned");
        recovered["delivery"] = json!("restored");
        recovered["parent_session"] = json!("");
        if explicit_cause {
            recovered["terminal_cause"] = json!("restart");
        }
        journal.push_str(&format!("{launched}\n{recovered}\n"));
    }
    std::fs::write(&file, journal).unwrap();

    let restarted = Runtime::try_with_state(Some(state)).unwrap();
    let view = restarted.call("run.get", json!({"run_id":run_id})).unwrap();
    for id in ["t1", "t2", "t3", "t4"] {
        assert_eq!(view["tasks"][id]["status"], "reserving");
        assert_eq!(view["tasks"][id]["state_word"], "Lost");
    }
    let wrong_parent = restarted
        .call("run.get", json!({"run_id":other_run}))
        .unwrap();
    assert_eq!(wrong_parent["tasks"]["t1"]["state_word"], "Waiting");
    drop(restarted);
    crate::test_support::remove_own(&dir).unwrap();
}
