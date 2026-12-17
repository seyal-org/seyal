//! Permission and session state, read without prompting. Nothing here posts an event, opens a
//! capture stream or asks the system to show a permission dialog.

use objc2_application_services::AXIsProcessTrusted;
use objc2_core_graphics::{CGDisplayIsAsleep, CGMainDisplayID, CGPreflightScreenCaptureAccess};
use objc2_foundation::NSBundle;

/// What the helper may do, as the system currently reports it for this binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct State {
    /// The bundle identifier of the running binary; `None` when it is not inside an app bundle,
    /// in which case macOS attaches permissions to whatever launched it instead.
    pub(crate) bundle_id: Option<String>,
    pub(crate) accessibility: bool,
    pub(crate) screen_recording: bool,
    pub(crate) display_asleep: bool,
    pub(crate) console_locked: bool,
}

pub(crate) fn read() -> State {
    // SAFETY: AXIsProcessTrusted takes no arguments and only reads the caller's grant; it does
    // not prompt (the variant with the prompt option is not used).
    let accessibility = unsafe { AXIsProcessTrusted() };
    State {
        bundle_id: NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string()),
        accessibility,
        // Reports the Screen Recording grant of this binary; unlike the request call, it never
        // shows a prompt.
        screen_recording: CGPreflightScreenCaptureAccess(),
        display_asleep: CGDisplayIsAsleep(CGMainDisplayID()),
        console_locked: console_locked(),
    }
}

/// Whether the login session is locked, from the I/O registry (no permission needed).
fn console_locked() -> bool {
    std::process::Command::new("/usr/sbin/ioreg")
        .env_clear()
        .args(["-r", "-k", "IOConsoleLocked", "-d", "1"])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("\"IOConsoleLocked\" = Yes"))
}

/// The reasons a trial run cannot start now (empty when it can).
pub(crate) fn blockers(state: &State) -> Vec<&'static str> {
    let mut why = Vec::new();
    if !state.accessibility {
        why.push("Accessibility is not granted to this binary");
    }
    if !state.screen_recording {
        why.push("Screen Recording is not granted to this binary");
    }
    if state.display_asleep {
        why.push("the display is asleep");
    }
    if state.console_locked {
        why.push("the console is locked");
    }
    why
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            bundle_id: None,
            accessibility: true,
            screen_recording: true,
            display_asleep: false,
            console_locked: false,
        }
    }

    #[test]
    fn nothing_blocks_a_fully_permitted_awake_session() {
        assert!(blockers(&state()).is_empty());
    }

    #[test]
    fn every_missing_condition_is_named() {
        let all = State {
            accessibility: false,
            screen_recording: false,
            display_asleep: true,
            console_locked: true,
            ..state()
        };
        assert_eq!(blockers(&all).len(), 4);
    }

    #[test]
    fn reading_the_state_does_not_prompt_or_panic() {
        // Whatever the grants are, this must return a value and not show a dialog.
        let _ = read();
    }
}
