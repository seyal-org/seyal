//! What a system notification says and when it is not sent: one notice per open question, many
//! open questions as one, nothing once somebody has answered, and bare words when the person
//! turned the words off (`notify.show_words`). Pure data; the parent module feeds it from Core and
//! sends what it decides.

use std::collections::VecDeque;

use serde_json::Value;

/// The whole title of a notification with the words turned off.
pub(crate) const BARE_TITLE: &str = "An agent needs you";

/// The most open notices kept in mind; the oldest is forgotten past this.
const LIVE_MAX: usize = 64;

/// What asking is about: one question per agent (a reported wait and the request it made are the
/// same question), one line of news per agent and kind.
pub(crate) fn question_key(alert: &Value) -> String {
    let kind = alert["kind"].as_str().unwrap_or("");
    match alert["agent"].as_str() {
        Some(agent) if kind == "request" => format!("ask|{agent}"),
        Some(agent) => format!("{kind}|{agent}"),
        None => match alert["request"].as_str() {
            Some(id) => format!("ask|#{id}"),
            None => format!("alert|{}", alert["id"].as_str().unwrap_or("")),
        },
    }
}

/// What Core says is open right now: pending requests and blocked agents.
#[derive(Default)]
pub(crate) struct Open {
    pub requests: Vec<String>,
    pub blocked: Vec<String>,
}

impl Open {
    /// Whether the news of `alert` is still something to act on.
    pub(crate) fn holds(&self, alert: &Value) -> bool {
        let agent = alert["agent"].as_str().unwrap_or("");
        match alert["kind"].as_str() {
            Some("request") => match alert["request"].as_str() {
                Some(id) => self.requests.iter().any(|r| r == id),
                None => self.blocked.iter().any(|a| a == agent),
            },
            _ => true,
        }
    }
}

/// One notification to show.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub title: String,
    pub body: String,
    pub sound: String,
}

struct Live {
    key: String,
    alert: Value,
    workspace: String,
}

/// The questions that were sent and are still open.
#[derive(Default)]
pub(crate) struct Ledger {
    live: VecDeque<Live>,
}

impl Ledger {
    /// The open notices, for Core to say which are still open.
    pub(crate) fn alerts(&self) -> Vec<Value> {
        self.live.iter().map(|l| l.alert.clone()).collect()
    }

    /// Forgets what is no longer open: an answered question may be asked again later.
    pub(crate) fn purge(&mut self, open: &Open) {
        self.live.retain(|l| open.holds(&l.alert));
    }

    /// Records the question `alert` and returns what to show, or `None` when it is already on
    /// screen.
    pub(crate) fn admit(&mut self, alert: &Value, workspace: &str, words: bool) -> Option<Note> {
        let key = question_key(alert);
        if self.live.iter().any(|l| l.key == key) {
            return None;
        }
        self.live.push_back(Live {
            key,
            alert: alert.clone(),
            workspace: workspace.to_owned(),
        });
        while self.live.len() > LIVE_MAX {
            self.live.pop_front();
        }
        Some(self.note(words))
    }

    /// One notification for everything open: the notice itself, or a count of agents.
    fn note(&self, words: bool) -> Note {
        let newest = &self.live[self.live.len() - 1];
        if self.live.len() == 1 {
            return news(&newest.alert, &newest.workspace, words);
        }
        let mut places: Vec<&str> = Vec::new();
        for live in self.live.iter().rev() {
            if !live.workspace.is_empty() && !places.contains(&live.workspace.as_str()) {
                places.push(&live.workspace);
            }
        }
        Note {
            title: format!("{} agents need you", self.live.len()),
            body: crate::app::text_safe::clean(&places.join(", "))
                .chars()
                .take(200)
                .collect(),
            sound: super::alert_note(&newest.alert).2,
        }
    }
}

/// The notification for one alert: Core's own words, or with the words off the bare title and the
/// workspace.
pub(crate) fn news(alert: &Value, workspace: &str, words: bool) -> Note {
    let (title, body, sound) = super::alert_note(alert);
    if words {
        return Note { title, body, sound };
    }
    Note {
        title: BARE_TITLE.into(),
        body: crate::app::text_safe::clean(workspace)
            .chars()
            .take(80)
            .collect(),
        sound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask(agent: &str, request: Option<&str>) -> Value {
        json!({"id": "n1", "kind": "request", "agent": agent, "request": request,
            "title": "Needs your decision", "line": "Delete the database?",
            "reason": "rm -rf /data sk-secret", "sound": "ping"})
    }

    #[test]
    fn the_same_question_is_one_notice_and_an_answered_one_may_come_again() {
        let mut ledger = Ledger::default();
        assert!(ledger.admit(&ask("a", None), "shop", true).is_some());
        // A request it made is the same question as its reported wait.
        assert!(ledger.admit(&ask("a", Some("r1")), "shop", true).is_none());
        assert!(ledger.admit(&ask("a", None), "shop", true).is_none());
        ledger.purge(&Open::default());
        assert!(ledger.admit(&ask("a", None), "shop", true).is_some());
    }

    #[test]
    fn three_agents_are_one_notification_with_their_workspaces() {
        let mut ledger = Ledger::default();
        ledger.admit(&ask("a", None), "shop", true);
        ledger.admit(&ask("b", None), "blog", true);
        let note = ledger.admit(&ask("c", None), "shop", true).unwrap();
        assert_eq!(note.title, "3 agents need you");
        assert_eq!(note.body, "shop, blog");
    }

    #[test]
    fn an_answer_anywhere_removes_it_from_the_count() {
        let mut ledger = Ledger::default();
        ledger.admit(&ask("a", None), "shop", true);
        ledger.admit(&ask("b", None), "blog", true);
        ledger.purge(&Open {
            blocked: vec!["b".into()],
            ..Open::default()
        });
        let note = ledger.admit(&ask("c", None), "shop", true).unwrap();
        assert_eq!(note.title, "2 agents need you");
    }

    #[test]
    fn with_the_words_off_only_the_bare_title_and_the_workspace_show() {
        let mut ledger = Ledger::default();
        let note = ledger.admit(&ask("a", Some("r1")), "shop", false).unwrap();
        assert_eq!(note.title, BARE_TITLE);
        assert_eq!(note.body, "shop");
        let all = format!("{} {} {}", note.title, note.body, note.sound);
        for secret in ["Delete", "rm -rf", "sk-secret", "Needs your decision"] {
            assert!(!all.contains(secret), "{all}");
        }
        // Also when many become one.
        ledger.admit(&ask("b", None), "blog", false);
        let many = ledger.admit(&ask("c", None), "blog", false).unwrap();
        assert!(!many.body.contains("Delete") && !many.title.contains("Delete"));
    }

    #[test]
    fn a_notification_has_no_way_to_allow_a_command() {
        // The notification is text and a sound only: nothing in it can answer a request, so a
        // server command is only ever approved in the window's card, after its review.
        let mut ledger = Ledger::default();
        let note = ledger.admit(&ask("a", Some("r1")), "shop", true).unwrap();
        let all = format!("{} {}", note.title, note.body).to_lowercase();
        assert!(!all.contains("allow") && !all.contains("approve"), "{all}");
    }

    #[test]
    fn open_tells_answered_questions_from_open_ones() {
        let open = Open {
            requests: vec!["r1".into()],
            blocked: vec!["b".into()],
        };
        assert!(open.holds(&ask("a", Some("r1"))));
        assert!(!open.holds(&ask("a", Some("r2"))));
        assert!(open.holds(&ask("b", None)));
        assert!(!open.holds(&ask("a", None)));
        assert!(open.holds(&json!({"kind": "done", "agent": "a"})));
    }
}
