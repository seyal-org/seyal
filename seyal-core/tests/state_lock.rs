//! ARCH-F19-03: one writer per state directory. A second runtime or daemon on a directory that a
//! live one owns is refused with a clear, typed error; a crashed owner leaves no stale lock.
mod common;

use std::{
    io::Read,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_client::Client;
use seyal_core::runtime::Runtime;

#[test]
fn two_runtimes_cannot_share_a_state_directory() {
    let d = common::unique_dir("lock-two-runtimes");
    let file = d.join("layout.json");
    let first = Runtime::try_with_state(Some(file.clone())).expect("the first one owns it");
    let refused = Runtime::try_with_state(Some(file.clone()))
        .err()
        .expect("a second one is refused");
    assert_eq!(refused.code, "busy");
    assert!(
        refused.message.contains("in use by another Seyal process"),
        "{}",
        refused.message
    );
    // Refusal touched nothing: the first still works and no file of the second appeared.
    first
        .call("workspace.create", json!({"name": "w"}))
        .unwrap();
    // A runtime in another directory, and one with no state at all, are unaffected.
    let other = common::unique_dir("lock-other");
    assert!(Runtime::try_with_state(Some(other.join("layout.json"))).is_ok());
    assert!(Runtime::try_with_state(None).is_ok());
    drop(first);
    assert!(
        Runtime::try_with_state(Some(file)).is_ok(),
        "released when the owner goes"
    );
}

fn start(sock: &std::path::Path) -> Child {
    // The daemon's state directory is the socket's directory.
    Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn a_second_daemon_is_refused_and_a_crashed_owner_leaves_no_stale_lock() {
    let d = common::unique_dir("lock-daemons");
    let mut owner = start(&d.join("a.sock"));
    common::wait_ready(&d.join("a.sock"));

    // A second daemon on the same state directory exits with status 2 and says why.
    let mut second = start(&d.join("b.sock"));
    let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
    let status = loop {
        if let Some(s) = second.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < end, "the second daemon kept running");
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut said = String::new();
    second
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert_eq!(status.code(), Some(2), "{said}");
    assert!(said.contains("in use by another Seyal process"), "{said}");
    // The advice fits this program: seyald's state directory is its socket's directory, so
    // SEYAL_STATE_DIR is not offered; and a refused daemon never says it is listening.
    assert!(said.contains("socket path in another directory"), "{said}");
    assert!(!said.contains("SEYAL_STATE_DIR"), "{said}");
    assert!(!said.contains("listening"), "{said}");
    // The owner is untouched.
    let mut c = Client::connect(&d.join("a.sock")).unwrap();
    assert!(c.call("session.list", json!({})).is_ok());
    drop(c);

    // Killed hard, with no shutdown path: the lock file stays, the lock does not.
    owner.kill().unwrap();
    owner.wait().unwrap();
    assert!(d.join("state.lock").exists());
    let mut third = start(&d.join("c.sock"));
    common::wait_ready(&d.join("c.sock"));
    let mut c = Client::connect(&d.join("c.sock")).unwrap();
    assert!(c.call("session.list", json!({})).is_ok());
    third.kill().unwrap();
    third.wait().unwrap();
}
