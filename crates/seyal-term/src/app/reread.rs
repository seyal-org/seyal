//! Reads whose silence must not be taken as an answer, and the bounded retry that brings the
//! window up to date once the service answers, without the person doing anything.
//!
//! A read that did not answer (the window connection held by a slow action, a service that is
//! restarting) leaves what is on screen alone and marks what to read again. A refusal the service
//! will repeat (a key or action an older service does not have, a feature turned off) is an
//! answer, handled as it always was.

use super::*;
#[cfg(test)]
use seyal_protocol::error::ErrorBody;

/// What to read again.
pub(super) mod what {
    pub(in crate::app) const SETTINGS: u16 = 1;
    pub(in crate::app) const PANELS: u16 = 1 << 1;
    pub(in crate::app) const CONFIG: u16 = 1 << 2;
    pub(in crate::app) const HOSTS: u16 = 1 << 3;
    pub(in crate::app) const BINDINGS: u16 = 1 << 4;
    pub(in crate::app) const REQUESTS: u16 = 1 << 5;
    pub(in crate::app) const AGENTS: u16 = 1 << 6;
    pub(in crate::app) const INBOX: u16 = 1 << 7;
    pub(in crate::app) const SHEET: u16 = 1 << 8;
    pub(in crate::app) const FOCUS: u16 = 1 << 9;
}

/// The first wait; it doubles up to `LONGEST`.
const FIRST: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(5);
/// Attempts in one run of failures (about three minutes).
const ATTEMPTS: u32 = 40;
/// A failure this long after the last scheduled attempt starts a new run.
const NEW_RUN: Duration = Duration::from_secs(30);

/// One shared backoff timer for everything waiting to be read again.
#[derive(Default)]
pub(super) struct Reread {
    wanted: u16,
    pub(super) bindings_loaded: bool,
    at: Option<Instant>,
    last_attempt: Option<Instant>,
    tries: u32,
    in_round: bool,
}

impl Reread {
    fn failed(&mut self, what: u16, now: Instant) {
        self.wanted |= what;
        if self
            .at
            .or(self.last_attempt)
            .is_some_and(|at| now.saturating_duration_since(at) > NEW_RUN)
        {
            // A stale deadline or an exhausted round must not block a later request.
            self.at = None;
            self.tries = 0;
        }
        if self.at.is_none() && self.tries < ATTEMPTS {
            let wait = FIRST.saturating_mul(1 << self.tries.min(10)).min(LONGEST);
            self.at = Some(now + wait);
            self.tries += 1;
        }
    }

    fn answered(&mut self, what: u16) {
        self.wanted &= !what;
        if self.wanted == 0 && !self.in_round {
            self.at = None;
            self.tries = 0;
        }
    }

    /// What is due now, taken: each read that fails again asks again.
    fn take_due(&mut self, now: Instant) -> u16 {
        if self.at.is_none_or(|at| at > now) {
            return 0;
        }
        self.at = None;
        self.last_attempt = Some(now);
        self.in_round = true;
        std::mem::take(&mut self.wanted)
    }

    /// `pending_answer`: some of the round's reads answer later, on a worker.
    fn end_round(&mut self, pending_answer: bool) {
        self.in_round = false;
        if self.wanted == 0 && !pending_answer {
            self.tries = 0;
        }
    }
}

/// Whether a failure says that the service could not answer now. Any other one is its answer, and
/// asking again changes nothing.
pub(super) fn unanswered(code: &str) -> bool {
    matches!(code, "busy" | "unavailable" | "timeout" | "shutting_down")
}

/// The reply of a read, or `None` when it did not answer. A refusal is a reply
/// (`{"error": ..}`, which callers read as their default).
pub(super) fn answer_of(method: &str, result: backend::CallResult) -> Option<Value> {
    match result {
        Err(e) if unanswered(&e.code) => None,
        result => Some(reply_value(method, result)),
    }
}

impl App {
    /// A read of state the window shows: `None` when the service did not answer, and the caller
    /// keeps what it has.
    pub(super) fn read_answer(&self, method: &str, params: Value) -> Option<Value> {
        #[cfg(test)]
        if let Some(error) = self.injected_fault(method, &params) {
            return answer_of(method, Err(error));
        }
        answer_of(method, self.rt.call(method, params))
    }

    /// The `value` of each named setting, or `None` unless every one answered.
    pub(super) fn read_values(
        &self,
        keys: &[&'static str],
    ) -> Option<HashMap<&'static str, Value>> {
        keys.iter()
            .map(|key| {
                let reply = self.read_answer("settings.get", json!({"key": key}))?;
                Some((*key, reply["value"].clone()))
            })
            .collect()
    }

    /// The person's key bindings, or `None` (and a retry) when they could not be read.
    pub(super) fn bindings_pending(&self) -> bool {
        self.reread.wanted & what::BINDINGS != 0
    }

    pub(super) fn read_bindings(&mut self) -> Option<Vec<Value>> {
        let Some(reply) = self.read_answer("keys.list", json!({"include_disabled":true})) else {
            self.set_shortcut_lookup_ready(false);
            self.reread_failed(what::BINDINGS);
            return None;
        };
        super::keys::prefix::remember(&reply);
        let bindings = reply["bindings"].as_array().cloned();
        self.set_shortcut_lookup_ready(bindings.is_some());
        if bindings.is_some() {
            self.reread.bindings_loaded = true;
            self.reread_answered(what::BINDINGS);
        } else {
            self.reread_failed(what::BINDINGS);
        }
        bindings
    }

    /// Re-reads the person's keybindings, keeping the current set if the read does not answer.
    pub(super) fn reload_user_bindings(&mut self) {
        if let Some(bindings) = self.read_bindings() {
            self.user_bindings = bindings;
            self.warm_param_cache();
        }
    }

    pub(super) fn reread_failed(&mut self, what: u16) {
        self.reread.failed(what, Instant::now());
    }

    pub(super) fn reread_answered(&mut self, what: u16) {
        self.reread.answered(what);
    }

    /// Reads again whatever is due and returns when to wake for the next attempt. Nothing is
    /// marked dirty unless something was read.
    pub(super) fn reread_tick(&mut self, now: Instant) -> Option<Instant> {
        let due = self.reread.take_due(now);
        if due != 0 {
            let wants = |what: u16| due & what != 0;
            if wants(what::SETTINGS) {
                // Covers the panels too.
                self.settings();
            } else if wants(what::PANELS) && self.read_panel_settings() {
                self.force_dirty = true;
            }
            if wants(what::CONFIG) {
                self.config_note();
            }
            if wants(what::HOSTS) {
                self.refresh_hosts();
            }
            if wants(what::BINDINGS) {
                self.reload_user_bindings();
                if self.reread.wanted & what::BINDINGS == 0 {
                    self.bindings_caught_up();
                }
            }
            if wants(what::REQUESTS) {
                self.reload_pending(false);
            }
            if wants(what::AGENTS) {
                self.refresh_agent_status();
            }
            if wants(what::INBOX) && self.overlay == Overlay::Bell {
                self.read_inbox();
            }
            if wants(what::FOCUS) {
                self.alert_focus = None;
                self.report_attention_focus();
            }
            if wants(what::SHEET) {
                self.settings_sheet_notes();
            }
            // Agent status answers on a worker when there is an event loop.
            self.reread
                .end_round(wants(what::AGENTS) && self.proxy.is_some());
        }
        self.reread.at
    }

    /// The bindings could be read after all: the views that list them show them.
    fn bindings_caught_up(&mut self) {
        if self.settings_open() {
            self.key_bindings = self.user_bindings.clone();
            self.settings_page_data();
        } else if self.overlay == Overlay::Keymap {
            self.open_keymap();
        }
        self.force_dirty = true;
    }

    /// A read made to fail by a test (`read_fault`): the method or setting key it names.
    #[cfg(test)]
    pub(super) fn injected_fault(&self, method: &str, params: &Value) -> Option<ErrorBody> {
        if self.fail_reads {
            return Some(ErrorBody::new("busy", "injected"));
        }
        let (target, code) = self.read_fault?;
        (target == method || params["key"] == target).then(|| ErrorBody::new(code, "injected"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_back_off_and_stop() {
        let mut state = Reread::default();
        let mut now = Instant::now();
        let mut waits = Vec::new();
        state.failed(what::HOSTS, now);
        while let Some(at) = state.at {
            waits.push(at - now);
            now = at;
            assert_eq!(state.take_due(now), what::HOSTS);
            state.failed(what::HOSTS, now);
            state.end_round(false);
        }
        assert_eq!(waits.len(), ATTEMPTS as usize);
        assert_eq!(waits[0], FIRST);
        assert!(waits.iter().all(|w| *w <= LONGEST));

        let later = now + NEW_RUN + FIRST;
        state.failed(what::CONFIG, later);
        assert_eq!(state.at, Some(later + FIRST));
        assert_eq!(state.take_due(later + FIRST), what::HOSTS | what::CONFIG);
    }

    #[test]
    fn one_read_answering_does_not_restart_the_wait_of_another() {
        let mut state = Reread::default();
        let mut now = Instant::now();
        state.failed(what::HOSTS | what::CONFIG, now);
        for _ in 0..8 {
            now = state.at.unwrap();
            state.take_due(now);
            state.answered(what::CONFIG);
            state.failed(what::HOSTS, now);
            state.end_round(false);
        }
        assert_eq!(state.at.unwrap() - now, LONGEST);
        state.answered(what::HOSTS);
        assert_eq!(state.at, None);
        state.failed(what::HOSTS, now);
        assert_eq!(state.at.unwrap() - now, FIRST, "a new run starts short");
    }
}
