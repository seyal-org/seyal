//! Build-channel policies shared by the service and its native client.

/// Stable macOS releases use a cold service restart for app upgrades.
pub fn manual_service_restart(channel: Option<&str>, platform: &str) -> bool {
    channel == Some("stable") && platform == "macos"
}

/// Whether this binary must refuse live service handoff.
pub fn manual_service_restart_for_this_build() -> bool {
    manual_service_restart(option_env!("RELEASE_CHANNEL"), std::env::consts::OS)
}

#[cfg(test)]
mod tests {
    use super::manual_service_restart;

    #[test]
    fn manual_restart_is_limited_to_stable_macos() {
        assert!(manual_service_restart(Some("stable"), "macos"));
        assert!(!manual_service_restart(Some("beta"), "macos"));
        assert!(!manual_service_restart(Some("alpha"), "macos"));
        assert!(!manual_service_restart(None, "macos"));
        assert!(!manual_service_restart(Some("stable"), "linux"));
    }
}
