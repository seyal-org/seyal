//! Who is at the other end of a local socket (SEC-019): the peer credential check each OS offers,
//! and the count of peers refused. Platform code only; the server decides what to do with the answer.

use std::os::unix::net::UnixStream;

/// Connections refused because the peer was another OS user (or could not be identified).
static REJECTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn rejected_peers() -> u64 {
    REJECTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Counts one refused peer.
pub(crate) fn note_rejected() {
    REJECTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Per-user server mode (REMOTE-010): a daemon serves exactly the OS user that runs it. An
/// unknown peer is refused, never assumed to be the owner.
pub fn peer_allowed(peer: Option<u32>, owner: u32) -> bool {
    peer == Some(owner)
}

/// The OS user at the other end of `conn`, when the system can say.
pub fn peer_uid_of(conn: &UnixStream) -> Option<u32> {
    peer_uid(conn)
}

/// The process at the other end of `conn` as the system reports it at connect time (the peer's
/// pid), when it can say. A hint for classifying a client, never a credential: a process that
/// passed the descriptor on is not who connected.
pub fn peer_pid_of(conn: &UnixStream) -> Option<u32> {
    peer_pid(conn)
}

/// True when the peer has closed its end of the connection entirely: nothing can be answered to
/// it any more. A peer that only half-closed (shut down its writing side after sending, as
/// `socat` and `nc -N` do) still reads, so it is not gone: its reply is wanted. Never blocks and
/// never consumes input (a pipelined next request stays in the socket).
///
/// A reader sees end of stream in both cases, so this asks the kernel about the other direction:
/// on macOS a kqueue write filter reports `EV_EOF` once the peer closed, not when it only
/// half-closed (checked here); on Linux `poll` reports `POLLHUP` only when both directions are
/// shut (`unix_poll`: the peer's close sets `SHUTDOWN_MASK`, its `shutdown(SHUT_WR)` only
/// `RCV_SHUTDOWN`). Elsewhere it falls back to end of stream on a peek, which cannot tell the two.
pub fn peer_gone(conn: &UnixStream) -> bool {
    gone_fd(conn)
}

#[cfg(target_os = "macos")]
fn gone_fd(conn: &UnixStream) -> bool {
    use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};
    use std::os::fd::AsRawFd;
    let Ok(kq) = Kqueue::new() else {
        return false;
    };
    // The write filter is registered and read back in the same call with a zero timeout, so
    // nothing blocks; the descriptor is only observed, never read or written.
    let change = KEvent::new(
        conn.as_raw_fd() as usize,
        EventFilter::EVFILT_WRITE,
        EventFlag::EV_ADD | EventFlag::EV_ENABLE,
        FilterFlag::empty(),
        0,
        0,
    );
    let mut out = [change];
    let none = nix::libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let Ok(n) = kq.kevent(&[change], &mut out, Some(none)) else {
        return false;
    };
    let flags = out[0].flags();
    n > 0 && !flags.contains(EventFlag::EV_ERROR) && flags.contains(EventFlag::EV_EOF)
}

#[cfg(target_os = "linux")]
fn gone_fd(conn: &UnixStream) -> bool {
    use rustix::event::{PollFd, PollFlags, poll};
    // Zero timeout (non-blocking); POLLHUP and POLLERR are always reported.
    let mut fds = [PollFd::new(conn, PollFlags::empty())];
    let zero = rustix::event::Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut fds, Some(&zero)).is_ok_and(|n| {
        n > 0
            && fds[0]
                .revents()
                .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL)
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn gone_fd(conn: &UnixStream) -> bool {
    use rustix::net::{RecvFlags, recv};
    // MSG_PEEK leaves the data queued and MSG_DONTWAIT makes the call non-blocking.
    let mut byte = [0u8; 1];
    matches!(
        recv(conn, &mut byte, RecvFlags::PEEK | RecvFlags::DONTWAIT),
        Ok((0, _))
    )
}

#[cfg(target_os = "linux")]
fn peer_uid(conn: &UnixStream) -> Option<u32> {
    nix::sys::socket::getsockopt(conn, nix::sys::socket::sockopt::PeerCredentials)
        .ok()
        .map(|cred| cred.uid())
}

#[cfg(target_os = "macos")]
fn peer_uid(conn: &UnixStream) -> Option<u32> {
    nix::sys::socket::getsockopt(conn, nix::sys::socket::sockopt::LocalPeerCred)
        .ok()
        .map(|cred| cred.uid())
}

#[cfg(target_os = "linux")]
pub(crate) fn peer_pid(conn: &UnixStream) -> Option<u32> {
    nix::sys::socket::getsockopt(conn, nix::sys::socket::sockopt::PeerCredentials)
        .ok()
        .and_then(|cred| u32::try_from(cred.pid()).ok())
}

#[cfg(target_os = "macos")]
pub(crate) fn peer_pid(conn: &UnixStream) -> Option<u32> {
    nix::sys::socket::getsockopt(conn, nix::sys::socket::sockopt::LocalPeerPid)
        .ok()
        .and_then(|pid| u32::try_from(pid).ok())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn peer_pid(_conn: &UnixStream) -> Option<u32> {
    None
}

/// No credential check is implemented on any other target: the answer is "unknown", which
/// `peer_allowed` refuses (fail closed), as `platform::report` states.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_uid(_conn: &UnixStream) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_peer_is_refused_and_this_platform_names_its_own_uid() {
        assert!(!peer_allowed(None, 1000));
        let (a, _b) = UnixStream::pair().unwrap();
        let mine = crate::platform::sys::uid();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(peer_uid_of(&a), Some(mine));
        // A socket pair's peer is this very process.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(peer_pid_of(&a), Some(std::process::id()));
        // Any other target has no check, so nothing is ever allowed.
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        assert!(!peer_allowed(peer_uid_of(&a), mine));
    }
}
