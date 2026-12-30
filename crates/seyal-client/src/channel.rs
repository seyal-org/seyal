//! The install channel is fixed at compile time by `SEYAL_CHANNEL`.
//! A build and its bundled tools agree on the default socket, state and registration names.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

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

enum Channel {
    Release,
    Beta,
    Dev,
}

const CHANNEL: Channel = match option_env!("SEYAL_CHANNEL") {
    None => Channel::Dev,
    Some(v) if equals(v, "release") => Channel::Release,
    Some(v) if equals(v, "beta") => Channel::Beta,
    Some(v) if equals(v, "dev") || v.is_empty() => Channel::Dev,
    Some(_) => panic!("SEYAL_CHANNEL must be `release`, `beta` or `dev`"),
};

/// True for production and legacy alpha builds.
pub const RELEASE: bool = matches!(CHANNEL, Channel::Release);

const fn pick(release: &'static str, beta: &'static str, dev: &'static str) -> &'static str {
    match CHANNEL {
        Channel::Release => release,
        Channel::Beta => beta,
        Channel::Dev => dev,
    }
}

/// The per-user directory name and the tool server's registration name.
pub const DIR: &str = pick("seyal", "seyal-beta", "seyal-dev");

/// The per-user state directory name (under `$XDG_STATE_HOME` or `~/.local/state`).
pub const STATE_DIR: &str = pick("seyal-next", "seyal-beta-next", "seyal-dev-next");

/// The app's name as a person reads it.
pub const APP_NAME: &str = pick("Seyal", "Seyal Beta", "Seyal Dev");

/// The window's name where the terminal has not set one.
pub const WINDOW_TITLE: &str = pick(
    "Seyal Terminal",
    "Seyal Beta Terminal",
    "Seyal Dev Terminal",
);

/// Short channel marker for SSH control paths, which must fit a Unix socket address.
pub const SSH_MARK: &str = pick("", "b", "d");

/// Resumable transfer suffix for an app-owned partial file beside the user-selected target.
pub const TRANSFER_PART_SUFFIX: &str = pick(".seyal-part", ".seyal-beta-part", ".seyal-dev-part");

/// Service manager name for a user-installed headless runtime.
pub const DAEMON_LABEL: &str = pick("seyald", "seyald-beta", "seyald-dev");

/// The pane variable that names the channel of the app a pane belongs to.
pub const PANE_CHANNEL_VAR: &str = "SEYAL_PANE_CHANNEL";

/// A marked pane belongs to the channel that launched it. Older unmarked panes are
/// treated as production panes so their credentials keep the legacy behavior.
pub fn in_foreign_pane() -> bool {
    foreign(
        std::env::var_os(PANE_CHANNEL_VAR).as_deref(),
        std::env::var_os("SEYAL_SESSION").is_some(),
    )
}

/// A marked foreign pane cannot use this channel's service without losing its pane scope.
pub fn foreign_pane_refusal() -> Option<&'static str> {
    (std::env::var_os(PANE_CHANNEL_VAR).is_some() && in_foreign_pane()).then_some(
        "This command targets a different Seyal channel. Run it from that channel's pane or from outside Seyal.",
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

fn foreign(marker: Option<&OsStr>, in_pane: bool) -> bool {
    in_pane && marker.unwrap_or_else(|| OsStr::new("seyal")) != OsStr::new(DIR)
}

/// Resolve an existing alias and retain any final components that have yet to be created.
pub fn resolve_profile_path(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::path::absolute(if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    })?;
    let mut ancestor = path.as_path();
    let mut missing = Vec::new();
    loop {
        match fs::canonicalize(ancestor) {
            Ok(mut resolved) => {
                resolved.extend(missing.into_iter().rev());
                return Ok(resolved);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A broken symlink or '..' below a missing parent cannot be resolved safely.
                if fs::symlink_metadata(ancestor).is_ok() {
                    return Err(e);
                }
                missing.push(ancestor.file_name().ok_or_else(|| {
                    std::io::Error::other("profile path has an unresolved parent")
                })?);
                ancestor = ancestor.parent().ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Whether a resolved path belongs to a profile, including macOS aliases.
pub fn profile_contains(dir: &Path, root: &Path) -> bool {
    if resolve_profile_path(root).is_ok_and(|resolved| dir.starts_with(resolved)) {
        return true;
    }
    // macOS can expose the same inode through both a firmlink and its backing volume path.
    fs::metadata(root).is_ok_and(|root| {
        dir.ancestors().any(|ancestor| {
            fs::metadata(ancestor).is_ok_and(|m| m.dev() == root.dev() && m.ino() == root.ino())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_channel_recognizes_foreign_panes() {
        let ours = Some(OsStr::new(DIR));
        assert!(!foreign(ours, true));
        assert!(!foreign(None, false));
        assert_eq!(foreign(None, true), !RELEASE, "an older unmarked release");
        for other in ["seyal", "seyal-beta", "seyal-dev"]
            .into_iter()
            .filter(|name| *name != DIR)
        {
            assert!(foreign(Some(OsStr::new(other)), true), "{other}");
        }
    }

    #[test]
    fn each_channel_has_its_own_names() {
        let names = [DIR, STATE_DIR, APP_NAME, WINDOW_TITLE, SSH_MARK];
        let expected = match CHANNEL {
            Channel::Release => ["seyal", "seyal-next", "Seyal", "Seyal Terminal", ""],
            Channel::Beta => [
                "seyal-beta",
                "seyal-beta-next",
                "Seyal Beta",
                "Seyal Beta Terminal",
                "b",
            ],
            Channel::Dev => [
                "seyal-dev",
                "seyal-dev-next",
                "Seyal Dev",
                "Seyal Dev Terminal",
                "d",
            ],
        };
        assert_eq!(names, expected);
    }
}
