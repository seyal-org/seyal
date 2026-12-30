//! Keep the service manager's process alive while the daemon hands off its sessions.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use rustix::{io::Errno, process::Pid};

use crate::managed_service::{ENV, START_TIMEOUT, in_service_group, probe};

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

fn replacement(public: &Path, previous: u32) -> anyhow::Result<Option<Pid>> {
    // Live handoff and managed cold restart bind the successor before the old daemon exits.
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        match probe(public) {
            Ok(conn) => {
                let pid = crate::peer::peer_pid_of(&conn).filter(|pid| *pid != previous);
                if crate::peer::peer_uid_of(&conn) == Some(crate::platform::sys::uid())
                    && let Some(pid) = pid.filter(|pid| in_service_group(*pid))
                {
                    return Ok(i32::try_from(pid).ok().and_then(Pid::from_raw));
                }
                anyhow::bail!(
                    "public socket is not served by another daemon in the managed service"
                );
            }
            Err(Errno::AGAIN | Errno::INPROGRESS | Errno::INTR) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => break,
        }
    }
    match std::fs::symlink_metadata(public) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
        Ok(_) => anyhow::bail!("managed daemon exited with an unusable public socket"),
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
