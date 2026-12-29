use super::*;
use crate::agents::{task_model::RequestReceipt, team::Task};
use serde_json::json;

#[test]
fn keyed_replay_precedes_missing_dependency_but_conflicting_input_does_not_replay() {
    let rt = Arc::new(Runtime::new());
    let original = json!({
        "new":{"kind":"standin","name":"never-launched","argv":["/bin/sh","-c","exit 0"]},
        "task":"original intent",
        "after":["t-evicted"],
        "request_id":"replay-after-eviction"
    });
    let request_id = original["request_id"].as_str().unwrap();
    let scope = super::super::task_scope::task_request_scope("client", "");
    let fingerprint = super::super::task_scope::task_request_fingerprint(&original);
    rt.x_team(|team| {
        team.tasks.insert(
            "t1".into(),
            Task {
                parent: "client".into(),
                child: "archived-child".into(),
                parent_session: String::new(),
                child_session: String::new(),
                depth: 1,
                status: "done".into(),
                result: None,
                created_ms: 1,
                summary: "prior task".into(),
                delivery: "delivered".into(),
                kind: "task",
                ext: Some(Box::default()),
            },
        );
        team.request_receipts.insert(
            super::super::task_scope::task_request_key(&scope, request_id),
            RequestReceipt {
                fingerprint,
                task_id: "t1".into(),
                outcome: "done".into(),
                erased: false,
            },
        );
    });

    let replay = rt
        .start_task(&original, super::super::task_shape::Shape::Task)
        .unwrap();
    assert_eq!(replay["task"], "t1");
    assert_eq!(replay["replayed"], true);

    let mut conflicting = original;
    conflicting["task"] = json!("different intent");
    let error = rt
        .start_task(&conflicting, super::super::task_shape::Shape::Task)
        .unwrap_err();
    assert_eq!(error.code, "request_conflict", "{}", error.message);
}
