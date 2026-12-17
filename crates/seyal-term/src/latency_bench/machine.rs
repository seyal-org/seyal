//! Machine and build metadata recorded with every result, so two results compare only on
//! matching hardware (the harness applies its matched-metadata rules to these fields).

use std::process::Command;

use serde_json::{Value, json};

/// Runs a system tool by absolute path with an empty environment (it would otherwise run under
/// this helper's permissions with whatever PATH the caller chose).
fn command_output(program: &str, args: &[&str]) -> Option<String> {
    debug_assert!(program.starts_with('/'));
    let out = Command::new(program).env_clear().args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn sysctl(key: &str) -> Option<String> {
    command_output("/usr/sbin/sysctl", &["-n", key])
}

/// Hardware, OS and display facts; unknown values are `null`, never guessed.
pub(crate) fn describe(
    refresh_hz: Option<f64>,
    scale: Option<f64>,
    bundle_id: Option<&str>,
) -> Value {
    json!({
        "os": "Darwin",
        "os_version": command_output("/usr/bin/sw_vers", &["-productVersion"]),
        "arch": std::env::consts::ARCH,
        "cpu": sysctl("machdep.cpu.brand_string"),
        "model": sysctl("hw.model"),
        "ncpu": sysctl("hw.ncpu").and_then(|v| v.parse::<u64>().ok()),
        "mem_bytes": sysctl("hw.memsize").and_then(|v| v.parse::<u64>().ok()),
        "refresh_hz": refresh_hz,
        "backing_scale": scale,
        "helper": {"name": "seyal-latency-bench", "version": env!("CARGO_PKG_VERSION"), "bundle_id": bundle_id},
        "power": command_output("/usr/bin/pmset", &["-g", "batt"]).and_then(|t| t.lines().next().map(str::to_string)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_always_names_the_helper_and_keeps_unknowns_null() {
        let v = describe(None, Some(2.0), None);
        assert_eq!(v["helper"]["name"], "seyal-latency-bench");
        assert!(v["refresh_hz"].is_null());
        assert_eq!(v["backing_scale"], 2.0);
        assert_eq!(v["arch"], std::env::consts::ARCH);
    }
}
