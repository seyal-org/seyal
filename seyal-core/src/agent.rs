//! Agent lifecycle: identity, state and detection.
//!
//! State has a source. `Reported` comes from the agent or its hooks (a claim); `Observed` comes
//! from what the terminal screen actually shows (a fact). Observed approval prompts override a
//! reported "working" because hooks do not cover every approval dialog. Never invent progress.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
}

impl State {
    pub fn to_string_lower(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Working => "working",
            State::Blocked => "blocked",
            State::Done => "done",
            State::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Reported,
    Observed,
}

/// Kinds with a known launch command. Anything else needs an explicit argv.
pub fn command_for(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "claude" => &["claude"],
        "codex" => &["codex"],
        "gemini" => &["gemini"],
        "opencode" => &["opencode"],
        "amp" => &["amp"],
        "pi" => &["pi"],
        "droid" => &["droid"],
        "copilot" => &["copilot"],
        _ => return None,
    })
}

/// Launch argv that resumes a provider conversation, for kinds with a known resume form.
/// Anything else cannot be resumed safely, so the caller must start fresh (never guess).
pub fn resume_command(kind: &str, id: &str) -> Option<Vec<String>> {
    let id_ok = !id.is_empty()
        && !id.starts_with('-')
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !id_ok {
        return None;
    }
    let v = |a: &[&str]| {
        a.iter()
            .map(|s| s.to_string())
            .chain([id.to_string()])
            .collect::<Vec<_>>()
    };
    Some(match kind {
        "claude" => v(&["claude", "--resume"]),
        "codex" => v(&["codex", "resume"]),
        _ => return None,
    })
}

/// What the screen shows. Conservative: `Unknown` when nothing recognisable is present.
pub fn observe(screen_text: &str) -> State {
    let tail: String = screen_text
        .lines()
        .rev()
        .take(25)
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    const BLOCKED: &[&str] = &[
        "do you want to",
        "(y/n)",
        "[y/n]",
        "allow this",
        "approve",
        "press enter to confirm",
        "yes, and don't ask again",
        // Not the bare word: an idle screen can list a "/permissions" command.
        "permission to",
        "requires permission",
        // Auth screens: sign-in, login, 2FA, API keys
        "password:",
        "enter your password",
        "please authenticate",
        "authentication required",
        "sign in to",
        "sign in with",
        "sign-in required",
        "log in to",
        "log in with",
        "login required",
        "login:",
        "api key:",
        "enter your api key",
        "enter your api_key",
        "enter your code",
        "enter your 2fa",
        "enter your two-factor",
        "enter your verification code",
        "verification code:",
        "code required",
        // Config/setup: theme selection, preferences
        "choose theme",
        "select theme",
        "choose a theme",
        "select a theme",
        "select a color scheme",
        "select language",
        "choose a language",
        // Generic waiting prompts that need user interaction
        "press enter",
        "press any key",
        "[enter]",
        "[y/n",
    ];
    const WORKING: &[&str] = &[
        "esc to interrupt",
        "ctrl+c to interrupt",
        "ctrl-c to interrupt",
        "press esc to cancel",
        "working (",
        "thinking",
    ];
    if BLOCKED.iter().any(|m| tail.contains(m)) {
        State::Blocked
    } else if WORKING.iter().any(|m| tail.contains(m)) {
        State::Working
    } else if tail.trim().is_empty() {
        State::Unknown
    } else {
        State::Idle
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub state: State,
    pub message: Option<String>,
    pub seq: u64,
    pub at: Instant,
}

/// Combines a report and an observation into the state shown to clients.
/// A report older than `ttl` is stale and ignored. Returns (state, source).
pub fn resolve(
    report: Option<&Report>,
    observed: State,
    exited: bool,
    ttl: Duration,
) -> (State, Source) {
    if exited {
        return (State::Done, Source::Observed);
    }
    if observed == State::Blocked {
        return (State::Blocked, Source::Observed);
    }
    match report {
        Some(r) if r.at.elapsed() <= ttl => (r.state, Source::Reported),
        _ => (observed, Source::Observed),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lifetime {
    /// Closed when its work finishes.
    Ephemeral,
    /// Kept alive and reusable until closed.
    #[default]
    Persistent,
}

pub struct Agent {
    pub name: String,
    pub kind: String,
    pub pane: Option<String>,
    pub session: String,
    pub parent: Option<String>,
    pub role: Option<String>,
    pub lifetime: Lifetime,
    pub report: Option<Report>,
    /// The provider's own conversation id, if the agent or its hook reported it.
    pub provider_session: Option<String>,
    pub created: Instant,
    pub state_since: Instant,
    pub last_state: State,
}

pub fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && n.len() <= 32
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_' || x == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observation_is_conservative() {
        assert_eq!(observe(""), State::Unknown);
        assert_eq!(observe("> \n"), State::Idle);
        assert_eq!(observe("✻ Thinking… (esc to interrupt)"), State::Working);
        assert_eq!(observe("Do you want to proceed?\n 1. Yes"), State::Blocked);
        assert_eq!(
            observe(
                "a long scrollback line mentioning thinking\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n> "
            ),
            State::Idle,
            "old output is ignored"
        );
        // Auth screens are blocked (not ready for prompt)
        assert_eq!(observe("Enter your password:"), State::Blocked);
        assert_eq!(observe("API Key:"), State::Blocked);
        assert_eq!(observe("Please authenticate"), State::Blocked);
        // Config/setup screens are blocked
        assert_eq!(observe("Choose theme: [1] Light [2] Dark"), State::Blocked);
        assert_eq!(observe("Select language (press enter):"), State::Blocked);
        // Generic prompts needing interaction are blocked
        assert_eq!(observe("Press any key to continue"), State::Blocked);
    }

    #[test]
    fn observed_blocked_beats_reported_working_and_exit_wins() {
        let r = Report {
            state: State::Working,
            message: None,
            seq: 1,
            at: Instant::now(),
        };
        let ttl = Duration::from_secs(30);
        assert_eq!(
            resolve(Some(&r), State::Idle, false, ttl),
            (State::Working, Source::Reported)
        );
        assert_eq!(
            resolve(Some(&r), State::Blocked, false, ttl),
            (State::Blocked, Source::Observed)
        );
        assert_eq!(
            resolve(Some(&r), State::Idle, true, ttl),
            (State::Done, Source::Observed)
        );
        let stale = Report {
            at: Instant::now() - Duration::from_secs(60),
            ..r
        };
        assert_eq!(
            resolve(Some(&stale), State::Idle, false, ttl),
            (State::Idle, Source::Observed)
        );
    }

    #[test]
    fn names() {
        assert!(valid_name("rev-1_a"));
        assert!(!valid_name("1a") && !valid_name("A") && !valid_name(""));
    }
}

#[cfg(test)]
mod resume_tests {
    use super::*;

    #[test]
    fn resume_is_only_for_known_kinds_and_safe_ids() {
        assert_eq!(
            resume_command("claude", "abc-123").unwrap(),
            vec!["claude", "--resume", "abc-123"]
        );
        assert_eq!(resume_command("codex", "x").unwrap()[1], "resume");
        assert!(resume_command("pi", "x").is_none());
        assert!(
            resume_command("claude", "--evil").is_none(),
            "an id can never be an option"
        );
        assert!(
            resume_command("claude", "a b").is_none() && resume_command("claude", "").is_none()
        );
    }
}
