//! Storage addressed by a filename within a Core-owned library or an authorized project.
use super::model::{Error, MAX_BYTES, Place, Workflow, parse};
use crate::runtime::{Runtime, err};
use rustix::fs::{Mode, OFlags, open, openat};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
#[cfg(test)]
thread_local! {
    pub(super) static FAIL_DELETE_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const SUFFIX: &str = ".toml";
pub(super) const MAX_ITEMS: usize = 128;
const MAX_SCAN: usize = 4096;

pub(super) struct Listing {
    pub(super) ids: Vec<String>,
    pub(super) warning: Option<String>,
}

impl Listing {
    pub(super) fn full(&self) -> bool {
        self.ids.len() >= MAX_ITEMS || self.warning.is_some()
    }
}

pub(super) fn id(value: &str) -> Result<(), crate::proto::ErrorBody> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(err(
            "invalid_params",
            "use a workflow ID of 1–128 letters, digits, dashes or underscores",
        ));
    }
    Ok(())
}

pub(super) fn project(rt: &Runtime, path: &Path) -> Result<PathBuf, crate::proto::ErrorBody> {
    let path = std::fs::canonicalize(path).map_err(|e| err("io", e.to_string()))?;
    if rt.authorize_repo(&path)? != path {
        return Err(err(
            "denied",
            "the project directory changed during authorization",
        ));
    }
    rt.refuse_state(&path)?;
    if !path.is_dir() || path.parent().is_none() || path.to_str().is_none() {
        return Err(err(
            "invalid_params",
            "choose a project directory with a UTF-8 path",
        ));
    }
    Ok(path)
}

pub(super) struct Library {
    dir: File,
    pub(super) identity: String,
    place: Place,
}

fn descend(dir: &File, name: impl rustix::path::Arg) -> std::io::Result<File> {
    Ok(openat(dir, name, DIRECTORY, Mode::empty())?.into())
}

fn child_dir(dir: &File, name: &str, create: bool, mode: Mode) -> std::io::Result<File> {
    if create {
        match rustix::fs::mkdirat(dir, name, mode) {
            Ok(()) => dir.sync_all()?,
            Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
    }
    descend(dir, name)
}

impl Library {
    pub(super) fn project(root: &Path, create: bool) -> Result<Option<Self>, Error> {
        let folder = File::from(crate::roots::open_absolute_dir(root)?);
        let meta = folder.metadata()?;
        let identity = format!("{}:{}:{}", meta.dev(), meta.ino(), root.display());
        let mode = Mode::from_raw_mode(0o755);
        match child_dir(&folder, ".seyal", create, mode)
            .and_then(|dir| child_dir(&dir, "workflows", create, mode))
        {
            Ok(dir) => Ok(Some(Self {
                dir,
                identity,
                place: Place::Project,
            })),
            Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) fn mac(state: &Path, create: bool) -> Result<Option<Self>, Error> {
        let folder =
            File::from(open(state, DIRECTORY, Mode::empty()).map_err(std::io::Error::from)?);
        match child_dir(&folder, "workflows", create, Mode::from_raw_mode(0o700)) {
            Ok(dir) => Ok(Some(Self {
                dir,
                identity: String::new(),
                place: Place::Mac,
            })),
            Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) fn read(&self, id: &str) -> Result<Option<Workflow>, Error> {
        let file = match openat(
            &self.dir,
            format!("{id}{SUFFIX}"),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(file) => File::from(file),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(std::io::Error::from(e).into()),
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(Error::State(
                "workflow must be a regular file with one link",
            ));
        }
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(Error::Limit("workflow exceeds 128 KiB"));
        }
        let source =
            std::str::from_utf8(&bytes).map_err(|_| Error::State("workflow must be UTF-8"))?;
        Ok(Some(parse(source)?.loaded_at(self.place)))
    }

    pub(super) fn ids(&self) -> Result<Listing, Error> {
        let mut ids = Vec::new();
        let entries = rustix::fs::Dir::read_from(&self.dir).map_err(std::io::Error::from)?;
        let mut warning = None;
        // Bound the scan even when unrelated files fill the directory.
        for (index, entry) in entries.enumerate() {
            if index == MAX_SCAN {
                warning = Some(format!(
                    "workflow library scan exceeded {MAX_SCAN} directory entries"
                ));
                break;
            }
            let entry = entry.map_err(std::io::Error::from)?;
            if let Ok(name) = entry.file_name().to_str()
                && let Some(name) = name.strip_suffix(SUFFIX)
                && id(name).is_ok()
            {
                ids.push(name.to_owned());
            }
        }
        if ids.len() > MAX_ITEMS {
            warning = Some(format!(
                "workflow library contains more than {MAX_ITEMS} definitions"
            ));
        }
        ids.sort_unstable();
        ids.truncate(MAX_ITEMS);
        Ok(Listing { ids, warning })
    }

    pub(super) fn replace(
        &self,
        id: &str,
        source: Option<&str>,
        create_only: bool,
    ) -> Result<Option<std::io::Error>, Error> {
        use rustix::fs::{AtFlags, linkat, renameat, unlinkat};
        let name = format!("{id}{SUFFIX}");
        let Some(source) = source else {
            unlinkat(&self.dir, name, AtFlags::empty()).map_err(std::io::Error::from)?;
            #[cfg(test)]
            if FAIL_DELETE_SYNC.get() {
                return Ok(Some(std::io::Error::other(
                    "injected directory sync failure",
                )));
            }
            return Ok(self.dir.sync_all().err());
        };
        let temp = format!(".{}.tmp", super::fill::random_id()?);
        let file = openat(
            &self.dir,
            &temp,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(if self.place == Place::Mac {
                0o600
            } else {
                0o644
            }),
        )
        .map_err(std::io::Error::from)?;
        let result = (|| -> std::io::Result<()> {
            let mut file = File::from(file);
            file.write_all(source.as_bytes())?;
            file.sync_all()?;
            if create_only {
                linkat(&self.dir, &temp, &self.dir, name, AtFlags::empty())?;
            } else {
                renameat(&self.dir, &temp, &self.dir, name)?;
            }
            Ok(())
        })();
        let _ = unlinkat(&self.dir, &temp, AtFlags::empty());
        result?;
        self.dir.sync_all()?;
        Ok(None)
    }
}
