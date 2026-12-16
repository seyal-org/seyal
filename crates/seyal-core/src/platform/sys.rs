//! Safe process-id helpers over `rustix`, so signalling and uid lookups need no `unsafe` at the
//! call site. A pid that is not positive is refused here (as `EINVAL`) instead of reaching
//! `kill(2)`, where `0` and negative values mean "a group" and "every process".

use rustix::process::{Pid, Signal};
use std::io;

/// The real user id of this process.
pub(crate) fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// The effective user id of this process.
pub(crate) fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// The real group id of this process.
pub(crate) fn gid() -> u32 {
    rustix::process::getgid().as_raw()
}

fn pid_of(pid: i32) -> io::Result<Pid> {
    Pid::from_raw(pid)
        .filter(|_| pid > 0)
        .ok_or_else(|| io::Error::from_raw_os_error(rustix::io::Errno::INVAL.raw_os_error()))
}

/// `kill(pid, sig)` for a positive pid.
pub(crate) fn signal(pid: i32, sig: Signal) -> io::Result<()> {
    Ok(rustix::process::kill_process(pid_of(pid)?, sig)?)
}

/// `kill(-pgid, sig)`: signals the process group `pgid` (positive).
pub(crate) fn signal_group(pgid: i32, sig: Signal) -> io::Result<()> {
    Ok(rustix::process::kill_process_group(pid_of(pgid)?, sig)?)
}

/// `kill(pid, 0) == 0`: the process exists and may be signalled by us.
pub(crate) fn exists(pid: i32) -> bool {
    pid_of(pid).is_ok_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// Like [`exists`], but a process owned by another user (`EPERM`) also counts as existing.
pub(crate) fn exists_any_owner(pid: i32) -> bool {
    pid_of(pid).is_ok_and(|p| match rustix::process::test_kill_process(p) {
        Ok(()) => true,
        Err(e) => e == rustix::io::Errno::PERM,
    })
}

/// `kill(-pgid, 0) == 0`: the process group exists and may be signalled by us.
pub(crate) fn group_exists(pgid: i32) -> bool {
    pid_of(pgid).is_ok_and(|p| rustix::process::test_kill_process_group(p).is_ok())
}
