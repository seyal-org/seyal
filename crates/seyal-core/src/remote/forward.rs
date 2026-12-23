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
}

impl Fwd {
    pub fn view(&self) -> Value {
        json!({"forward_id": self.id, "host_id": self.host_id, "kind": self.kind, "listen": self.listen,
            "target": self.target, "exposed": self.exposed, "age_ms": self.created.elapsed().as_millis() as u64,
            "owner": "seyal", "socket": self.socket})
    }
    pub fn flag(&self) -> &'static str {
        if self.kind == "reverse" { "-R" } else { "-L" }
    }
}

#[derive(Default)]
pub struct Forwards {
    pub items: Vec<Fwd>,
    pub next: u64,
}

pub const MAX_FORWARDS: usize = 64;

pub struct Req {
    pub reverse: bool,
    pub listen_port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub expose: bool,
}

/// Whether `h` names this machine's own loopback (an address or `localhost`).
pub fn is_loopback(h: &str) -> bool {
    let h = h.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost")
        || h.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

/// Builds the ssh forward spec. Loopback unless exposure was explicitly requested.
pub fn spec(r: &Req) -> Result<(String, String, String), String> {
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
    let bind = if r.expose { "0.0.0.0" } else { "127.0.0.1" };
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
            reverse: false,
            listen_port: 8080,
            target_host: "127.0.0.1".into(),
            target_port: 3000,
            expose,
        };
        assert_eq!(spec(&mk(false)).unwrap().0, "127.0.0.1:8080:127.0.0.1:3000");
        assert!(spec(&mk(true)).unwrap().0.starts_with("0.0.0.0:8080:"));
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
