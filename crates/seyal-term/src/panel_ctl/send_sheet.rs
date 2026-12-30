//! The Send sheet: opened with what `agent.list` answered, driven by keys and the pointer, and
//! sent with `review.send`. The agent is chosen for the person only when it cannot be mistaken.

use super::composer::Take;
use super::*;
use crate::app::panels::review_sheet::{self as sheet, At, Focus, Parts, SendSheet, SheetHit};
use crate::app::panels::{Comment, panel_layout};
use crate::app::review_flow::{Reply, agent_rows};
use crate::app::scene::contains;
use crate::app::text_edit::{EditCommand, EditLayout};

/// The sheet's width in the wide view.
const WIDE: f32 = 360.0;

impl App {
    /// Opens the sheet with every open, anchored, unsent comment.
    pub(in crate::app) fn open_send_sheet(&mut self, agents: &Value) {
        let ids: Vec<u64> = self
            .panels
            .review
            .comments
            .iter()
            .filter(|c| c.sendable())
            .map(|c| c.id)
            .collect();
        if ids.is_empty() {
            self.review_status("Nothing new to send");
            return;
        }
        let rows = agent_rows(agents, &self.panels.review.repo);
        let picked = picked(&self.panels.review.comments, &rows);
        let mut sheet = SendSheet::new(ids, rows, picked);
        // The box keeps its text; the keys are the sheet's now.
        if let Some(composer) = self.panels.review.composer.as_mut() {
            composer.focused = false;
        }
        let words = format!("{}. To: {}", sheet.title(), sheet.to());
        sheet.listing = None;
        self.panels.review.sheet = Some(sheet);
        self.panels.review.status = None;
        self.announce(words);
        self.force_dirty = true;
        self.sync();
    }

    /// The sheet is on screen.
    pub(in crate::app) fn sheet_shown(&self) -> bool {
        if self.panels.review.sheet.is_none() {
            return false;
        }
        if self.overlay == Overlay::ReviewView {
            return self.panels.review_bound();
        }
        self.overlay == Overlay::None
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
            return Some(sheet::parts(held, x, width, At::Below(top)));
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
        ))
    }

    pub(in crate::app) fn sheet_close(&mut self) {
        self.panels.review.sheet = None;
        self.panels.review.preedit.clear();
        self.force_dirty = true;
        self.sync();
    }

    fn sheet_choose(&mut self, index: usize) {
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return;
        };
        let Some(choice) = held.choices.get(index) else {
            return;
        };
        if choice.disabled {
            let why = choice.detail.clone().unwrap_or_default();
            self.announce(why);
            return;
        }
        let name = choice.label.clone();
        held.picked = Some(index);
        held.listing = None;
        held.error = None;
        held.focus = Focus::Message;
        self.announce(format!("To: {name}"));
    }

    pub(in crate::app) fn sheet_submit(&mut self) {
        let repo = self.panels.review.repo.clone();
        let Some(held) = self.panels.review.sheet.as_mut() else {
            return;
        };
        if held.busy {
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
        let mut params = json!({"path": repo, "ids": held.ids, "agent": picked["agent"]});
        if picked["run_id"].is_string() {
            params["run_id"] = picked["run_id"].clone();
        }
        if !held.message.text().trim().is_empty() {
            params["message"] = json!(held.message.text());
        }
        held.busy = true;
        held.error = None;
        let ticket = self.panels.review.next_ticket();
        self.panels.review.form_ticket = ticket;
        self.force_dirty = true;
        self.review_call("review.send", params, move |value| Reply::Send {
            ticket,
            repo,
            value,
        });
    }

    /// Core's answer to `review.send`.
    pub(in crate::app) fn sheet_answered(
        &mut self,
        ticket: u64,
        repo: &str,
        failure: Option<String>,
        summary: String,
    ) {
        let current = ticket == self.panels.review.form_ticket && repo == self.panels.review.repo;
        match (current, self.panels.review.sheet.as_mut(), failure) {
            (true, Some(held), Some(message)) => {
                held.busy = false;
                held.error = Some(message.clone());
                self.announce(format!("Error. {message}"));
            }
            (true, _, None) => {
                self.sheet_close();
                self.panels.review.select = None;
                // A new round: the last undo is behind it.
                self.panels.review.undo = None;
                self.review_status(summary);
            }
            (_, _, Some(message)) => self.failed("Comments not sent", &message),
            _ => {}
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
                if let Some(at) = held.listing {
                    self.sheet_choose(at);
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
                    Some(at) => self.sheet_choose(at),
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
        Some(held.layout(parts.text[2], "").0)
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
            SheetHit::Agent(i) => self.sheet_choose(i),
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
        let (layout, first) = held.layout(parts.text[2], "");
        let y = pointer[1] - parts.text[1] + first as f32 * layout.line_height;
        let (byte, upstream) = layout.byte_at(pointer[0] - parts.text[0], y);
        held.message.point(byte, upstream, extend);
        self.force_dirty = true;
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
/// still the same one, or the only agent in this checkout that can take them.
fn picked(comments: &[Comment], rows: &[(bool, crate::app::form::Choice)]) -> Option<usize> {
    let last = comments
        .iter()
        .filter_map(|c| c.sent.as_ref().map(|(agent, at)| (*at, agent, &c.sent_run)))
        .max_by_key(|(at, ..)| *at);
    if let Some((_, agent, run)) = last
        && !run.is_empty()
        && let Some(at) = rows.iter().position(|(_, choice)| {
            let value: Value = serde_json::from_str(&choice.value).unwrap_or_default();
            !choice.disabled && value["agent"] == agent.as_str() && value["run_id"] == run.as_str()
        })
    {
        return Some(at);
    }
    let mut here = rows
        .iter()
        .enumerate()
        .filter(|(_, (here, choice))| *here && !choice.disabled);
    match (here.next(), here.next()) {
        (Some((at, _)), None) => Some(at),
        _ => None,
    }
}
