//! The Send sheet: opened with what `agent.list` answered, driven by keys and the pointer, and
//! sent with `review.send`. The agent is chosen for the person only when it cannot be mistaken.

use super::composer::Take;
use super::*;
use crate::app::panels::review_composer::LINE;
use crate::app::panels::review_sheet::{self as sheet, At, Focus, Parts, SendSheet, SheetHit};
use crate::app::panels::{Comment, SENDING, Sending, panel_layout};
use crate::app::review_flow::{AgentRow, MAX_AGENTS, Reply, agent_rows};
use crate::app::scene::contains;
use crate::app::text_edit::{EditCommand, EditLayout};
use winit::event::MouseScrollDelta;

/// The sheet's width in the wide view.
const WIDE: f32 = 360.0;

impl App {
    /// Opens the sheet with every open, anchored, unsent comment.
    pub(in crate::app) fn open_send_sheet(&mut self, agents: &Value) {
        if self.panels.review.sending_here() {
            self.review_status(SENDING);
            return;
        }
        let support = agents.get("attribution_support");
        let agents = agents.get("agents").unwrap_or(agents);
        let clipped = agents
            .as_array()
            .is_some_and(|agents| agents.len() > MAX_AGENTS);
        let rows = agent_rows(agents, &self.panels.review.repo);
        let changes = &self.panels.changes;
        let context = changes
            .attribution_context
            .clone()
            .or_else(|| (support == Some(&Value::Bool(true))).then(String::new));
        let supported = context.is_some() || changes.has_file_attribution();
        let mut local = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.exited && !row.other_checkout);
        let first = local.next();
        let multiple = local.next().is_some();
        let attribute = supported && multiple;
        let (ids, recipient) = if attribute {
            self.attributed_send_batch()
        } else {
            (self.sendable_ids(), None)
        };
        if ids.is_empty() {
            self.review_status("Nothing new to send");
            return;
        }
        let picked = if support == Some(&Value::Null) || (supported && clipped) {
            None
        } else if !supported {
            picked(&self.panels.review.comments, &rows)
        } else if !multiple {
            first
                .filter(|(_, row)| row.here && !row.choice.disabled)
                .map(|(index, _)| index)
        } else {
            recipient.as_ref().and_then(|(agent, run)| {
                rows.iter().position(|row| {
                    let value: Value = serde_json::from_str(&row.choice.value).unwrap_or_default();
                    row.here
                        && !row.choice.disabled
                        && value["agent"] == agent.as_str()
                        && value["run_id"] == run.as_str()
                })
            })
        };
        let rows = rows.into_iter().map(|a| (a.here, a.choice)).collect();
        let mut sheet = SendSheet::new(ids, rows, picked);
        sheet.evidence_selection = recipient.filter(|_| picked.is_some());
        if picked.is_some() {
            sheet.automatic_context = context;
        }
        sheet.repo = self.panels.review.repo.clone();
        sheet.stale = self.panels.review.unconfirmed(&sheet.repo);
        // What was written and cancelled is still there.
        if let Some(at) = self
            .send_messages
            .iter()
            .position(|(r, _)| *r == sheet.repo)
        {
            let (_, message) = self.send_messages.remove(at);
            sheet.message.insert(&message);
        }
        // The box keeps its text; the keys are the sheet's now.
        if let Some(composer) = self.panels.review.composer.as_mut() {
            composer.focused = false;
        }
        let words = format!("{}. To: {}", sheet.title(), sheet.to());
        self.panels.review.sheet = Some(sheet);
        self.panels.review.status = None;
        self.announce(words);
        self.force_dirty = true;
        if self.panels.review.unconfirmed(&self.panels.review.repo) {
            self.review_refresh();
        }
        self.sync();
    }

    fn sendable_ids(&self) -> Vec<u64> {
        let comments = &self.panels.review.comments;
        comments
            .iter()
            .filter(|c| c.sendable())
            .map(|c| c.id)
            .collect()
    }

    /// One send still has one recipient. Prefer the selected file's batch so the
    /// person can review each recipient in the existing sheet.
    fn attributed_send_batch(&self) -> (Vec<u64>, Option<(String, String)>) {
        let changes = &self.panels.changes;
        let owner = |comment: &Comment| {
            (!comment.elsewhere)
                .then(|| {
                    changes
                        .attribution
                        .get(&comment.file)?
                        .recipient(changes.attribution_truncated)
                })
                .flatten()
        };
        let comments = self.panels.review.comments.iter().filter(|c| c.sendable());
        let selected = self
            .panels
            .review
            .view
            .orphan
            .as_deref()
            .or_else(|| self.panels.selected_file().map(|file| file.path.as_str()));
        let recipient = comments
            .clone()
            .find(|c| Some(c.file.as_str()) == selected)
            .or_else(|| comments.clone().next())
            .and_then(owner);
        let ids = comments
            .filter(|c| owner(c) == recipient)
            .map(|c| c.id)
            .collect();
        (ids, recipient.map(|c| (c.agent.clone(), c.run_id.clone())))
    }

    /// The comments were read again: the sheet sends only what still waits to be sent.
    pub(in crate::app) fn sheet_narrow(&mut self) {
        let repo = self.panels.review.repo.clone();
        let sendable = self.sendable_ids();
        let unconfirmed = self.panels.review.unconfirmed(&repo);
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return;
        };
        if held.repo != repo || held.busy {
            return;
        }
        held.stale = unconfirmed;
        if held.stale {
            return;
        }
        held.ids.retain(|id| sendable.contains(id));
        if let Some((agent, run)) = &held.evidence_selection
            && (held.automatic_context != self.panels.changes.attribution_context
                || self.panels.review.comments.iter().any(|comment| {
                    held.ids.contains(&comment.id)
                        && (comment.elsewhere
                            || self
                                .panels
                                .changes
                                .attribution
                                .get(&comment.file)
                                .and_then(|e| {
                                    e.recipient(self.panels.changes.attribution_truncated)
                                })
                                .is_none_or(|c| &c.agent != agent || &c.run_id != run))
                }))
        {
            held.evidence_selection = None;
            held.automatic_context = None;
            held.picked = None;
            held.focus = Focus::To;
            held.error = Some("File attribution changed. Choose an agent.".into());
        }
        if held.ids.is_empty() {
            held.error = Some("These comments were already sent.".into());
        }
    }

    /// The sheet is on screen.
    pub(in crate::app) fn sheet_shown(&self) -> bool {
        if self.panels.review.sheet.is_none() {
            return false;
        }
        if self.overlay == Overlay::ReviewView {
            return self.panels.review_bound();
        }
        self.panel_unobstructed()
            && self.geometry().right_panel.is_some()
            && self.panels.review_here()
    }

    pub(in crate::app) fn sheet_parts(&self) -> Option<Parts> {
        if !self.sheet_shown() {
            return None;
        }
        let held = self.panels.review.sheet.as_ref()?;
        if self.overlay == Overlay::ReviewView {
            let layout = self.review_view_layout();
            let width = WIDE.min(layout.card[2] - 16.0);
            let x = (layout.send[0] + layout.send[2] - width).max(layout.card[0] + 8.0);
            let top = layout.send[1] + layout.send[3] + 8.0;
            let [_, _, _, height] = self.geometry().viewport;
            let region = self.review_region();
            let within = (region[1] + 4.0, height - 4.0);
            return Some(sheet::parts(held, x, width, At::Below(top), within));
        }
        let rect = self.geometry().right_panel?;
        let footer = panel_layout(rect, &self.panels).footer;
        let bottom = if footer[3] > 0.0 {
            footer[1] - 6.0
        } else {
            rect[1] + rect[3] - 8.0
        };
        Some(sheet::parts(
            held,
            rect[0] + 6.0,
            rect[2] - 12.0,
            At::Above(bottom),
            (rect[1] + 4.0, rect[1] + rect[3] - 4.0),
        ))
    }

    pub(in crate::app) fn sheet_close(&mut self) {
        // A message not yet sent is kept for its checkout.
        if let Some(held) = self.panels.review.sheet.take()
            && !held.busy
        {
            self.send_messages.retain(|(r, _)| *r != held.repo);
            if !held.message.text().trim().is_empty() {
                let message = held.message.text().to_owned();
                self.send_messages.push((held.repo, message));
            }
        }
        self.panels.review.preedit.clear();
        self.force_dirty = true;
        self.sync();
    }

    /// Chooses the agent; false, with why said, when it cannot take the comments.
    fn sheet_choose(&mut self, index: usize) -> bool {
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return false;
        };
        let Some(choice) = held.choices.get(index) else {
            return false;
        };
        if choice.disabled {
            let why = choice.detail.clone().unwrap_or_default();
            self.announce(why);
            return false;
        }
        let name = choice.label.clone();
        held.picked = Some(index);
        held.evidence_selection = None;
        held.automatic_context = None;
        held.listing = None;
        held.error = None;
        held.focus = Focus::Message;
        self.announce(format!("To: {name}"));
        true
    }

    pub(in crate::app) fn sheet_submit(&mut self) {
        // Only what still waits to be sent, and never while another send is unanswered.
        self.sheet_narrow();
        if self.panels.review.sending_here() {
            return;
        }
        // Still unknown what went: ask again; Send stays off until a listing answers.
        if self.panels.review.sheet.as_ref().is_some_and(|s| s.stale) {
            self.review_status("Checking what was sent\u{2026}");
            self.review_refresh();
            return;
        }
        let ticket = self.panels.review.next_ticket();
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return;
        };
        if held.busy || held.stale || held.ids.is_empty() {
            return;
        }
        let picked: Value = held
            .picked
            .and_then(|i| held.choices.get(i))
            .and_then(|c| serde_json::from_str(&c.value).ok())
            .unwrap_or_default();
        if picked["agent"].as_str().is_none() {
            held.focus = Focus::To;
            held.error.get_or_insert_with(|| "Choose an agent".into());
            let words = held.error.clone().unwrap_or_default();
            self.announce(words);
            self.force_dirty = true;
            return;
        }
        let repo = held.repo.clone();
        // Never a second time, even when Core is still typing a send this window gave up on.
        let mut params = json!({"path": repo, "ids": held.ids, "agent": picked["agent"],
            "unsent_only": true});
        if picked["run_id"].is_string() {
            params["run_id"] = picked["run_id"].clone();
        }
        if let Some(context) = &held.automatic_context {
            params["automatic"] = json!(context);
        }
        if !held.message.text().trim().is_empty() {
            params["message"] = json!(held.message.text());
        }
        held.busy = true;
        held.ticket = Some(ticket);
        held.error = None;
        self.panels.review.sending.retain(|s| s.repo != repo);
        self.panels.review.sending.push(Sending { ticket, repo });
        self.force_dirty = true;
        self.review_call("review.send", params, move |value| Reply::Send {
            ticket,
            value,
        });
    }

    /// Core's answer to `review.send`, for the sheet that made it.
    pub(in crate::app) fn sheet_answered(
        &mut self,
        ticket: u64,
        failure: Option<(String, String)>,
        summary: String,
    ) {
        let sending = &mut self.panels.review.sending;
        let Some(at) = sending.iter().position(|s| s.ticket == ticket) else {
            return;
        };
        let sent = sending.remove(at);
        let choose_again = failure
            .as_ref()
            .is_some_and(|(code, _)| code == "review_recipient_changed");
        if failure.is_some() && !choose_again {
            // Part of it may have been typed, and Core may still be at it.
            let after = self.panels.review.ticket;
            let unconfirmed = &mut self.panels.review.unconfirmed;
            unconfirmed.retain(|(repo, _)| *repo != sent.repo);
            unconfirmed.push((sent.repo.clone(), after));
        }
        let here = sent.repo == self.panels.review.repo;
        let own = self
            .panels
            .review
            .sheet
            .as_ref()
            .is_some_and(|s| s.ticket == Some(ticket));
        match failure {
            Some((_, message)) if own => {
                if let Some(held) = self.panels.review.sheet.as_mut() {
                    held.busy = false;
                    held.ticket = None;
                    // Part of it may have been typed: read what was sent before another try.
                    held.stale = !choose_again;
                    if choose_again {
                        held.picked = None;
                        held.evidence_selection = None;
                        held.automatic_context = None;
                        held.focus = Focus::To;
                    }
                    held.error = Some(message.clone());
                }
                self.announce(format!("Error. {message}"));
            }
            Some((_, message)) => self.failed("Comments not sent", &message),
            None => {
                if own {
                    self.panels.review.sheet = None;
                    self.panels.review.preedit.clear();
                }
                if here {
                    self.panels.review.select = None;
                    // A new round: the last undo is behind it.
                    self.panels.review.undo = None;
                    self.review_status(summary);
                }
            }
        }
        self.force_dirty = true;
        self.review_refresh();
    }

    // ------------------------------------------------------------- keys

    /// A key while the sheet is up; `take` is what the text rules make of it.
    pub(super) fn sheet_take(&mut self, take: Take, key: &WinitKey) {
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return;
        };
        let focus = held.focus;
        // Up and Down choose an agent; Return and Space open and take from the list.
        if focus == Focus::To {
            let count = held.choices.len();
            match key {
                WinitKey::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if count > 0 => {
                    let at = held.listing.or(held.picked).unwrap_or(0);
                    let to = if *key == WinitKey::Named(NamedKey::ArrowUp) {
                        at.saturating_sub(1)
                    } else if held.listing.is_some() || held.picked.is_some() {
                        (at + 1).min(count - 1)
                    } else {
                        0
                    };
                    held.listing = Some(to);
                    let words = held.choices[to].label.clone();
                    self.announce(words);
                    return;
                }
                _ => {}
            }
        }
        match take {
            Take::Close => {
                if held.listing.take().is_none() {
                    self.sheet_close();
                }
            }
            Take::Submit => {
                // An agent that was refused sends nothing to the one chosen before.
                if let Some(at) = held.listing
                    && !self.sheet_choose(at)
                {
                    return;
                }
                self.sheet_submit();
            }
            Take::Tab(back) => {
                let order = [Focus::To, Focus::Message, Focus::Cancel, Focus::Send];
                let at = order.iter().position(|f| *f == focus).unwrap_or(0);
                held.focus = order[(at + if back { 3 } else { 1 }) % 4];
                held.listing = None;
                let words = match held.focus {
                    Focus::To => format!("To: {}", held.to()),
                    Focus::Message => "Message".into(),
                    Focus::Cancel => "Cancel".into(),
                    Focus::Send => "Send".into(),
                };
                self.announce(words);
            }
            Take::Activate => match focus {
                Focus::Cancel => self.sheet_close(),
                Focus::Send => self.sheet_submit(),
                Focus::To => match held.listing {
                    Some(at) => {
                        self.sheet_choose(at);
                    }
                    None if !held.choices.is_empty() => {
                        held.listing = Some(held.picked.unwrap_or(0));
                    }
                    None => {}
                },
                Focus::Message => {}
            },
            Take::Newline => self.sheet_insert("\n"),
            Take::Type(text) => self.sheet_insert(&text),
            Take::Edit(command) => self.sheet_edit(command),
            Take::Swallow | Take::Pass => {}
        }
    }

    pub(super) fn sheet_insert(&mut self, text: &str) {
        let Some(held) = self.panels.review.sheet.as_mut().filter(|s| !s.busy) else {
            return;
        };
        if held.focus != Focus::Message {
            return;
        }
        if held.message.insert(text) {
            held.error = None;
        } else if !held.message.fits(text) {
            held.error = Some("That is more than a message can hold".into());
        }
    }

    fn sheet_layout(&self) -> Option<EditLayout> {
        let parts = self.sheet_parts()?;
        let held = self.panels.review.sheet.as_ref()?;
        Some(held.layout(parts.text[2], parts.lines, "").0)
    }

    pub(super) fn sheet_edit(&mut self, command: EditCommand) {
        match command {
            EditCommand::Paste => {
                if let Some(text) = self.clipboard_text() {
                    self.sheet_insert(&text);
                }
                return;
            }
            EditCommand::Copy | EditCommand::Cut => {
                let selected = self
                    .panels
                    .review
                    .sheet
                    .as_ref()
                    .and_then(|s| s.message.selected_text().map(str::to_owned));
                let Some(text) = selected else {
                    return;
                };
                if !self.put_clipboard(&text) || command == EditCommand::Copy {
                    return;
                }
            }
            _ => {}
        }
        let layout = self.sheet_layout();
        if let Some(held) = self.panels.review.sheet.as_mut().filter(|s| !s.busy) {
            match &layout {
                Some(layout) => held.message.apply_in(command, layout),
                None => held.message.apply(command),
            };
        }
    }

    // ------------------------------------------------------------ mouse

    /// A press while the sheet is up: inside it acts, outside closes it. Either way it is the
    /// sheet's.
    pub(super) fn sheet_press(&mut self) -> bool {
        let Some(parts) = self.sheet_parts() else {
            return false;
        };
        let pointer = self.logical_pointer();
        match sheet::hit(&parts, pointer) {
            None => self.sheet_close(),
            Some(SheetHit::Message) => {
                self.sheet_act(SheetHit::Message);
                self.sheet_point(pointer, self.modifiers.shift_key());
                self.composer_pointer.sheet_drag = true;
            }
            Some(hit) => self.sheet_act(hit),
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// One control of the sheet, pressed.
    pub(super) fn sheet_act(&mut self, hit: SheetHit) {
        match hit {
            SheetHit::Cancel => self.sheet_close(),
            SheetHit::Send => self.sheet_submit(),
            SheetHit::Agent(i) => {
                self.sheet_choose(i);
            }
            SheetHit::To => {
                if let Some(held) = self.panels.review.sheet.as_mut() {
                    held.focus = Focus::To;
                    held.listing = match held.listing {
                        None if !held.choices.is_empty() => Some(held.picked.unwrap_or(0)),
                        _ => None,
                    };
                }
            }
            SheetHit::Message => {
                if let Some(held) = self.panels.review.sheet.as_mut() {
                    held.focus = Focus::Message;
                    held.listing = None;
                }
            }
            SheetHit::Card => {}
        }
        self.force_dirty = true;
    }

    fn sheet_point(&mut self, pointer: [f32; 2], extend: bool) {
        let Some(parts) = self.sheet_parts() else {
            return;
        };
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return;
        };
        if !contains(parts.area, pointer) && !extend {
            return;
        }
        let (layout, first) = held.layout(parts.text[2], parts.lines, "");
        let y = pointer[1] - parts.text[1] + first as f32 * layout.line_height;
        let (byte, upstream) = layout.byte_at(pointer[0] - parts.text[0], y);
        held.message.point(byte, upstream, extend);
        self.force_dirty = true;
    }

    /// The wheel over a message with more lines than show scrolls it, the caret left where it
    /// is. False elsewhere and past an end.
    pub(super) fn sheet_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        let pointer = self.logical_pointer();
        let Some(parts) = self.sheet_parts().filter(|p| contains(p.area, pointer)) else {
            return false;
        };
        let travel = self.wheel_points(delta, LINE);
        let Some(held) = self.panels.review.sheet.as_ref() else {
            return false;
        };
        let (layout, first) = held.layout(parts.text[2], parts.lines, &self.panels.review.preedit);
        let most = layout.line_count().saturating_sub(parts.lines);
        if most == 0 || (travel < 0.0 && first == 0) || (travel > 0.0 && first == most) {
            self.composer_pointer.wheel = 0.0;
            return false;
        }
        self.composer_pointer.wheel += travel;
        let steps = (self.composer_pointer.wheel / LINE).trunc();
        if steps != 0.0 {
            self.composer_pointer.wheel -= steps * LINE;
            let to = (first as isize + steps as isize).clamp(0, most as isize);
            held.window.set(to as usize);
            held.browsing.set(Some(held.place_of_caret()));
            self.force_dirty = true;
            self.sync();
        }
        true
    }

    pub(super) fn sheet_drag(&mut self) -> bool {
        if !self.composer_pointer.sheet_drag {
            return false;
        }
        self.sheet_point(self.logical_pointer(), true);
        self.sync();
        true
    }
}

/// The agent the sheet may choose itself: the run these comments were last sent to, while it is
/// that run and can take them; else the only agent still running in this checkout, when it can.
/// While the last one is alive but busy with an approval, nobody is chosen for the person.
fn picked(comments: &[Comment], rows: &[AgentRow]) -> Option<usize> {
    let last = comments
        .iter()
        .filter_map(|c| c.sent.as_ref().map(|(agent, at)| (*at, agent, &c.sent_run)))
        .max_by_key(|(at, ..)| *at);
    if let Some((_, agent, run)) = last
        && !run.is_empty()
        && let Some(at) = rows.iter().position(|row| {
            let value: Value = serde_json::from_str(&row.choice.value).unwrap_or_default();
            !row.exited && value["agent"] == agent.as_str() && value["run_id"] == run.as_str()
        })
    {
        return (!rows[at].choice.disabled).then_some(at);
    }
    let mut here = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.here && !row.exited);
    match (here.next(), here.next()) {
        (Some((at, row)), None) if !row.choice.disabled => Some(at),
        _ => None,
    }
}
