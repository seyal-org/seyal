//! Framing and descriptor passing for the private live handoff.

use std::{
    io::{IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
};

use serde_json::Value;

use super::{MAX_FDS, MAX_MSG};

pub(super) fn send_with_fds(
    mut sock: &UnixStream,
    data: &[u8],
    fds: &[BorrowedFd<'_>],
) -> std::io::Result<()> {
    if fds.is_empty() {
        return sock.write_all(data);
    }
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
    let mut space = vec![MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(fds.len()))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !control.push(SendAncillaryMessage::ScmRights(fds)) {
        return Err(std::io::Error::other(
            "descriptors do not fit the control buffer",
        ));
    }
    let n = sendmsg(
        sock,
        &[IoSlice::new(data)],
        &mut control,
        SendFlags::empty(),
    )?;
    if n != data.len() {
        return Err(std::io::Error::other("short sendmsg"));
    }
    Ok(())
}

pub(super) fn recv_with_fds(
    sock: &UnixStream,
    buf: &mut [u8],
) -> std::io::Result<(usize, Vec<OwnedFd>)> {
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg};
    let mut space = vec![MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    // Linux closes the received descriptors on exec atomically; elsewhere the `fcntl_setfd`
    // below does it a moment later (a fork in between could inherit one).
    #[cfg(target_os = "linux")]
    let recv_flags = RecvFlags::CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let recv_flags = RecvFlags::empty();
    let got = recvmsg(sock, &mut [IoSliceMut::new(buf)], &mut control, recv_flags)?;
    let mut fds = vec![];
    // Every SCM_RIGHTS descriptor the kernel installed arrives as an `OwnedFd`, so each is closed
    // on every path.
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(received) = message {
            for fd in received {
                let _ = rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC);
                fds.push(fd);
            }
        }
    }
    if got.flags.contains(ReturnFlags::CTRUNC) {
        return Err(std::io::Error::other("descriptors were truncated"));
    }
    Ok((got.bytes, fds))
}

pub(super) fn write_msg(s: &mut UnixStream, v: &Value) -> std::io::Result<()> {
    let b = serde_json::to_vec(v)?;
    s.write_all(&(b.len() as u32).to_be_bytes())?;
    s.write_all(&b)
}

pub(super) fn read_body(s: &mut UnixStream, len: usize) -> std::io::Result<Value> {
    if len > MAX_MSG {
        return Err(std::io::Error::other("handoff message too large"));
    }
    let mut b = vec![0u8; len];
    s.read_exact(&mut b)?;
    serde_json::from_slice(&b).map_err(std::io::Error::other)
}

pub(super) fn read_msg(s: &mut UnixStream) -> std::io::Result<Value> {
    let mut h = [0u8; 4];
    s.read_exact(&mut h)?;
    read_body(s, u32::from_be_bytes(h) as usize)
}
