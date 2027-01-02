//! Messages that wait for an agent (D13): what the window knows about them, how it learns it, and
//! what Edit, Send Now, Remove and Undo do. Everything goes through Core's typed actions
//! `agent.queue_messages`, `agent.queue_edit`, `agent.queue_remove` and `agent.queue_send_now`;
//! the window keeps only the last list it was told, and never reaches Core while it draws.
//!
//! A list is read on a worker (`window-waiting`) when an agent's pane is first seen (a window
//! that restarts reads the same messages again) and after an event that can change it
//! (`agent.queue_changed`, `agent.reply_delivered`, a change of the agent's state). The reply
//! wakes the window; nothing is polled and an idle window draws no frames.

use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Messages the strip lists; the rest are "and N more".
pub(super) const SHOWN: usize = 2;
/// Messages the popover lists.
pub(super) const MOST: usize = 8;

/// What the agent is doing, which decides what the waiting messages say and whether Send Now can
/// work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    Working,
    Asks,
    Idle,
    Ended,
    Failed,
    Unknown,
}

impl Why {
    fn parse(word: &str) -> Self {
        match word {
            "working" => Why::Working,
            "asks" => Why::Asks,
            "idle" => Why::Idle,
            "ended" => Why::Ended,
            "failed" => Why::Failed,
            _ => Why::Unknown,
        }
    }

    /// The line above the messages.
    pub(super) fn title(self) -> &'static str {
        match self {
            Why::Working => "Sent when this agent is done",
            Why::Idle => "Sent in a moment, this agent is free",
            Why::Asks => "This agent asks you a question. Your messages wait here",
            Why::Ended => "This agent has ended. Your messages stay here and are not sent",
            Why::Failed => "This agent failed. Your messages stay here and are not sent",
            Why::Unknown => "Seyal cannot tell what this agent does. Your messages wait here",
        }
    }

    /// Why Send Now cannot work now: nothing is typed into a question, an approval or an ended
    /// agent. Core refuses it too; this is only what the button says.
    pub(super) fn refuses(self) -> Option<&'static str> {
        match self {
            Why::Asks => Some("The agent asks a question, nothing is typed into it"),
            Why::Ended => Some("The agent has ended"),
            Why::Failed => Some("The agent failed"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Msg {
    pub id: u64,
    pub text: String,
    /// Not sent (a restart, or the agent went away): nothing types it by itself.
    pub unsent: bool,
    /// It was being typed when Seyal stopped, so the agent may have it already.
    pub maybe_sent: bool,
}

/// The line above the messages: the agent's own state, unless some messages were not sent.
pub(super) fn title_of(why: Why, items: &[Msg]) -> &'static str {
    if items.iter().any(|m| m.unsent) {
        "Not sent. Seyal stopped, so these wait for you"
    } else {
        why.title()
    }
}

/// The messages of one agent, as Core last listed them: those still waiting, in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Queue {
    /// The agent's session when Core listed them: message numbers belong to it.
    pub session: String,
    pub why: Why,
    pub items: Vec<Msg>,
    /// The task this agent waits to start: what comes next and what it waits for (D1).
    pub next: Option<panels::failed_task::FailedTask>,
}

impl Queue {
    pub(super) fn parse(v: &Value) -> Option<Self> {
        let items = v["items"]
            .as_array()?
            .iter()
            .filter(|i| {
                matches!(
                    i["status"].as_str(),
                    Some("queued" | "sending" | "dropped" | "unsent")
                )
            })
            // A message whose text is not ours to read is not shown.
            .filter_map(|i| {
                Some(Msg {
                    id: i["id"].as_u64()?,
                    text: i["text"].as_str().map(|t| panels::plain(t, 4096))?,
                    unsent: i["status"] == "unsent",
                    maybe_sent: i["maybe_sent"] == true,
                })
            })
            .collect();
        Some(Self {
            session: v["session"].as_str()?.to_owned(),
            why: Why::parse(v["agent_state"].as_str().unwrap_or("")),
            items,
            next: None,
        })
    }
}

/// The message a person just removed, which can be taken back.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Undo {
    pub agent: String,
    pub session: String,
    pub id: u64,
}

/// The open list (the same rows as the strip, as a popover), and the row and button the keys are on.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Popover {
    pub pane: String,
    pub row: usize,
    pub button: Button,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Button {
    Edit,
    SendNow,
    Remove,
}

impl Button {
    pub(super) const ALL: [Button; 3] = [Button::Edit, Button::SendNow, Button::Remove];
    pub(super) fn label(self) -> &'static str {
        match self {
            Button::Edit => "Edit",
            Button::SendNow => "Send Now",
            Button::Remove => "Remove",
        }
    }
}

/// What a waiting message is being edited as: the card's own state.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Edit {
    pub agent: String,
    pub session: String,
    pub id: u64,
}

/// A message that was not sent, for an agent that is gone.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Gone {
    pub agent: String,
    pub id: u64,
    pub text: String,
    pub queued_ms: u64,
    pub maybe_sent: bool,
}

struct Reply {
    /// The messages not sent for agents that are gone, and whether to say so (first time).
    gone: Option<(Option<Vec<Gone>>, usize)>,
    agent: String,
    /// `None` when Core could not list them (the agent is gone).
    queue: Option<Queue>,
    /// The answer to a Send Now: the message and Core's refusal in words, if it refused.
    sent: Option<(String, u64, Result<(), String>)>,
    /// How many lists had been asked for when this one was (0 for an answer to a Send Now).
    ask: u64,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) lists: HashMap<String, Queue>,
    pub(super) known: HashSet<String>,
    pub(super) stale: HashSet<String>,
    pub(super) asking: HashSet<String>,
    /// The waiting task the pane said each agent had when its list was last asked for: a
    /// different one now (a task given or started meanwhile) makes the list stale.
    seen_task: HashMap<String, Option<String>>,
    worker: Option<dispatch::Dispatch>,
    /// Send Now runs here: a slow refusal never holds up the list or the window.
    sender: Option<dispatch::Dispatch>,
    /// Messages being sent now (agent, session, id): shown as "Sending…", pressed once.
    pub(super) sending: HashSet<(String, String, u64)>,
    /// Not sent, for agents that are gone (the notification centre lists them).
    pub(super) gone: Vec<Gone>,
    gone_asked: bool,
    /// A capture pinned synthetic rows: what Core says is not read over them.
    scene_hold: bool,
    /// Core answered the read of the messages not sent at least once (captures wait for it).
    gone_read: bool,
    gone_stale: bool,
    /// Messages this window removed or sent (session, id): an answer that was already on its way
    /// when it did so does not bring them back.
    hidden: HashMap<(String, u64), u64>,
    /// Lists asked for so far: an answer to an ask made before a removal is old news.
    pub(super) asks: u64,
    inbox: Arc<Mutex<Vec<Reply>>>,
    pub(super) undo: Option<Undo>,
    /// Core's words for a refusal, shown in the strip until something changes.
    pub(super) note: Option<(String, String)>,
    pub(super) popover: Option<Popover>,
    /// Where each agent pane's list is drawn this frame.
    pub(super) placed: HashMap<String, super::waiting_draw::Place>,
    /// What the accessibility tree says now.
    pub(super) a11y: Option<super::waiting_a11y::Shown>,
    pub(super) hover: Option<super::waiting_draw::Hit>,
}

#[cfg(test)]
thread_local! {
    /// Lists this thread asked Core for itself (the window thread must make none while drawing).
    pub(super) static OWN_CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn list_from_core(
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
    agent: &str,
    waiting_task: Option<&str>,
) -> Option<Queue> {
    #[cfg(test)]
    OWN_CALLS.with(|n| n.set(n.get() + 1));
    let mut queue = Queue::parse(&call("agent.queue_messages", json!({"agent": agent})).ok()?)?;
    queue.next = waiting_task
        .and_then(|task| {
            let row = call("agent.delegation", json!({"task": task})).ok()?;
            panels::failed_task::parse(task, &row)
        })
        .filter(|card| card.waiting);
    Some(queue)
}

fn read_gone(call: impl FnOnce(&str, Value) -> backend::CallResult) -> Option<(Vec<Gone>, usize)> {
    let done = call("agent.queue_messages", json!({})).ok()?;
    let fresh = done["new"].as_u64().unwrap_or(0) as usize;
    Some((
        done["items"]
            .as_array()?
            .iter()
            .filter(|i| i["status"] == "unsent")
            .filter_map(|i| {
                Some(Gone {
                    agent: panels::plain(i["agent"].as_str()?, 48),
                    id: i["id"].as_u64()?,
                    text: panels::plain(i["text"].as_str()?, 4096),
                    queued_ms: i["queued_ms"].as_u64().unwrap_or(0),
                    maybe_sent: i["maybe_sent"] == true,
                })
            })
            .collect(),
        fresh,
    ))
}

/// Core's refusal in words for a person.
fn refusal(e: &seyal_protocol::ErrorBody) -> String {
    match e.code.as_str() {
        "agent_replaced" => "That agent was replaced, so nothing was changed".into(),
        "not_found" => "That message is gone".into(),
        "denied" => "That message was queued by someone else".into(),
        _ => panels::plain(&e.message, 160),
    }
}

impl App {
    /// Where the count of waiting messages starts in a pane's header (none when the strip shows
    /// them), so the header's words stop short of it.
    pub(crate) fn waiting_chip_left(&self, pane: &str) -> Option<f32> {
        super::waiting_draw::chip_left(self, pane)
    }

    /// The agent whose pane this is.
    pub(super) fn waiting_agent(&self, pane: &str) -> Option<String> {
        self.panels
            .pane_metadata(pane)
            .and_then(|row| row.agent.as_ref().map(|a| a.name.clone()))
    }

    /// The pane an agent's messages are shown on: the focused one when it is that agent's.
    #[cfg(test)]
    pub(super) fn waiting_pane_of(&self, agent: &str) -> Option<String> {
        self.views
            .iter()
            .filter(|v| self.waiting_agent(&v.pane).as_deref() == Some(agent))
            .max_by_key(|v| v.pane == self.focused)
            .map(|v| v.pane.clone())
    }

    /// The messages waiting on `pane`, when it is an agent's.
    pub(super) fn waiting_queue(&self, pane: &str) -> Option<(String, &Queue)> {
        let agent = self.waiting_agent(pane)?;
        let queue = self.waiting.lists.get(&agent)?;
        Some((agent, queue))
    }

    /// An event that can change what waits for an agent: its list is read again at the next frame.
    pub(super) fn waiting_events(&mut self, events: &Value) {
        let mut any = false;
        for event in events.as_array().into_iter().flatten() {
            // Events were missed: whatever waits is read again.
            if event["kind"] == backend::GAP_KIND {
                self.waiting.gone_stale = true;
                let known: Vec<String> = self.waiting.known.iter().cloned().collect();
                self.waiting.stale.extend(known);
                any = true;
                continue;
            }
            if event["kind"] == "agent.queue_changed" {
                self.waiting.gone_stale = true;
                any = true;
            }
            // A run changed while a card waits: it may be the task the card is about.
            if event["kind"] == "run.updated" {
                let carded: Vec<String> = self
                    .waiting
                    .lists
                    .iter()
                    .filter(|(_, q)| q.next.is_some())
                    .map(|(a, _)| a.clone())
                    .collect();
                any |= !carded.is_empty();
                self.waiting.stale.extend(carded);
                continue;
            }
            // A task is given "to" an agent; the other events name it as `agent`.
            let (Some(kind), Some(agent)) = (
                event["kind"].as_str(),
                event["data"]["agent"]
                    .as_str()
                    .or_else(|| event["data"]["to"].as_str()),
            ) else {
                continue;
            };
            let known = self.waiting.lists.get(agent);
            let changes = match kind {
                "agent.queue_changed" | "agent.reply_delivered" => true,
                // It changes why messages wait and what the agent waits for (the card).
                "agent.state" => known.is_some(),
                other => other.starts_with("agent.") && known.is_some(),
            };
            if changes {
                self.waiting.stale.insert(agent.to_owned());
                any = true;
            }
        }
        if any {
            self.force_dirty = true;
        }
    }

    /// Once per frame, before anything is drawn: takes in the worker's answers, asks for the
    /// lists of agent panes not read yet or changed since, and works out where each list goes.
    pub(super) fn waiting_frame(&mut self, geometry: &super::scene::Geometry) {
        self.waiting_take_replies();
        let panes: Vec<(String, String)> = self
            .views
            .iter()
            .map(|v| (v.pane.clone(), v.session.clone()))
            .collect();
        let agents: Vec<String> = panes
            .iter()
            .filter_map(|(pane, _)| self.waiting_agent(pane))
            .collect();
        for agent in &agents {
            // A task given to it or started for it since the list was read (the pane's own
            // row changes whatever the events said).
            if self.waiting.known.contains(agent)
                && self.waiting.seen_task.get(agent) != Some(&self.waiting_task_of(agent))
            {
                self.waiting.stale.insert(agent.clone());
            }
            let fresh = !self.waiting.known.contains(agent);
            if (fresh || self.waiting.stale.contains(agent)) && !self.waiting.asking.contains(agent)
            {
                self.waiting_ask(agent);
            }
        }
        if !self.waiting.gone_asked || self.waiting.gone_stale {
            self.waiting_ask_gone();
        }
        // An agent that is no longer in a pane leaves nothing behind.
        self.waiting.lists.retain(|a, _| agents.contains(a));
        self.waiting.known.retain(|a| agents.contains(a));
        let placed = super::waiting_draw::place_all(self, geometry);
        if placed != self.waiting.placed {
            self.waiting.placed = placed;
            self.force_dirty = true;
        }
        // The agent left its pane (it ended to its shell): the list is gone and takes no key.
        if let Some(p) = &self.waiting.popover
            && !self.waiting.placed.contains_key(&p.pane)
        {
            self.waiting.popover = None;
        }
    }

    /// Reads the messages not sent for agents that are gone, and says so once: the first time a
    /// newest message is seen, and never again at the next start (Core keeps that in `waiting.json`).
    fn waiting_ask_gone(&mut self) {
        self.waiting.gone_stale = false;
        self.waiting.gone_asked = true;
        let state = &mut self.waiting;
        if state.worker.is_none() {
            state.worker = dispatch::Dispatch::start(self.rt.clone(), "window-waiting");
        }
        let inbox = state.inbox.clone();
        let proxy = self.proxy.clone();
        let submitted = state.worker.as_ref().is_some_and(|w| {
            w.submit(move |worker| {
                // Core counts the messages that are new to a person (`new`) and keeps, in its own
                // file, how far they were told: once, never by a one-time notice name.
                let (gone, fresh) = match read_gone(|m, p| worker.call(m, p)) {
                    Some((rows, fresh)) => (Some(rows), fresh),
                    None => (None, 0),
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Reply {
                        gone: Some((gone, fresh)),
                        agent: String::new(),
                        queue: None,
                        sent: None,
                        ask: 0,
                    });
                }
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::WaitingReady);
                }
            })
        });
        if !submitted {
            self.waiting.gone_asked = false;
        }
    }

    pub(super) fn waiting_gone_store(&mut self, gone: Vec<Gone>, fresh: usize) {
        if fresh > 0 {
            self.confirm(format!(
                "{fresh} {} not sent. Find {} in the notification centre",
                if fresh == 1 {
                    "message was"
                } else {
                    "messages were"
                },
                if fresh == 1 { "it" } else { "them" }
            ));
        }
        if self.waiting.gone != gone {
            self.waiting.gone = gone;
            self.force_dirty = true;
        }
    }

    /// The task an agent's pane says it still waits to start, when it says so.
    fn waiting_task_of(&self, agent: &str) -> Option<String> {
        self.views.iter().find_map(|view| {
            let chip = self.panels.pane_metadata(&view.pane)?.agent.as_ref()?;
            (chip.name == agent
                && chip
                    .task_status
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with("waiting")))
            .then(|| chip.task_id.clone())
            .flatten()
        })
    }

    fn waiting_ask(&mut self, agent: &str) {
        let waiting_task = self.waiting_task_of(agent);
        self.waiting
            .seen_task
            .insert(agent.to_owned(), waiting_task.clone());
        self.waiting.known.insert(agent.to_owned());
        self.waiting.stale.remove(agent);
        let state = &mut self.waiting;
        if state.worker.is_none() {
            state.worker = dispatch::Dispatch::start(self.rt.clone(), "window-waiting");
        }
        let inbox = state.inbox.clone();
        let proxy = self.proxy.clone();
        let name = agent.to_owned();
        state.asks += 1;
        let ask = state.asks;
        let sent = state.worker.as_ref().is_some_and(|w| {
            w.submit(move |worker| {
                let queue =
                    list_from_core(|m, p| worker.call(m, p), &name, waiting_task.as_deref());
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Reply {
                        gone: None,
                        agent: name,
                        queue,
                        sent: None,
                        ask,
                    });
                }
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::WaitingReady);
                }
            })
        });
        if sent {
            state.asking.insert(agent.to_owned());
        } else {
            // The worker could not take it. Never ask Core from here (this runs while drawing):
            // it is asked again at the next frame an event wakes.
            state.known.remove(agent);
            state.stale.insert(agent.to_owned());
        }
    }

    pub(super) fn waiting_store(&mut self, agent: &str, queue: Option<Queue>, ask: u64) {
        if self.waiting.scene_hold {
            return;
        }
        match queue {
            Some(mut queue) => {
                // Only an answer to a list asked for before the removal can be stale. A later
                // one is what Core says now: a message another client put back is shown again.
                let hidden = &mut self.waiting.hidden;
                hidden.retain(|_, at| ask <= *at);
                queue
                    .items
                    .retain(|m| !hidden.contains_key(&(queue.session.clone(), m.id)));
                if self.waiting.lists.get(agent) != Some(&queue) {
                    // Something changed under the person's hands: an old refusal is not news.
                    if self.waiting.note.as_ref().is_some_and(|(a, _)| a == agent)
                        && self
                            .waiting
                            .lists
                            .get(agent)
                            .is_some_and(|old| old.why != queue.why)
                    {
                        self.waiting.note = None;
                    }
                    self.waiting.lists.insert(agent.to_owned(), queue);
                }
            }
            None => {
                self.waiting.lists.remove(agent);
            }
        }
        if self.waiting.undo.as_ref().is_some_and(|u| u.agent == agent)
            && self
                .waiting
                .lists
                .get(agent)
                .is_none_or(|q| Some(&q.session) != self.waiting.undo.as_ref().map(|u| &u.session))
        {
            // The agent was replaced or ended: there is nothing to take back.
            self.waiting.undo = None;
        }
        self.force_dirty = true;
    }

    /// A button of a message that was not sent, in the notification centre.
    pub(in crate::app) fn unsent_act(&mut self, row: &Value, act: panels::Act) {
        let (Some(agent), Some(id)) = (row["agent"].as_str(), row["message_id"].as_u64()) else {
            return;
        };
        let Some(msg) = self
            .waiting
            .gone
            .iter()
            .find(|g| g.agent == agent && g.id == id)
            .cloned()
        else {
            return;
        };
        match act {
            panels::Act::CopyText => {
                if self.copy_text(
                    &mut crate::clipboard::RealClipboard,
                    "The message",
                    &msg.text,
                ) {
                    self.confirm("Copied");
                }
            }
            panels::Act::SendText => {
                self.set_overlay(Overlay::None);
                self.give_unsent(&msg.agent, msg.id, &msg.text);
            }
            _ => match self
                .rt
                .call("agent.queue_remove", json!({"agent": agent, "id": id}))
            {
                Ok(_) => {
                    self.waiting
                        .gone
                        .retain(|g| !(g.agent == agent && g.id == id));
                    self.announce("Message removed".to_owned());
                    self.read_inbox();
                }
                Err(e) => self.failed("Couldn\u{2019}t remove it", refusal(&e)),
            },
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Takes the worker's answers into what the window draws from.
    pub(super) fn waiting_take_replies(&mut self) {
        let replies: Vec<Reply> = self
            .waiting
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for reply in replies {
            if let Some((gone, fresh)) = reply.gone {
                self.waiting.gone_asked = true;
                self.waiting.gone_read = true;
                if let Some(gone) = gone {
                    self.waiting_gone_store(gone, fresh);
                }
                continue;
            }
            if let Some((session, id, result)) = reply.sent {
                self.waiting_sent(&reply.agent, &session, id, result);
                continue;
            }
            self.waiting.asking.remove(&reply.agent);
            self.waiting_store(&reply.agent, reply.queue, reply.ask);
        }
    }

    /// Waits (briefly) until every visible agent pane's list has been read. For tests and scripted
    /// captures, never the window.
    pub(super) fn settle_waiting(&mut self, geometry: &super::scene::Geometry) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            self.waiting_frame(geometry);
            if self.waiting.asking.is_empty()
                && self.waiting.stale.is_empty()
                && self.waiting.gone_read
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    /// For a scripted capture: every visible agent's list is read again and waited for.
    pub(super) fn settle_waiting_for_capture(&mut self) {
        let known: Vec<String> = self.waiting.known.iter().cloned().collect();
        self.waiting.stale.extend(known);
        let geometry = self.geometry();
        self.settle_waiting(&geometry);
    }

    /// A capture step `{"waiting": {"open": true, "remove": 0, "edit": 0}}` on the focused pane.
    pub(super) fn waiting_scene(&mut self, v: &Value) {
        // Only opening the list: what an earlier step set up stays as it is.
        if v["open"] != true || v["remove"].is_u64() || v["edit"].is_u64() {
            self.settle_waiting_for_capture();
        }
        let pane = self.focused.clone();
        // Capture only: synthetic "not sent" state, drawn as Core's would be.
        if let Some(rows) = v["unsent"].as_array()
            && let Some(agent) = self.waiting_agent(&pane)
        {
            self.waiting.scene_hold = true;
            let session = self
                .waiting
                .lists
                .get(&agent)
                .map(|q| q.session.clone())
                .unwrap_or_default();
            self.waiting.lists.insert(
                agent,
                Queue {
                    session,
                    why: Why::Working,
                    next: None,
                    items: rows
                        .iter()
                        .enumerate()
                        .map(|(i, r)| Msg {
                            id: (1 << 40) + i as u64,
                            text: r["text"].as_str().unwrap_or("").to_owned(),
                            unsent: true,
                            maybe_sent: r["maybe_sent"] == true,
                        })
                        .collect(),
                },
            );
        }
        if let Some(rows) = v["gone"].as_array() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            self.waiting.gone = rows
                .iter()
                .enumerate()
                .map(|(i, r)| Gone {
                    agent: r["agent"].as_str().unwrap_or("agent").to_owned(),
                    id: (1 << 40) + 100 + i as u64,
                    text: r["text"].as_str().unwrap_or("").to_owned(),
                    queued_ms: now.saturating_sub(r["ago_ms"].as_u64().unwrap_or(0)),
                    maybe_sent: r["maybe_sent"] == true,
                })
                .collect();
        }
        if let Some(i) = v["remove"].as_u64() {
            self.waiting_act(&pane, i as usize, Button::Remove);
        }
        if let Some(i) = v["edit"].as_u64() {
            self.waiting_act(&pane, i as usize, Button::Edit);
        }
        if v["open"] == true {
            self.open_waiting_list();
        }
    }

    // ------------------------------------------------------------------------------ actions

    fn waiting_message(&self, pane: &str, index: usize) -> Option<(String, Queue, Msg)> {
        let (agent, queue) = self.waiting_queue(pane)?;
        let msg = queue.items.get(index)?.clone();
        Some((agent, queue.clone(), msg))
    }

    fn waiting_refused(&mut self, agent: &str, text: String) {
        self.waiting.note = Some((agent.to_owned(), text));
        self.waiting.stale.insert(agent.to_owned());
        self.force_dirty = true;
    }

    /// One of the three buttons on the message at `index` of `pane`.
    pub(super) fn waiting_act(&mut self, pane: &str, index: usize, button: Button) {
        let Some((agent, queue, msg)) = self.waiting_message(pane, index) else {
            return;
        };
        self.waiting.note = None;
        self.waiting.undo = None;
        match button {
            Button::Edit => self.waiting_open_edit(&agent, &queue, &msg),
            Button::SendNow => self.waiting_send(&agent, &queue.session, msg.id),
            Button::Remove => {
                let removed = self.rt.call(
                    "agent.queue_remove",
                    json!({"agent": agent, "id": msg.id, "session": queue.session}),
                );
                match removed {
                    Ok(done) => {
                        self.waiting_take_out(&agent, msg.id);
                        // A message that was not sent is erased at once: nothing to take back.
                        if done["undo"].is_null() {
                            self.announce("Message removed".to_owned());
                        } else {
                            self.waiting.undo = Some(Undo {
                                agent: agent.clone(),
                                session: queue.session,
                                id: msg.id,
                            });
                            self.announce("Message removed. Undo is available".to_owned());
                        }
                    }
                    Err(e) => self.waiting_refused(&agent, refusal(&e)),
                }
            }
        }
        self.waiting_after_action(pane);
    }

    /// Send Now on the action worker: the row says "Sending…" and takes no second press.
    fn waiting_send(&mut self, agent: &str, session: &str, id: u64) {
        if !self
            .waiting
            .sending
            .insert((agent.to_owned(), session.to_owned(), id))
        {
            return;
        }
        if self.waiting.sender.is_none() {
            self.waiting.sender = dispatch::Dispatch::start(self.rt.clone(), "window-waiting-send");
        }
        let inbox = self.waiting.inbox.clone();
        let proxy = self.proxy.clone();
        let params = json!({"agent": agent, "id": id, "session": session});
        let name = agent.to_owned();
        let session_of = session.to_owned();
        let sent = self.waiting.sender.as_ref().is_some_and(|w| {
            w.submit(move |worker| {
                let result = worker
                    .call("agent.queue_send_now", params)
                    .map(|_| ())
                    .map_err(|e| refusal(&e));
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Reply {
                        gone: None,
                        agent: name,
                        queue: None,
                        sent: Some((session_of, id, result)),
                        ask: 0,
                    });
                }
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::WaitingReady);
                }
            })
        });
        if !sent {
            self.waiting
                .sending
                .remove(&(agent.to_owned(), session.to_owned(), id));
            self.waiting_refused(agent, "Could not send it now. Try again".into());
        }
        self.force_dirty = true;
    }

    /// Core's answer to a Send Now.
    fn waiting_sent(&mut self, agent: &str, session: &str, id: u64, result: Result<(), String>) {
        self.waiting
            .sending
            .remove(&(agent.to_owned(), session.to_owned(), id));
        match result {
            Ok(()) => {
                self.waiting_take_out(agent, id);
                self.announce(format!("Sent to {}", panels::plain(agent, 48)));
            }
            Err(why) => {
                self.announce(why.clone());
                self.waiting_refused(agent, why);
            }
        }
        self.force_dirty = true;
    }

    /// Takes the message back that was just removed.
    pub(super) fn waiting_undo(&mut self) {
        let Some(undo) = self.waiting.undo.take() else {
            return;
        };
        let result = self.rt.call(
            "agent.queue_remove",
            json!({"agent": undo.agent, "id": undo.id, "session": undo.session, "undo": true}),
        );
        self.waiting.hidden.remove(&(undo.session.clone(), undo.id));
        match result {
            Ok(_) => self.announce("Message is waiting again".to_owned()),
            Err(e) => {
                let why = format!("Could not take it back: {}", refusal(&e));
                self.waiting_refused(&undo.agent, why);
            }
        }
        self.waiting.stale.insert(undo.agent);
        self.force_dirty = true;
        self.sync();
    }

    fn waiting_take_out(&mut self, agent: &str, id: u64) {
        if let Some(queue) = self.waiting.lists.get_mut(agent) {
            queue.items.retain(|m| m.id != id);
            if self.waiting.hidden.len() > 256 {
                self.waiting.hidden.clear();
            }
            let asks = self.waiting.asks;
            self.waiting
                .hidden
                .insert((queue.session.clone(), id), asks);
        }
        self.waiting.stale.insert(agent.to_owned());
    }

    /// After a button: the popover's cursor stays on a row that exists, and it closes when there
    /// is nothing left to show.
    fn waiting_after_action(&mut self, pane: &str) {
        let left = self.waiting_queue(pane).map_or(0, |(_, q)| q.items.len());
        let undo = self.waiting.undo.is_some();
        if let Some(p) = &mut self.waiting.popover {
            p.row = p.row.min(left.saturating_sub(1));
            if left == 0 && !undo && self.waiting.note.is_none() && self.overlay == Overlay::None {
                self.waiting.popover = None;
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    // ---------------------------------------------------------------------- the edit card

    fn waiting_open_edit(&mut self, agent: &str, queue: &Queue, msg: &Msg) {
        use form::{Control, Field, Form, Kind};
        let mut field = Field::new("text", "Message", Control::Text);
        field.text = msg.text.clone();
        field.help = Some(
            "It is one line. If the agent takes it while you edit, it is sent as it was and this \
             change is not saved"
                .into(),
        );
        let mut form = Form::new(
            "agent.queue_edit",
            "Edit waiting message",
            "Save",
            vec![field],
        );
        form.description = Some(format!("For {}", panels::plain(agent, 48)));
        form.kind = Kind::Waiting(Box::new(Edit {
            agent: agent.to_owned(),
            session: queue.session.clone(),
            id: msg.id,
        }));
        self.form = Some(form);
        self.waiting.popover = None;
        self.set_overlay(Overlay::Palette);
        self.force_dirty = true;
    }

    /// Return on the edit card: saves, or says why it cannot.
    pub(in crate::app) fn waiting_edit_run(&mut self, form: form::Form) {
        let form::Kind::Waiting(edit) = &form.kind else {
            return;
        };
        let text = form
            .fields
            .first()
            .map(|f| f.text.replace(['\n', '\r'], " ").trim().to_owned())
            .unwrap_or_default();
        let refuse = |app: &mut App, why: String| {
            if let Some(open) = app.form.as_mut()
                && let Some(field) = open.fields.first_mut()
            {
                field.error = Some(why);
            }
            app.force_dirty = true;
        };
        if text.is_empty() {
            return refuse(
                self,
                "A message can\u{2019}t be empty. Use Remove to take it away".into(),
            );
        }
        let result = self.rt.call(
            "agent.queue_edit",
            json!({"agent": edit.agent, "id": edit.id, "text": text, "session": edit.session}),
        );
        match result {
            Ok(done) => {
                let saved = done["text"]
                    .as_str()
                    .map_or(text, |t| panels::plain(t, 4096));
                if let Some(queue) = self.waiting.lists.get_mut(&edit.agent)
                    && let Some(m) = queue.items.iter_mut().find(|m| m.id == edit.id)
                {
                    m.text = saved;
                }
                self.waiting.stale.insert(edit.agent.clone());
                self.form = None;
                self.set_overlay(Overlay::None);
                self.confirm("Message saved");
                self.force_dirty = true;
            }
            Err(e) => {
                let why = if e.code == "conflict" {
                    "It was sent while you edited, so nothing was changed".to_owned()
                } else {
                    refusal(&e)
                };
                self.waiting.stale.insert(edit.agent.clone());
                refuse(self, why);
            }
        }
    }

    // ------------------------------------------------------------------------ the open list

    /// "Waiting Messages…": the list for the focused agent, as the popover.
    pub(super) fn open_waiting_list(&mut self) {
        let pane = self.focused.clone();
        let Some(agent) = self.waiting_agent(&pane) else {
            return self.confirm("Focus an agent to see the messages waiting for it");
        };
        self.waiting.stale.insert(agent);
        self.waiting.popover = Some(Popover {
            pane,
            row: 0,
            button: Button::Edit,
        });
        self.force_dirty = true;
        self.sync();
    }

    /// Keys while the list is open. True when the key was used.
    pub(super) fn waiting_key(&mut self, key: &WinitKey, repeat: bool) -> bool {
        let Some(open) = self.waiting.popover.clone() else {
            return false;
        };
        if self.overlay != Overlay::None || self.cx_open() {
            self.waiting.popover = None;
            return false;
        }
        // A held Return or Backspace acts once, not on one message after another.
        if repeat
            && matches!(
                key,
                WinitKey::Named(
                    NamedKey::Enter | NamedKey::Space | NamedKey::Backspace | NamedKey::Delete
                )
            )
        {
            return true;
        }
        let count = self
            .waiting_queue(&open.pane)
            .map_or(0, |(_, q)| q.items.len());
        let undo_row = self.waiting.undo.is_some().then_some(count);
        let rows = count + usize::from(undo_row.is_some());
        let mut next = open.clone();
        match key {
            WinitKey::Named(
                NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::Super
                | NamedKey::Meta,
            ) => return true,
            WinitKey::Named(NamedKey::Escape) => {
                self.waiting.popover = None;
                self.force_dirty = true;
                self.sync();
                return true;
            }
            WinitKey::Named(NamedKey::ArrowDown) if rows > 0 => next.row = (open.row + 1) % rows,
            WinitKey::Named(NamedKey::ArrowUp) if rows > 0 => {
                next.row = (open.row + rows - 1) % rows;
            }
            WinitKey::Named(NamedKey::ArrowRight) => {
                let at = Button::ALL
                    .iter()
                    .position(|b| *b == open.button)
                    .unwrap_or(0);
                next.button = Button::ALL[(at + 1) % 3];
            }
            WinitKey::Named(NamedKey::ArrowLeft) => {
                let at = Button::ALL
                    .iter()
                    .position(|b| *b == open.button)
                    .unwrap_or(0);
                next.button = Button::ALL[(at + 2) % 3];
            }
            WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
                if Some(open.row) == undo_row {
                    self.waiting_undo();
                } else if open.row < count {
                    self.waiting_act(&open.pane, open.row, open.button);
                }
                return true;
            }
            WinitKey::Named(NamedKey::Backspace | NamedKey::Delete) if open.row < count => {
                self.waiting_act(&open.pane, open.row, Button::Remove);
                return true;
            }
            _ => {
                self.waiting.popover = None;
                self.force_dirty = true;
                return false;
            }
        }
        self.waiting.popover = Some(next);
        self.force_dirty = true;
        self.sync();
        true
    }

    /// The pointer moved: draw again only when the button it is on changed.
    pub(super) fn waiting_hover_moved(&mut self) {
        let now = super::waiting_draw::hit_at(self, self.logical_pointer());
        if now != self.waiting.hover {
            self.waiting.hover = now;
            self.force_dirty = true;
            self.sync();
        }
    }

    /// A press on a button of the strip, its count chip or the popover. True when it was used.
    pub(super) fn waiting_press(&mut self) -> bool {
        use super::waiting_draw::{Hit, hit_at};
        if self.overlay != Overlay::None || self.cx_open() {
            self.waiting.popover = None;
            return false;
        }
        let hit = hit_at(self, self.logical_pointer());
        let open = self.waiting.popover.take();
        match hit {
            Some(Hit::Button {
                pane,
                index,
                button,
            }) => {
                self.waiting.popover = open;
                self.waiting_act(&pane, index, button);
            }
            Some(Hit::Undo) => {
                self.waiting.popover = open;
                self.waiting_undo();
            }
            Some(Hit::StartNow(pane)) => {
                self.waiting.popover = open;
                self.next_start_now(&pane);
            }
            Some(Hit::Chip(pane)) => {
                if open.as_ref().is_none_or(|p| p.pane != pane) {
                    self.waiting.popover = Some(Popover {
                        pane,
                        row: 0,
                        button: Button::Edit,
                    });
                }
            }
            Some(Hit::Inside) => self.waiting.popover = open,
            None => {
                // A press outside the open list only closes it.
                let used = open.is_some();
                self.force_dirty = true;
                self.sync();
                return used && false;
            }
        }
        self.force_dirty = true;
        self.sync();
        true
    }
}
