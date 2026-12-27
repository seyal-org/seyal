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
    /// The row says `replay` itself. A service from before it sends too little of the route
    /// (no user, port, jump or key) for a saved host to be matched by it.
    pub routed: bool,
    /// The command said nothing but user, host and port.
    pub plain: bool,
    /// The rest of the route, for saving it.
    pub jump: Option<String>,
    pub identity_file: Option<String>,
    pub config_file: Option<String>,
    pub hostname: Option<String>,
    /// The command held options or a remote command that no saved host keeps.
    pub other_options: bool,
    /// A value is shown cleaned: nothing may be opened or saved from these.
    pub altered: bool,
}

/// A path or jump list, to Core's limit; one over it has set [`TypedSsh::altered`].
fn long(value: &Value) -> Option<String> {
    value.as_str().map(super::path).filter(|s| !s.is_empty())
}

/// Shown, and written again only when [`TypedSsh::altered`] is false: never cut.
fn shown(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| s.chars().count() <= 255)
        .map(|s| super::plain(s, 255))
        .filter(|s| !s.is_empty())
}

/// A value that is run again: never cut.
fn whole(value: &Value) -> Option<String> {
    value.as_str().map(super::name).filter(|s| !s.is_empty())
}

impl TypedSsh {
    pub(super) fn parse(typed: &Value) -> Option<Self> {
        // A host name is a name: one over that limit is not kept, and must be known of.
        let hostname_lost = typed["hostname"]
            .as_str()
            .is_some_and(|h| super::name(h).is_empty() && !h.is_empty());
        let altered = hostname_lost
            || !super::intact(
                typed,
                &[
                    "destination",
                    "user",
                    "jump",
                    "identity_file",
                    "config_file",
                    "hostname",
                ],
            );
        let typed_id = typed["typed_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 64)
            .map(str::to_owned);
        let user = match typed["user"].as_str().filter(|user| !user.is_empty()) {
            // Without the user it would be another sign-in, so the whole address goes.
            Some(_) => Some(shown(&typed["user"])?),
            None => None,
        };
        Some(Self {
            typed_id,
            replay: typed["replay"] != false,
            routed: typed["replay"].is_boolean(),
            plain: typed["plain"] == true,
            destination: shown(&typed["destination"])?,
            altered,
            other_options: typed["other_options"] == true,
            user,
            port: typed["port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0),
            saved_label: opt(&typed["saved_label"], 64),
            jump: long(&typed["jump"]),
            identity_file: long(&typed["identity_file"]),
            config_file: long(&typed["config_file"]),
            hostname: whole(&typed["hostname"]),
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
            &json!({"destination": "h.example\u{1b}[31m", "user": "x\u{1b}",
            "port": 70000, "saved_label": null}),
        )
        .unwrap();
        assert!(!typed.destination.contains('\u{1b}'));
        assert!(typed.user.is_some_and(|u| !u.contains('\u{1b}')));
        assert_eq!((typed.port, typed.saved_label), (None, None));
        assert_eq!(TypedSsh::parse(&json!({"user": "me"})), None);
        // Never cut, and never without the user it named.
        let long = "x".repeat(256);
        for row in [
            json!({"destination": long}),
            json!({"destination": "h.example", "user": long}),
        ] {
            assert_eq!(TypedSsh::parse(&row), None);
        }
        let ended =
            Ended::parse(&json!({"reason": "no_answer", "at_ms": 5, "host_id": "h1"})).unwrap();
        assert_eq!((ended.reason.as_str(), ended.at_ms), ("no_answer", 5));
        assert_eq!(Ended::parse(&json!({"reason": "dropped"})), None);
    }

    #[test]
    fn a_route_keeps_its_long_paths_and_says_when_one_is_over_the_limit() {
        let row = |file: &str| json!({"destination": "h.example", "identity_file": file, "jump": "j".repeat(400)});
        let typed = TypedSsh::parse(&row(&format!("/{}", "k".repeat(600)))).unwrap();
        assert!(!typed.altered);
        assert_eq!(typed.identity_file.map(|f| f.len()), Some(601));
        assert_eq!(typed.jump.map(|j| j.len()), Some(400));
        let over = TypedSsh::parse(&row(&format!("/{}", "k".repeat(1100)))).unwrap();
        assert!(over.altered);
    }
}
