//! What a click on a system notification does. The notification carries ids only (which agent,
//! which request); when one comes back it is checked like any other input and Core is asked to
//! show that agent, so the click can never do more than a person could do by looking. Pure
//! decisions here; the platform side (`mac.rs`) only hands the ids in and runs the effects.

// The click follower is used by the macOS notification centre only; other platforms keep the
// ids and the button list (they are data) and nothing calls the rest.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

/// The longest id accepted.
const ID_MAX: usize = 64;

/// What a notification points at: ids, never words, commands or tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Target {
    pub agent: Option<String>,
    pub request: Option<String>,
}

/// Whether `id` looks like an id Core hands out (letters, digits, `-`, `_`, `.`, `:`).
pub(crate) fn valid_id(id: &str) -> bool {
    (1..=ID_MAX).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn checked(id: Option<&str>) -> Option<String> {
    id.filter(|id| valid_id(id)).map(str::to_owned)
}

impl Target {
    /// The ids of an `alert.new` payload.
    pub(crate) fn of_alert(alert: &serde_json::Value) -> Self {
        Self::of_ids(alert["agent"].as_str(), alert["request"].as_str())
    }

    /// The ids that came back with a click; anything that is not an id is dropped.
    pub(crate) fn of_ids(agent: Option<&str>, request: Option<&str>) -> Self {
        Self {
            agent: checked(agent),
            request: checked(request),
        }
    }
}

/// The ids of a target as the one string a notification carries: `agent=<id>;request=<id>`.
/// None when there is nothing to point at.
pub(crate) fn encode(target: &Target) -> Option<String> {
    let parts: Vec<String> = [("agent", &target.agent), ("request", &target.request)]
        .into_iter()
        .filter_map(|(key, id)| id.as_ref().map(|id| format!("{key}={id}")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(";"))
}

/// The target of a string that came back with a click. Anything that is not exactly an id is
/// dropped, so a forged string can only name an agent Core is then asked about.
pub(crate) fn decode(text: &str) -> Target {
    let (mut agent, mut request) = (None, None);
    for part in text.split(';') {
        match part.split_once('=') {
            Some(("agent", id)) => agent = Some(id),
            Some(("request", id)) => request = Some(id),
            _ => {}
        }
    }
    Target::of_ids(agent, request)
}

/// The buttons a notification offers. A question offers Review and nothing else: a server
/// command is approved only in the window's card, after its review.
pub(crate) fn buttons(question: bool) -> &'static [&'static str] {
    if question { &["Review"] } else { &[] }
}

/// What the click does to the world; the platform fills it in.
pub(crate) struct Effects<'a> {
    /// Asks Core to show the agent (its workspace, tab and pane, where the question is).
    /// False when there is no such agent any more.
    pub focus: &'a dyn Fn(&str) -> bool,
    /// Brings the app forward, starting it when it is not running.
    pub open_app: &'a dyn Fn(),
    /// Whether a window is attached to the service.
    pub attached: &'a dyn Fn() -> bool,
    /// Waits a moment for a window to attach; false when the time ran out.
    pub wait_for_window: &'a dyn Fn() -> bool,
    /// Tells the person something plain (title, body).
    pub say: &'a dyn Fn(&str, &str),
}

/// What happened, for tests and logs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The agent is in view.
    Shown,
    /// The app is forward but the agent is gone; the person was told.
    Gone,
    /// There was nothing to point at; the app is forward.
    Opened,
}

/// Follows a click: the window opens first when none is attached, then the agent is shown in it.
pub(crate) fn follow(target: &Target, fx: &Effects) -> Outcome {
    let Some(agent) = target.agent.as_deref() else {
        (fx.open_app)();
        return Outcome::Opened;
    };
    // Core's selection is what every window follows: set it now so an open window moves at once.
    let mut shown = (fx.focus)(agent);
    if !(fx.attached)() {
        (fx.open_app)();
        // A window that starts later shows what Core has selected; say it again once it is there
        // in case it restored its own last view.
        if (fx.wait_for_window)() && shown {
            shown = (fx.focus)(agent);
        }
    } else {
        (fx.open_app)();
    }
    if shown {
        Outcome::Shown
    } else {
        (fx.say)("That agent has ended", "Its question is no longer open.");
        Outcome::Gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Rig {
        known: bool,
        attached: Cell<bool>,
        log: RefCell<Vec<String>>,
    }

    fn run(target: &Target, known: bool, attached: bool) -> (Outcome, Vec<String>) {
        let rig = Rig {
            known,
            attached: Cell::new(attached),
            log: RefCell::default(),
        };
        let focus = |a: &str| {
            rig.log.borrow_mut().push(format!("focus {a}"));
            rig.known
        };
        let open = || {
            rig.log.borrow_mut().push("open".into());
            rig.attached.set(true);
        };
        let at = || rig.attached.get();
        let wait = || {
            rig.log.borrow_mut().push("wait".into());
            true
        };
        let say = |t: &str, _: &str| rig.log.borrow_mut().push(format!("say {t}"));
        let fx = Effects {
            focus: &focus,
            open_app: &open,
            attached: &at,
            wait_for_window: &wait,
            say: &say,
        };
        let out = follow(target, &fx);
        (out, rig.log.into_inner())
    }

    fn agent(id: &str) -> Target {
        Target::of_ids(Some(id), Some("r1"))
    }

    #[test]
    fn a_click_with_a_window_open_shows_the_agent_and_brings_the_app_forward() {
        let (out, log) = run(&agent("a1"), true, true);
        assert_eq!(out, Outcome::Shown);
        assert_eq!(log, ["focus a1", "open"]);
    }

    #[test]
    fn a_click_with_no_window_opens_it_and_then_shows_the_agent() {
        let (out, log) = run(&agent("a1"), true, false);
        assert_eq!(out, Outcome::Shown);
        assert_eq!(log, ["focus a1", "open", "wait", "focus a1"]);
    }

    #[test]
    fn a_click_on_an_ended_agent_opens_the_app_and_says_so() {
        for attached in [true, false] {
            let (out, log) = run(&agent("gone"), false, attached);
            assert_eq!(out, Outcome::Gone);
            assert!(log.contains(&"open".to_owned()));
            assert_eq!(log.last().unwrap(), "say That agent has ended");
        }
    }

    #[test]
    fn a_click_with_nothing_to_point_at_still_opens_the_app() {
        let (out, log) = run(&Target::default(), true, true);
        assert_eq!((out, log), (Outcome::Opened, vec!["open".to_owned()]));
    }

    #[test]
    fn ids_that_come_back_are_checked_and_words_are_dropped() {
        for bad in [
            "",
            "run it now",
            "a b",
            "x;y",
            "a\u{1b}[2J",
            &"x".repeat(65),
            "../x",
        ] {
            assert_eq!(
                Target::of_ids(Some(bad), Some(bad)),
                Target::default(),
                "{bad:?}"
            );
        }
        let t = Target::of_ids(Some("agent-1"), Some("req_2"));
        assert_eq!(t.agent.as_deref(), Some("agent-1"));
        assert_eq!(t.request.as_deref(), Some("req_2"));
        let alert = serde_json::json!({"agent": "a1", "request": null, "reason": "run it now"});
        assert_eq!(Target::of_alert(&alert).request, None);
    }

    #[test]
    fn the_ids_round_trip_and_a_forged_string_names_nothing_but_ids() {
        let t = Target::of_ids(Some("a1"), Some("r-2"));
        assert_eq!(decode(&encode(&t).unwrap()), t);
        assert_eq!(encode(&Target::default()), None);
        assert_eq!(decode("agent=run it now;request=$(x)"), Target::default());
        assert_eq!(decode("agent=a1;agent=b2").agent.as_deref(), Some("b2"));
        assert_eq!(decode(""), Target::default());
    }

    #[test]
    fn a_question_offers_review_only() {
        assert_eq!(buttons(true), ["Review"]);
        assert!(buttons(false).is_empty());
        assert!(
            buttons(true)
                .iter()
                .all(|b| !b.to_lowercase().contains("allow")
                    && !b.to_lowercase().contains("approve"))
        );
    }
}
