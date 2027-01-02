//! The waiting messages of the focused agent as a screen reader meets them: a group named with
//! why they wait, and for each message Edit, Send Now and Remove as buttons with the same press
//! action as the mouse; Undo after a removal; and the count that opens the list.

use super::waiting::{Button, MOST};
use super::waiting_draw::{Extra, content};
use super::*;

pub(super) const A11Y_WAITING: u64 = 0x7804_0000;
const OPEN: u64 = 1;
const UNDO: u64 = 2;
const NEXT: u64 = 4;
const FIRST: u64 = 8;

pub(super) fn owns(id: u64) -> bool {
    (A11Y_WAITING..A11Y_WAITING + 0x100).contains(&id)
}

/// What the tree shows for the focused pane.
pub(super) struct Shown {
    pub pane: String,
    pub label: String,
    pub rows: Vec<(u64, String, bool)>,
}

pub(super) fn shown(app: &App) -> Option<Shown> {
    let pane = app.focused.clone();
    let content = content(app, &pane)?;
    let next = app
        .waiting
        .lists
        .get(&content.agent)
        .and_then(|q| q.next.clone())
        .filter(|_| {
            app.waiting
                .placed
                .get(&pane)
                .is_some_and(|p| p.next.is_some())
        });
    let listed = !(content.items.is_empty() && content.extra.is_none());
    if !listed && next.is_none() {
        return None;
    }
    let mut rows = Vec::new();
    if listed {
        rows.push((
            A11Y_WAITING + OPEN,
            format!("Waiting messages, {}. Opens the list", content.items.len()),
            false,
        ));
    }
    if let Some(card) = &next {
        // The card on the pane: what comes next, what it waits for, and Start Now.
        rows.push((
            A11Y_WAITING + NEXT,
            format!(
                "{}. Starts by itself when {} is done. Start Now, button",
                card.headline(),
                card.waits_for.join(", ")
            ),
            false,
        ));
    }
    for (i, msg) in content.items.iter().take(MOST).enumerate() {
        let n = i + 1;
        let said = panels::plain(&msg.text, 200);
        let said = if msg.maybe_sent {
            format!("may have been sent. {said}")
        } else {
            said
        };
        for (b, button) in Button::ALL.iter().enumerate() {
            let label = match button {
                Button::Edit if msg.unsent => format!("Edit message {n}, not sent: {said}"),
                Button::Edit => format!("Edit message {n}: {said}"),
                Button::SendNow
                    if app
                        .waiting
                        .sending
                        .iter()
                        .any(|(a, _, id)| *a == content.agent && *id == msg.id) =>
                {
                    format!("Send Now, message {n}, sending")
                }
                Button::SendNow => match content.why.refuses() {
                    Some(why) => format!("Send Now, message {n}, not available now. {why}"),
                    None => format!("Send Now, message {n}: {said}"),
                },
                Button::Remove => format!("Remove message {n}: {said}"),
            };
            rows.push((A11Y_WAITING + FIRST + (i * 3 + b) as u64, label, false));
        }
    }
    match &content.extra {
        Some(Extra::Undo) => rows.push((
            A11Y_WAITING + UNDO,
            "Message removed. Undo puts it back".to_owned(),
            false,
        )),
        Some(Extra::Note(text)) => rows.push((A11Y_WAITING + 3, text.clone(), false)),
        None => {}
    }
    Some(Shown {
        pane,
        label: format!(
            "Messages waiting for {}. {}",
            panels::plain(&content.agent, 48),
            if content.items.is_empty() && listed {
                "None left".to_owned()
            } else if content.items.is_empty() {
                "Its next task waits".to_owned()
            } else {
                super::waiting::title_of(content.why, &content.items).to_owned()
            }
        ),
        rows,
    })
}

impl App {
    /// A press on one of the nodes. True when the node was one of them.
    pub(super) fn waiting_a11y_click(&mut self, node: accesskit::NodeId) -> bool {
        if !owns(node.0) {
            return false;
        }
        let Some(pane) = self.waiting.a11y.as_ref().map(|s| s.pane.clone()) else {
            return true;
        };
        match node.0 - A11Y_WAITING {
            OPEN => {
                self.open_waiting_list();
                return true;
            }
            UNDO => self.waiting_undo(),
            NEXT => self.next_start_now(&pane),
            n if n >= FIRST => {
                let at = (n - FIRST) as usize;
                self.waiting_act(&pane, at / 3, Button::ALL[at % 3]);
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
        true
    }
}
