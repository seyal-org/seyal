//! Notifications, approval actions and keyboard navigation for the inbox.

fn bell_row_identity(row: &Value) -> Option<String> {
    let kind = row["type"].as_str().unwrap_or("agent");
    let id = match kind {
        "request" => row["request_id"].as_str()?.to_owned(),
        "notice" => row["notice_id"].as_u64()?.to_string(),
        "alert" => row["alert_id"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| row["alert_id"].as_u64().map(|id| id.to_string()))?,
        "background" => row["bg"].as_u64()?.to_string(),
        "mail" | "agent" => format!(
            "{}:{}:{}:{}",
            row["agent"].as_str()?,
            row["session"].as_str().unwrap_or(""),
            row["run_id"].as_str().unwrap_or(""),
            row["pane"].as_str().unwrap_or("")
        ),
        _ => return None,
    };
    Some(format!("{kind}:{id}"))
}

use super::*;

impl App {
    pub(in crate::app) fn inbox_bounds(&self) -> panels::InboxBounds {
        let [_, _, width, height] = self.geometry().viewport;
        let bell = chrome::Toolbar::new(self, width)
            .control_rect(&chrome::Tool::Attention)
            .unwrap_or([
                width - 8.0,
                0.0,
                0.0,
                super::super::scene::TITLE_HEIGHT - 12.0,
            ]);
        panels::InboxBounds {
            width,
            height,
            bell,
        }
    }

    /// Opens the inbox, or closes it when it is open.
    pub(in crate::app) fn show_notifications(&mut self) {
        if self.overlay == Overlay::Bell {
            self.set_overlay(Overlay::None);
            return;
        }
        // The inbox: everything that needs a person, set-aside requests included, then what is
        // working and what finished. A request opens from its row.
        self.replace_pending(|app| app.refresh_pending_items(None));
        self.open_bell();
        self.force_dirty = true;
    }

    pub(in crate::app) fn open_bell(&mut self) {
        self.read_inbox();
        self.notices.mark_all_seen();
        self.selected = 0;
        self.inbox_first = 0;
        self.inbox_act = 0;
        self.menu_lens = false;
        self.set_overlay(Overlay::Bell);
    }

    /// Reads the rows the inbox groups: requests and notices, then agents.
    pub(in crate::app) fn read_inbox(&mut self) {
        let read = self
            .bell_items()
            .and_then(|agents| self.with_attention_keys(agents))
            .zip(self.finished_turn_rows());
        let Some((agents, finished)) = read else {
            // Requests and notices are the window's own; agent rows stay as last read.
            self.reread_failed(what::INBOX);
            let mut rows = self.centre_rows();
            rows.extend(
                std::mem::take(&mut self.panels.bell)
                    .into_iter()
                    .filter(|row| !matches!(row["type"].as_str(), Some("request" | "notice"))),
            );
            self.panels.bell = rows;
            return;
        };
        self.reread_answered(what::INBOX);
        self.panels.bell = self.centre_rows();
        self.panels.bell.extend(agents);
        // Background work (processes and jobs an agent or a tab started) is working too.
        let background: Vec<Value> = self
            .panels
            .activity
            .background
            .iter()
            .enumerate()
            .map(|(i, b)| {
                json!({"type":"background","bg":i,"label":b.label,"program":b.program,
                    "foreground":b.foreground,"agent":b.owner,"secs":b.secs})
            })
            .collect();
        self.panels.bell.extend(background);
        self.panels.bell.extend(finished);
    }

    /// Rebinds only metadata for an already-open inbox to the exact recipient rows just fetched
    /// by the agent status worker. No mailbox body or acknowledgement is requested.
    pub(in crate::app) fn refresh_open_bell_mail(&mut self, agents: &Value) {
        if self.overlay != Overlay::Bell {
            return;
        }
        let Some(items) = agents.as_array() else {
            return;
        };
        let selected = self
            .inbox_entries()
            .get(self.selected)
            .and_then(|entry| self.panels.bell.get(entry.source))
            .and_then(bell_row_identity);
        for row in &mut self.panels.bell {
            if row["type"].is_string() {
                continue;
            }
            let Some(name) = row["agent"].as_str() else {
                continue;
            };
            let matched = items.iter().find(|item| {
                item["agent"] == name
                    && row["session"]
                        .as_str()
                        .filter(|session| !session.is_empty())
                        .is_some_and(|session| item["session"] == session)
                    && row["run_id"]
                        .as_str()
                        .filter(|run_id| !run_id.is_empty())
                        .is_some_and(|run_id| item["run_id"] == run_id)
                    && row["pane"]
                        .as_str()
                        .filter(|pane| !pane.is_empty())
                        .is_some_and(|pane| item["pane"] == pane)
                    && item["session"].as_str().is_some_and(|s| !s.is_empty())
                    && item["run_id"].as_str().is_some_and(|s| !s.is_empty())
                    && item["pane"].as_str().is_some_and(|s| !s.is_empty())
            });
            row["mail"] = matched.map_or(Value::Null, |agent| agent["mail"].clone());
            if let Some(agent) = matched {
                if row["state"] != agent["state"] {
                    row["attention_key"] = Value::Null;
                    row["state"] = agent["state"].clone();
                }
                row["wait"] = agent["wait"].clone();
                row["reported_message"] = agent["reported_message"].clone();
            } else if row["state"] == "blocked" && row["session"].is_string() {
                row["state"] = Value::Null;
            }
        }
        self.panels.bell.retain(|row| row["type"] != "mail");
        for agent in items {
            let mail = panels::mail_summary(&agent["mail"]);
            if mail.is_none() && agent["state"] != "blocked" {
                continue;
            }
            let Some(name) = agent["agent"].as_str() else {
                continue;
            };
            let (Some(pane), Some(session), Some(run_id)) = (
                agent["pane"].as_str().filter(|s| !s.is_empty()),
                agent["session"].as_str().filter(|s| !s.is_empty()),
                agent["run_id"].as_str().filter(|s| !s.is_empty()),
            ) else {
                continue;
            };
            let has_exact_lifecycle_row = self.panels.bell.iter().any(|row| {
                !row["type"].is_string()
                    && row["agent"] == name
                    && row["pane"] == pane
                    && row["session"] == session
                    && row["run_id"] == run_id
            });
            if has_exact_lifecycle_row {
                continue;
            }
            if agent["state"] == "blocked" {
                self.panels.bell.push(agent.clone());
                continue;
            }
            self.panels.bell.push(json!({
                "type":"mail", "agent":name, "pane":pane, "session":session, "run_id":run_id,
                "kind":agent["kind"], "workspace":agent["workspace"],
                "mail":agent["mail"], "source":"mail",
                "state":if mail.is_some_and(|m| m.unwoken > 0) { "blocked" } else { "working" }
            }));
        }
        let entries = self.inbox_entries();
        let restored = selected.and_then(|identity| {
            entries.iter().position(|entry| {
                self.panels
                    .bell
                    .get(entry.source)
                    .and_then(bell_row_identity)
                    .as_deref()
                    == Some(identity.as_str())
            })
        });
        self.selected = restored.unwrap_or(entries.len());
        self.inbox_first = self.inbox_first.min(entries.len().saturating_sub(1));
        self.force_dirty = true;
    }

    /// The inbox's entries in the order they are drawn and walked with the keys.
    pub(in crate::app) fn inbox_entries(&self) -> Vec<crate::app::panels::InboxEntry> {
        let mut entries =
            crate::app::panels::inbox_entries(&self.panels.bell, &self.panels.workspace_names);
        self.panels.keep_attention_entries(&mut entries);
        // An agent's tile is the one its sidebar row shows (its pane's tile token), not a generic
        // run glyph from the kind of agent.
        for entry in &mut entries {
            if let Some(tile) = self
                .panels
                .bell
                .get(entry.source)
                .and_then(|row| row["pane"].as_str())
                .and_then(|pane| self.panels.pane_tile(pane))
            {
                entry.retile(tile);
            }
        }
        entries
    }

    /// Does what button `act` of entry `index` says.
    pub(in crate::app) fn inbox_act(&mut self, index: usize, act: crate::app::panels::Act) {
        use crate::app::panels::Act;
        let entries = self.inbox_entries();
        let Some(entry) = entries.get(index) else {
            return;
        };
        let Some(row) = self.panels.bell.get(entry.source).cloned() else {
            return;
        };
        if matches!(act, Act::Clear | Act::Snooze) && self.motion_allowed() {
            // The row slides out while the list closes up (the design's 200 ms exit).
            let layout = panels::inbox_layout(self.inbox_bounds(), &entries, self.inbox_first);
            if let Some(laid) = layout.rows.iter().find(|r| r.entry == index) {
                self.inbox_leaving = Some((entry.clone(), laid.rect, Instant::now()));
            }
        }
        match act {
            Act::Review | Act::Answer => {
                // Reaching a request puts it first in line again, on the card that shows all of
                // it: Allow is answered there, never from a row that shows only a headline.
                let id = row["request_id"].as_str().unwrap_or("").to_owned();
                self.set_overlay(Overlay::None);
                self.replace_pending(|app| {
                    app.dismissed_approvals.remove(&id);
                    if let Some(at) = app
                        .pending_requests
                        .iter()
                        .position(|r| r["id"] == id.as_str())
                    {
                        let request = app.pending_requests.remove(at);
                        app.pending_requests.insert(0, request);
                    }
                });
                self.attention_shown_at = Some(Instant::now());
                self.open_attention(true);
                self.sync();
            }
            Act::Reject => {
                let id = row["request_id"].as_str().unwrap_or("").to_owned();
                let Some(request) = self
                    .pending_requests
                    .iter()
                    .find(|r| r["id"] == id.as_str())
                    .cloned()
                else {
                    return;
                };
                let card = crate::app::request_card::Card::from_request(&request);
                if !card.deny_offered() {
                    return;
                }
                let (method, params) = card.deny_call();
                self.answer_with(&id, &method, params);
                self.refresh_inbox_after_answer();
                self.sync();
            }
            Act::Show => match row["type"].as_str() {
                Some("background") => {
                    self.set_overlay(Overlay::None);
                    let place = row["bg"]
                        .as_u64()
                        .and_then(|i| self.panels.activity.background.get(i as usize))
                        .and_then(|b| b.place.clone());
                    if let Some(place) = place {
                        self.goto_place(&place);
                    }
                    self.sync();
                }
                Some("request") => {
                    self.set_overlay(Overlay::None);
                    if let Some(pane) = row["pane"].as_str() {
                        self.reveal_pane(pane.to_owned());
                    }
                    self.sync();
                }
                _ => {
                    let identity = (
                        row["agent"].as_str().filter(|s| !s.is_empty()),
                        row["session"].as_str().filter(|s| !s.is_empty()),
                        row["pane"]
                            .as_str()
                            .or(row["held_pane"].as_str())
                            .filter(|s| !s.is_empty()),
                    );
                    let (Some(agent), Some(session), Some(pane)) = identity else {
                        self.notify_error(
                            "Agent unavailable",
                            "This agent no longer has the same visible pane.",
                            None,
                        );
                        self.sync();
                        return;
                    };
                    self.set_overlay(Overlay::None);
                    self.change_focus(super::super::dispatch::FocusTarget::Agent {
                        agent: agent.to_owned(),
                        session: session.to_owned(),
                        pane: pane.to_owned(),
                    });
                    self.sync();
                }
            },
            Act::Snooze | Act::Clear if row["attention_key"].is_string() => {
                let pane = row["pane"].as_str().unwrap_or("").to_owned();
                let key = row["attention_key"].as_str().unwrap_or("").to_owned();
                self.hide_attention(&pane, &key, act == Act::Snooze);
                self.refresh_inbox_after_answer();
                self.sync();
            }
            Act::Snooze => {}
            Act::AgentSettings => {
                if let Some(id) = row["notice_id"]
                    .as_u64()
                    .filter(|_| row["agent_settings"] == true)
                {
                    self.open_agent_settings_from_notice(id);
                }
            }
            Act::Clear => {
                if let Some(id) = row["notice_id"].as_u64() {
                    self.notices.clear(id);
                }
                if let Some(id) = row["alert_id"].as_str() {
                    // Seen: Core keeps the alert, no longer unread.
                    self.action("alert.ack", json!({"id": id}));
                }
                self.refresh_inbox_after_answer();
                self.sync();
            }
        }
    }

    /// Reads the list again after an entry went away and keeps the selection on a real row.
    fn refresh_inbox_after_answer(&mut self) {
        self.read_inbox();
        let last = self.inbox_entries().len().saturating_sub(1);
        self.selected = self.selected.min(last);
        self.inbox_act = 0;
        self.force_dirty = true;
    }

    /// A press while the inbox is open. True when it was used.
    pub(in crate::app) fn bell_click(&mut self, toolbar_hit: bool) -> bool {
        let point = self.logical_pointer();
        let entries = self.inbox_entries();
        let layout = panels::inbox_layout(self.inbox_bounds(), &entries, self.inbox_first);
        for row in &layout.rows {
            if let Some((_, act)) = row.acts.iter().find(|(r, _)| contains(*r, point)) {
                self.selected = row.entry;
                self.inbox_act(row.entry, *act);
                return true;
            }
            if contains(row.rect, point) {
                self.selected = row.entry;
                self.inbox_act(row.entry, entries[row.entry].primary);
                return true;
            }
        }
        if contains(layout.frame, point) {
            return true;
        }
        if !toolbar_hit {
            self.set_overlay(Overlay::None);
            self.sync();
            return true;
        }
        false
    }

    /// Keys in the inbox: Up and Down walk the entries, Left and Right (or Tab) the buttons of
    /// the one selected, Enter presses the focused button, Escape closes.
    pub(in crate::app) fn bell_key(&mut self, key: &WinitKey) {
        use super::super::{commands, keys};
        if commands::base_key(key).is_some_and(|base| {
            keys::command(keys::window::MAC, commands::mods_of(self.modifiers), base)
                == Some(keys::Command::JumpToAttention)
        }) {
            self.run_command(keys::Command::JumpToAttention);
            self.sync();
            return;
        }
        let entries = self.inbox_entries();
        let count = entries.len();
        let bounds = self.inbox_bounds();
        let buttons = entries.get(self.selected).map_or(0, |e| e.acts.len());
        self.menu_lens = true;
        match key {
            WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = if self.selected >= count {
                    0
                } else {
                    (self.selected + 1).min(count.saturating_sub(1))
                };
                self.inbox_act = 0;
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                self.selected = if self.selected >= count {
                    count.saturating_sub(1)
                } else {
                    self.selected.saturating_sub(1)
                };
                self.inbox_act = 0;
            }
            WinitKey::Named(NamedKey::ArrowRight | NamedKey::Tab) => {
                if buttons > 0 {
                    self.inbox_act = (self.inbox_act + 1) % buttons;
                }
            }
            WinitKey::Named(NamedKey::ArrowLeft) => {
                if buttons > 0 {
                    self.inbox_act = (self.inbox_act + buttons - 1) % buttons;
                }
            }
            WinitKey::Named(NamedKey::Enter) => {
                if let Some(entry) = entries.get(self.selected) {
                    let act = entry
                        .acts
                        .get(self.inbox_act)
                        .copied()
                        .unwrap_or(entry.primary);
                    self.inbox_act(self.selected, act);
                }
            }
            _ => {}
        }
        // The selected entry stays in view.
        self.inbox_first =
            crate::app::panels::inbox_first(bounds, &entries, self.selected, self.inbox_first);
        self.force_dirty = true;
        self.sync();
    }

    /// The inbox as a screen reader reads it: a list with one row per entry (pressing it does the
    /// entry's main action, and the row says what that is) and one row per extra button.
    pub(in crate::app) fn accessible_inbox(&self) -> crate::app::panels::AccessiblePanel {
        let entries = self.inbox_entries();
        let mut rows = Vec::new();
        for (i, entry) in entries
            .iter()
            .enumerate()
            .take(crate::app::panels::BELL_MAX_ROWS)
        {
            let base = crate::app::accessibility::A11Y_INBOX + 1 + 4 * i as u64;
            let age = if entry.age.is_empty() {
                String::new()
            } else {
                format!(", {}", entry.age)
            };
            rows.push((
                base,
                format!(
                    "{}: {}. {}{age}. Press to {}.",
                    entry.group.title(),
                    entry.title,
                    if entry.evidence.is_empty() {
                        entry.detail.clone()
                    } else {
                        format!("{} ({})", entry.detail, entry.evidence)
                    },
                    entry.primary.label().to_lowercase()
                ),
                i == self.selected,
            ));
            // The first button is the row's own action; the others get their own rows.
            for (j, act) in entry.acts.iter().enumerate().skip(1).take(2) {
                rows.push((
                    base + j as u64,
                    format!("{}: {}", act.label(), entry.title),
                    i == self.selected && j == self.inbox_act,
                ));
            }
        }
        crate::app::panels::AccessiblePanel {
            id: crate::app::accessibility::A11Y_INBOX,
            label: format!("Notifications, {} need you", self.attention_count()),
            rows,
        }
    }

    /// An assistive technology pressing button `act` (0 = the row's own action) of entry `index`.
    pub(in crate::app) fn accessible_inbox_click(&mut self, index: usize, act: usize) {
        let entries = self.inbox_entries();
        let Some(entry) = entries.get(index) else {
            return;
        };
        let act = if act == 0 {
            entry.primary
        } else {
            match entry.acts.get(act) {
                Some(a) => *a,
                None => return,
            }
        };
        self.selected = index;
        self.inbox_act(index, act);
    }
}

#[cfg(test)]
impl App {
    /// Presses the main button of the inbox entry made from source row `source`.
    pub(in crate::app) fn bell_activate(&mut self, source: usize) {
        let entries = self.inbox_entries();
        if let Some(i) = entries.iter().position(|e| e.source == source) {
            self.inbox_act(i, entries[i].primary);
        }
    }
}
