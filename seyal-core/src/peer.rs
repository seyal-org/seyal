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
pub fn peer_allowed(peer: Option<libc::uid_t>, owner: libc::uid_t) -> bool {
    peer == Some(owner)
}

/// The OS user at the other end of `conn`, when the system can say.
pub fn peer_uid_of(conn: &UnixStream) -> Option<libc::uid_t> {
    peer_uid(conn)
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
    use std::os::fd::AsRawFd;
    gone_fd(conn.as_raw_fd())
}

#[cfg(target_os = "macos")]
fn gone_fd(fd: std::os::fd::RawFd) -> bool {
    // SAFETY: `kqueue` has no preconditions; the queue is closed before returning.
    let kq = unsafe { libc::kqueue() };
    if kq < 0 {
        return false;
    }
    let change = libc::kevent {
        ident: fd as libc::uintptr_t,
        filter: libc::EVFILT_WRITE,
        flags: libc::EV_ADD | libc::EV_ENABLE,
        fflags: 0,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let mut out = change;
    let none = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `change` and `out` are valid for one event each; `kq` is open; a zero timeout makes
    // the call non-blocking; the descriptor is only observed, never read or written.
    let n = unsafe { libc::kevent(kq, &change, 1, &mut out, 1, &none) };
    // SAFETY: `kq` is open and owned here.
    unsafe { libc::close(kq) };
    n > 0 && out.flags & libc::EV_ERROR == 0 && out.flags & libc::EV_EOF != 0
}

#[cfg(target_os = "linux")]
fn gone_fd(fd: std::os::fd::RawFd) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: 0,
        revents: 0,
    };
    // SAFETY: one valid `pollfd`; zero timeout (non-blocking); POLLHUP and POLLERR are always
    // reported.
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    n > 0 && p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn gone_fd(fd: std::os::fd::RawFd) -> bool {
    let mut byte = 0u8;
    // SAFETY: the descriptor is open for the caller's borrow; the buffer is one valid byte;
    // MSG_PEEK leaves the data queued and MSG_DONTWAIT makes the call non-blocking.
    let n = unsafe {
        libc::recv(
            fd,
            std::ptr::from_mut(&mut byte).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    n == 0
}

#[cfg(target_os = "linux")]
fn peer_uid(conn: &UnixStream) -> Option<libc::uid_t> {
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
fn peer_uid(conn: &UnixStream) -> Option<libc::uid_t> {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
    // SAFETY: valid fd and out-pointers for the duration of the call.
    (unsafe { libc::getpeereid(conn.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
}

/// No credential check is implemented on any other target: the answer is "unknown", which
/// `peer_allowed` refuses (fail closed), as `platform::report` states.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_uid(_conn: &UnixStream) -> Option<libc::uid_t> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_peer_is_refused_and_this_platform_names_its_own_uid() {
        assert!(!peer_allowed(None, 1000));
        let (a, _b) = UnixStream::pair().unwrap();
        // SAFETY: getuid has no preconditions.
        let mine = unsafe { libc::getuid() };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(peer_uid_of(&a), Some(mine));
        // Any other target has no check, so nothing is ever allowed.
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        assert!(!peer_allowed(peer_uid_of(&a), mine));
    }
}
