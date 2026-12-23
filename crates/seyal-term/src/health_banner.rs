//! Tells the user when the runtime is degraded: a store is frozen (changes are kept in memory and
//! lost at restart), a save keeps failing, a lock was poisoned, or the last start could not bring
//! everything back (#147: what was lost and what to do next). Pure decision logic plus a small
//! poll timer; the window asks `core.health` every few seconds and shows the text on the banner
//! line when nothing more urgent is shown there.

use std::time::{Duration, Instant};

use serde_json::Value;

/// How often `core.health` is read.
const EVERY: Duration = Duration::from_secs(5);
/// Stores named in the text before it says "and others".
const NAMED: usize = 3;

fn names(list: &Value, key: &str) -> Vec<String> {
    let mut v: Vec<String> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e[key].as_str().map(str::to_owned))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn join(v: &[String]) -> String {
    let shown = v.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
    if v.len() > NAMED {
        format!("{shown} and {} more", v.len() - NAMED)
    } else {
        shown
    }
}

/// Reads `core.health` and, only while it is degraded, `restore.summary` (under `restore`): what
/// became of the saved layout. An older service answers neither the call nor the fields; the
/// message then stays the general one.
pub(super) fn read(call: impl Fn(&str) -> Option<Value>) -> Option<Value> {
    let mut health = call("core.health")?;
    if health["status"] == "degraded" {
        health["restore"] = call("restore.summary").unwrap_or_default();
    }
    Some(health)
}

fn is_empty(list: &Value) -> bool {
    list.as_array().is_none_or(Vec::is_empty)
}

/// The line to show for a [`read`] reply, or None when everything is fine. It has room for about
/// 65 characters; the troubleshooting page has the detail. The most consequential condition wins:
/// a saved layout that is not in use and not being written, then frozen stores (changes that a
/// restart loses), then failing writes, then panes with no shell, then a damaged layout, then the
/// rest.
pub(super) fn message(health: &Value) -> Option<String> {
    if health["status"] != "degraded" {
        return None;
    }
    let frozen = names(&health["frozen_stores"], "store");
    let layout = &health["restore"]["layout"];
    // Only while that is still why nothing is saved: a rollback or a deletion since then replaced
    // the file and froze the store for its own reason.
    if layout["outcome"] == "left_untouched"
        && frozen == ["layout"]
        && health["frozen_stores"][0]["reason"] == layout["reason"]
    {
        return Some(
            if layout["reason"] == "newer_format" {
                "Layout is from a newer Seyal · update to use it · not saving now"
            } else {
                "Can't open saved layout · see Troubleshooting · not saving now"
            }
            .to_owned(),
        );
    }
    if !frozen.is_empty() {
        return Some(format!(
            "Not saving: {} (changes are lost at restart) · see core.health",
            join(&frozen)
        ));
    }
    let failing = names(&health["write_failures"], "store");
    if !failing.is_empty() {
        return Some(format!(
            "Cannot save {} (disk error) · changes are kept until it works",
            join(&failing)
        ));
    }
    match health["restore_failed_panes"].as_u64() {
        None | Some(0) => {}
        Some(1) => return Some("1 pane could not start a shell · close it, open a new one".into()),
        Some(n) => {
            return Some(format!(
                "{n} panes could not start a shell · close them, open new ones"
            ));
        }
    }
    // The outcome is fixed for the life of the service; its line goes once the person has moved
    // the damaged file away. The list of names is cut at 64: past that, assume it is there.
    let aside = health["quarantined"].as_array();
    let listed = aside.is_some_and(|l| l.contains(&layout["set_aside"]))
        || health["quarantined_total"].as_u64() > aside.map(|l| l.len() as u64);
    if listed {
        match layout["outcome"].as_str() {
            Some("recovered_previous") => {
                return Some(
                    "Saved layout was damaged · older copy restored · check your tabs".into(),
                );
            }
            Some("started_empty") => {
                return Some(
                    "Saved layout damaged, no good copy · open new tabs · file kept".into(),
                );
            }
            _ => {}
        }
    }
    if !is_empty(&health["quarantined"])
        && is_empty(&health["faults"])
        && is_empty(&health["poisoned_locks"])
    {
        return Some("A damaged state file was set aside · see Troubleshooting".into());
    }
    Some("Seyal is degraded · see core.health".to_owned())
}

/// What the window currently shows and when to ask again.
#[derive(Default)]
pub(super) struct Watch {
    text: Option<String>,
    asked: Option<Instant>,
}

impl Watch {
    pub(super) fn due(&self, now: Instant) -> bool {
        self.asked.is_none_or(|t| now.duration_since(t) >= EVERY)
    }

    /// When the next poll is due (None before the first one, which is due at once).
    pub(super) fn next_due(&self) -> Option<Instant> {
        self.asked.map(|t| t + EVERY)
    }

    /// Records a reply (None: it could not be read: the last text stays). True if the text changed.
    pub(super) fn update(&mut self, now: Instant, health: Option<&Value>) -> bool {
        self.asked = Some(now);
        let Some(h) = health else { return false };
        let next = message(h);
        let changed = next != self.text;
        self.text = next;
        changed
    }

    pub(super) fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_healthy_runtime_shows_nothing() {
        assert_eq!(message(&json!({"status": "ok", "frozen_stores": []})), None);
        assert_eq!(message(&json!({})), None);
    }

    #[test]
    fn frozen_stores_win_and_are_named_without_reasons() {
        let h = json!({"status": "degraded",
            "frozen_stores": [{"store": "work", "reason": "rolled_back"}, {"store": "settings", "reason": "x"}],
            "write_failures": [{"store": "layout", "error": "StorageFull"}]});
        let m = message(&h).unwrap();
        assert!(m.starts_with("Not saving: settings, work"), "{m}");
        assert!(!m.contains("rolled_back") && !m.contains("layout"), "{m}");
    }

    #[test]
    fn write_failures_then_a_generic_degraded_line() {
        let h = json!({"status": "degraded", "frozen_stores": [],
            "write_failures": [{"store": "layout", "error": "StorageFull"}]});
        assert!(message(&h).unwrap().starts_with("Cannot save layout"));
        let h = json!({"status": "degraded", "frozen_stores": [], "write_failures": [], "faults": [{}]});
        assert_eq!(message(&h).unwrap(), "Seyal is degraded · see core.health");
    }

    /// A degraded reply after a start whose saved layout ended as `outcome`.
    fn after_start(outcome: &str, reason: Value) -> Value {
        json!({"status": "degraded", "frozen_stores": [], "write_failures": [],
            "quarantined": ["layout.json.corrupt-1-0"],
            "quarantined_total": 1,
            "restore": {"layout": {"outcome": outcome, "reason": reason,
                "set_aside": "layout.json.corrupt-1-0"}}})
    }

    #[test]
    fn each_layout_outcome_says_what_happened_and_what_to_do() {
        let m = message(&after_start("recovered_previous", Value::Null)).unwrap();
        assert!(
            m.contains("older copy restored") && m.contains("check your tabs"),
            "{m}"
        );
        let m = message(&after_start("started_empty", Value::Null)).unwrap();
        assert!(
            m.contains("no good copy") && m.contains("open new tabs"),
            "{m}"
        );
        assert!(!m.contains("restored"), "{m}");
        for (reason, next) in [
            ("newer_format", "update to use it"),
            ("unreadable", "see Troubleshooting"),
        ] {
            let mut h = after_start("left_untouched", json!(reason));
            h["frozen_stores"] = json!([{"store": "layout", "reason": reason}]);
            let m = message(&h).unwrap();
            assert!(m.contains(next) && m.contains("not saving"), "{m}");
            // Rolled back since: the file it speaks of is gone.
            h["frozen_stores"] = json!([{"store": "layout", "reason": "rolled_back"}]);
            assert!(message(&h).unwrap().starts_with("Not saving: layout"));
            // Another store that is not saving either is not hidden behind the layout.
            h["frozen_stores"] = json!([{"store": "layout"}, {"store": "work"}]);
            assert!(message(&h).unwrap().starts_with("Not saving: layout, work"));
        }
    }

    #[test]
    fn a_failing_save_wins_over_what_the_last_start_lost() {
        let mut h = after_start("started_empty", Value::Null);
        h["write_failures"] = json!([{"store": "layout", "error": "StorageFull"}]);
        assert!(message(&h).unwrap().starts_with("Cannot save layout"));
    }

    #[test]
    fn a_damaged_layout_line_gives_way_to_a_dead_pane_and_goes_when_the_file_is_moved() {
        let mut h = after_start("recovered_previous", Value::Null);
        h["restore_failed_panes"] = json!(1);
        assert!(message(&h).unwrap().starts_with("1 pane could not"));
        h["restore_failed_panes"] = json!(0);
        // Moved away, while something else keeps the service degraded.
        h["quarantined"] = json!(["work.json.corrupt-2-0"]);
        assert!(message(&h).unwrap().contains("state file was set aside"));
        // Not listed only because the list is cut.
        h["quarantined_total"] = json!(65);
        assert!(message(&h).unwrap().contains("older copy restored"));
    }

    #[test]
    fn panes_without_a_shell_and_other_set_aside_files_are_named_as_such() {
        let mut h = after_start("ok", Value::Null);
        assert!(message(&h).unwrap().contains("set aside"));
        h["faults"] = json!([{}]);
        assert_eq!(message(&h).unwrap(), "Seyal is degraded · see core.health");
        h["restore_failed_panes"] = json!(1);
        assert!(message(&h).unwrap().starts_with("1 pane could not"));
        h["restore_failed_panes"] = json!(3);
        assert!(message(&h).unwrap().starts_with("3 panes could not"));
    }

    #[test]
    fn the_summary_is_read_only_while_degraded_and_an_older_service_gets_the_general_line() {
        let asked = std::cell::RefCell::new(vec![]);
        let reply = |status: &'static str| {
            let asked = &asked;
            move |m: &str| {
                asked.borrow_mut().push(m.to_owned());
                (m == "core.health").then(|| json!({"status": status}))
            }
        };
        assert_eq!(message(&read(reply("ok")).unwrap()), None);
        assert_eq!(asked.take(), ["core.health"]);
        let h = read(reply("degraded")).unwrap();
        assert_eq!(asked.take(), ["core.health", "restore.summary"]);
        assert_eq!(message(&h).unwrap(), "Seyal is degraded · see core.health");
        assert!(read(|_| None).is_none());
    }

    #[test]
    fn many_stores_are_summarised() {
        let stores: Vec<Value> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|s| json!({"store": s}))
            .collect();
        let m = message(&json!({"status": "degraded", "frozen_stores": stores})).unwrap();
        assert!(m.contains("a, b, c and 2 more"), "{m}");
    }

    #[test]
    fn the_watch_asks_on_a_timer_and_keeps_the_text_when_a_read_fails() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        assert!(w.due(t0));
        assert_eq!(w.next_due(), None);
        let bad = json!({"status": "degraded", "frozen_stores": [{"store": "work"}]});
        assert!(w.update(t0, Some(&bad)));
        assert!(w.text().unwrap().contains("work"));
        assert_eq!(w.next_due(), Some(t0 + EVERY));
        assert!(!w.due(t0 + Duration::from_secs(1)));
        assert!(w.due(t0 + EVERY));
        // Same reply: unchanged. Unreadable reply: the text stays. Recovery: it clears.
        assert!(!w.update(t0 + EVERY, Some(&bad)));
        assert!(!w.update(t0 + EVERY * 2, None));
        assert!(w.text().is_some());
        assert!(w.update(t0 + EVERY * 3, Some(&json!({"status": "ok"}))));
        assert!(w.text().is_none());
    }
}
