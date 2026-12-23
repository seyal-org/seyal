//! Reading one policy source: the trust checks, then the content.

use std::{
    io::Read,
    os::unix::{fs::MetadataExt, fs::OpenOptionsExt},
    path::Path,
};

use serde_json::Value;

use super::{SourceState, TrustRules, safe_value};

/// The largest policy file read.
const MAX_BYTES: u64 = 64 * 1024;

/// The only format version this build reads.
const VERSION: u64 = 1;

/// Why a source is not usable: shown to the administrator by `policy.status`.
pub(crate) struct Why(String);

impl From<&str> for Why {
    fn from(s: &str) -> Why {
        Why(s.to_owned())
    }
}

impl From<String> for Why {
    fn from(s: String) -> Why {
        Why(s)
    }
}

fn untrusted(why: impl Into<String>) -> SourceState {
    SourceState::Untrusted(why.into())
}

fn owner_and_mode(m: &std::fs::Metadata, what: &str, trust: &TrustRules) -> Result<(), Why> {
    if !trust.admin_uids.contains(&m.uid()) {
        return Err(format!("{what} is owned by uid {}, not an administrator", m.uid()).into());
    }
    if m.mode() & 0o022 != 0 {
        return Err(format!("{what} is writable by its group or by others").into());
    }
    Ok(())
}

/// Reads and checks the policy at `path`. Absent only when nothing is there at all; anything else
/// that is not a trusted, valid policy is [`SourceState::Untrusted`].
pub(crate) fn read_source(path: &Path, trust: &TrustRules) -> SourceState {
    match std::fs::symlink_metadata(path) {
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound) => return SourceState::Absent,
        Err(e) if e.raw_os_error() == Some(libc::ENOTDIR) => return SourceState::Absent,
        Err(e) => return untrusted(format!("cannot be examined: {e}")),
        Ok(m) if m.file_type().is_symlink() => {
            return untrusted("the policy file is a symbolic link");
        }
        Ok(_) => {}
    }
    let dir = path.parent().unwrap_or(Path::new("/"));
    match std::fs::symlink_metadata(dir) {
        Err(e) => return untrusted(format!("its directory cannot be examined: {e}")),
        Ok(m) if m.file_type().is_symlink() => {
            return untrusted("its directory is a symbolic link");
        }
        Ok(m) => {
            if let Err(e) = owner_and_mode(&m, "its directory", trust) {
                return untrusted(e.0);
            }
        }
    }
    // Open without following a link, then judge the handle, so a swap after the check changes
    // nothing.
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => return untrusted(format!("cannot be opened: {e}")),
    };
    let m = match f.metadata() {
        Ok(m) => m,
        Err(e) => return untrusted(format!("cannot be examined: {e}")),
    };
    if !m.is_file() {
        return untrusted("the policy is not a regular file");
    }
    if let Err(e) = owner_and_mode(&m, "the policy file", trust) {
        return untrusted(e.0);
    }
    if m.len() > MAX_BYTES {
        return untrusted(format!("invalid: larger than {MAX_BYTES} bytes"));
    }
    let mut text = String::new();
    if let Err(e) = (&f).take(MAX_BYTES).read_to_string(&mut text) {
        return untrusted(format!("cannot be read: {e}"));
    }
    parse(&text).unwrap_or_else(|e| untrusted(format!("invalid: {}", e.0)))
}

/// Parses policy text. An unknown key is a warning; a known key of the wrong type or value is an
/// error (the whole policy is then invalid).
pub(crate) fn parse(text: &str) -> Result<SourceState, Why> {
    let v: Value = serde_json::from_str(text).map_err(|e| Why(format!("not valid JSON: {e}")))?;
    let obj = v.as_object().ok_or("the top level must be an object")?;
    let mut warnings = vec![];
    let mut organisation = None;
    let mut locks = vec![];
    let mut versioned = false;
    for (k, val) in obj {
        match k.as_str() {
            "version" => {
                if val.as_u64() != Some(VERSION) {
                    return Err(format!("version must be {VERSION}").into());
                }
                versioned = true;
            }
            "organisation" => {
                let s = val.as_str().ok_or("organisation must be text")?;
                if s.is_empty() || s.chars().count() > 120 || s.chars().any(char::is_control) {
                    return Err("organisation must be 1..120 characters without controls".into());
                }
                organisation = Some(s.to_owned());
            }
            "lock" => {
                let m = val.as_object().ok_or("lock must be an object")?;
                for (key, want) in m {
                    match safe_value(key) {
                        Some(safe) if &safe == want => locks.push(key.clone()),
                        Some(safe) => {
                            return Err(format!(
                                "lock {key} must be {safe}: a policy only restricts"
                            )
                            .into());
                        }
                        None => warnings.push(format!("lock {key}: unknown key, ignored")),
                    }
                }
            }
            other => warnings.push(format!("{other}: unknown key, ignored")),
        }
    }
    if !versioned {
        return Err(format!("version {VERSION} is required").into());
    }
    Ok(SourceState::Valid {
        organisation,
        locks,
        warnings,
    })
}
