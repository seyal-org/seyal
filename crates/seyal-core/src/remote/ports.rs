//! Port discovery (REMOTE-011): parse `ss` or `lsof` output. A missing tool is reported as a
//! missing capability, which is different from "no ports are listening".

use serde_json::{Value, json};

/// Prints `@ss`, `@lsof` or `@none` first, then the tool's listing.
pub const DISCOVER_CMD: &str = "if command -v ss >/dev/null 2>&1; then echo @ss; ss -H -tlnp 2>/dev/null; elif command -v lsof >/dev/null 2>&1; then echo @lsof; lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null; else echo @none; fi";

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Listener {
    pub addr: String,
    pub port: u16,
    pub process: Option<String>,
    pub pid: Option<u32>,
}

impl Listener {
    pub fn json(&self) -> Value {
        json!({"addr": self.addr, "port": self.port, "process": self.process, "pid": self.pid,
            "loopback_only": is_loopback(&self.addr)})
    }
}

pub fn is_loopback(a: &str) -> bool {
    a.starts_with("127.") || a == "[::1]" || a == "::1" || a == "localhost"
}

fn split_addr(s: &str) -> Option<(String, u16)> {
    let (a, p) = s.rsplit_once(':')?;
    Some((a.to_string(), p.parse().ok()?))
}

/// `LISTEN 0 4096 127.0.0.1:8080 0.0.0.0:* users:(("node",pid=123,fd=19))`
fn parse_ss(out: &str) -> Vec<Listener> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.first() != Some(&"LISTEN") || f.len() < 5 {
                return None;
            }
            let (addr, port) = split_addr(f[3])?;
            let users = f.iter().find(|x| x.starts_with("users:"));
            let process = users.and_then(|u| {
                let s = u.split("((\"").nth(1)?;
                Some(s.split('"').next()?.to_string())
            });
            let pid = users.and_then(|u| {
                let s = u.split("pid=").nth(1)?;
                s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
            });
            Some(Listener {
                addr,
                port,
                process,
                pid,
            })
        })
        .collect()
}

/// `node 123 me 19u IPv4 0x... 0t0 TCP 127.0.0.1:8080 (LISTEN)`
fn parse_lsof(out: &str) -> Vec<Listener> {
    out.lines()
        .filter_map(|l| {
            if !l.trim_end().ends_with("(LISTEN)") {
                return None;
            }
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 10 {
                return None;
            }
            let (addr, port) = split_addr(f[f.len() - 2])?;
            let addr = if addr == "*" { "0.0.0.0".into() } else { addr };
            Some(Listener {
                addr,
                port,
                process: Some(f[0].to_string()),
                pid: f[1].parse().ok(),
            })
        })
        .collect()
}

pub enum Discovery {
    Ports(Vec<Listener>),
    /// Neither `ss` nor `lsof` exists.
    Unsupported,
}

pub fn parse(out: &str) -> Option<Discovery> {
    let (first, rest) = out.split_once('\n').unwrap_or((out, ""));
    let mut v = match first.trim() {
        "@ss" => parse_ss(rest),
        "@lsof" => parse_lsof(rest),
        "@none" => return Some(Discovery::Unsupported),
        _ => return None,
    };
    v.sort_by_key(|l| (l.port, l.addr.clone()));
    v.dedup();
    v.truncate(512);
    Some(Discovery::Ports(v))
}

/// Whether a local TCP port is taken: binding the exact address fails, or something already
/// accepts connections on it (a wildcard listener can let a bind of one address through).
pub fn local_port_taken(bind: &str, port: u16) -> bool {
    if std::net::TcpListener::bind((bind, port)).is_err() {
        return true;
    }
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

/// What holds a local port, from this machine's own listener listing (`ss` or `lsof`), when
/// that says: `node (pid 123)`. `None` when no tool is there or it does not name one.
pub fn local_holder(port: u16) -> Option<String> {
    use super::ssh::Transport;
    let local = super::ssh::LocalTransport;
    let o = local
        .run(DISCOVER_CMD, None, std::time::Duration::from_secs(3))
        .ok()?;
    holder_in(&String::from_utf8_lossy(&o.stdout), port)
}

fn holder_in(out: &str, port: u16) -> Option<String> {
    let Discovery::Ports(v) = parse(out)? else {
        return None;
    };
    let l = v.iter().find(|l| l.port == port && l.process.is_some())?;
    let name: String = l
        .process
        .as_deref()?
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    Some(match l.pid {
        Some(pid) => format!("{name} (pid {pid})"),
        None => name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ss_and_lsof() {
        let ss = "@ss\nLISTEN 0 4096 127.0.0.1:8080 0.0.0.0:* users:((\"node\",pid=123,fd=19))\nLISTEN 0 128 [::]:22 [::]:*\n";
        let Some(Discovery::Ports(p)) = parse(ss) else {
            panic!()
        };
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].port, p[0].pid), (22, None));
        assert_eq!(p[1].process.as_deref(), Some("node"));
        assert_eq!(p[1].pid, Some(123));
        assert!(p[1].json()["loopback_only"].as_bool().unwrap());
        let lsof = "@lsof\nCOMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\nnode 77 me 19u IPv4 0xabc 0t0 TCP *:3000 (LISTEN)\npython 78 me 4u IPv6 0xdef 0t0 TCP [::1]:9000 (LISTEN)\n";
        let Some(Discovery::Ports(p)) = parse(lsof) else {
            panic!()
        };
        assert_eq!(
            (p[0].addr.as_str(), p[0].port, p[0].pid),
            ("0.0.0.0", 3000, Some(77))
        );
        assert_eq!(p[1].addr, "[::1]");
        assert!(matches!(parse("@none\n"), Some(Discovery::Unsupported)));
        assert!(matches!(parse("@ss\n"), Some(Discovery::Ports(v)) if v.is_empty()));
        assert!(parse("garbage").is_none());
    }

    #[test]
    fn names_the_holder_of_a_port_and_probes_it() {
        let ss = "@ss\nLISTEN 0 4096 127.0.0.1:8080 0.0.0.0:* users:((\"node\",pid=123,fd=19))\n";
        assert_eq!(holder_in(ss, 8080).as_deref(), Some("node (pid 123)"));
        assert_eq!(holder_in(ss, 8081), None);
        assert_eq!(holder_in("@none\n", 8080), None);
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(local_port_taken("127.0.0.1", port));
        drop(l);
        // Other tests in this binary ask the system for free ports at the same time and may be
        // handed this one for a moment; it reads as free again within a short wait.
        let freed = (0..40).any(|_| {
            let free = !local_port_taken("127.0.0.1", port);
            if !free {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            free
        });
        assert!(freed, "port {port} still taken after the listener closed");
    }
}
