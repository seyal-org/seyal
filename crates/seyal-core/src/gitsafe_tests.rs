use super::{Run, SCAN_DEADLINE, read_refusal, risky_key, run_bounded_out};
use std::time::{Duration, Instant};

/// Runs `script` as the scan's child and returns how it ended, how long it took, and the
/// pid the script recorded for its background `sleep`.
fn scan_with(script: &str, tag: &str) -> (Run, Duration, i32) {
    let pidfile = std::env::temp_dir().join(format!("seyal-scan-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_file(&pidfile);
    let mut c = std::process::Command::new("/bin/sh");
    c.arg("-c").arg(script).arg("sh").arg(&pidfile);
    let t = Instant::now();
    let r = run_bounded_out(c);
    let took = t.elapsed();
    let pid = std::fs::read_to_string(&pidfile)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let _ = std::fs::remove_file(&pidfile);
    (r, took, pid)
}

fn gone(pid: i32) -> bool {
    let end = Instant::now() + Duration::from_secs(3);
    while crate::childenv::pid_alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    !crate::childenv::pid_alive(pid)
}

/// SEC-F19: a leftover process that holds the output pipe must not hold the scan past its
/// deadline, and the whole group is ended (the first child exits at once, the second lives).
#[test]
fn a_process_holding_the_pipe_cannot_hold_the_scan_past_its_deadline() {
    let (r, took, pid) = scan_with("sleep 60 & echo $! > \"$1\"; exit 0", "held");
    assert!(matches!(r, Run::TimedOut), "refused, not read as complete");
    assert!(
        took < SCAN_DEADLINE + Duration::from_secs(3),
        "took {took:?}"
    );
    assert!(pid > 0 && gone(pid), "the leftover process {pid} survived");
}

/// The same when the direct child itself runs past the deadline: its descendants go too.
#[test]
fn a_slow_child_and_its_descendants_end_at_the_deadline() {
    let (r, took, pid) = scan_with("sleep 60 & echo $! > \"$1\"; sleep 60", "slow");
    assert!(matches!(r, Run::TimedOut));
    assert!(
        took < SCAN_DEADLINE + Duration::from_secs(3),
        "took {took:?}"
    );
    assert!(pid > 0 && gone(pid), "the descendant {pid} survived");
}

/// A normal run is unchanged: output, exit status.
#[test]
fn an_ordinary_run_still_returns_its_output_and_status() {
    let mut c = std::process::Command::new("/bin/sh");
    c.args(["-c", "printf abc"]);
    assert!(matches!(run_bounded_out(c), Run::Ok(b) if b == b"abc"));
    let mut c = std::process::Command::new("/bin/sh");
    c.args(["-c", "echo x; exit 3"]);
    assert!(matches!(run_bounded_out(c), Run::Failed));
}

#[test]
fn program_naming_keys_are_recognised() {
    for k in [
        "core.fsmonitor",
        "core.hooksPath",
        "core.sshCommand",
        "diff.external",
        "filter.lfs.clean",
        "filter.x.smudge",
        "filter.x.process",
        "diff.pdf.textconv",
        "merge.ours.driver",
        "credential.helper",
        "credential.https://x.helper",
        "gpg.program",
        "core.editor",
    ] {
        assert!(risky_key(k), "{k}");
    }
    for k in [
        "user.name",
        "core.autocrlf",
        "remote.origin.url",
        "branch.main.remote",
        "filter.x.required",
        "alias.st",
    ] {
        assert!(!risky_key(k), "{k}");
    }
}

#[test]
fn a_git_too_old_for_the_overrides_refuses_every_read() {
    assert!(read_refusal((2, 25)).is_some());
    assert!(read_refusal((2, 30)).is_some());
    assert!(
        read_refusal((0, 0)).is_some(),
        "an unknown version is not trusted"
    );
    assert!(read_refusal((2, 31)).is_none());
    assert!(read_refusal((3, 0)).is_none());
}

/// HNC-01: a repository's own FIFO, device or link is never read through; HNB-01: untracked
/// contents are part of a fingerprint, and a tree that cannot be fingerprinted fails closed.
#[test]
fn untracked_contents_count_and_planted_entries_are_not_read_through() {
    use sha2::{Digest, Sha256};
    let d = crate::test_support::unique_dir("hnb01");
    std::fs::write(d.join("a.txt"), "one").unwrap();
    let fp = |d: &std::path::Path, list: &str| {
        let mut h = Sha256::new();
        crate::untracked::hash_untracked(&mut h, d, list).map(|()| h.finalize().to_vec())
    };
    let before = fp(&d, "a.txt\0").unwrap();
    std::fs::write(d.join("a.txt"), "two").unwrap();
    assert_ne!(
        before,
        fp(&d, "a.txt\0").unwrap(),
        "content change not seen"
    );

    // A FIFO is not a regular file: refused without blocking.
    let fifo = d.join("pipe");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `c` is a valid NUL-terminated path for the duration of the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(crate::private::read_regular(&fifo, 10).is_none());
    assert!(fp(&d, "pipe\0").is_err(), "fails closed");
    // A link is refused by the reader, and hashed by its target text in a fingerprint.
    std::os::unix::fs::symlink("/dev/zero", d.join("zero")).unwrap();
    assert!(crate::private::read_regular(&d.join("zero"), 10).is_none());
    assert!(fp(&d, "zero\0").is_ok());
    // Past the file cap there is no fingerprint.
    let names: String = (0..5001).map(|i| format!("f{i}\0")).collect();
    assert_eq!(fp(&d, &names).unwrap_err().code, "too_large");
}
