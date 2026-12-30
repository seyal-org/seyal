"""Deterministic successor failure fixture. The predecessor must recover the original socket."""
import array
import json
import os
from pathlib import Path
import signal
import socket
import struct
import sys


def write_msg(conn, value):
    body = json.dumps(value).encode()
    conn.sendall(struct.pack(">I", len(body)) + body)


def read_exact(conn, size):
    result = bytearray()
    while len(result) < size:
        chunk = conn.recv(size - len(result))
        if not chunk:
            raise EOFError("predecessor closed its handoff connection")
        result.extend(chunk)
    return result


def read_msg(conn):
    size = struct.unpack(">I", read_exact(conn, 4))[0]
    return json.loads(read_exact(conn, size))


mode, published, channel, protocol, flag, private, public = sys.argv[1:]
assert flag == "--adopt"
public = Path(public)
pending = public.with_name(f"{public.name}.{os.getpid()}")
with socket.socket(socket.AF_UNIX) as conn, socket.socket(socket.AF_UNIX) as listener:
    conn.connect(private)
    schema = "seyal.handoff.live/5"
    protocol = int(protocol)
    write_msg(conn, {"hello": schema, "channel": channel, "protocol": protocol})
    assert read_msg(conn) == {"schema": schema, "channel": channel, "protocol": protocol}
    write_msg(conn, {"ready": True})
    indexes = array.array("i")
    header, ancillary, flags, _ = conn.recvmsg(4, socket.CMSG_SPACE(200 * indexes.itemsize))
    assert not flags & socket.MSG_CTRUNC
    for level, kind, data in ancillary:
        if level == socket.SOL_SOCKET and kind == socket.SCM_RIGHTS:
            indexes.frombytes(data[: len(data) - (len(data) % indexes.itemsize)])
    header += read_exact(conn, 4 - len(header))
    offer = json.loads(read_exact(conn, struct.unpack(">I", header)[0]))
    assert len(indexes) == len(offer["sessions"]) == 1
    for index in indexes:
        os.close(index)
    write_msg(conn, {"adopted": [row["session"] for row in offer["sessions"]]})
    assert read_msg(conn) == {"go": True}
    listener.bind(str(pending))
    os.chmod(pending, 0o600)
    listener.listen()
    if "socket_rollback" in offer:
        directory = public.parent / offer["socket_rollback"]
        os.link(pending, directory / "successor")
    os.replace(pending, public)
    Path(published).write_text(str(public.stat().st_ino), encoding="ascii")
    if mode == "state-lost":
        lock = public.parent / "state.lock"
        os.replace(lock, lock.with_name("test-original-state.lock"))
        lock.mkdir()
    if mode in ("crash", "state-lost"):
        os.kill(os.getpid(), signal.SIGKILL)
    assert mode == "timeout"
    signal.pause()
    raise AssertionError("the predecessor did not reap the timed-out successor")
