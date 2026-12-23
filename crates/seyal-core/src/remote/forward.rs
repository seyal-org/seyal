//! Port forward bookkeeping and specs (REMOTE-012/013). Forwards ride the host's private ssh
//! control connection, so closing or losing that connection closes them too; the registry is
//! cleaned in step and never claims a port is secured without checking.

use std::time::Instant;

use serde_json::{Value, json};

use crate::remote::valid_host;

#[derive(Clone, Debug)]
pub struct Fwd {
    pub id: String,
    pub host_id: String,
    /// `local`, `reverse` or `socket`.
    pub kind: &'static str,
    /// The argument given to ssh `-L` / `-R`, also used to cancel it.
    pub spec: String,
    pub listen: String,
    pub target: String,
    pub exposed: bool,
    pub created: Instant,
    /// For `socket` forwards: the local socket path.
    pub socket: Option<std::path::PathBuf>,
    /// The saved rule this forward was opened from (CONN-005).
    pub rule_id: Option<String>,
    /// Who opened it: the grant's token id, or `person` (CONN-005: revoking the grant closes it).
    pub opened_by: String,
}

impl Fwd {
    pub fn view(&self) -> Value {
        json!({"forward_id": self.id, "host_id": self.host_id, "kind": self.kind, "listen": self.listen,
            "target": self.target, "exposed": self.exposed, "age_ms": self.created.elapsed().as_millis() as u64,
            "owner": "seyal", "socket": self.socket, "state": "open", "rule_id": self.rule_id,
            "opened_by": self.opened_by})
    }
    pub fn flag(&self) -> &'static str {
        flag(self.kind)
    }
}

/// The ssh option that opens or cancels a forward of `kind`.
pub fn flag(kind: &str) -> &'static str {
    match kind {
        "reverse" => "-R",
        "dynamic" => "-D",
        _ => "-L",
    }
}

/// A forward that ended or failed to open, kept so `forward.list {include_ended}` can say what
/// happened to it (bounded: the oldest is dropped first).
#[derive(Clone, Debug)]
pub struct Ended {
    pub view: Value,
}

#[derive(Default)]
pub struct Forwards {
    pub items: Vec<Fwd>,
    pub next: u64,
    /// Most recent last; at most [`MAX_ENDED`].
    pub ended: std::collections::VecDeque<Ended>,
    /// The last error of each saved rule that failed to open, by (host id, rule id); cleared when
    /// the rule opens.
    pub rule_errors: std::collections::HashMap<(String, String), String>,
}

impl Forwards {
    pub fn remember(&mut self, view: Value) {
        if self.ended.len() >= MAX_ENDED {
            self.ended.pop_front();
        }
        self.ended.push_back(Ended { view });
    }
}

pub const MAX_FORWARDS: usize = 64;
pub const MAX_ENDED: usize = 32;

/// The TCP forward kinds (`socket` forwards have their own action).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `-L`: a local port reaches a target through the host.
    Local,
    /// `-R`: a port on the host reaches a target here.
    Reverse,
    /// `-D`: a local SOCKS proxy whose connections leave from the host.
    Dynamic,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "local" => Some(Kind::Local),
            "reverse" => Some(Kind::Reverse),
            "dynamic" => Some(Kind::Dynamic),
            _ => None,
        }
    }
    pub fn word(self) -> &'static str {
        match self {
            Kind::Local => "local",
            Kind::Reverse => "reverse",
            Kind::Dynamic => "dynamic",
        }
    }
    /// Whether the forward listens on this machine (so its port can be checked here).
    pub fn listens_here(self) -> bool {
        self != Kind::Reverse
    }
}

pub struct Req {
    pub kind: Kind,
    pub listen_port: u16,
    pub target_host: String,
    /// Ignored for `dynamic`.
    pub target_port: u16,
    pub expose: bool,
}

/// Whether `h` names this machine's own loopback (an address or `localhost`).
pub fn is_loopback(h: &str) -> bool {
    let h = h.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost")
        || h.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

/// Builds the ssh forward spec. Loopback unless exposure was explicitly requested. Returns the
/// spec, the listen address and the target (`socks` for a dynamic forward).
pub fn spec(r: &Req) -> Result<(String, String, String), String> {
    let bind = if r.expose { "0.0.0.0" } else { "127.0.0.1" };
    if r.kind == Kind::Dynamic {
        if r.listen_port == 0 {
            return Err("ports must be 1..65535".into());
        }
        let listen = format!("{bind}:{}", r.listen_port);
        return Ok((listen.clone(), listen, "socks".into()));
    }
    if r.listen_port == 0 || r.target_port == 0 {
        return Err("ports must be 1..65535".into());
    }
    let h = &r.target_host;
    // `:` separates spec fields, so IPv6 targets must be bracketed.
    if !valid_host(h)
        || h.contains('@')
        || (h.contains(':') && !(h.starts_with('[') && h.ends_with(']')))
    {
        return Err("invalid target_host".into());
    }
    let target = format!("{}:{}", r.target_host, r.target_port);
    let spec = format!("{bind}:{}:{target}", r.listen_port);
    Ok((spec, format!("{bind}:{}", r.listen_port), target))
}

/// A unix socket path that is safe to put in an ssh forward spec (`:` separates its fields).
pub fn socket_ok(p: &str) -> bool {
    p.starts_with('/')
        && p.len() <= 200
        && !p.contains(':')
        && !p.split('/').any(|c| c == "..")
        && !p.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    #[test]
    fn loopback_targets_are_recognised() {
        for h in ["127.0.0.1", "127.1.2.3", "localhost", "[::1]", "::1"] {
            assert!(super::is_loopback(h), "{h}");
        }
        for h in [
            "10.0.0.5",
            "192.168.1.1",
            "example.com",
            "0.0.0.0",
            "[fe80::1]",
        ] {
            assert!(!super::is_loopback(h), "{h}");
        }
    }

    use super::*;

    #[test]
    fn specs_default_to_loopback_and_reject_junk() {
        let mk = |expose| Req {
            kind: Kind::Local,
            listen_port: 8080,
            target_host: "127.0.0.1".into(),
            target_port: 3000,
            expose,
        };
        assert_eq!(spec(&mk(false)).unwrap().0, "127.0.0.1:8080:127.0.0.1:3000");
        assert!(spec(&mk(true)).unwrap().0.starts_with("0.0.0.0:8080:"));
        let mut socks = mk(false);
        socks.kind = Kind::Dynamic;
        socks.target_port = 0;
        assert_eq!(
            spec(&socks).unwrap(),
            (
                "127.0.0.1:8080".into(),
                "127.0.0.1:8080".into(),
                "socks".into()
            )
        );
        socks.expose = true;
        assert_eq!(spec(&socks).unwrap().0, "0.0.0.0:8080");
        assert_eq!(flag("dynamic"), "-D");
        assert_eq!(flag("reverse"), "-R");
        assert_eq!(flag("socket"), "-L");
        let mut bad = mk(false);
        bad.target_host = "a:b".into();
        assert!(spec(&bad).is_err());
        bad.target_host = "-oX".into();
        assert!(spec(&bad).is_err());
        assert!(socket_ok("/run/user/1000/seyal/core.sock"));
        for b in ["rel", "/a:b", "/a/../b", "/a\nb"] {
            assert!(!socket_ok(b), "{b:?}");
        }
    }
}
