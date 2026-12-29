use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use super::{
    HookOwnership, MAX_FILE, check_output_size, open_settings_parent, read_settings_at,
    read_settings_with_identity_at,
};
use crate::{proto::ErrorBody, runtime::err};

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SettingsIdentity {
    device: u64,
    inode: u64,
    modified: i64,
    modified_nanos: i64,
}

impl SettingsIdentity {
    pub(crate) fn of(file: &std::fs::File) -> Result<Self, ErrorBody> {
        file.metadata()
            .map(|metadata| Self::from_metadata(&metadata))
            .map_err(|e| err("io", e.to_string()))
    }

    pub(super) fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            modified: metadata.mtime(),
            modified_nanos: metadata.mtime_nsec(),
        }
    }
}

pub(crate) struct SettingsSnapshot {
    pub text: String,
    pub mode: u32,
    pub identity: SettingsIdentity,
}

pub(crate) struct SettingsPrior<'a> {
    pub snapshot: Option<(&'a str, u32)>,
    pub identity: Option<SettingsIdentity>,
}

/// Reopen the named file, checking both path and contents before changing ownership or bytes.
pub(crate) fn verify_settings(
    dir: &std::fs::File,
    path: &Path,
    expected: Option<&str>,
    identity: Option<SettingsIdentity>,
    limit: u64,
) -> Result<(), ErrorBody> {
    let conflict = || err("conflict", "settings changed during the edit");
    let name = path.file_name().ok_or_else(conflict)?;
    let current_parent = open_settings_parent(path, false)?.ok_or_else(conflict)?;
    let metadata = |file: &std::fs::File| file.metadata().map_err(|e| err("io", e.to_string()));
    let original_dir = metadata(dir)?;
    let current_dir = metadata(&current_parent)?;
    if (original_dir.dev(), original_dir.ino()) != (current_dir.dev(), current_dir.ino()) {
        return Err(conflict());
    }
    let current =
        read_settings_with_identity_at(dir, Path::new(name), limit).map_err(|_| conflict())?;
    if current.as_ref().map(|snapshot| snapshot.text.as_str()) != expected
        || identity
            .is_some_and(|expected| current.is_none_or(|snapshot| snapshot.identity != expected))
    {
        return Err(conflict());
    }
    Ok(())
}

pub(crate) fn commit_locked_settings(
    dir: &std::fs::File,
    path: &Path,
    snapshot: Option<&(String, u32)>,
    proposed: &str,
    limit: u64,
    suffix: &str,
    ownership: Option<(PathBuf, Vec<u8>)>,
) -> Result<bool, ErrorBody> {
    let prior = SettingsPrior {
        snapshot: snapshot.map(|(text, mode)| (text.as_str(), *mode)),
        identity: None,
    };
    commit_locked_settings_with(dir, path, prior, proposed, limit, suffix, |_| Ok(ownership))
}

/// Prepare ownership after the replacement file has been written and synced but before
/// publishing it. A pending record can then identify that exact file on a retry.
pub(crate) fn commit_locked_settings_with(
    dir: &std::fs::File,
    path: &Path,
    prior: SettingsPrior<'_>,
    proposed: &str,
    limit: u64,
    suffix: &str,
    prepare_ownership: impl FnOnce(&std::fs::File) -> Result<Option<(PathBuf, Vec<u8>)>, ErrorBody>,
) -> Result<bool, ErrorBody> {
    let name = path
        .file_name()
        .ok_or_else(|| err("invalid_params", "missing settings filename"))?;
    check_output_size(proposed, limit)?;
    let SettingsPrior { snapshot, identity } = prior;
    let conflict = || {
        err(
            "conflict",
            "settings changed during the edit; nothing was written",
        )
    };
    let check = || {
        verify_settings(dir, path, snapshot.map(|(text, _)| text), identity, limit)
            .map_err(|e| if e.code == "conflict" { conflict() } else { e })
    };
    check()?;
    let mut backup = name.to_owned();
    backup.push(suffix);
    let backed_up = if let Some((original, _)) = snapshot {
        let created =
            write_settings_at(dir, &backup, original.as_bytes(), 0o600, false, |_| Ok(()))?;
        if created {
            if let Err(e) = dir.sync_all() {
                let _ = rustix::fs::unlinkat(dir, &backup, rustix::fs::AtFlags::empty());
                return Err(err("io", e.to_string()));
            }
        } else {
            read_settings_at(dir, Path::new(&backup), limit)?.ok_or_else(conflict)?;
        }
        created
    } else {
        false
    };
    let mut ownership_before_write = None;
    let result = (|| {
        if !write_settings_at(
            dir,
            name,
            proposed.as_bytes(),
            snapshot.map_or(0o600, |(_, mode)| mode),
            snapshot.is_some(),
            |file| {
                check()?;
                if let Some((path, bytes)) = prepare_ownership(file)? {
                    let previous = match crate::private::read_bounded_following(&path, MAX_FILE) {
                        Ok(bytes) => Some(bytes),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => {
                            return Err(err("io", format!("could not read hook ownership: {e}")));
                        }
                    };
                    ownership_before_write = Some((path.clone(), bytes.clone(), previous));
                    HookOwnership::save(Some((path, bytes)))?;
                }
                check()
            },
        )? {
            return Err(conflict());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let backup_rollback = if backed_up {
            rustix::fs::unlinkat(dir, &backup, rustix::fs::AtFlags::empty())
        } else {
            Ok(())
        };
        if let Some((path, bytes, previous)) = ownership_before_write
            && crate::private::read_bounded_following(&path, MAX_FILE)
                .is_ok_and(|current| current == bytes)
        {
            let rollback = match previous {
                Some(old) => crate::private::write_durable(&path, &old),
                None => std::fs::remove_file(&path),
            };
            rollback.map_err(|e| {
                err(
                    "io",
                    format!("{}; ownership rollback failed: {e}", error.message),
                )
            })?;
        }
        backup_rollback.map_err(|e| {
            err(
                "io",
                format!("{}; backup rollback failed: {e}", error.message),
            )
        })?;
        return Err(error);
    }
    dir.sync_all().map_err(|e| err("io", e.to_string()))?;
    Ok(backed_up)
}

fn write_settings_at(
    dir: &std::fs::File,
    name: &std::ffi::OsStr,
    bytes: &[u8],
    mode: u32,
    replace: bool,
    check: impl FnOnce(&std::fs::File) -> Result<(), ErrorBody>,
) -> Result<bool, ErrorBody> {
    use rustix::fs::{AtFlags, Mode, OFlags, fchmod, linkat, openat, renameat, unlinkat};
    use rustix::io::Errno;
    use std::io::Write;
    let io_error = |e: std::io::Error| err("io", e.to_string());
    let temp = format!(
        ".seyal-hooks-{}",
        crate::private::random_hex(16).map_err(io_error)?
    );
    let fd = openat(
        dir,
        temp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::from_raw_mode(0o600),
    )
    .map_err(|e| io_error(e.into()))?;
    let mut file = std::fs::File::from(fd);
    let result = (|| {
        file.write_all(bytes).map_err(io_error)?;
        fchmod(&file, Mode::from_raw_mode(mode as _)).map_err(|e| io_error(e.into()))?;
        file.sync_all().map_err(io_error)?;
        check(&file)?;
        if replace {
            renameat(dir, temp.as_str(), dir, name).map_err(|e| io_error(e.into()))?;
        } else {
            match linkat(dir, temp.as_str(), dir, name, AtFlags::empty()) {
                Ok(()) => {}
                Err(Errno::EXIST) => return Ok(false),
                Err(e) => return Err(io_error(e.into())),
            }
        }
        Ok(true)
    })();
    let _ = unlinkat(dir, temp.as_str(), AtFlags::empty());
    result
}
