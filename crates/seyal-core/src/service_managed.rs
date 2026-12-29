//! Keep the service manager's process alive while the daemon hands off its sessions.

use std::{
    io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

use rustix::process::{Pid, getpgid, getpgrp};

pub(crate) const ENV: &str = "SEYAL_MANAGED_SERVICE";
const START_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn enabled() -> bool {
    std::env::var_os(ENV).is_some_and(|value| value == "1")
}

pub(crate) fn in_service_group(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .is_some_and(|pid| getpgid(Some(pid)).is_ok_and(|group| group == getpgrp()))
}

/// Keep the ordinary stop and restart policies of the printed unit across daemon replacement.
pub fn supervise(executable: PathBuf, public: &Path) -> anyhow::Result<()> {
    let mut child = crate::childenv::clean(&mut crate::childenv::command(executable))
        .env(ENV, "1")
        .arg(public)
        .stdin(Stdio::null())
        .spawn()?;
    let status = child.wait()?;
    if !status.success() {
        anyhow::bail!("managed daemon exited with {status}");
    }
    let mut previous = child.id();
    while let Some(pid) = replacement(public, previous)? {
        wait_for_exit(pid)?;
        previous = pid.as_raw_pid() as u32;
    }
    Ok(())
}

/// Let the bounded daemon shutdown remove its public socket before the manager signals its group.
pub fn wait_for_stop(public: &Path) -> anyhow::Result<()> {
    let deadline = Instant::now() + crate::runtime::SHUTDOWN_BOUND + Duration::from_secs(2);
    loop {
        match std::fs::symlink_metadata(public) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
            Ok(_) if Instant::now() >= deadline => {
                anyhow::bail!("timed out waiting for the service socket to close")
            }
            Ok(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
}

/// Keep the retiring daemon alive until its cold replacement has bound the public socket.
pub(crate) fn wait_for_restart(child: &mut Child, public: &Path) -> io::Result<()> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if child.try_wait()?.is_some() {
            return Err(io::Error::other("replacement exited before listening"));
        }
        if let Ok(conn) = UnixStream::connect(public)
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

fn replacement(public: &Path, previous: u32) -> anyhow::Result<Option<Pid>> {
    // Live handoff and managed cold restart bind the successor before the old daemon exits.
    if let Ok(conn) = UnixStream::connect(public) {
        let pid = crate::peer::peer_pid_of(&conn).filter(|pid| *pid != previous);
        if crate::peer::peer_uid_of(&conn) == Some(crate::platform::sys::uid())
            && let Some(pid) = pid.filter(|pid| in_service_group(*pid))
        {
            return Ok(i32::try_from(pid).ok().and_then(Pid::from_raw));
        }
        anyhow::bail!("public socket is not served by another daemon in the managed service");
    }
    match std::fs::symlink_metadata(public) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
        Ok(_) => anyhow::bail!("managed daemon exited with its public socket still present"),
    }
}

#[cfg(target_os = "linux")]
fn wait_for_exit(pid: Pid) -> io::Result<()> {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::process::{PidfdFlags, pidfd_open};

    let fd = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::SRCH) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut poll_fd = [PollFd::new(&fd, PollFlags::IN)];
    loop {
        match poll(&mut poll_fd, None) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(target_os = "macos")]
fn wait_for_exit(pid: Pid) -> io::Result<()> {
    use nix::errno::Errno;
    use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};

    let queue = Kqueue::new()?;
    let event = KEvent::new(
        pid.as_raw_pid() as usize,
        EventFilter::EVFILT_PROC,
        EventFlag::EV_ADD | EventFlag::EV_ONESHOT,
        FilterFlag::NOTE_EXIT,
        0,
        0,
    );
    let mut received = [event];
    match queue.kevent(&[event], &mut [], None) {
        Ok(_) => {}
        Err(Errno::ESRCH) => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    loop {
        match queue.kevent(&[], &mut received, None) {
            Ok(_) => return Ok(()),
            Err(Errno::EINTR) => continue,
            Err(error) => return Err(error.into()),
        }
    }
}
