//! Which install this build is: the released app, or a local development build.
//!
//! The channel is fixed at compile time by `SEYAL_CHANNEL` (`release` or `dev`, the default), so
//! a build made while developing Seyal never shares a socket, state, config file or agent
//! registration with the Seyal a person is running. Only the release and packaging steps ask for
//! `release`. A binary, its client and the hooks in its panes are built together, so they agree
//! without any environment variable.

use std::ffi::OsStr;

use crate::ClientError;

const fn equals(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// True only in a build made with `SEYAL_CHANNEL=release`. Any other value than `release`,
/// `dev` or unset fails the build, so a typing mistake cannot pick a channel silently.
pub const RELEASE: bool = match option_env!("SEYAL_CHANNEL") {
    None => false,
    Some(v) if equals(v, "release") => true,
    Some(v) if equals(v, "dev") || v.is_empty() => false,
    Some(_) => panic!("SEYAL_CHANNEL must be `release` or `dev`"),
};

const fn pick(release: &'static str, dev: &'static str) -> &'static str {
    if RELEASE { release } else { dev }
}

/// The per-user directory name: under the runtime, data and config directories. Also the name of
/// the command-line link and of the tool server's registration with agents.
pub const DIR: &str = pick("seyal", "seyal-dev");

/// The per-user state directory name (under `$XDG_STATE_HOME` or `~/.local/state`).
pub const STATE_DIR: &str = pick("seyal-next", "seyal-dev-next");

/// The app's name as a person reads it.
pub const APP_NAME: &str = pick("Seyal", "Seyal Dev");

/// The window's name where the terminal has not set one.
pub const WINDOW_TITLE: &str = pick("Seyal Terminal", "Seyal Dev Terminal");

/// The pane variable that names the channel of the app a pane belongs to.
pub const PANE_CHANNEL_VAR: &str = "SEYAL_PANE_CHANNEL";

/// True in a development build running in a pane of another app: the released one (also a
/// release from before panes named their channel). Such a pane's token and `SEYAL_CLI` belong
/// to that app. A release build never says so, so it treats every pane as it always has.
pub fn in_foreign_pane() -> bool {
    foreign(
        RELEASE,
        std::env::var_os(PANE_CHANNEL_VAR).as_deref(),
        std::env::var_os("SEYAL_SESSION").is_some(),
    )
}

/// Whether a refusal of `token` is expected and to be ignored: it is the token of another
/// app's pane, which only that app's service knows, so the program goes on as one outside any
/// pane. Only the service's `auth_failed` counts, never a busy reply or a broken link. A token
/// is always presented first, and one handed on without its pane's session keeps failing as
/// it did.
pub fn refused_elsewhere(token: &str, error: &ClientError) -> bool {
    matches!(error, ClientError::Service(e) if e.code == "auth_failed")
        && in_foreign_pane()
        && std::env::var("SEYAL_PANE_TOKEN").is_ok_and(|pane| pane == token)
}

/// The pane this program runs in, if it is one of this build's app: pane ids are per service,
/// so another app's id would name an unrelated pane here.
pub fn pane_id() -> Option<String> {
    if in_foreign_pane() {
        return None;
    }
    std::env::var("SEYAL_PANE").ok()
}

fn foreign(release: bool, marker: Option<&OsStr>, in_pane: bool) -> bool {
    !release && in_pane && marker != Some(OsStr::new(DIR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_development_build_calls_a_pane_foreign() {
        let ours = Some(OsStr::new(DIR));
        let released = Some(OsStr::new("seyal"));
        assert!(!foreign(true, None, true));
        assert!(!foreign(true, Some(OsStr::new("seyal-dev")), true));
        assert!(!foreign(false, ours, true));
        assert!(!foreign(false, None, false));
        assert!(foreign(false, None, true), "a release that set no marker");
        if !RELEASE {
            assert!(foreign(false, released, true));
        }
    }

    #[test]
    fn each_channel_has_its_own_names() {
        // The released names are what installed copies already use: changing one orphans them.
        let names = [DIR, STATE_DIR, APP_NAME, WINDOW_TITLE];
        if RELEASE {
            assert_eq!(names, ["seyal", "seyal-next", "Seyal", "Seyal Terminal"]);
        } else {
            assert_eq!(
                names,
                [
                    "seyal-dev",
                    "seyal-dev-next",
                    "Seyal Dev",
                    "Seyal Dev Terminal"
                ]
            );
        }
    }
}
