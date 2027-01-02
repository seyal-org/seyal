//! Developer snapshot fixtures for Recently Closed. The window still renders the shared palette.

use serde_json::{Value, json};

use super::RecentlyClosed;
use crate::app::{App, Overlay, pick};

/// A scene spec the fixture cannot show.
#[derive(Debug)]
pub(in crate::app) struct UnknownState;

impl std::fmt::Display for UnknownState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("recently_closed_scene needs state: loading, empty, failed or ready")
    }
}

pub(in crate::app) fn apply(app: &mut App, spec: &Value) -> Result<(), UnknownState> {
    let now = 3 * 24 * 60 * 60 * 1000;
    let list = match spec["state"].as_str() {
        Some("loading") => RecentlyClosed::Loading,
        Some("empty") => RecentlyClosed::from_reply(json!({"items": []}), now),
        Some("failed") => RecentlyClosed::from_reply(
            json!({"error": {"message": "The service is unavailable. Reopen this list to retry."}}),
            now,
        ),
        Some("ready") => RecentlyClosed::from_reply(fixture(now), now),
        _ => {
            return Err(UnknownState);
        }
    };
    if let Some(size) = spec["text_size"].as_f64() {
        app.appearance.metrics.text_size = size.clamp(10.0, 24.0) as f32;
    }
    app.set_overlay(Overlay::Palette);
    app.enter_pick(pick::Pick::recently_closed(
        list,
        false,
        pick::Saved::default(),
    ));
    Ok(())
}

fn fixture(now: u64) -> Value {
    json!({"items": [
        {"id": "5", "name": "shop", "kind": "pane", "restore": "as it was",
         "live_remaining_secs": 8, "closed_at_ms": now, "panes": [{"cwd": "/work/shop"}]},
        {"id": "4", "name": "Write login tests", "kind": "pane", "restore": "its conversation",
         "closed_at_ms": now - 12 * 60_000, "panes": [{"agent_name": "shop"}]},
        {"id": "3", "name": "API integration tests for the customer workspace and companion service",
         "kind": "pane", "restore": "a new shell",
         "closed_at_ms": now - 60 * 60_000, "panes": [{"cwd": "/work/api"}]},
        {"id": "2", "name": "orders-db", "kind": "pane", "restore": "connects again",
         "closed_at_ms": now - 2 * 60 * 60_000, "reconnect_required": true,
         "panes": [{"saved_host_label": "Orders database"}]},
        {"id": "1", "name": "Incident 02:04", "kind": "tab", "pane_count": 3,
         "closed_at_ms": now - 24 * 60 * 60_000, "restore": "same layout, new shells"},
        {"id": "0", "name": "legacy-db", "kind": "pane", "restore": "connects again",
         "closed_at_ms": now - 24 * 60 * 60_000, "unavailable": "The saved host was removed."}
    ]})
}
