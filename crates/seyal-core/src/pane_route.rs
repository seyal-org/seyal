//! Private, non-authorizing route to the service that owns a pane (#528).
//!
//! A pane receives only the location of this descriptor. Before sending anything to a socket, a
//! tool verifies both the published socket and the peer PID. A stale or missing descriptor never
//! turns into a connection to the default service. A live handoff republishes the descriptor.
use std::{
    ffi::OsString,
    fs,
    io::{self, Read},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{client::ClientError, runtime::Runtime};

pub(crate) const ENV: &str = "SEYAL_PANE_ROUTE";
pub(crate) const FILE: &str = "pane-service.json";
const MAX_BYTES: u64 = 4096;

/// Pane environments store UTF-8 strings. Preserve a non-UTF-8 local descriptor path without
/// changing the ordinary absolute-path form. Invalid encodings stay invalid route hints.
pub(crate) fn env_value(path: &Path) -> String {
    path.to_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("bytes:{:?}", path.as_os_str().as_bytes()))
}

pub(crate) fn descriptor_path(value: OsString) -> PathBuf {
    if let Some(raw) = value.to_str().and_then(|text| text.strip_prefix("bytes:"))
        && raw.len() <= 32 * 1024
        && let Ok(bytes) = serde_json::from_str::<Vec<u8>>(raw)
    {
        return PathBuf::from(OsString::from_vec(bytes));
    }
    PathBuf::from(value)
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Route {
    socket: Vec<u8>,
    device: u64,
    inode: u64,
    pid: u32,
}

pub(crate) fn publish(runtime: &Runtime, socket: &Path) {
    let Some(directory) = &runtime.st.dir else {
        return;
    };
    let Ok(directory) = directory
        .canonicalize()
        .or_else(|_| std::path::absolute(directory))
    else {
        return;
    };
    let descriptor = directory.join(FILE);
    // Advertise the descriptor even if the write fails. The client must fail closed rather than
    // trying another service with this pane's token.
    let _ = runtime.st.pane_route.set(descriptor.clone());
    let result = publish_at(&descriptor, socket);
    runtime.st.note_side_write(FILE, &result);
}

fn publish_at(descriptor: &Path, socket: &Path) -> io::Result<()> {
    let socket = socket.canonicalize()?;
    let metadata = fs::symlink_metadata(&socket)?;
    let route = Route {
        socket: socket.as_os_str().as_bytes().to_vec(),
        device: metadata.dev(),
        inode: metadata.ino(),
        pid: std::process::id(),
    };
    crate::private::write(descriptor, &serde_json::to_vec(&route)?)
}

fn bad(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, reason)
}

impl Route {
    pub(crate) fn read(descriptor: &Path) -> io::Result<Self> {
        if !descriptor.is_absolute() || descriptor.file_name().is_none_or(|name| name != FILE) {
            return Err(bad("invalid pane service descriptor"));
        }
        seyal_client::socket::check_dir(descriptor)
            .map_err(|_| bad("unsafe pane service directory"))?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(descriptor)
            .map_err(|_| bad("the pane service descriptor is unavailable; reopen the pane"))?;
        let meta = file
            .metadata()
            .map_err(|_| bad("unsafe pane service descriptor"))?;
        if !meta.is_file()
            || meta.uid() != nix::unistd::getuid().as_raw()
            || meta.mode() & 0o077 != 0
            || meta.len() > MAX_BYTES
        {
            return Err(bad("unsafe pane service descriptor"));
        }
        let mut contents = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut contents)?;
        if contents.len() as u64 > MAX_BYTES {
            return Err(bad("oversize pane service descriptor"));
        }
        serde_json::from_slice(&contents).map_err(|_| bad("invalid pane service descriptor"))
    }

    pub(crate) fn socket(&self) -> PathBuf {
        PathBuf::from(OsString::from_vec(self.socket.clone()))
    }

    pub(crate) fn connect(&self) -> Result<crate::client::Client, ClientError> {
        let socket = self.socket();
        if !socket.is_absolute() {
            return Err(ClientError::Connect(bad("invalid pane service socket")));
        }
        let meta = fs::symlink_metadata(&socket).map_err(ClientError::Connect)?;
        if !meta.file_type().is_socket() || meta.dev() != self.device || meta.ino() != self.inode {
            return Err(ClientError::Connect(bad(
                "the pane service socket was replaced; reconnect to the pane",
            )));
        }
        let client = crate::client::Client::connect(&socket)?;
        let peer = client.cancellation_socket().map_err(ClientError::Connect)?;
        if crate::peer::peer_pid(&peer) != Some(self.pid) {
            return Err(ClientError::Connect(bad(
                "the socket belongs to another service; reconnect to the pane",
            )));
        }
        Ok(client)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_environment_round_trips_non_utf8_paths() {
        let path = PathBuf::from(OsString::from_vec(
            b"/some/\xff/path/pane-service.json".to_vec(),
        ));
        assert_eq!(descriptor_path(env_value(&path).into()), path);
        assert!(!descriptor_path("bytes:not-valid".into()).is_absolute());
    }
}
