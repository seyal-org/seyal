//! F08 cross-UID boundary: a different OS user cannot reach or inspect the service socket.
//!
//! Ignored by default: it needs a second OS user and passwordless `sudo` to become it, which CI
//! and most workstations do not have. Run it where that exists with `make test-cross-uid`
//! (override the user with `SEYAL_OTHER_USER`, default `nobody`). It has NOT been run in the
//! environment that produced this change (sudo asked for a password).
mod common;

use std::{path::PathBuf, process::Command, thread};

use seyal_core::{runtime::Runtime, server};

#[test]
#[ignore = "needs a second OS user and passwordless sudo: make test-cross-uid"]
fn another_os_user_cannot_connect_to_or_inspect_the_service() {
    use std::os::unix::fs::PermissionsExt;
    let user = std::env::var("SEYAL_OTHER_USER").unwrap_or_else(|_| "nobody".into());
    // Open every filesystem door (traversable directory, world-writable socket) so the refusal can
    // only come from the peer-uid check: the second user connects, is identified, and is dropped.
    // (On macOS the temp dir is a per-user 0700 directory, hence a dedicated one under /tmp.)
    let dir = PathBuf::from("/tmp").join(format!("xuid-open{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sock = dir.join("core.sock");
    let (rt, s) = (Runtime::new(), sock.clone());
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o666)).unwrap();
    let probe = r#"
import socket, sys, json, struct
s = socket.socket(socket.AF_UNIX)
try:
    s.connect(sys.argv[1])
except OSError as e:
    print("refused-at-connect", e.errno); sys.exit(0)
body = json.dumps({"id": 1, "method": "session.list", "params": {}}).encode()
s.settimeout(3)
try:
    # The service may close before the write (EPIPE): that is a rejection too.
    s.sendall(struct.pack(">I", len(body)) + body)
    data = s.recv(4096)
except OSError as e:
    print("closed", e.errno); sys.exit(0)
print("closed" if not data else "ANSWERED"); sys.exit(0 if not data else 1)
"#;
    let out = Command::new("sudo")
        .args(["-n", "-u", &user, "python3", "-I", "-c", probe])
        .arg(&sock)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && !text.contains("ANSWERED"),
        "{text} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.starts_with("closed"),
        "the peer check must be what refused: {text}"
    );
    assert!(
        server::rejected_peers() > 0,
        "the service did not count a rejected peer"
    );
}
