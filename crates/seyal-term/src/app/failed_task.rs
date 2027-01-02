//! The choices a failed task offers in a run's Summary: try again, give it to another agent, or
//! start a task that waited for it without it. Each is a typed Core action; this file only asks.

use super::*;
use crate::app::panels::failed_task::{self, Choice};

/// What to tell the person when tasks waiting on the retried one could not start again.
pub(super) fn still_held_text(done: &Value) -> Option<String> {
    let held = done["still_held"]
        .as_array()
        .filter(|held| !held.is_empty())?;
    let why = panels::plain(
        held[0]["why"].as_str().unwrap_or("it may not start yet"),
        160,
    );
    Some(match held.len() {
        1 => format!("1 waiting task stays stopped: {why}"),
        n => format!("{n} waiting tasks stay stopped: {why}"),
    })
}

/// What reading the failed-task card found.
pub(super) struct FailedRead {
    pub card: Option<failed_task::FailedTask>,
    /// Tasks Core says were tried again: dealt with.
    pub retried: Vec<String>,
    /// Core could not be asked (or did not answer): this says nothing about the task, and is
    /// not taken for "it was dealt with".
    pub failed: bool,
    /// Which request this answers; only the newest request's answer is used.
    pub ticket: u64,
}

static TICKETS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    /// The newest request this window made: an answer to an older one arrives out of order and
    /// is dropped (requests run on threads of their own).
    static NEWEST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn next_ticket() -> u64 {
    let ticket = TICKETS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    NEWEST.with(|n| n.set(ticket));
    ticket
}

/// Picks the task the card is about and reads its row, skipping tasks Core says were retried.
/// `ask` reads one `agent.delegation` row.
pub(super) fn read_failed_card(
    tasks: &[panels::RunTask],
    mut handled: Vec<String>,
    ask: &dyn Fn(&str) -> Value,
) -> FailedRead {
    let mut retried = Vec::new();
    for _ in 0..8 {
        let Some(task) = failed_task::pick(tasks, &handled)
            .or_else(|| failed_task::pick_waiting(tasks))
            .map(|task| task.id.clone())
        else {
            break;
        };
        let row = ask(&task);
        if row.is_null() {
            return FailedRead {
                card: None,
                retried,
                failed: true,
                ticket: 0,
            };
        }
        if row["retried_as"].as_str().is_some() {
            handled.push(task.clone());
            retried.push(task);
            continue;
        }
        return FailedRead {
            card: failed_task::parse(&task, &row),
            retried,
            failed: false,
            ticket: 0,
        };
    }
    FailedRead {
        card: None,
        retried,
        failed: false,
        ticket: 0,
    }
}

impl App {
    /// Reads the newest failed task of the shown run from Core, for the Summary's card. Called
    /// when the run loads and when its tasks change. Nothing is asked while the task ids and
    /// statuses are the ones already read (or being read) unless `force` is set (after a
    /// choice); the asking happens off the window thread.
    pub(super) fn refresh_failed_card(&mut self, force: bool) {
        let Some(run) = self.panels.run_evidence.as_mut() else {
            return;
        };
        let key: Vec<(String, String)> = run
            .tasks
            .iter()
            .map(|task| (task.id.clone(), task.status.clone()))
            .collect();
        if !force && (run.failure_read == key || run.failure_reading == key) {
            return;
        }
        run.failure_reading = key.clone();
        let ticket = next_ticket();
        let (run_id, tasks, handled) = (
            run.run_id.clone(),
            run.tasks.clone(),
            run.failure_handled.clone(),
        );
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let mut read = read_failed_card(&tasks, handled, &|task| {
                    rt.call("agent.delegation", json!({"task": task}))
                        .unwrap_or(Value::Null)
                });
                read.ticket = ticket;
                let _ = proxy.send_event(UserEvent::FailedCard(run_id, key, read));
            });
        } else {
            let mut read = read_failed_card(&tasks, handled, &|task| {
                self.call("agent.delegation", json!({"task": task}))
            });
            read.ticket = ticket;
            self.failed_card_read(&run_id, key, read);
        }
    }

    /// The card that was read off the window thread arrives.
    pub(super) fn failed_card_read(
        &mut self,
        run_id: &str,
        key: Vec<(String, String)>,
        read: FailedRead,
    ) {
        let Some(run) = self
            .panels
            .run_evidence
            .as_mut()
            .filter(|run| run.run_id == run_id)
        else {
            return;
        };
        // An answer to an older request comes after a newer one was made: the newer one decides.
        if read.ticket != 0 && NEWEST.with(std::cell::Cell::get) != read.ticket {
            return;
        }
        run.failure_reading.clear();
        if read.failed {
            // Not read: the card stays as it was, and the next change reads again.
            return;
        }
        run.failure_read = key;
        for task in read.retried {
            if !run.failure_handled.contains(&task) {
                run.failure_handled.push(task);
            }
        }
        if run.failure != read.card {
            run.failure = read.card;
            self.force_dirty = true;
        }
    }

    /// A click inside the Summary's card.
    pub(super) fn failed_card_click(&mut self, card: [f32; 4], point: [f32; 2]) -> bool {
        let Some(choice) = self
            .panels
            .run_evidence
            .as_ref()
            .filter(|run| run.view == panels::RunView::Now)
            .and_then(|run| run.failure.as_ref()?.hit(card, point))
        else {
            return false;
        };
        self.failed_choice(choice);
        true
    }

    /// A, G and S are the keys of the three choices while the card is shown.
    pub(super) fn failed_card_key(&mut self, key: &WinitKey) -> bool {
        let WinitKey::Character(character) = key else {
            return false;
        };
        let Some(card) = self
            .panels
            .run_evidence
            .as_ref()
            .filter(|run| run.view == panels::RunView::Now)
            .and_then(|run| run.failure.as_ref())
        else {
            return false;
        };
        let choice = match character.to_ascii_lowercase().as_str() {
            "a" => Choice::Retry,
            "g" => Choice::Give,
            "s" if card.waiting => Choice::Now,
            "s" => Choice::Start(0),
            _ => return false,
        };
        if card.enabled(choice) {
            self.failed_choice(choice);
        }
        true
    }

    pub(super) fn failed_choice(&mut self, choice: Choice) {
        let Some(card) = self
            .panels
            .run_evidence
            .as_ref()
            .and_then(|run| run.failure.clone())
        else {
            return;
        };
        match choice {
            Choice::Retry => {
                let done = self.call(
                    "agent.task_retry",
                    json!({"task": card.task, "run": card.run_id}),
                );
                if let Some(why) = done["error"].as_str() {
                    self.failed("Couldn\u{2019}t try again", why.to_owned());
                    return self.refresh_failed_card(true);
                }
                if let Some(text) = still_held_text(&done) {
                    self.failed("Tried again", text);
                }
                self.failure_handled(&card.task);
            }
            Choice::Give => {
                self.handover_fill = Some(card.ask.clone());
                self.set_overlay(Overlay::Palette);
                let row = json!({"name": "agent.handover", "title": "Give to Another Agent"});
                self.start_palette_action("agent.handover".into(), &row, false);
            }
            Choice::Now => {
                let done = self.call(
                    "agent.task_start_now",
                    json!({"task": card.task, "run": card.run_id}),
                );
                if let Some(why) = done["error"].as_str() {
                    self.failed("Couldn\u{2019}t start the task", why.to_owned());
                }
                self.refresh_failed_card(true);
            }
            Choice::Start(index) => {
                let Some(held) = card.holds.get(index) else {
                    return;
                };
                let done = self.call(
                    "agent.task_start_now",
                    json!({"task": held.task, "run": held.run_id}),
                );
                if let Some(why) = done["error"].as_str() {
                    self.failed("Couldn\u{2019}t start the task", why.to_owned());
                }
                self.refresh_failed_card(true);
            }
        }
    }

    fn failure_handled(&mut self, task: &str) {
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.failure_handled.push(task.to_owned());
        }
        self.refresh_failed_card(true);
    }
}

#[cfg(test)]
#[path = "failed_task_tests.rs"]
mod tests;
