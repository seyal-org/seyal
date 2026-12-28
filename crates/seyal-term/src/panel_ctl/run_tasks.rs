//! Stable, bounded task selection for a selected run.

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
    !matches!(
        status,
        "done"
            | "failed"
            | "cancelled"
            | "deadline"
            | "undelivered"
            | "dependency_failed"
            | "child_finished_without_result"
    )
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
