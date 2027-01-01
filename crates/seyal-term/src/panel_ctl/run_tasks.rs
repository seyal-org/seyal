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
                    .or_else(|| task["status"].as_str())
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
    fn task_rows_show_waiting_instead_of_idle_and_share_state_words() {
        let tasks = serde_json::from_value(json!({
            "t1":{"kind":"task","status":"waiting","state_id":"waiting","state_word":"Waiting"},
            "t2":{"kind":"task","status":"dependency_failed","state_id":"on_hold","state_word":"On hold"},
            "t3":{"kind":"task","status":"needs_attention","state_id":"needs_you","state_word":"Needs you"}
        }))
        .unwrap();
        let (parsed, _, _) = parse_run_tasks(&tasks);
        assert_eq!(parsed[0].status, "needs_attention");
        assert_eq!(parsed[0].state_id, "needs_you");
        assert_eq!(parsed[0].state_word, "Needs you");
        assert_eq!(parsed[1].status, "dependency_failed");
        assert_eq!(parsed[1].state_word, "On hold");
        assert_eq!(parsed[2].status, "waiting");
        assert_eq!(parsed[2].state_word, "Waiting");
    }
}
