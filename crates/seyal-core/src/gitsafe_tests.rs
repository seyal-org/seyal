use super::{Run, SCAN_DEADLINE, read_command_until, read_refusal, risky_key, run_bounded_out};
use std::time::{Duration, Instant};

static PREFLIGHT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
fn expired_preflight_fails_closed_and_immediate_retry_can_succeed() {
    let _guard = PREFLIGHT_TEST_LOCK.lock().unwrap();
    let dir = crate::test_support::unique_dir("git-preflight-retry");
    assert!(read_command_until(&dir, Instant::now()).is_none());
    assert!(
        read_command_until(&dir, Instant::now() + Duration::from_secs(4)).is_some(),
        "an expired preflight must not cache a refusal or unknown version"
    );
}

#[test]
fn cold_git_version_probe_timeout_is_not_cached_and_retry_is_immediate() {
    let cache = std::sync::Mutex::new(None);
    let program = super::git_bin().as_os_str();
    let start = Instant::now();
    let timed_out = super::runner::with_test_spawn_delay(Duration::from_millis(250), || {
        super::runner::git_version_from_cache(
            &cache,
            program,
            Some(start + Duration::from_millis(90)),
        )
    });
    assert!(timed_out.is_none());
    assert!(cache.lock().unwrap().is_none());
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(
        super::runner::git_version_from_cache(
            &cache,
            program,
            Some(Instant::now() + Duration::from_secs(4))
        )
        .is_some(),
        "the failed cold probe must not cache a fallback version"
    );
}

#[test]
fn warm_git_version_cache_hit_does_not_probe() {
    let cache = std::sync::Mutex::new(Some((2, 50)));
    let got = super::runner::with_test_spawn_delay(Duration::from_millis(250), || {
        super::runner::git_version_from_cache(
            &cache,
            super::git_bin().as_os_str(),
            Some(Instant::now() + Duration::from_millis(80)),
        )
    });
    assert_eq!(got, Some((2, 50)));
}

#[test]
fn a_budgeted_probe_outlasts_another_thread_reading_the_cache() {
    let cache = std::sync::Arc::new(std::sync::Mutex::new(Some((2, 50))));
    let held = cache.lock().unwrap();
    let reader = cache.clone();
    let budgeted = std::thread::spawn(move || {
        super::runner::git_version_from_cache(
            &reader,
            super::git_bin().as_os_str(),
            Some(Instant::now() + Duration::from_secs(4)),
        )
    });
    std::thread::sleep(Duration::from_millis(100));
    drop(held);
    assert_eq!(budgeted.join().unwrap(), Some((2, 50)));
}

#[test]
fn budgeted_version_probe_does_not_wait_behind_a_normal_cold_probe() {
    let cache = std::sync::Arc::new(std::sync::Mutex::new(None));
    let normal_cache = cache.clone();
    let program = super::git_bin().clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let normal = std::thread::spawn(move || {
        super::runner::with_test_spawn_delay(Duration::from_millis(800), || {
            started_tx.send(()).unwrap();
            super::runner::git_version_from_cache(&normal_cache, program.as_os_str(), None)
        })
    });
    started_rx.recv().unwrap();
    let began = Instant::now();
    let budgeted = super::runner::git_version_from_cache(
        &cache,
        super::git_bin().as_os_str(),
        Some(Instant::now() + Duration::from_secs(2)),
    );
    assert!(budgeted.is_some());
    assert!(began.elapsed() < Duration::from_millis(500));
    assert_eq!(normal.join().unwrap(), budgeted);
}

#[test]
fn delayed_preflight_subprocess_obeys_inherited_deadline_and_retries_cleanly() {
    let start = Instant::now();
    let mut slow = std::process::Command::new("/bin/sh");
    slow.args(["-c", "sleep 30"]);
    assert!(matches!(
        super::runner::run_bounded_out_until(slow, Some(start + Duration::from_millis(80))),
        Run::TimedOut
    ));
    assert!(start.elapsed() < Duration::from_secs(2));

    let mut fast = std::process::Command::new("/bin/sh");
    fast.args(["-c", "printf ready"]);
    assert!(matches!(
        super::runner::run_bounded_out_until(fast, Some(Instant::now() + Duration::from_secs(1))),
        Run::Ok(bytes) if bytes == b"ready"
    ));
}

#[test]
fn deadline_read_builder_still_overrides_repository_fsmonitor_programs() {
    let _guard = PREFLIGHT_TEST_LOCK.lock().unwrap();
    let dir = crate::test_support::unique_dir("git-preflight-neutralize");
    let initialized = std::process::Command::new("git")
        .args(["init", "-q", "--template="])
        .current_dir(&dir)
        .output()
        .expect("git is available for the fixture");
    assert!(initialized.status.success());
    std::fs::write(
        dir.join(".git/config"),
        "[core]\n\tfsmonitor = /definitely/not/a/command\n",
    )
    .unwrap();
    let mut command = read_command_until(&dir, Instant::now() + Duration::from_secs(4))
        .expect("the config is safely neutralized");
    command.args(["status", "--porcelain"]);
    let output = command.output().unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
}

#[test]
fn deadline_read_builder_still_refuses_an_unresolvable_config_include() {
    let _guard = PREFLIGHT_TEST_LOCK.lock().unwrap();
    let dir = crate::test_support::unique_dir("git-preflight-refuse-include");
    let initialized = std::process::Command::new("git")
        .args(["init", "-q", "--template="])
        .current_dir(&dir)
        .output()
        .expect("git is available for the fixture");
    assert!(initialized.status.success());
    std::fs::write(
        dir.join(".git/config"),
        "[include]\n\tpath = ~seyal-nonexistent-user/unsafe.cfg\n",
    )
    .unwrap();
    assert!(
        read_command_until(&dir, Instant::now() + Duration::from_secs(4)).is_none(),
        "unresolvable include ancestry must remain fail-closed"
    );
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
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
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
