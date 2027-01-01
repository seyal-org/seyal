//! NEW-1 (F19 final architecture recheck): no helper process of the runtime can stall a caller
//! (the supervisor among them) for longer than its bound.
//!
//! 1. A fake `ps` that never answers is on PATH of a child process of this test; the
//!    process-table read the supervisor's auto-detect uses must return (empty) within the
//!    bound, and the whole child must end long before the fake would.
//! 2. A guard: `.output()` / `.status()` on a command in `crates/seyal-core/src` is only allowed
//!    where listed here with a reason. Everything else goes through `childenv::run_output` or
//!    `run_bounded` (process-group kill, deadline-bounded join, typed `timeout`).
mod common;

use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const CHILD: &str = "SEYAL_SLOW_PS_CHILD";
/// Failure deadline only: the child must be done far sooner (its bound is 5 s).
const DEADLINE: Duration = Duration::from_secs(90);

#[test]
fn a_stalled_ps_does_not_stall_the_process_table_read() {
    if std::env::var_os(CHILD).is_some() {
        return child_body();
    }
    let dir = common::unique_dir("slow-ps");
    let fake = dir.join("ps");
    std::fs::write(&fake, "#!/bin/sh\nexec sleep 600\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_stalled_ps_does_not_stall_the_process_table_read",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("PATH", path)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let t = Instant::now();
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            assert!(s.success(), "the child failed: {s:?}");
            return;
        }
        if t.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            panic!("a stalled ps stalled the process-table read for over {DEADLINE:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn child_body() {
    let table = seyal_core::agents::discover::process_table();
    assert!(table.is_empty(), "a ps that never answered gave a table");
}

/// Files whose unbounded `.output()` / `.status()` calls are accepted, with how many and why.
const ALLOWED: &[(&str, usize, &str)] = &[
    (
        "childenv.rs",
        1,
        "`kill -0 <pid>`: answers at once, cannot block",
    ),
    ("redact.rs", 1, "`Backtrace::status()`, not a process"),
    (
        "session/tests/ssh_recovery.rs",
        3,
        "test-only loopback SSH fixture: tool version, key generation, and local readiness probe",
    ),
    (
        "workflows/tests_property.rs",
        2,
        "test-only: runs the rendered text in a real local shell",
    ),
    (
        "workflows/tests_pty.rs",
        1,
        "test-only: runs the rendered text in a real local shell",
    ),
    (
        "workflows/tests_review.rs",
        6,
        "test-only: runs the rendered text in a real local shell",
    ),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_new_unbounded_subprocess_wait_in_the_runtime() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    rust_files(&src, &mut files);
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for f in files {
        let name = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        if name.ends_with("tests.rs") || name.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        // Test modules inside a file (after the first `#[cfg(test)]`) do not count.
        let body = text.split("#[cfg(test)]").next().unwrap();
        let n = body
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| l.matches(".output()").count() + l.matches(".status()").count())
            .sum::<usize>();
        if n > 0 {
            found.insert(name, n);
        }
    }
    let mut bad = vec![];
    for (name, n) in &found {
        match ALLOWED.iter().find(|(f, _, _)| f == name) {
            Some((_, allowed, _)) if n <= allowed => {}
            Some((_, allowed, _)) => bad.push(format!("{name}: {n} calls, {allowed} allowed")),
            None => bad.push(format!(
                "{name}: {n} unbounded `.output()`/`.status()`; use childenv::run_output (or run_bounded)"
            )),
        }
    }
    for (f, allowed, why) in ALLOWED {
        match found.get(*f) {
            Some(n) if n == allowed => {}
            other => bad.push(format!(
                "{f}: allowlist says {allowed} ({why}) but {other:?} found: update the list"
            )),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
