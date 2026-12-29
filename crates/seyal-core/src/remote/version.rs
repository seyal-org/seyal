//! Protocol version negotiation (REMOTE-020): both sides advertise a range and features; the
//! highest common version wins, anything else is a clear, actionable error.

use serde_json::{Value, json};

use seyal_protocol::{Hello, Offer, VERSION};

/// Oldest wire version this build still speaks.
pub const MIN_PROTOCOL: u32 = 1;

/// Optional capabilities a peer can require.
pub const FEATURES: &[&str] = &[
    "resume-events",
    "scoped-tokens",
    "host-profiles",
    "forwards",
    "file-copy",
    "capture",
    "tape",
];

pub fn info() -> Value {
    json!({"name":"seyal-core","version":env!("CARGO_PKG_VERSION"),"protocol":VERSION,
        "min_protocol":MIN_PROTOCOL,"features":FEATURES,"channel":seyal_client::channel::DIR,
        "trust_boundary":"same-user","isolation":crate::access::isolation_status(),
        "trust_note":"any process of this user that can open the socket holds every scope; scopes and targets bind only connections that narrow themselves. Use execution isolation (isolation.run) to confine untrusted programs"})
}

#[derive(Debug, PartialEq, Eq)]
pub struct Peer {
    pub max: u32,
    pub min: u32,
    pub require: Vec<String>,
}

/// What this build speaks.
pub const OFFER: Offer = Offer {
    min: MIN_PROTOCOL,
    max: VERSION,
    features: FEATURES,
};

/// Picks the version both sides speak, or says exactly why not (the rules are the contract's:
/// `seyal_protocol::version`).
pub fn negotiate(peer: &Peer) -> Result<u32, (String, String)> {
    let hello = Hello {
        protocol: peer.max,
        min_protocol: peer.min,
        require: peer.require.clone(),
    };
    seyal_protocol::version::negotiate(&OFFER, &hello)
        .map_err(|e| (e.code.as_str().to_string(), e.message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(max: u32, min: u32) -> Peer {
        Peer {
            max,
            min,
            require: vec![],
        }
    }

    #[test]
    fn picks_highest_common_and_explains_mismatch() {
        assert_eq!(negotiate(&peer(VERSION + 3, 1)), Ok(VERSION));
        let (c, m) = negotiate(&peer(VERSION + 5, VERSION + 2)).unwrap_err();
        assert_eq!(c, "incompatible_protocol");
        assert!(m.contains("upgrade seyald"), "{m}");
        let (c, _) = negotiate(&Peer {
            require: vec!["teleport".into()],
            ..peer(VERSION, 1)
        })
        .unwrap_err();
        assert_eq!(c, "missing_feature");
        assert_eq!(negotiate(&peer(1, 2)).unwrap_err().0, "invalid_params");
    }
}
