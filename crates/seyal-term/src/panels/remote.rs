//! What a pane row says about a remote session: the parts of a typed `ssh` destination, and why
//! a saved host's ssh ended. Both come over the wire and are bounded and made printable.

use serde_json::Value;

use super::opt;

/// `identity.typed`: what a person's `ssh` command line was told. A guess, never confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "the host chip's menu reads it")]
pub(crate) struct TypedSsh {
    pub destination: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// The saved host the destination matches.
    pub saved_label: Option<String>,
    /// The remembered entry that is this very route, when Core names one.
    pub typed_id: Option<String>,
    /// False when the command said something a replay would drop.
    pub replay: bool,
    /// The command said nothing but user, host and port.
    pub plain: bool,
}

impl TypedSsh {
    pub(super) fn parse(typed: &Value) -> Option<Self> {
        let typed_id = typed["typed_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 64)
            .map(str::to_owned);
        Some(Self {
            typed_id,
            replay: typed["replay"] != false,
            plain: typed["plain"] == true,
            destination: opt(&typed["destination"], 255)?,
            user: opt(&typed["user"], 64),
            port: typed["port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0),
            saved_label: opt(&typed["saved_label"], 64),
        })
    }
}

/// `ended`: the LIKELY reason the ssh of a saved-host pane ended. It only selects words; nothing
/// is started from it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "the recovery card reads it")]
pub(crate) struct Ended {
    /// Core's word (`no_answer`, `refused`, ...); one this window does not know is kept.
    pub reason: String,
    pub at_ms: u64,
    /// The local time it ended, `HH:MM`.
    pub at: Option<String>,
    pub host_id: String,
}

impl Ended {
    pub(super) fn parse(ended: &Value) -> Option<Self> {
        Some(Self {
            reason: opt(&ended["reason"], 32)?,
            at_ms: ended["at_ms"].as_u64().unwrap_or(0),
            at: opt(&ended["at"], 5),
            host_id: opt(&ended["host_id"], 64)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_row_parses_typed_ssh_and_ended_bounded() {
        let typed = TypedSsh::parse(
            &json!({"destination": "h.example\u{1b}[31m", "user": "x".repeat(500),
            "port": 70000, "saved_label": null}),
        )
        .unwrap();
        assert!(!typed.destination.contains('\u{1b}'));
        assert!(typed.user.is_some_and(|u| u.chars().count() <= 65));
        assert_eq!((typed.port, typed.saved_label), (None, None));
        assert_eq!(TypedSsh::parse(&json!({"user": "me"})), None);
        let ended =
            Ended::parse(&json!({"reason": "no_answer", "at_ms": 5, "host_id": "h1"})).unwrap();
        assert_eq!((ended.reason.as_str(), ended.at_ms), ("no_answer", 5));
        assert_eq!(Ended::parse(&json!({"reason": "dropped"})), None);
    }
}
