//! Stable, bounded task selection for a selected run.

use crate::app::panels::{RunTask, plain};
use serde_json::{Map, Value};

fn task_number(id: &str) -> Option<u64> {
    id.strip_prefix('t')?.parse().ok()
}

fn ordered_task_entries(tasks: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut entries = tasks
        .iter()
        .map(|(id, task)| (id.as_str(), task))
        .collect::<Vec<_>>();
    entries.sort_by(|(left, _), (right, _)| {
        task_number(right)
            .unwrap_or(0)
            .cmp(&task_number(left).unwrap_or(0))
            .then_with(|| right.cmp(left))
    });
    entries
}

fn unresolved_task(status: &str) -> bool {
    crate::app::panels::task_is_open(status)
}

pub(super) fn visible_task_entries(
    tasks: &Map<String, Value>,
) -> (Vec<(&str, &Value)>, usize, usize) {
    const RECENT: usize = 8;
    const MAX_VISIBLE: usize = 16;
    let ordered = ordered_task_entries(tasks);
    let mut visible = ordered.iter().take(RECENT).copied().collect::<Vec<_>>();
    let mut unresolved_included = 0;
    let older_unresolved = ordered
        .iter()
        .skip(RECENT)
        .filter(|entry| unresolved_task(entry.1["status"].as_str().unwrap_or("")))
        .count();
    for entry in ordered.iter().skip(RECENT) {
        if visible.len() == MAX_VISIBLE {
            break;
        }
        if unresolved_task(entry.1["status"].as_str().unwrap_or("")) {
            visible.push(*entry);
            unresolved_included += 1;
        }
    }
    visible.sort_by(|(left, _), (right, _)| {
        task_number(right)
            .unwrap_or(0)
            .cmp(&task_number(left).unwrap_or(0))
            .then_with(|| right.cmp(left))
    });
    (
        visible,
        unresolved_included,
        older_unresolved.saturating_sub(unresolved_included),
    )
}

pub(super) fn parse_run_tasks(tasks: &Map<String, Value>) -> (Vec<RunTask>, usize, usize) {
    let (visible, included, omitted) = visible_task_entries(tasks);
    let parsed = visible
        .into_iter()
        .map(|(id, task)| RunTask {
            id: plain(id, 96),
            kind: plain(task["kind"].as_str().unwrap_or("unknown"), 32),
            status: plain(task["status"].as_str().unwrap_or("unknown"), 32),
            state_id: plain(task["state_id"].as_str().unwrap_or("unknown"), 32),
            state_word: plain(
                task["state_word"]
                    .as_str()
                    .or_else(|| match task["status"].as_str() {
                        Some("cancelled") => Some("Cancelled"),
                        Some("closed" | "parent_closed") => Some("Closed"),
                        status => status,
                    })
                    .unwrap_or("unknown"),
                32,
            ),
            delivery: plain(task["delivery"].as_str().unwrap_or("unknown"), 32),
            source: plain(task["source"].as_str().unwrap_or("unknown"), 32),
            inferred_source: bounded_optional(task["inferred_source"].as_str(), 32),
            run_id: bounded_optional(task["run_id"].as_str(), 96),
            verified: task["verified"].as_bool(),
            submission_generation: task["submission_generation"].as_u64(),
            thread: bounded_optional(task["thread"].as_str(), 96),
        })
        .collect();
    (parsed, included, omitted)
}

fn bounded_optional(value: Option<&str>, max: usize) -> Option<String> {
    value
        .filter(|value| !value.is_empty())
        .map(|value| plain(value, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn receipt_parser_preserves_false_true_and_unknown_verification_metadata() {
        let tasks = serde_json::from_value(json!({
            "t2":{"kind":"delegate","status":"done","delivery":"delivered","source":"result","inferred_source":"screen","run_id":"run-child","verified":false,"submission_generation":9,"thread":"th-2"},
            "t1":{"kind":"delegate","status":"done","delivery":"delivered","source":"result","verified":true},
            "t0":{"kind":"delegate","status":"done","delivery":"delivered","source":"result","verified":null}
        }))
        .unwrap();
        let (parsed, included, omitted) = parse_run_tasks(&tasks);
        assert_eq!(
            parsed
                .iter()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["t2", "t1", "t0"]
        );
        assert_eq!(parsed[0].verified, Some(false));
        assert_eq!(parsed[1].verified, Some(true));
        assert_eq!(parsed[2].verified, None);
        assert_eq!(parsed[0].inferred_source.as_deref(), Some("screen"));
        assert_eq!(parsed[0].run_id.as_deref(), Some("run-child"));
        assert_eq!(parsed[0].submission_generation, Some(9));
        assert_eq!(parsed[0].thread.as_deref(), Some("th-2"));
        assert_eq!((included, omitted), (0, 0));
    }

    #[test]
    fn task_rows_read_state_words_from_a_real_run_get_reply() {
        use seyal_core::runtime::Runtime;

        let dir = crate::test_support::unique_dir("term-run-task-state");
        let runtime = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
        let call = |method: &str, params| runtime.call(method, params).unwrap();
        let lead = call(
            "agent.start",
            json!({
                "name":"state-lead","kind":"generic","argv":["/bin/cat"],"placement":"tab"
            }),
        );
        let child = call(
            "agent.start",
            json!({
                "name":"state-child","kind":"generic","argv":["/bin/cat"],"placement":"tab"
            }),
        );
        call(
            "agent.report",
            json!({"agent":"state-child","state":"working"}),
        );
        let queued = call(
            "agent.handover",
            json!({
                "from":"state-lead","to":"state-child","access":"read","task":"Inspect the sample"
            }),
        );
        let detail = call("run.get", json!({"run_id":lead["run_id"]}));
        let (parsed, _, _) = parse_run_tasks(detail["tasks"].as_object().unwrap());
        let task = parsed
            .iter()
            .find(|task| Some(task.id.as_str()) == queued["task"].as_str())
            .expect("the run retains the queued handover");
        assert_eq!(task.status, "queued", "{detail}");
        assert_eq!(task.state_id, "waiting", "{detail}");
        assert_eq!(task.state_word, "Waiting", "{detail}");
        let panel = call("panel.state", json!({"processes":false}));
        let rows = crate::app::panels::pane_rows(&panel);
        let pane = rows
            .iter()
            .find(|row| Some(row.pane.as_str()) == child["pane"].as_str())
            .expect("the started agent has a panel row");
        assert_eq!(
            pane.header_status(),
            Some((crate::app::appearance::Status::Working, "Working".into())),
            "{panel}"
        );
    }
    #[test]
    fn ended_agent_panes_keep_their_explicit_exit_outcome() {
        use crate::app::{
            appearance::Status,
            panels::{NavigatorRow, PanelsState, TreeDepth, navigator_rows, pane_rows},
        };
        use seyal_core::runtime::Runtime;
        use std::time::{Duration, Instant};

        let rt = Runtime::new();
        for (code, status) in [(0, Status::Exited), (2, Status::Failed)] {
            let name = format!("ended-{code}");
            let script = format!("read line; exit {code}");
            let started = rt.call("agent.start", json!({
                "name":name, "kind":"generic", "placement":"tab", "argv":["/bin/sh","-c",script]
            })).unwrap();
            rt.call(
                "agent.prompt",
                json!({"agent":name,"text":"finish","force":true}),
            )
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let row = loop {
                let panel = rt.call("panel.state", json!({"processes":false})).unwrap();
                if let Some(row) = pane_rows(&panel).into_iter().find(|row| {
                    Some(row.pane.as_str()) == started["pane"].as_str()
                        && row.status_source.as_deref() == Some("session_exit")
                }) {
                    break row;
                }
                assert!(Instant::now() < deadline, "exit was not recorded: {panel}");
                std::thread::yield_now();
            };
            assert!(row.agent.is_some(), "the ended pane retains its agent");
            assert_eq!(row.header_status(), Some((status, status.label())));
            if status == Status::Exited {
                assert_eq!(row.agent_rank(status), (false, status.priority()));
                continue;
            }
            let tab = row.tab.clone();
            let layout = json!({"model":{"workspaces":[{"id":row.workspace,"tabs":[{
                "id":tab,"root":{"type":"split","a":{"pane":row.pane},"b":{"pane":"waiting-pane"}}
            }]}]}});
            let waiting = pane_rows(&json!({"rows":[{
                "pane":"waiting-pane","tab":tab,"workspace":row.workspace,"agent":{
                    "agent":"waiting-worker","state":"idle","state_id":"waiting",
                    "state_word":"Waiting","state_priority":2
                }
            }]}))
            .remove(0);
            let mut panels = PanelsState::new();
            panels.replace_pane_rows(vec![row, waiting]);
            assert_eq!(panels.tab_status(&tab), Some(Status::Failed));
            let navigator = navigator_rows(
                &layout,
                &panels.rows,
                TreeDepth::Tabs,
                &mut Default::default(),
            );
            let [NavigatorRow::Tab(tab)] = navigator.as_slice() else {
                panic!("expected one split tab");
            };
            assert_eq!(tab.status, Some(Status::Failed));
        }
    }
}
