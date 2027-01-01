//! The choices a failed task offers in a run's Summary: try again, give it to another agent, or
//! start a task that waited for it without it. Each is a typed Core action; this file only asks.

use super::*;
use crate::app::panels::failed_task::{self, Choice};

impl App {
    /// Reads the newest failed task of the shown run from Core, for the Summary's card. Called
    /// when the run loads and when its tasks change; a card already read for the same task is
    /// kept unless `force` is set (after a choice).
    pub(super) fn refresh_failed_card(&mut self, force: bool) {
        let Some(run) = self.panels.run_evidence.as_ref() else {
            return;
        };
        // Core knows a task was tried again (`retried_as`) even after this run is reopened: that
        // task is dealt with, and the next one is looked at.
        let mut handled = run.failure_handled.clone();
        let mut card = None;
        let mut wanted_task = None;
        for _ in 0..8 {
            let Some(run) = self.panels.run_evidence.as_ref() else {
                return;
            };
            let Some(task) = failed_task::pick(&run.tasks, &handled)
                .or_else(|| failed_task::pick_waiting(&run.tasks))
                .map(|task| task.id.clone())
            else {
                break;
            };
            let row = self.call("agent.delegation", json!({"task": task}));
            if row["retried_as"].as_str().is_some() {
                handled.push(task);
                continue;
            }
            card = failed_task::parse(&task, &row);
            wanted_task = Some(task);
            break;
        }
        if !force && wanted_task == self.panels.run_evidence.as_ref().and_then(|run| run.failure.as_ref().map(|card| card.task.clone())) {
            return;
        }
        if let Some(run) = self.panels.run_evidence.as_mut()
            && run.failure != card
        {
            run.failure = card;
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
