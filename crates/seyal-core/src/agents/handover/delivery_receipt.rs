//! Preserve the last known handover state when the delivery receipt is uncertain.

use super::super::team::Task;

pub(super) fn mark_handover_uncertain(task: &mut Task, note: &str, hold_writer: bool) {
    let previous = std::mem::replace(&mut task.status, "uncertain".into());
    task.delivery = "uncertain".into();
    if let Some(ext) = task.ext.as_mut() {
        if previous != "uncertain" {
            ext.status_before_uncertain = Some(previous);
        }
        ext.delivery_note = Some(note.to_owned());
        if hold_writer {
            ext.writer_held = Some(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Runtime;
    use serde_json::json;

    #[test]
    fn live_uncertain_handover_keeps_the_previous_word_at_each_read_boundary() {
        let rt = Runtime::new();
        let started = rt
            .call(
                "agent.start",
                json!({"name":"worker","kind":"generic","argv":["/bin/sh","-c","read line"]}),
            )
            .unwrap();
        let session = started["session"].as_str().unwrap().to_owned();
        let run_id = started["run_id"].as_str().unwrap().to_owned();
        rt.x_team(|team| {
            let mut task = Task {
                parent: "lead".into(),
                parent_session: String::new(),
                child: "worker".into(),
                child_session: session,
                depth: 1,
                status: "running".into(),
                result: None,
                created_ms: 1,
                summary: "handover".into(),
                delivery: "delivering".into(),
                kind: "handover",
                ext: Some(Box::default()),
            };
            task.ext.as_mut().unwrap().run_id = Some(run_id.clone());
            mark_handover_uncertain(&mut task, "delivery receipt could not be synced", false);
            team.tasks.insert("t1".into(), task);
        });
        rt.persist_task("t1");

        let handover = rt.call("agent.handovers", json!({"task":"t1"})).unwrap();
        let awaited = rt
            .call("agent.await", json!({"tasks":["t1"],"timeout_ms":0}))
            .unwrap();
        let run = rt.call("run.get", json!({"run_id":run_id})).unwrap();
        for row in [&handover, &awaited["pending"][0], &run["tasks"]["t1"]] {
            assert_eq!(row["status"], "uncertain");
            assert_eq!(row["state_word"], "Working");
        }

        rt.x_team(|team| {
            let task = team.tasks.get_mut("t1").unwrap();
            task.status = "done".into();
            task.result = Some(("settled result".into(), 1));
        });
        let handover = rt.call("agent.handovers", json!({"task":"t1"})).unwrap();
        assert_eq!(handover["status"], "result_ready");
        assert_eq!(handover["state_word"], "Done");
    }
}
