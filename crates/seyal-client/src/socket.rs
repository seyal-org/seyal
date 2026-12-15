//! Where the per-user service socket lives and whether a live one is there: pure path and
//! filesystem logic shared by clients and the server (re-exported from `server`).

use std::{
    fs,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
};

use std::io;

/// What candidate discovery reads from the machine; injectable so Linux logic is testable anywhere.
pub struct Env<'a> {
    pub var: &'a dyn Fn(&str) -> Option<std::ffi::OsString>,
    pub uid: u32,
    pub macos: bool,
    /// Where per-user runtime directories live on Linux (`/run/user`).
    pub run_user_root: PathBuf,
    pub is_dir: &'a dyn Fn(&Path) -> bool,
}

/// Per-user socket candidates, best first: `$SEYAL_SOCKET`, the runtime dir, then the data dir.
/// A desktop session and an SSH session may see different environments (an SSH login usually has
/// no `XDG_RUNTIME_DIR`), so on Linux the per-user runtime directory `/run/user/<uid>` is also
/// tried when it exists; both then reach the one daemon this user runs (STATE-021).
pub fn candidates_in(env: &Env) -> Vec<PathBuf> {
    let var = |k: &str| (env.var)(k).filter(|p| !p.is_empty());
    let mut v = vec![];
    if let Some(p) = var("SEYAL_SOCKET") {
        v.push(PathBuf::from(p));
    }
    match var("XDG_RUNTIME_DIR") {
        Some(d) => v.push(PathBuf::from(d).join("seyal/core.sock")),
        None if !env.macos => {
            let d = env.run_user_root.join(env.uid.to_string());
            if (env.is_dir)(&d) {
                v.push(d.join("seyal/core.sock"));
            }
        }
        None => {}
    }
    // With no HOME there is no per-user directory to guess, and a shared one (`/tmp`) is never
    // one: only the explicit and runtime-dir candidates apply, then the per-user runtime
    // directory `<run_user_root>/<uid>` as the last resort.
    let home = var("HOME").map(PathBuf::from);
    let xdg = var("XDG_DATA_HOME")
        .map(|d| PathBuf::from(d).join("seyal/core.sock"))
        .or_else(|| {
            home.as_ref()
                .map(|h| h.join(".local/share/seyal/core.sock"))
        });
    let mac = home
        .as_ref()
        .map(|h| h.join("Library/Application Support/seyal/core.sock"));
    let data: Vec<PathBuf> = if env.macos { [mac, xdg] } else { [xdg, mac] }
        .into_iter()
        .flatten()
        .collect();
    v.extend(data);
    if v.is_empty() {
        v.push(
            env.run_user_root
                .join(env.uid.to_string())
                .join("seyal/core.sock"),
        );
    }
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| seen.insert(p.clone()));
    v
}

pub fn candidates() -> Vec<PathBuf> {
    candidates_in(&Env {
        var: &|k| std::env::var_os(k),
        // SAFETY: getuid has no preconditions.
        uid: unsafe { libc::getuid() },
        macos: cfg!(target_os = "macos"),
        run_user_root: PathBuf::from("/run/user"),
        is_dir: &|p| p.is_dir(),
    })
}

/// Default socket path for a daemon to bind: the first candidate.
pub fn default_socket() -> PathBuf {
    candidates().remove(0)
}

/// What `discover` found.
#[derive(Debug)]
pub struct Discovery {
    /// Socket to use: the live one, else where a daemon should bind.
    pub socket: PathBuf,
    pub live: bool,
    /// Other candidates that also have a live daemon (a split brain to resolve).
    pub also_live: Vec<PathBuf>,
    /// A socket that answered but is served by someone else (set only when nothing live was
    /// found): "no daemon is running" would be the wrong thing to tell the person.
    pub foreign: Option<PathBuf>,
}

/// Finds this user's daemon among `candidates`, ignoring any socket in an insecure directory.
pub fn discover_in(cands: &[PathBuf]) -> Discovery {
    let mut foreign = None;
    let live: Vec<PathBuf> = cands
        .iter()
        .filter(|p| match connect_verified(p) {
            Ok(_) => true,
            Err(e) => {
                if e.kind() == io::ErrorKind::PermissionDenied && foreign.is_none() {
                    foreign = Some((*p).clone());
                }
                false
            }
        })
        .cloned()
        .collect();
    match live.split_first() {
        Some((first, rest)) => Discovery {
            socket: first.clone(),
            live: true,
            also_live: rest.to_vec(),
            foreign: None,
        },
        None => Discovery {
            socket: cands.first().cloned().unwrap_or_else(default_socket),
            live: false,
            also_live: vec![],
            foreign,
        },
    }
}

pub fn discover() -> Discovery {
    discover_in(&candidates())
}

/// The OS user at the other end of `conn`, when the system can say.
#[cfg(target_os = "linux")]
fn peer_uid(conn: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: valid fd; `cred`/`len` are valid for writes and `len` matches the buffer size.
    let rc = unsafe {
        libc::getsockopt(
            conn.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (rc == 0).then_some(cred.uid)
}

#[cfg(target_os = "macos")]
fn peer_uid(conn: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
    // SAFETY: valid fd and out-pointers for the duration of the call.
    (unsafe { libc::getpeereid(conn.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_uid(_conn: &UnixStream) -> Option<u32> {
    None
}

/// Whether the other end of `conn` is a process of `uid` (an unknown peer is not).
pub fn peer_is(conn: &UnixStream, uid: u32) -> bool {
    peer_uid(conn) == Some(uid)
}

/// Connects to a socket only if its directory is ours and the process serving it runs as this
/// user: a socket another user planted (or took over) is refused before anything is sent.
pub fn connect_verified(sock: &Path) -> io::Result<UnixStream> {
    // SAFETY: getuid has no preconditions.
    connect_verified_as(sock, unsafe { libc::getuid() })
}

/// [`connect_verified`] for an explicit user (what a test uses to stand in for a socket served
/// by someone else).
pub fn connect_verified_as(sock: &Path, uid: u32) -> io::Result<UnixStream> {
    check_dir(sock)?;
    let conn = UnixStream::connect(sock)?;
    if !peer_is(&conn, uid) {
        // A typed kind (not `Other`): a caller can tell a foreign server from none running.
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{} is served by another user (or one that cannot be identified); refusing it",
                sock.display()
            ),
        ));
    }
    Ok(conn)
}

/// The socket's directory must be ours and closed to group and world writes; otherwise another
/// user could replace the socket. A missing directory is fine (the daemon creates it 0700).
pub fn check_dir(sock: &Path) -> io::Result<()> {
    let bail = |m: String| -> io::Result<()> { Err(io::Error::other(m)) };
    use std::os::unix::fs::MetadataExt;
    let Some(dir) = sock.parent() else {
        return bail("socket path has no directory".into());
    };
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return Ok(());
    };
    if !meta.is_dir() {
        return bail(format!("{} is not a directory", dir.display()));
    }
    // SAFETY: getuid has no preconditions.
    if meta.uid() != unsafe { libc::getuid() } {
        return bail(format!("{} is not owned by you", dir.display()));
    }
    if meta.mode() & 0o022 != 0 {
        return bail(format!(
            "{} is writable by group or others (mode {:o}); refusing to use a socket there",
            dir.display(),
            meta.mode() & 0o7777
        ));
    }
    Ok(())
}
