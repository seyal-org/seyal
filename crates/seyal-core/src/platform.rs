//! What this build can do on this OS (SEC-019). Capabilities the OS cannot provide are reported
//! `enabled:false` with a reason; nothing is simulated. `evidence` says what was actually run:
//! it is a fixed statement about the project's test record (docs/platforms.md), not a probe.

use serde_json::{Value, json};

pub(crate) mod process;
pub(crate) mod sys;
// The one implementation lives in the client crate, so a window that never links Core reads
// the same zone.
pub(crate) use seyal_client::zone;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub use process::SERVICE_MALLOC_ARENAS;
pub use process::limit_allocator_arenas;

/// Wall-clock milliseconds since the Unix epoch (0 if the clock is before it).
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A directory we own, not a link, with no group/other access.
pub(crate) fn private_dir_ok(dir: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == sys::uid() && m.mode() & 0o077 == 0)
}

/// The operating system families Seyal has platform-specific code for. Every OS-specific action
/// matches on this, so a platform with no implementation (`Other`) is an explicit arm that reports
/// `unsupported`, never a fall-through to another OS's tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Macos,
    Linux,
    Other,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else {
            Os::Other
        }
    }

    /// The `std::env::consts::OS` style name (`other` for a family without an implementation).
    pub fn name(self) -> &'static str {
        match self {
            Os::Macos => "macos",
            Os::Linux => "linux",
            Os::Other => "other",
        }
    }
}

/// Qualification record for (os, arch). Only combinations with recorded runs are above
/// `unverified`.
pub fn tier(os: &str, arch: &str) -> (&'static str, &'static str) {
    match (os, arch) {
        ("macos", "aarch64") => (
            "verified",
            "full core test suite and terminal client run on Apple silicon macOS",
        ),
        ("linux", "aarch64") => (
            "core-verified",
            "every core test binary passed in an aarch64 Linux container; no Linux GPU or window run",
        ),
        _ => ("unverified", "no recorded test run on this OS/architecture"),
    }
}

/// The first file named `exe` in a PATH directory (a path containing `/` is taken as it is).
pub(crate) fn find_on_path(exe: &str) -> Option<std::path::PathBuf> {
    if exe.contains('/') {
        let p = std::path::PathBuf::from(exe);
        return p.is_file().then_some(p);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

/// True when `exe` names a file on PATH (or is itself a file path).
pub(crate) fn on_path(exe: &str) -> bool {
    find_on_path(exe).is_some()
}

pub fn report() -> Value {
    report_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn report_for(os: &str, arch: &str) -> Value {
    let unix = matches!(os, "macos" | "linux");
    let (t, evidence) = tier(os, arch);
    let off = |why: &str| json!({"enabled": false, "reason": why});
    let on = |how: &str| json!({"enabled": true, "mechanism": how});
    let sandbox = match os {
        "macos" => json!({"enabled": true, "mechanism": "sandbox-exec", "probed": false,
            "note": "isolation.capabilities probes whether it works here"}),
        "linux" => json!({"enabled": true, "mechanism": "unshare", "probed": false,
            "note": "network namespace only; isolation.capabilities probes whether it works here"}),
        _ => off("no isolation mechanism is implemented for this OS"),
    };
    json!({"os": os, "arch": arch, "tier": t, "evidence": evidence,
    "capabilities": {
        "pty": if unix { on("portable-pty") } else { off("PTY backend is only qualified on macOS and Linux") },
        "local_socket": if unix { on("unix domain socket, owner-only") } else { off("the daemon needs Unix domain sockets") },
        "peer_credentials": match os {
            "linux" => on("SO_PEERCRED"),
            "macos" => on("getpeereid"),
            _ => off("no peer credential check, so the daemon refuses to serve"),
        },
        "sandbox": sandbox,
        "remote_transport": off("no network transport exists; ssh is driven through the system client"),
    }})
}

pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut n = max;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    s[..n].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_os_family_matches_the_build_target() {
        #[cfg(target_os = "macos")]
        assert_eq!(Os::current(), Os::Macos);
        #[cfg(target_os = "linux")]
        assert_eq!(Os::current(), Os::Linux);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        assert_eq!(Os::current(), Os::Other);
        assert_eq!(Os::Other.name(), "other");
    }

    #[test]
    fn unsupported_capabilities_are_disabled_not_simulated() {
        let r = report_for("windows", "x86_64");
        assert_eq!(r["tier"], "unverified");
        for k in ["pty", "local_socket", "peer_credentials", "sandbox"] {
            assert_eq!(r["capabilities"][k]["enabled"], false, "{k}");
            assert!(r["capabilities"][k]["reason"].is_string());
        }
        let m = report_for("macos", "aarch64");
        assert_eq!(m["tier"], "verified");
        assert_eq!(m["capabilities"]["sandbox"]["mechanism"], "sandbox-exec");
        assert_eq!(report_for("linux", "x86_64")["tier"], "unverified");
    }
}
