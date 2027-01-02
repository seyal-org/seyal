//! The bell's agent rows and what a person may do with a pane's outcome: read the agents and
//! finished turns the inbox lists, and clear, snooze or restore an outcome under Core's key.

use super::*;

impl App {
    /// Agents that finished a turn and are idle again, from Core's unread alerts: they have no
    /// row of their own, so this is where "finished" is listed until it is seen.
    pub(super) fn finished_turn_rows(&self) -> Option<Vec<Value>> {
        let alerts = self.read_answer("alert.list", json!({"unread": true, "limit": 50}))?;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut seen = std::collections::HashSet::new();
        let rows = alerts["alerts"]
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
                        "pane": panels::agent_pane(agent), "workspace": agent["workspace"],
                        "program": agent["kind"],
                        "age_secs": a["at_ms"].as_u64().map(|at| now_ms.saturating_sub(at) / 1000)})
                })
            })
            .collect();
        Some(rows)
    }

    /// Gives each finished or failed agent row the key Core lets a person clear its pane's
    /// outcome by, and leaves out a row whose pane outcome was cleared or snoozed. Asks Core
    /// once, so news that arrived after the panes were last read is not filtered out.
    pub(super) fn with_attention_keys(&self, rows: Vec<Value>) -> Option<Vec<Value>> {
        let outcome = |row: &Value| matches!(row["state"].as_str(), Some("done" | "failed"));
        if !rows.iter().any(outcome) {
            return Some(rows);
        }
        let state = self.read_answer("panel.state", json!({"processes": false}))?;
        let attention = |pane: &str| {
            state["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["pane"] == pane)
                .map(|r| r["attention"].clone())
        };
        let kept = rows
            .into_iter()
            .filter_map(|mut row| {
                let a = row["pane"]
                    .as_str()
                    .filter(|_| outcome(&row))
                    .and_then(attention);
                if let Some(a) = a {
                    if !a["hidden"].is_null() {
                        if panels::unwoken_mail(&row) {
                            row["type"] = json!("mail");
                            return Some(row);
                        }
                        return None;
                    }
                    if let Some(key) = a["key"].as_str() {
                        row["attention_key"] = json!(key);
                    }
                }
                Some(row)
            })
            .collect();
        Some(kept)
    }

    /// Clears (`inbox.dismiss`) or snoozes (`inbox.snooze`, for as long as Core's
    /// `ui.attention_snooze_minutes` says) the outcome of `pane` under Core's key. The row stops
    /// asking for notice at once; the next look at the panes confirms it.
    pub(super) fn hide_attention(&mut self, pane: &str, key: &str, snooze: bool) {
        let method = if snooze {
            "inbox.snooze"
        } else {
            "inbox.dismiss"
        };
        match self.rt.call(method, json!({"key": key})) {
            // Hidden at once; for a snooze, the refresh `mark_attention` runs brings Core's end.
            Ok(_) => self.mark_attention(pane, key, Some(None)),
            Err(error) => self.failed(
                if snooze {
                    "Couldn\u{2019}t snooze"
                } else {
                    "Couldn\u{2019}t clear"
                },
                error.message,
            ),
        }
    }

    /// Shows a cleared or snoozed outcome again (`inbox.restore`).
    pub(super) fn restore_attention(&mut self, pane: &str, key: &str) {
        match self.rt.call("inbox.restore", json!({"key": key})) {
            Ok(_) => self.mark_attention(pane, key, None),
            Err(error) => self.failed("Couldn\u{2019}t restore", error.message),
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
    pub(in crate::app) fn bell_items(&self) -> Option<Vec<Value>> {
        let mut items: Vec<Value> = self
            .read_answer("agent.list", json!({}))?
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|agent| {
                if matches!(
                    agent["state"].as_str(),
                    Some("blocked" | "working" | "done" | "failed")
                ) {
                    return Some(agent.clone());
                }
                let mail = crate::app::panels::mail_summary(&agent["mail"])?;
                let name = agent["agent"].as_str()?;
                let session = agent["session"].as_str().filter(|s| !s.is_empty())?;
                let run_id = agent["run_id"].as_str().filter(|s| !s.is_empty())?;
                let pane = crate::app::panels::agent_pane(agent)?;
                Some(json!({
                    "type":"mail", "agent":name, "pane":pane,
                    "session":session, "run_id":run_id,
                    "kind":agent["kind"], "workspace":agent["workspace"],
                    "mail":agent["mail"], "source":"mail",
                    "state":if mail.unwoken > 0 { "blocked" } else { "working" }
                }))
            })
            .collect();
        items.sort_by_key(|a| match a["state"].as_str() {
            Some("blocked") => 0,
            Some("working") => 1,
            _ => 2,
        });
        Some(items)
    }
}
