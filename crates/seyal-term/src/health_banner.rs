//! Tells the user when the runtime is degraded: a store is frozen (changes are kept in memory and
//! lost at restart), a save keeps failing, or a lock was poisoned. Pure decision logic plus a small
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

/// The line to show for a `core.health` reply, or None when everything is fine. The most
/// consequential condition wins: frozen stores (changes that a restart loses), then failing
/// writes, then any other degraded state.
pub(super) fn message(health: &Value) -> Option<String> {
    if health["status"] != "degraded" {
        return None;
    }
    let frozen = names(&health["frozen_stores"], "store");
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
