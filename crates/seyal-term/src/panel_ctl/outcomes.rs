//! The bell's agent rows and what a person may do with a pane's outcome: read the agents and
//! finished turns the inbox lists, and clear, snooze or restore an outcome under Core's key.

use super::*;

impl App {
    /// Agents that finished a turn and are idle again, from Core's unread alerts: they have no
    /// row of their own, so this is where "finished" is listed until it is seen.
    pub(super) fn finished_turn_rows(&self) -> Vec<Value> {
        let alerts = self.call("alert.list", json!({"unread": true, "limit": 50}));
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut seen = std::collections::HashSet::new();
        alerts["alerts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["kind"] == "turn")
            .filter_map(|a| {
                let name = a["agent"].as_str()?;
                let agent = self
                    .agents
                    .as_array()?
                    .iter()
                    .find(|x| x["agent"] == name && x["state"] == "idle")?;
                seen.insert(name.to_owned()).then(|| {
                    json!({"type": "alert", "alert_id": a["id"], "agent": name,
                        "pane": agent["pane"], "workspace": agent["workspace"],
                        "program": agent["kind"],
                        "age_secs": a["at_ms"].as_u64().map(|at| now_ms.saturating_sub(at) / 1000)})
                })
            })
            .collect()
    }

    /// Gives each finished or failed agent row the key Core lets a person clear its pane's
    /// outcome by, and leaves out a row whose pane outcome was cleared or snoozed.
    pub(super) fn with_attention_keys(&self, rows: Vec<Value>) -> Vec<Value> {
        rows.into_iter()
            .filter_map(|mut row| {
                let outcome = matches!(row["state"].as_str(), Some("done" | "failed"));
                let attention = row["pane"]
                    .as_str()
                    .and_then(|pane| self.panels.pane_metadata(pane))
                    .map(|meta| &meta.attention);
                if let Some(a) = attention.filter(|_| outcome) {
                    if a.hidden.is_some() {
                        return None;
                    }
                    if let Some(key) = &a.key {
                        row["attention_key"] = json!(key);
                    }
                }
                Some(row)
            })
            .collect()
    }

    /// Clears (`inbox.dismiss`) or snoozes (`inbox.snooze`, for `ui.attention_snooze_minutes`)
    /// the outcome of `pane` under Core's key. The row stops asking for notice at once; the next
    /// look at the panes confirms it.
    pub(super) fn hide_attention(&mut self, pane: &str, key: &str, snooze: bool) {
        let (method, params) = if snooze {
            let minutes = self.call(
                "settings.get",
                json!({"key": "ui.attention_snooze_minutes"}),
            )["value"]
                .as_u64()
                .unwrap_or(60)
                .clamp(1, 1440);
            (
                "inbox.snooze",
                json!({"key": key, "snooze_ms": minutes * 60_000}),
            )
        } else {
            ("inbox.dismiss", json!({"key": key}))
        };
        match self.rt.call(method, params) {
            Ok(_) => self.mark_attention(pane, key, Some(None)),
            Err(error) => self.toast(error.message),
        }
    }

    /// Shows a cleared or snoozed outcome again (`inbox.restore`).
    pub(super) fn restore_attention(&mut self, pane: &str, key: &str) {
        match self.rt.call("inbox.restore", json!({"key": key})) {
            Ok(_) => self.mark_attention(pane, key, None),
            Err(error) => self.toast(error.message),
        }
    }

    fn mark_attention(&mut self, pane: &str, key: &str, hidden: Option<Option<u64>>) {
        if let Some(row) = self
            .panels
            .rows
            .iter_mut()
            .find(|r| r.pane == pane && r.attention.key.as_deref() == Some(key))
        {
            row.attention.hidden = hidden;
        }
        self.force_dirty = true;
        self.refresh_panels();
    }

    /// Agents on every workspace, grouped for the inbox: the ones waiting for a person, then the
    /// ones working, then the ones that finished or failed.
    pub(in crate::app) fn bell_items(&self) -> Vec<Value> {
        let mut items: Vec<Value> = self
            .call("agent.list", json!({}))
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| {
                matches!(
                    a["state"].as_str(),
                    Some("blocked" | "working" | "done" | "failed")
                )
            })
            .cloned()
            .collect();
        items.sort_by_key(|a| match a["state"].as_str() {
            Some("blocked") => 0,
            Some("working") => 1,
            _ => 2,
        });
        items
    }
}
