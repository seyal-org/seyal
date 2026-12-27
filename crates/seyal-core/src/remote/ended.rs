//! Why the `ssh` of a pane Seyal opened on a saved host ended (`host.list` `last_end`, the ended
//! pane's `panel.state` row, the `host.ended` event).
//!
//! Three rules hold. The pane's screen is read only after its `ssh` has exited: while `ssh` runs,
//! only `ssh` talks to the person, and nothing here looks. The reason is LIKELY, not known: it
//! comes from the last lines on the screen, which the far side could have printed too, so it only
//! selects words and starts nothing (no retry, no check, no record of activity). And it exists
//! only for saved hosts. The lines themselves are never kept or returned.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::runtime::Runtime;
use crate::session::Session;
use crate::sync::LockExt;

/// A saved-host pane whose `ssh` has lived this long shows the host is fine.
const UP: Duration = Duration::from_secs(30);
/// Rows read back from an ended pane to find its last lines.
const ROWS_READ: usize = 500;
/// The last non-empty lines the reason is chosen from, and the most characters of each.
const LAST_LINES: usize = 8;
const LINE_CHARS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    HostKeyChanged,
    SignInRefused,
    NameNotFound,
    Refused,
    NoAnswer,
    Dropped,
    Unknown,
}

impl Reason {
    fn name(self) -> &'static str {
        match self {
            Reason::HostKeyChanged => "host_key_changed",
            Reason::SignInRefused => "sign_in_refused",
            Reason::NameNotFound => "name_not_found",
            Reason::Refused => "refused",
            Reason::NoAnswer => "no_answer",
            Reason::Dropped => "dropped",
            Reason::Unknown => "unknown",
        }
    }
}

/// The likely reason for `lines` (oldest first): the first match from the last line upwards.
fn reason(lines: &[&str]) -> Reason {
    let lower: Vec<String> = lines.iter().map(|l| l.to_ascii_lowercase()).collect();
    // `ssh` says a reset during the key exchange twice; the second line alone reads like a drop.
    let during_kex = lower
        .iter()
        .any(|l| l.starts_with("kex_exchange_identification"));
    // Only words that say a known key is another now. A key ssh does not know, or a person's
    // "no", ends in the bare "Host key verification failed." as well.
    let changed = |l: &String| {
        l.contains("remote host identification has changed")
            || l.contains("has changed and you have requested strict checking")
            || l.contains("host key for ") && l.contains(" has changed")
            || l.starts_with("offending ") && l.contains(" key ")
    };
    for (at, l) in lower.iter().enumerate().rev() {
        let any = |needles: &[&str]| needles.iter().any(|n| l.contains(n));
        if changed(l) {
            return Reason::HostKeyChanged;
        }
        // The bare line ends the reading: what stands above it is not this end's reason.
        if l.contains("host key verification failed") {
            return if lower[..at].iter().any(changed) {
                Reason::HostKeyChanged
            } else {
                Reason::Unknown
            };
        }
        if any(&[
            "permission denied (",
            "too many authentication failures",
            "no supported authentication methods",
        ]) {
            return Reason::SignInRefused;
        }
        if any(&["could not resolve hostname"]) {
            return Reason::NameNotFound;
        }
        if any(&["connection refused"]) {
            return Reason::Refused;
        }
        if l.starts_with("ssh:")
            && any(&[
                "operation timed out",
                "connection timed out",
                "no route to host",
                "network is unreachable",
            ])
        {
            return Reason::NoAnswer;
        }
        // The host took the connection and said nothing: no line starts with `ssh:` then.
        if any(&["timed out during banner exchange"])
            || l.starts_with("connection to ") && l.contains(" port ") && l.ends_with(" timed out")
        {
            return Reason::NoAnswer;
        }
        if any(&[
            "client_loop:",
            "broken pipe",
            "closed by remote host",
            "not responding",
        ]) || any(&["connection reset by"])
            && !during_kex
            && !l.starts_with("kex_exchange_identification")
        {
            return Reason::Dropped;
        }
    }
    Reason::Unknown
}

/// The part of `text` (logical lines) after the last line that is `separator`; all of it when
/// there is none, or the line has scrolled out of what was read.
fn current_attempt<'a>(text: &'a str, separator: Option<&str>) -> &'a str {
    let Some(separator) = separator else {
        return text;
    };
    let mut after = 0;
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        end += line.len();
        if line.trim_end() == separator {
            after = end;
        }
    }
    &text[after..]
}

/// The last non-empty lines of the screen, cut and without control characters.
fn last_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control())
                .take(LINE_CHARS)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .take(LAST_LINES)
        .collect();
    lines.reverse();
    lines
}

/// The newest end of one host's panes.
#[derive(Clone)]
struct LastEnd {
    at_ms: u64,
    reason: Reason,
    session: String,
    pane: String,
}

/// How one pane's session ended, for its card.
struct SessionEnd {
    host: String,
    reason: Reason,
    at_ms: u64,
    /// The local time, `HH:MM`.
    at: String,
}

/// What is known about ended panes; in memory only.
#[derive(Default)]
pub(crate) struct Ends {
    hosts: HashMap<String, LastEnd>,
    /// By ended session: host, reason and time. One card per ended pane, however many ended.
    sessions: HashMap<String, SessionEnd>,
}

/// What the watcher remembers between passes.
#[derive(Default)]
pub(crate) struct Watch {
    /// Sessions whose end was looked at.
    done: HashSet<String>,
    /// When each running saved-host session was first seen.
    first: HashMap<String, Instant>,
    /// Sessions that have already cleared their host's last end by staying up.
    stayed: HashSet<String>,
}

impl Runtime {
    pub(crate) fn note_ended_host_panes(
        &self,
        sessions: &[(String, Arc<Session>)],
        watch: &mut Watch,
    ) {
        self.note_ended_at(sessions, watch, Instant::now());
    }

    fn note_ended_at(&self, sessions: &[(String, Arc<Session>)], watch: &mut Watch, now: Instant) {
        let live: HashSet<&str> = sessions.iter().map(|(id, _)| id.as_str()).collect();
        watch.done.retain(|id| live.contains(id.as_str()));
        watch.first.retain(|id, _| live.contains(id.as_str()));
        watch.stayed.retain(|id| live.contains(id.as_str()));
        // Bookkeeping: a runtime with no saved-host pane must not load the Remote pack.
        if let Some(rx) = self.rx_if_started() {
            rx.ended
                .locked()
                .sessions
                .retain(|id, _| live.contains(id.as_str()));
        }
        let saved: Vec<(&String, &Arc<Session>, String)> = {
            let meta = self.st.meta.locked();
            sessions
                .iter()
                .filter_map(|(id, s)| {
                    let origin = meta.get(id)?.pane_origin.as_ref()?;
                    (origin.pack == "remote").then(|| (id, s, origin.id.clone()))
                })
                .collect()
        };
        for (id, session, host) in saved {
            let up = |watch: &Watch| {
                watch
                    .first
                    .get(id)
                    .is_some_and(|at| now.duration_since(*at) >= UP)
            };
            if !session.exit_recorded() {
                watch.first.entry(id.clone()).or_insert(now);
                if up(watch) && watch.stayed.insert(id.clone()) {
                    self.rx().ended.locked().hosts.remove(&host);
                }
                continue;
            }
            if !watch.done.insert(id.clone()) {
                continue;
            }
            let Some((code, signal)) = session.exit_info() else {
                continue;
            };
            // Any other status is the far shell's own: not a failure of ssh.
            if code != 255 && signal.is_none() {
                if up(watch) {
                    self.rx().ended.locked().hosts.remove(&host);
                }
                continue;
            }
            let pane = self
                .model
                .locked()
                .panes
                .iter()
                .find(|p| &p.session == id)
                .map(|p| p.id.clone());
            // No pane: Seyal or the person closed it. A removed host gets nothing.
            let Some(pane) = pane else { continue };
            if self.host(&host).is_err() {
                continue;
            }
            // The one read of the screen, made only now that ssh has exited.
            let text = session
                .history_text(0, ROWS_READ, false, true)
                .ok()
                .flatten()
                .map(|(text, _)| text)
                .unwrap_or_default();
            // What an earlier attempt printed, shown again above the line, says nothing
            // about this one.
            let line = self
                .st
                .meta
                .locked()
                .get(id)
                .and_then(|m| m.reconnect_line.clone());
            let lines = last_lines(current_attempt(&text, line.as_deref()));
            let why = reason(&lines.iter().map(String::as_str).collect::<Vec<_>>());
            // Asked before any lock is taken.
            let at = crate::runtime::local_time();
            let end = LastEnd {
                at_ms: crate::platform::now_ms(),
                reason: why,
                session: id.clone(),
                pane: pane.clone(),
            };
            {
                let mut ends = self.rx().ended.locked();
                let shown = SessionEnd {
                    host: host.clone(),
                    reason: why,
                    at_ms: end.at_ms,
                    at,
                };
                ends.sessions.insert(id.clone(), shown);
                ends.hosts.insert(host.clone(), end);
            }
            self.emit(
                "host.ended",
                json!({"host_id": host, "pane": pane, "reason": why.name()}),
            );
        }
    }

    /// `host.list`'s `last_end`, if the host has one.
    pub(crate) fn last_end(&self, host_id: &str) -> Option<Value> {
        let ends = self.rx().ended.locked();
        let e = ends.hosts.get(host_id)?;
        Some(
            json!({"at_ms": e.at_ms, "reason": e.reason.name(), "pane": e.pane,
            "session": e.session}),
        )
    }

    /// The `ended` of the `panel.state` row of `session`, if its ssh failed.
    pub(crate) fn ended_of(&self, session: &str) -> Option<Value> {
        let ends = self.rx_if_started()?.ended.locked();
        let e = ends.sessions.get(session)?;
        Some(json!({"reason": e.reason.name(), "at_ms": e.at_ms, "at": e.at, "host_id": e.host}))
    }

    /// A removed host takes what was known about its panes with it.
    pub(crate) fn forget_ends(&self, host_id: &str) {
        let mut ends = self.rx().ended.locked();
        ends.hosts.remove(host_id);
        ends.sessions.retain(|_, e| e.host != host_id);
    }
}

#[cfg(test)]
#[path = "ended/tests.rs"]
mod tests;
