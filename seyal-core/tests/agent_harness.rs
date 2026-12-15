//! Harness launch on a PTY (AGT): a harness CLI comes up as a terminal UI without being sent a
//! prompt. Hermetic by default (stand-in executables); the real installed CLIs are opt-in.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn tmp(name: &str) -> PathBuf {
    common::unique_dir(name)
}
fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn start(r: &Arc<Runtime>, name: &str, kind: &str, script: &str) -> Value {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["sh", "-c", script]}),
    )
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Launches a harness executable in a throwaway directory on a PTY, sends nothing, and checks
/// that a terminal UI came up: a first screen of several lines, and the agent still running.
fn launch_without_prompt(r: &Arc<Runtime>, exe: &str, program: &Path) {
    let dir = tmp(&format!("launch-{exe}"));
    start(
        r,
        exe,
        exe,
        &format!("cd '{}' && exec '{}'", dir.display(), program.display()),
    );
    let shown = until("harness draws its first screen", 120, || {
        let t = screen(r, exe);
        (t.trim().len() > 40 && t.lines().count() > 3).then_some(t)
    });
    assert!(shown.lines().count() > 3, "{exe}: {shown}");
    let g = ok(r, "agent.get", json!({"agent": exe}));
    assert_ne!(g["state"], "done", "{exe} still running");
    ok(r, "agent.close", json!({"agent": exe}));
}

#[test]
fn harnesses_launch_in_a_pty_without_a_prompt() {
    // Hermetic: stand-in executables that draw a full-screen banner and wait, so the test
    // depends on neither the machine's installed tools nor its connectivity.
    let r = rt();
    let bin = tmp("fake-harness-bin");
    for exe in ["claude", "codex"] {
        let path = bin.join(exe);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nprintf '\\033[2J\\033[H'\nprintf '{exe} test harness: welcome\\n'\n\
                 printf 'type a prompt to begin, or press ctrl-c to leave\\n'\nprintf '> '\n\
                 printf '\\n\\nmodel: fake   cwd: here\\n'\nexec sleep 300\n"
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        launch_without_prompt(&r, exe, &path);
    }
}

#[test]
fn installed_harnesses_launch_in_a_pty_without_a_prompt() {
    // Opt-in: launches whatever real harness CLIs are installed. It may use the network and the
    // user's own configuration, so it runs only when SEYAL_TEST_REAL_HARNESSES=1.
    if std::env::var_os("SEYAL_TEST_REAL_HARNESSES").is_none_or(|v| v != "1") {
        common::skipped("set SEYAL_TEST_REAL_HARNESSES=1 to launch the real installed harnesses");
        return;
    }
    let r = rt();
    let mut ran = 0;
    for exe in ["claude", "codex"] {
        if Command::new(exe).arg("--version").output().is_err() {
            continue;
        }
        launch_without_prompt(&r, exe, Path::new(exe));
        ran += 1;
    }
    eprintln!("real harnesses exercised: {ran}");
    if ran == 0 {
        common::skipped(
            "opted in, but neither claude nor codex is installed: nothing was launched",
        );
    }
}
