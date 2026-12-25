//! Which install this build is: the released app, or a local development build.
//!
//! The channel is fixed at compile time by `SEYAL_CHANNEL` (`release` or `dev`, the default), so
//! a build made while developing Seyal never shares a socket, state, config file or agent
//! registration with the Seyal a person is running. Only the release and packaging steps ask for
//! `release`. A binary, its client and the hooks in its panes are built together, so they agree
//! without any environment variable.

use std::path::{Path, PathBuf};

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

/// The state directory name of the channel this build is not.
const OTHER_STATE_DIR: &str = pick("seyal-dev-next", "seyal-next");

/// The token of the pane this program runs in, to present to this build's service.
///
/// A pane of the other channel's app (a development build run from a terminal in the released
/// app, or the reverse) holds a token only that app's service knows, so it is not presented. A
/// pane's `SEYAL_CLI` is a link under its app's state directory, which names the app.
pub fn pane_token() -> Option<String> {
    let cli = std::env::var_os("SEYAL_CLI").map(PathBuf::from);
    if cli.as_deref().is_some_and(of_the_other_channel) {
        return None;
    }
    std::env::var("SEYAL_PANE_TOKEN").ok()
}

fn of_the_other_channel(cli: &Path) -> bool {
    cli.parent()
        .filter(|bin| bin.file_name().is_some_and(|n| n == "bin"))
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .is_some_and(|state| state == OTHER_STATE_DIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_other_channels_pane_is_foreign() {
        let cli = |state: &str| {
            PathBuf::from("/h/.local/state")
                .join(state)
                .join("bin/seyalctl")
        };
        assert!(of_the_other_channel(&cli(OTHER_STATE_DIR)));
        assert!(!of_the_other_channel(&cli(STATE_DIR)));
        assert!(!of_the_other_channel(Path::new(
            "/Applications/Seyal.app/Contents/MacOS/seyalctl"
        )));
    }
}
