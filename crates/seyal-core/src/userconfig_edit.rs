//! Explicit preference edits keep the user's TOML and its comments in place.

use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde_json::Value;
use toml_edit::{DocumentMut, Item, TableLike, value};

use crate::{proto::ErrorBody, runtime::err, workspace::config};

pub(crate) const WORKSPACE_COLORS: &str = "workspace_colors";

/// Keep a reload from applying an older snapshot after a live preference edit.
pub(crate) fn gate() -> MutexGuard<'static, ()> {
    static GATE: Mutex<()> = Mutex::new(());
    GATE.lock().unwrap_or_else(crate::sync::recover)
}

fn resolve(path: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        // Preserve a dotfile symlink when the atomic write replaces its target.
        Ok(_) => path.canonicalize(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let Some((parent, file)) = path.parent().zip(path.file_name()) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "missing config filename",
                ));
            };
            crate::private::create_dir(parent)?;
            Ok(parent.canonicalize()?.join(file))
        }
        Err(e) => Err(e),
    }
}

fn read(path: &Path) -> io::Result<(String, u32)> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((String::new(), 0o600)),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > config::MAX_BYTES as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "config must be a regular file of at most 64 KiB",
        ));
    }
    let mut text = String::new();
    file.take(config::MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > config::MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "config exceeds 64 KiB",
        ));
    }
    Ok((text, meta.permissions().mode() & 0o777))
}

fn replace(table: &mut dyn TableLike, key: &str, update: Option<Item>) {
    match update {
        None => {
            table.remove(key);
        }
        Some(mut item) => {
            if let Some(old) = table.get_mut(key) {
                if let (Some(old_value), Some(new_value)) = (old.as_value(), item.as_value_mut()) {
                    *new_value.decor_mut() = old_value.decor().clone();
                }
                *old = item;
            } else {
                table.insert(key, item);
            }
        }
    }
}

pub(crate) fn setting_value(input: &Value) -> Result<Item, ErrorBody> {
    match input {
        Value::Bool(boolean) => Some(value(*boolean)),
        Value::Number(number) => number.as_i64().map(value),
        Value::String(text) => Some(value(text.as_str())),
        _ => None,
    }
    .ok_or_else(|| {
        err(
            "invalid_params",
            "expected TOML text, an integer or true/false",
        )
    })
}

pub(crate) type Stamp = (String, u128, u64, u64);

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some((
        path.display().to_string(),
        meta.mtime() as u128 * 1_000_000_000 + meta.mtime_nsec() as u128,
        meta.len(),
        meta.ino(),
    ))
}

pub(crate) struct Edit {
    pub(crate) parsed: config::Parsed,
    pub(crate) before: Option<Stamp>,
    pub(crate) after: Option<Stamp>,
    /// Whether the file's text differs from what was read (nothing is written otherwise).
    pub(crate) changed: bool,
}

/// The edit lock. It removes its file on release so none is left beside the config; a writer that
/// opened the file just before it was removed notices the inode changed and starts over.
struct Lock {
    path: PathBuf,
    _file: fs::File,
}

impl Lock {
    fn acquire(path: &Path) -> Result<Self, ErrorBody> {
        let io_error = |e: io::Error| err("io", format!("{}: {e}", path.display()));
        // A few restarts cover a releasing writer; more means the path never settles (for example
        // a filesystem without stable inodes), and the process-wide gate must not be held for it.
        for _ in 0..3 {
            let file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
                .map_err(io_error)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(fs::TryLockError::WouldBlock) => {
                    return Err(err(
                        "busy",
                        "the TOML file is being edited by another Seyal process",
                    ));
                }
                Err(fs::TryLockError::Error(error)) => return Err(io_error(error)),
            }
            let held = file.metadata().map_err(io_error)?;
            if fs::symlink_metadata(path)
                .is_ok_and(|m| m.ino() == held.ino() && m.dev() == held.dev())
            {
                return Ok(Self {
                    path: path.to_path_buf(),
                    _file: file,
                });
            }
        }
        Err(err("busy", "the TOML edit lock kept changing; try again"))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Removed while still locked (the file closes after this), so no other writer holds it.
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) fn write(
    path: &Path,
    section: &str,
    updates: &[(&str, Option<Item>)],
) -> Result<Edit, ErrorBody> {
    let sets = updates.iter().any(|(_, update)| update.is_some());
    write_doc(path, sets, |document, _| {
        for (key, update) in updates {
            update_entry(document, section, key, update.clone())?;
        }
        Ok(())
    })
}

/// One edit of the file as it is on disk right now, under the file's lock: `edit` is given the
/// parsed document and what the file's own text says, and changes the document in place. The file
/// is written once, and only when the text changed; `adds` says whether `edit` may add content, so
/// an empty file gets its `version` line first.
pub(crate) fn write_doc(
    path: &Path,
    adds: bool,
    edit: impl FnOnce(&mut DocumentMut, &config::Parsed) -> Result<(), ErrorBody>,
) -> Result<Edit, ErrorBody> {
    let io_error = |e: io::Error| err("io", format!("{}: {e}", path.display()));
    let target = resolve(path).map_err(io_error)?;
    // The separate lock stays on the same inode when the TOML file is replaced. Distinct state
    // directories can share this config, including through symlinks.
    let mut lock_name = std::ffi::OsString::from(".");
    lock_name.push(
        target
            .file_name()
            .ok_or_else(|| err("invalid_params", "missing TOML filename"))?,
    );
    lock_name.push(".seyal-lock");
    let _lock = Lock::acquire(&target.with_file_name(lock_name))?;
    let before = stamp(path);
    let (source, mode) = read(&target).map_err(io_error)?;
    let mut document: DocumentMut = source
        .parse()
        .map_err(|e| err("invalid_params", format!("{}: {e}", path.display())))?;
    let previous = crate::userconfig::parse(&source);
    if previous.fatal {
        return Err(err(
            "invalid_params",
            "the TOML file contains a syntax or version error",
        ));
    }
    if source.is_empty() && adds {
        document["version"] = value(config::VERSION);
    }
    edit(&mut document, &previous)?;
    let changed = document.to_string() != source;
    let parsed = commit(path, &target, &source, mode, document)?;
    Ok(Edit {
        parsed,
        before,
        after: stamp(path),
        changed,
    })
}

fn update_entry(
    document: &mut DocumentMut,
    section: &str,
    key: &str,
    update: Option<Item>,
) -> Result<(), ErrorBody> {
    if let Some(label) = section
        .strip_prefix(crate::userconfig::ENVIRONMENTS)
        .and_then(|rest| rest.strip_prefix('.'))
    {
        return update_label(document, label, key, update);
    }
    if section != WORKSPACE_COLORS {
        // A literal dotted key at the top level is already understood by the config reader.
        let dotted = format!("{section}.{key}");
        if document.contains_key(&dotted) {
            if document
                .get(section)
                .and_then(Item::as_table_like)
                .is_some_and(|table| table.contains_key(key))
            {
                return Err(err(
                    "invalid_params",
                    format!("config defines {section}.{key} more than once"),
                ));
            }
            replace(document.as_table_mut(), &dotted, update);
            return Ok(());
        }
    }
    if document.contains_key(section) || update.is_some() {
        if !document.contains_key(section) {
            document[section] = Item::Table(toml_edit::Table::new());
        }
        let table = document[section]
            .as_table_like_mut()
            .ok_or_else(|| err("invalid_params", format!("{section} must be a TOML table")))?;
        replace(table, key, update);
    }
    Ok(())
}

/// `[environments.<label>] key`: the label's own table inside the `environments` table, each
/// made when a value is written and neither when one is removed from a table that is not there.
pub(crate) fn update_label(
    document: &mut DocumentMut,
    label: &str,
    key: &str,
    update: Option<Item>,
) -> Result<(), ErrorBody> {
    let top = crate::userconfig::ENVIRONMENTS;
    let not_table = |what: &str| err("invalid_params", format!("{what} must be a TOML table"));
    if !document.contains_key(top) {
        if update.is_none() {
            return Ok(());
        }
        let mut table = toml_edit::Table::new();
        table.set_implicit(true);
        document[top] = Item::Table(table);
    }
    let all = document[top]
        .as_table_like_mut()
        .ok_or_else(|| not_table(top))?;
    if !all.contains_key(label) {
        if update.is_none() {
            return Ok(());
        }
        all.insert(label, Item::Table(toml_edit::Table::new()));
    }
    let table = all
        .get_mut(label)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| not_table(&format!("{top}.{label}")))?;
    replace(table, key, update);
    Ok(())
}

fn commit(
    path: &Path,
    target: &Path,
    source: &str,
    mode: u32,
    document: DocumentMut,
) -> Result<config::Parsed, ErrorBody> {
    let text = document.to_string();
    let parsed = crate::userconfig::parse(&text);
    if parsed.fatal {
        return Err(err(
            "invalid_params",
            "the updated TOML exceeds 64 KiB or is invalid",
        ));
    }
    if text != source {
        let io_error = |e: io::Error| err("io", format!("{}: {e}", path.display()));
        let (current, current_mode) = read(target).map_err(io_error)?;
        if resolve(path).map_err(io_error)? != target || current != source || current_mode != mode {
            return Err(err("busy", "the TOML file changed during the edit; retry"));
        }
        crate::private::write_durable_mode(target, text.as_bytes(), mode).map_err(io_error)?;
    }
    Ok(parsed)
}
