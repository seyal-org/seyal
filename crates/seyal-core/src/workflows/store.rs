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
    parse(source)
}
/// Project root and parent are resolved before opening. The final component may not be a
/// symlink. The project owner must recheck the root's authorization when using the result.
pub(crate) fn read_project_file(root: &Path, path: &Path) -> Result<Workflow, Error> {
    let root = root.canonicalize()?;
    let parent = path
        .parent()
        .ok_or(Error::State(
            "workflow has no parent; choose a project file",
        ))?
        .canonicalize()?;
    if !parent.starts_with(&root) {
        return Err(Error::State(
            "workflow leaves the project; choose a file inside the project",
        ));
    }
    read_file(path)
}
/// The caller supplies a path under its authorized Mac store, not a project path.
/// Existing symlinks are refused before the atomic private write.
pub(crate) fn write_mac(path: &Path, workflow: &Workflow) -> Result<(), Error> {
    if workflow.place != Place::Mac {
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
