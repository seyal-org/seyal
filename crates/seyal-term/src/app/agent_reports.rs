//! The one question about agent reports (A2.4), asked the first time an agent Seyal can connect
//! to starts in a window of a profile that has no reports yet.
//!
//! Nothing is installed without the yes: the card runs `hooks.install` for that agent only when
//! it is accepted. The question is recorded with `notice.claim` when it is shown. Esc means
//! later: it is asked once more after `LATER_DAYS`, then never again. Yes or No settles it for
//! good, for every agent. A profile that already has a hook
//! (1.0.0 integrations) is never asked. Settings, Agents stays the place to change it later.

use super::confirm::{Confirm, Rich};
use super::*;

const NOTICE_ID: &str = "agent-reports";

/// How long Esc leaves the question alone before it is asked the one more time.
const LATER_DAYS: u64 = 3;

/// The question waits until nothing has been typed for this long, so a key meant for a terminal
/// never lands on it.
const QUIET: Duration = Duration::from_secs(5);

/// Whether the person has been idle long enough to be asked.
fn quiet_enough(last_typed: Option<Instant>, now: Instant) -> bool {
    last_typed.is_none_or(|at| now.saturating_duration_since(at) >= QUIET)
}

/// Kinds already looked at in this window: each is read once.
#[derive(Default)]
pub(super) struct State {
    looked_at: std::collections::HashSet<String>,
    /// The question card is on screen.
    asking: bool,
    /// Esc was what closed it.
    pub(super) escaped: bool,
}

/// What an answer to the card does to the notice: Esc leaves it waiting, Yes and No end it.
fn settles(accepted: bool, escaped: bool) -> bool {
    accepted || !escaped
}

/// The kinds `integration.inventory` finds installed, and for each whether its hook is in place
/// (a dry run of `hooks.install`, which writes nothing). Kinds that take no hook are left out.
pub(super) fn hook_states(call: &dyn Fn(&str, Value) -> Option<Value>) -> Vec<(String, bool)> {
    let Some(inventory) = call("integration.inventory", json!({})) else {
        return vec![];
    };
    inventory["harnesses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| h["installed"] == true)
        .filter_map(|h| h["kind"].as_str())
        .filter_map(|kind| {
            let dry = call("hooks.install", json!({"agent": kind}))?;
            Some((kind.to_owned(), dry["would_change"] == false))
        })
        .collect()
}

/// What the person is asked, for the agent `kind`.
pub(super) fn card(kind: &str) -> Confirm {
    let kind = text_safe::clean(kind);
    let detail = format!(
        "Let {kind} tell Seyal what it is doing, so the sidebar, the bell and task states are right without guessing. This adds Seyal's status hook to {kind}'s own settings file."
    );
    let lead =
        format!("Let {kind} tell Seyal what it is doing, so the sidebar and bell are right.");
    Confirm {
        title: "Show what agents report?".to_owned(),
        subject: kind.clone(),
        detail,
        agents: None,
        action: "hooks.install".to_owned(),
        params: json!({"agent": kind}),
        label: "Yes, Turn On".to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: Some(json!(true)),
        rich: Some(Rich {
            lead,
            rows: vec![
                (
                    "Seyal reads".to_owned(),
                    "State, approvals, tool and files it reports".to_owned(),
                ),
                (
                    "Also reads".to_owned(),
                    "Its last reply, and where its transcript is".to_owned(),
                ),
                (
                    "Never read".to_owned(),
                    "What you type: a fingerprint, not the words".to_owned(),
                ),
                (
                    "Never touched".to_owned(),
                    "What an agent says to its AI service".to_owned(),
                ),
            ],
            note: Some("No asks nothing more. Settings, Agents changes this.".to_owned()),
            typed: None,
            review: None,
        }),
    }
}

/// The card to show for `kind`, or None. `claim` records the question and says whether this was
/// the first time; it runs only when a question would be asked, so a profile with reports
/// already on is not marked as having been asked.
pub(super) fn decide(
    states: &[(String, bool)],
    kind: &str,
    claim: impl FnOnce() -> bool,
) -> Option<Confirm> {
    if states.iter().all(|(k, _)| k != kind) || states.iter().any(|(_, connected)| *connected) {
        return None;
    }
    claim().then(|| card(kind))
}

impl App {
    /// The card was closed: an explicit Yes or No ends the question; Esc leaves it for later.
    pub(super) fn agent_reports_answered(&mut self, accepted: bool) {
        let escaped = std::mem::take(&mut self.agent_reports.escaped);
        if !std::mem::take(&mut self.agent_reports.asking) {
            return;
        }
        if settles(accepted, escaped) {
            let _ = self
                .rt
                .call("notice.claim", json!({"notice": NOTICE_ID, "settle": true}));
        }
    }

    /// After the agents list changed: asks once, when nothing else is on screen.
    pub(super) fn offer_agent_reports(&mut self) {
        if self.overlay != Overlay::None || self.confirm.is_some() || self.window_mode {
            return;
        }
        // Nothing is marked as looked at: the next change of the agents list asks again.
        if !quiet_enough(self.last_typed_at, Instant::now()) {
            return;
        }
        let kinds: Vec<String> = self
            .agents
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["kind"].as_str().map(str::to_owned))
            .filter(|kind| !self.agent_reports.looked_at.contains(kind))
            .collect();
        for kind in kinds {
            self.agent_reports.looked_at.insert(kind.clone());
            let rt = &self.rt;
            let states = hook_states(&|name, params| rt.call(name, params).ok());
            if states.iter().all(|(k, _)| *k != kind) {
                continue; // nothing Seyal can connect to
            }
            let rt = &self.rt;
            let claim = || {
                rt.call(
                    "notice.claim",
                    json!({"notice": NOTICE_ID, "later_days": LATER_DAYS}),
                )
                .is_ok_and(|reply| reply["first"] == true)
            };
            let Some(card) = decide(&states, &kind, claim) else {
                return; // asked before, or reports are already on
            };
            self.agent_reports.asking = true;
            self.agent_reports.escaped = false;
            self.confirm = Some(card);
            self.set_overlay(Overlay::Confirm);
            self.confirm_arrived = Some(Instant::now());
            self.force_dirty = true;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(kind: &str) -> Value {
        json!([{ "agent": "a1", "kind": kind, "pane": "p1", "state": "working" }])
    }

    #[test]
    fn the_card_says_what_is_read_and_never_read_and_no_is_the_default() {
        let c = card("claude");
        assert_eq!(c.action, "hooks.install");
        assert_eq!(c.focus, 0, "No is in focus");
        assert_eq!(c.cancel_label(), "No");
        let rich = c.rich.as_ref().unwrap();
        let labels: Vec<_> = rich.rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            labels,
            ["Seyal reads", "Also reads", "Never read", "Never touched"]
        );
        assert!(rich.rows[1].1.contains("last reply") && rich.rows[1].1.contains("transcript"));
        assert_eq!(
            c.accepted_params(),
            json!({"agent": "claude", "confirm": true})
        );
    }

    #[test]
    fn it_asks_once_never_over_an_existing_integration_and_never_for_an_unknown_kind() {
        let states = |a: bool, b: bool| vec![("claude".to_owned(), a), ("codex".to_owned(), b)];
        let asked = std::cell::Cell::new(0);
        let claim = |first: bool| {
            asked.set(asked.get() + 1);
            first
        };
        assert!(decide(&states(false, false), "codex", || claim(true)).is_some());
        assert_eq!(asked.get(), 1);
        // Claimed before (No, or a Yes): not asked again.
        assert!(decide(&states(false, false), "codex", || claim(false)).is_none());
        // A 1.0.0 integration on any agent: never asked, and the question is not used up.
        assert!(decide(&states(true, false), "codex", || claim(true)).is_none());
        assert!(decide(&states(false, false), "gemini", || claim(true)).is_none());
        assert_eq!(
            asked.get(),
            2,
            "claim ran only when a question was possible"
        );
    }

    #[test]
    fn the_question_waits_until_nothing_was_typed_for_a_few_seconds() {
        let now = Instant::now();
        assert!(quiet_enough(None, now));
        assert!(!quiet_enough(Some(now), now + Duration::from_secs(2)));
        assert!(quiet_enough(Some(now), now + Duration::from_secs(6)));
        let dir = crate::test_support::unique_dir("reports-typing");
        let mut app = App::with_runtime(
            None,
            Runtime::with_state(Some(dir.join("terminal-runtime.json"))),
        );
        app.agents = agent("claude");
        app.last_typed_at = Some(Instant::now());
        app.offer_agent_reports();
        assert!(
            !app.agent_reports.looked_at.contains("claude"),
            "deferred, not forgotten"
        );
    }

    #[test]
    fn only_esc_leaves_the_question_for_later() {
        assert!(settles(true, false), "Yes");
        assert!(settles(false, false), "No");
        assert!(!settles(false, true), "Esc");
    }

    #[test]
    fn esc_asks_again_once_no_never_and_it_holds_across_restarts() {
        let dir = crate::test_support::unique_dir("reports-later");
        let state = dir.join("terminal-runtime.json");
        let app_on = || {
            let mut app = App::with_runtime(None, Runtime::with_state(Some(state.clone())));
            app.agent_reports.asking = true;
            app
        };
        let claim = |app: &App| {
            app.rt
                .call(
                    "notice.claim",
                    json!({"notice": NOTICE_ID, "later_days": LATER_DAYS}),
                )
                .unwrap()["first"]
                == true
        };
        let first = app_on();
        assert!(claim(&first), "asked the first time");
        let mut first = first;
        first.agent_reports.escaped = true;
        first.agent_reports_answered(false);
        // Esc keeps it waiting, so a restart or a second window is not asked within the days.
        assert!(!claim(&app_on()));
        // An explicit No from the window that was asked ends it for good.
        let mut no = app_on();
        no.agent_reports_answered(false);
        assert!(!claim(&app_on()));
    }

    fn press(app: &mut App, named: NamedKey) {
        let key = WinitKey::Named(named);
        app.handle_key(&super::super::keyboard::KeyInput {
            logical: key.clone(),
            bare: key,
            text: None,
            repeat: false,
        });
    }

    /// A window of `state` showing the question, as `offer_agent_reports` leaves it.
    fn asking(state: &std::path::Path) -> App {
        let mut app = App::with_runtime(None, Runtime::with_state(Some(state.to_owned())));
        app.viewport_size = (1300, 820);
        let first = app
            .rt
            .call(
                "notice.claim",
                json!({"notice": NOTICE_ID, "later_days": LATER_DAYS}),
            )
            .unwrap()["first"]
            == true;
        assert!(first);
        app.agent_reports.asking = true;
        app.confirm = Some(card("claude"));
        app.set_overlay(Overlay::Confirm);
        app
    }

    fn again(state: &std::path::Path) -> bool {
        Runtime::with_state(Some(state.to_owned()))
            .call(
                "notice.claim",
                json!({"notice": NOTICE_ID, "later_days": LATER_DAYS}),
            )
            .unwrap()["first"]
            == true
    }

    #[test]
    fn esc_on_the_card_means_later_and_asks_exactly_once_more() {
        let dir = crate::test_support::unique_dir("reports-esc");
        let state = dir.join("terminal-runtime.json");
        let mut app = asking(&state);
        press(&mut app, NamedKey::Escape);
        assert!(app.confirm.is_none());
        assert!(
            !again(&state),
            "not asked again within the days, in any window"
        );
        // Where the file says the days have passed, the one more ask is exactly one.
        let notices = dir.join("notices").join(NOTICE_ID);
        std::fs::write(&notices, "asks=1\nagain_at=1\n").unwrap();
        assert!(again(&state), "asked once more");
        assert!(!again(&state), "a second window is not asked too");
    }

    #[test]
    fn an_explicit_no_settles_the_notice_even_after_its_days_pass() {
        let dir = crate::test_support::unique_dir("reports-no-late");
        let state = dir.join("terminal-runtime.json");
        let mut app = asking(&state);
        app.confirm_arrived = None;
        press(&mut app, NamedKey::Enter);
        assert!(app.confirm.is_none(), "No closes the card");
        // Its days pass: the settled notice does not come back.
        let file = dir.join("notices").join(NOTICE_ID);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("asks=1"));
        assert!(!again(&state));
    }

    #[test]
    fn a_kind_seyal_cannot_connect_to_is_never_offered() {
        let dir = crate::test_support::unique_dir("reports-none");
        let mut app = App::with_runtime(
            None,
            Runtime::with_state(Some(dir.join("terminal-runtime.json"))),
        );
        app.agents = agent("no-such-agent-kind");
        app.offer_agent_reports();
        assert!(app.confirm.is_none());
        assert!(app.agent_reports.looked_at.contains("no-such-agent-kind"));
    }
}
