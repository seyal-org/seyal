//! Retain the incumbent listener's inode until a live handoff commits.

use std::{
    fs, io,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
};

const PREFIX: &str = ".seyal-handoff-";

fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let st = fs::symlink_metadata(path)?;
    if !st.file_type().is_socket() || st.uid() != crate::platform::sys::uid() {
        return Err(io::Error::other("path is not an owned Unix socket"));
    }
    Ok((st.dev(), st.ino()))
}

pub(super) struct SocketRollback {
    public: PathBuf,
    directory: PathBuf,
    name: String,
    incumbent: (u64, u64),
}

impl SocketRollback {
    pub(super) fn prepare(public: &Path) -> io::Result<Self> {
        crate::socket::check_dir(public)?;
        let incumbent = identity(public)?;
        let probe = UnixStream::connect(public)?;
        if crate::peer::peer_uid_of(&probe) != Some(crate::platform::sys::uid())
            || crate::peer::peer_pid_of(&probe) != Some(std::process::id())
        {
            return Err(io::Error::other(
                "public socket does not belong to this daemon",
            ));
        }
        drop(probe);
        let name = format!("{PREFIX}{}", crate::private::random_hex(12)?);
        let directory = public.with_file_name(&name);
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let rollback = Self {
            public: public.to_owned(),
            directory,
            name,
            incumbent,
        };
        fs::hard_link(public, rollback.previous())?;
        if identity(&rollback.previous())? != incumbent || identity(public)? != incumbent {
            return Err(io::Error::other("public socket changed before handoff"));
        }
        Ok(rollback)
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    fn previous(&self) -> PathBuf {
        self.directory.join("incumbent")
    }

    /// Call after reaping the successor and retaking the state claim. The private socket
    /// directory excludes other users and the state claim excludes a second writer for this
    /// service during the inode check and rename. Leave any unrecognized public inode alone.
    pub(super) fn restore(&self) -> io::Result<()> {
        let previous = self.previous();
        if identity(&previous)? != self.incumbent {
            return Err(io::Error::other("the retained incumbent socket changed"));
        }
        match identity(&self.public) {
            Ok(now) if now == self.incumbent => Ok(()),
            Ok(now) if identity(&self.directory.join("successor")).ok() == Some(now) => {
                fs::rename(previous, &self.public)
            }
            Ok(_) => Err(io::Error::other(
                "the public socket was replaced by an unrecognized listener",
            )),
            // Linking refuses an existing target, including one created after the lookup.
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::hard_link(previous, &self.public),
            Err(e) => Err(e),
        }
    }
}

impl Drop for SocketRollback {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.previous());
        let _ = fs::remove_file(self.directory.join("successor"));
        let _ = fs::remove_dir(&self.directory);
    }
}

/// Resolve only the exact private sibling directory pattern created by the incumbent.
pub(super) fn marker(public: &Path, name: &str) -> io::Result<PathBuf> {
    if !name
        .strip_prefix(PREFIX)
        .is_some_and(|nonce| nonce.len() == 24 && nonce.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(io::Error::other("invalid handoff rollback directory"));
    }
    let marker = public.with_file_name(name).join("successor");
    crate::socket::check_dir(&marker)?;
    Ok(marker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn handoff_rollback_leaves_an_unrelated_public_listener_alone() {
        let directory = crate::test_support::unique_dir("handoff-socket");
        let public = directory.join("live");
        let pending = directory.join("pending");
        let _incumbent = UnixListener::bind(&public).unwrap();
        let rollback = SocketRollback::prepare(&public).unwrap();

        let _successor = UnixListener::bind(&pending).unwrap();
        fs::hard_link(&pending, marker(&public, rollback.name()).unwrap()).unwrap();
        fs::rename(&pending, &public).unwrap();

        let _unrelated = UnixListener::bind(&pending).unwrap();
        let unrelated = identity(&pending).unwrap();
        fs::rename(&pending, &public).unwrap();

        assert!(rollback.restore().is_err());
        assert_eq!(identity(&public).unwrap(), unrelated);
    }
}
