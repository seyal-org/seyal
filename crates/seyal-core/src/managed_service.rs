//! What the daemon and its replacement need to know about a service manager's process group.

use std::{
    io,
    os::unix::net::UnixStream,
    path::Path,
    process::Child,
    thread,
    time::{Duration, Instant},
};

use rustix::{
    io::{Errno, FdFlags, fcntl_setfd, ioctl_fionbio},
    net::{AddressFamily, SocketAddrUnix, SocketType, connect, socket},
};

pub(crate) const ENV: &str = "SEYAL_MANAGED_SERVICE";
pub(crate) const START_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn enabled() -> bool {
    std::env::var_os(ENV).is_some_and(|value| value == "1")
}

pub(crate) fn in_service_group(pid: u32) -> bool {
    let group = |pid| crate::platform::process::group_id(pid).ok().flatten();
    // A group that cannot be named (0 in a PID namespace) is not shown to be this one.
    i32::try_from(pid)
        .ok()
        .and_then(group)
        .is_some_and(|group| Some(group) == crate::platform::process::own_group_id())
}

/// Keep the retiring daemon alive until its cold replacement has bound the public socket.
pub(crate) fn wait_for_restart(child: &mut Child, public: &Path) -> io::Result<()> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if child.try_wait()?.is_some() {
            return Err(io::Error::other("replacement exited before listening"));
        }
        if let Ok(conn) = probe(public)
            && crate::peer::peer_uid_of(&conn) == Some(crate::platform::sys::uid())
            && crate::peer::peer_pid_of(&conn) == Some(child.id())
            && in_service_group(child.id())
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait()?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "replacement did not start listening",
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

pub(crate) fn probe(public: &Path) -> Result<UnixStream, Errno> {
    let fd = socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
    fcntl_setfd(&fd, FdFlags::CLOEXEC)?;
    ioctl_fionbio(&fd, true)?;
    connect(&fd, &SocketAddrUnix::new(public)?)?;
    Ok(fd.into())
}
