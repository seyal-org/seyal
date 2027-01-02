//! What a system notification says and when it is not sent: one notice per open question, many
//! open questions as one, nothing once somebody has answered, and bare words when the person
//! turned the words off (`notify.show_words`). Pure data; the parent module feeds it from Core and
//! sends what it decides.

use std::collections::VecDeque;

use serde_json::Value;

use super::click::Target;

/// The whole title of a notification with the words turned off.
pub(crate) const BARE_TITLE: &str = "An agent needs you";

/// The most open notices kept in mind; the oldest is forgotten past this.
const LIVE_MAX: usize = 64;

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub title: String,
    pub body: String,
    pub sound: String,
    /// Which agent and request a click goes to: ids only.
    pub target: Target,
    /// A question for the person (it offers Review); other news only opens the agent.
    pub question: bool,
}

struct Live {
    /// The request this question is (None: the agent reported a wait).
    request: Option<String>,
    agent: Option<String>,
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

    /// Forgets what is no longer open: an answered question may be asked again later. Returns
    /// whether anything was forgotten, so the notice on screen can be withdrawn or recounted.
    pub(crate) fn purge(&mut self, open: &Open) -> bool {
        let before = self.live.len();
        self.live.retain(|l| open.holds(&l.alert));
        self.live.len() != before
    }

    /// What is on screen for the open questions now: nothing when none is open.
    pub(crate) fn current(&self, words: bool) -> Option<Note> {
        (!self.live.is_empty()).then(|| self.note(words))
    }

    /// The agent went on working: its next wait is a new question.
    pub(crate) fn forget_wait(&mut self, agent: &str) -> bool {
        let before = self.live.len();
        self.live
            .retain(|l| !(l.request.is_none() && l.agent.as_deref() == Some(agent)));
        self.live.len() != before
    }

    /// Records the question `alert` and returns what to show, or `None` when it is already on
    /// screen. A request is its own question. A reported wait and a request of the same agent are
    /// one question when exactly one of them has a request id.
    pub(crate) fn admit(&mut self, alert: &Value, workspace: &str, words: bool) -> Option<Note> {
        let request = alert["request"].as_str().map(str::to_owned);
        let agent = alert["agent"].as_str().map(str::to_owned);
        if let Some(id) = &request
            && self.live.iter().any(|l| l.request.as_ref() == Some(id))
        {
            return None;
        }
        if let Some(name) = &agent {
            let same = |l: &Live| l.agent.as_ref() == Some(name);
            if request.is_some() {
                // Its reported wait already told the person; the request is that question.
                if let Some(wait) = self
                    .live
                    .iter_mut()
                    .find(|l| same(l) && l.request.is_none())
                {
                    wait.request = request;
                    wait.alert = alert.clone();
                    return None;
                }
            } else if self.live.iter().any(same) {
                return None;
            }
        }
        self.live.push_back(Live {
            request,
            agent,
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
        let mut agents: Vec<&str> = self
            .live
            .iter()
            .filter_map(|l| l.agent.as_deref())
            .collect();
        agents.sort_unstable();
        agents.dedup();
        // Agents are counted only when each question is from another one.
        let noun = if agents.len() == self.live.len() {
            "agents"
        } else {
            "questions"
        };
        Note {
            title: format!("{} {noun} need you", self.live.len()),
            body: crate::app::text_safe::clean(&places.join(", "))
                .chars()
                .take(200)
                .collect(),
            sound: super::alert_note(&newest.alert).2,
            // A click goes to the newest question.
            target: Target::of_alert(&newest.alert, None),
            question: true,
        }
    }
}

/// The notification for one alert: Core's own words, or with the words off the bare title and the
/// workspace.
pub(crate) fn news(alert: &Value, workspace: &str, words: bool) -> Note {
    let (title, body, sound) = super::alert_note(alert);
    let target = Target::of_alert(alert, None);
    let question = alert["kind"] == "request";
    if words {
        return Note {
            title,
            body,
            sound,
            target,
            question,
        };
    }
    Note {
        title: BARE_TITLE.into(),
        body: crate::app::text_safe::clean(workspace)
            .chars()
            .take(80)
            .collect(),
        sound,
        target,
        question,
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
    fn two_open_requests_of_one_agent_are_two_questions_each_announced_until_answered() {
        let mut ledger = Ledger::default();
        assert!(ledger.admit(&ask("a", Some("r1")), "shop", true).is_some());
        let second = ledger.admit(&ask("a", Some("r2")), "shop", true).unwrap();
        assert_eq!(second.title, "2 questions need you");
        // The first is answered: the second is still open and a third comes.
        let open = Open {
            requests: vec!["r2".into()],
            ..Open::default()
        };
        ledger.purge(&open);
        assert!(ledger.admit(&ask("a", Some("r3")), "shop", true).is_some());
        // Both answered: a later question is new.
        ledger.purge(&Open::default());
        assert!(ledger.admit(&ask("a", Some("r4")), "shop", true).is_some());
        // The same request twice is one question.
        assert!(ledger.admit(&ask("a", Some("r4")), "shop", true).is_none());
    }

    #[test]
    fn a_wait_followed_by_its_request_is_one_question_and_a_new_wait_after_working_is_new() {
        let mut ledger = Ledger::default();
        assert!(ledger.admit(&ask("a", None), "shop", true).is_some());
        assert!(ledger.admit(&ask("a", Some("r1")), "shop", true).is_none());
        // The request answered, the agent blocks again without a request: a new wait.
        ledger.purge(&Open::default());
        assert!(ledger.admit(&ask("a", None), "shop", true).is_some());
        // blocked, working, blocked between two purges.
        ledger.forget_wait("a");
        assert!(ledger.admit(&ask("a", None), "shop", true).is_some());
        // A request first, then the wait it caused: still one.
        let mut ledger = Ledger::default();
        assert!(ledger.admit(&ask("b", Some("r9")), "shop", true).is_some());
        assert!(ledger.admit(&ask("b", None), "shop", true).is_none());
    }

    #[test]
    fn a_reopened_window_with_both_questions_open_says_how_many() {
        let mut ledger = Ledger::default();
        let note = ledger.admit(&ask("a", Some("r1")), "shop", true);
        assert!(note.unwrap().title.starts_with("Needs your decision"));
        let mut fresh = Ledger::default();
        fresh.admit(&ask("a", Some("r1")), "shop", true);
        assert_eq!(
            fresh
                .admit(&ask("a", Some("r2")), "shop", true)
                .unwrap()
                .title,
            "2 questions need you"
        );
    }

    #[test]
    fn the_count_names_agents_only_when_each_question_is_from_another_agent() {
        let mut ledger = Ledger::default();
        ledger.admit(&ask("a", Some("r1")), "shop", true);
        assert_eq!(
            ledger
                .admit(&ask("b", Some("r2")), "shop", true)
                .unwrap()
                .title,
            "2 agents need you"
        );
        let noone = json!({"id": "n9", "kind": "request", "agent": null, "request": "r5",
            "title": "Needs your decision", "line": "x"});
        assert_eq!(
            ledger.admit(&noone, "shop", true).unwrap().title,
            "3 questions need you"
        );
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
