use super::model::{Error, MAX_BYTES, Place, Workflow, parse};
use std::{io::Read, path::Path};

pub(crate) fn read_file(path: &Path) -> Result<Workflow, Error> {
    use std::os::unix::fs::OpenOptionsExt;
    // NONBLOCK prevents an attacker-controlled FIFO from hanging the reader before fstat.
    // NOFOLLOW prevents final-component symlinks; project callers also check their parent.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::State(
            "workflow is not a regular file; choose a normal workflow file",
        ));
    }
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Limit(
            "workflow exceeds 128 KiB; choose a smaller file",
        ));
    }
    let source = std::str::from_utf8(&bytes)
        .map_err(|_| Error::State("workflow must be UTF-8; save it as UTF-8 text"))?;
    parse(source).map(|workflow| workflow.loaded_at(Place::Mac))
}
/// Walk below an authorized root using retained directory handles; no parent or leaf symlinks.
pub(crate) fn read_project_file(root: &Path, path: &Path) -> Result<Workflow, Error> {
    use rustix::fs::{Mode, OFlags, open, openat};
    use std::path::Component;
    let relative = path.strip_prefix(root).map_err(|_| {
        Error::State("workflow leaves the project; choose a file inside the project")
    })?;
    let mut dir = open(
        root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(Error::State("workflow path must be beneath project root"));
        };
        let last = components.peek().is_none();
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let file = openat(
            &dir,
            name,
            if last {
                flags
            } else {
                flags | OFlags::DIRECTORY
            },
            Mode::empty(),
        )
        .map_err(std::io::Error::from)?;
        if last {
            let file = std::fs::File::from(file);
            if !file.metadata()?.is_file() {
                return Err(Error::State("workflow is not a regular file"));
            }
            let mut bytes = Vec::new();
            file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
            if bytes.len() > MAX_BYTES {
                return Err(Error::Limit("workflow exceeds 128 KiB"));
            }
            let source =
                std::str::from_utf8(&bytes).map_err(|_| Error::State("workflow must be UTF-8"))?;
            return parse(source).map(|workflow| workflow.loaded_at(Place::Project));
        }
        dir = file;
    }
    Err(Error::State("workflow has no file name"))
}
/// The caller supplies a path under its authorized Mac store, not a project path.
/// Existing symlinks are refused before the atomic private write.
pub(crate) fn write_mac(path: &Path, workflow: &Workflow) -> Result<(), Error> {
    if workflow.place() != Place::Mac {
        return Err(Error::State(
            "project workflow cannot be written to Mac store",
        ));
    }
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(Error::State("workflow destination is a symlink"));
    }
    let parent = path
        .parent()
        .ok_or(Error::State("workflow path has no parent"))?;
    crate::private::create_dir(parent)?;
    crate::private::tighten_dir(parent)?;
    crate::private::write_durable(path, workflow.source().as_bytes())?;
    Ok(())
}
