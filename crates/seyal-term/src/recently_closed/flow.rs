//! Window-side loading and selection. Service calls stay off the event thread.

use super::{LIST, REOPEN, REOPEN_LAST, RecentlyClosed, live_section};
use crate::app::{
    App, Overlay, PendingForm, UserEvent, backend::CallResult, confirm::Confirm,
    dispatch::Dispatch, pick, reply_value,
};
use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

/// List and reopen on the ordered action worker, so the next key press sees the updated list.
/// A reconnect is returned to the window for confirmation with the exact item still selected.
pub(in crate::app) fn reopen_last(mut call: impl FnMut(&str, Value) -> CallResult) -> CallResult {
    let result = (|| {
        let listed = call(LIST, json!({}))?;
        let list = RecentlyClosed::from_reply(listed, now_ms());
        let mut reason = None;
        for row in list.reopen_choices() {
            let Some(params) = list.action(&row) else {
                reason = row["reason"].as_str().map(str::to_owned).or(reason);
                continue;
            };
            if row["reconnect"] == true {
                return Ok(
                    json!({"reopen_confirmation": row, "params": params, "skipped": reason}),
                );
            }
            match call(REOPEN, params) {
                Ok(mut restored) => {
                    if let (Some(reason), Some(reply)) = (reason, restored.as_object_mut()) {
                        let notice = reply
                            .get("notice")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        reply.insert("notice".into(), json!(format!("{reason} {notice}").trim()));
                    }
                    return Ok(restored);
                }
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "restore_failed" | "invalid_state" | "not_found" | "busy" | "conflict"
                    ) =>
                {
                    reason = Some(error.message);
                }
                Err(error) => return Err(error),
            }
        }
        let (_, detail) = list.empty("");
        Err(ErrorBody::new(
            "not_found",
            reason.unwrap_or_else(|| {
                if detail.is_empty() {
                    "No closed pane or tab is available.".into()
                } else {
                    detail
                }
            }),
        ))
    })();
    match result {
        Err(error) if error.code == "unknown_method" => match call("pane.reopen", json!({})) {
            Err(error) if matches!(error.code.as_str(), "not_found" | "unknown_method") => {
                Ok(Value::Null)
            }
            result => result,
        },
        result => result,
    }
}

impl App {
    pub(in crate::app) fn request_recently_closed(&mut self, from_list: bool) {
        let saved = pick::Saved {
            query: self.query.clone(),
            query_edit: self.query_edit.clone(),
            rows: self.filtered.clone(),
            selected: self.selected,
        };
        if !from_list {
            self.palette_closed();
        }
        self.enter_pick(pick::Pick::recently_closed(
            RecentlyClosed::Loading,
            from_list,
            saved,
        ));
        self.fetch_recently_closed();
    }

    /// The last record is read before showing any confirmation, so the selection stays exact if a
    /// different pane closes while the person is reading the question.
    pub(in crate::app) fn reopen_last_closed(&mut self) {
        self.set_overlay(Overlay::None);
        self.launch_action(REOPEN_LAST.into(), json!({}));
    }

    pub(in crate::app) fn recently_closed_session_ended(&mut self, id: &str) {
        if self.form_prep.is_none()
            && self
                .pick
                .as_ref()
                .and_then(|pick| pick.closed.as_ref())
                .is_some_and(|list| list.showing_live_session(id))
        {
            self.fetch_recently_closed();
        }
    }

    /// `privacy.delete` erased Recently Closed: a list on screen is read again, so the names it
    /// showed are gone at once.
    pub(in crate::app) fn recently_closed_cleared(&mut self) {
        if self.form_prep.is_none() && self.pick.as_ref().is_some_and(|pick| pick.closed.is_some())
        {
            self.fetch_recently_closed();
        }
    }

    fn recently_closed_deadline(&self) -> Option<Instant> {
        if self.overlay != Overlay::Palette || self.form_prep.is_some() {
            return None;
        }
        self.pick.as_ref()?.closed.as_ref()?.deadline()
    }

    pub(in crate::app) fn recently_closed_tick(&mut self, now: Instant) {
        let Some(deadline) = self.recently_closed_deadline() else {
            return;
        };
        if deadline <= now {
            self.fetch_recently_closed();
            return;
        }
        let section = live_section(deadline, now);
        for row in self
            .filtered
            .iter_mut()
            .filter(|row| row["closed_live"] == true)
        {
            if row["section"] != section {
                row["section"] = json!(section);
                self.force_dirty = true;
            }
        }
    }

    pub(in crate::app) fn recently_closed_wake(&self, now: Instant) -> Option<Instant> {
        let deadline = self.recently_closed_deadline()?;
        let seconds = deadline
            .saturating_duration_since(now)
            .as_millis()
            .div_ceil(1000) as u64;
        deadline.checked_sub(Duration::from_secs(seconds.saturating_sub(1)))
    }

    fn fetch_recently_closed(&mut self) {
        self.prep_seq = self.prep_seq.wrapping_add(1);
        let id = self.prep_seq;
        let tx = self.prep_tx.clone();
        let proxy = self.proxy.clone();
        if self.palette_dispatch.is_none() {
            self.palette_dispatch = Dispatch::start(self.rt.clone(), "palette-search");
        }
        self.form_prep = Some(PendingForm {
            id,
            name: LIST.to_owned(),
            row: Value::Null,
            from_list: false,
        });
        if !self.palette_dispatch.as_ref().is_some_and(|queue| {
            queue.submit(move |worker| {
                let result = worker.call(LIST, json!({}));
                let reply = match result {
                    Err(error) if error.code == "unknown_method" => json!({"unsupported":true}),
                    result => reply_value(LIST, result),
                };
                let _ = tx.send((id, reply));
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::PaletteReady);
                }
            })
        }) {
            self.form_prep = None;
            self.recently_closed_loaded(
                json!({"error":{"message": "Reopen Recently Closed to retry."}}),
            );
        }
        self.force_dirty = true;
    }

    pub(in crate::app) fn recently_closed_loaded(&mut self, reply: Value) {
        if reply["unsupported"] == true {
            if self.pick.as_ref().is_some_and(|pick| pick.closed.is_some()) {
                self.set_overlay(Overlay::None);
            }
            return;
        }
        let list = RecentlyClosed::from_reply(reply, now_ms());
        if let Some(chosen) = self.pick.as_mut().filter(|pick| pick.closed.is_some()) {
            let selected_id = self
                .filtered
                .get(self.selected)
                .and_then(|row| row["name"].as_str())
                .map(str::to_owned);
            chosen.closed = Some(list);
            self.show_pick_rows();
            if let Some(selected_id) = selected_id
                && let Some(selection) = self
                    .filtered
                    .iter()
                    .position(|row| row["name"] == selected_id)
            {
                self.selected = selection;
            }
        }
    }

    pub(in crate::app) fn activate_recently_closed(&mut self, list: &RecentlyClosed, row: &Value) {
        let Some(params) = list.action(row) else {
            if let Some(reason) = row["reason"].as_str() {
                self.failed("Couldn’t reopen the closed item", reason);
            }
            return;
        };
        if row["reconnect"] == true {
            self.confirm_closed_reconnect(row, params);
        } else {
            self.set_overlay(Overlay::None);
            self.launch_action(REOPEN.into(), params);
        }
    }

    pub(in crate::app) fn confirm_closed_reconnect(&mut self, row: &Value, params: Value) {
        self.confirm = Some(Confirm {
            title: "Reconnect to the saved host?".into(),
            subject: row["title"].as_str().unwrap_or_default().into(),
            detail: "Seyal will open a new connection to the saved host.".into(),
            agents: None,
            action: REOPEN.into(),
            params,
            label: "Connect".into(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: Some(Value::Bool(true)),
            rich: None,
        });
        self.set_overlay(Overlay::Confirm);
    }
}
