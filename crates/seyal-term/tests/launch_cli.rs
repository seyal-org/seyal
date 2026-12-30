//! The real application entry point reports help, version and usage without a window or runtime.

mod common;

use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn invoke(args: &[&str]) -> Output {
    let root = common::unique_dir("launch-cli");
    let state = root.join("state");
    let socket = root.join("core.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args(args)
        .env("SEYAL_STATE_DIR", &state)
        .env("SEYAL_SOCKET", &socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            let _ = child.wait();
            panic!("seyal {args:?} did not exit");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        !state.exists() && !socket.exists(),
        "seyal {args:?} created application state"
    );
    output
}

#[test]
fn top_level_help_reports_the_available_modes() {
    for flag in ["--help", "-h"] {
        let out = invoke(&[flag]);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let text = String::from_utf8(out.stdout).unwrap();
        for option in ["--version", "--window-size", "--session", "--stop-all"] {
            assert!(text.contains(option), "{text}");
        }
        #[cfg(feature = "embedded")]
        for option in [
            "--service",
            "--ctl",
            "--mcp",
            "--snapshot",
            "--local",
            "--bench",
        ] {
            assert!(text.contains(option), "{text}");
        }
    }
}

#[test]
fn top_level_version_reports_the_release_or_the_package() {
    let out = invoke(&["--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let version = String::from_utf8(out.stdout).unwrap();
    if let Some(release) = option_env!("SEYAL_RELEASE") {
        assert_eq!(version.trim(), format!("seyal {release}"));
    } else {
        assert_eq!(
            version.trim(),
            concat!("seyal ", env!("CARGO_PKG_VERSION"), " (package version)")
        );
    }
}

#[test]
fn invalid_arguments_exit_before_the_window_or_service() {
    for (args, bad) in [
        (&["--bogus"][..], "--bogus"),
        (&["typo"][..], "typo"),
        (&["--window-size", "1200x800", "--bogus"][..], "--bogus"),
        (&["--window-size", "bad"][..], "WIDTHxHEIGHT"),
        (&["--service", "--bogus"][..], "--bogus"),
    ] {
        let out = invoke(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("--help") && error.lines().count() == 1,
            "{error}"
        );
        // A client-only executable rejects --service itself before looking at its tail.
        let bad = if args[0] == "--service" && !cfg!(feature = "embedded") {
            "--service"
        } else {
            bad
        };
        assert!(error.contains(bad), "{error}");
    }
}

#[cfg(feature = "embedded")]
#[test]
fn delegated_modes_keep_their_own_arguments() {
    let ctl = invoke(&["--ctl", "--help"]);
    assert!(ctl.status.success());
    assert!(
        String::from_utf8(ctl.stdout)
            .unwrap()
            .contains("usage: seyalctl")
    );
    let version = invoke(&["--ctl", "--version"]);
    assert!(version.status.success());
    assert!(
        String::from_utf8(version.stdout)
            .unwrap()
            .starts_with("seyalctl ")
    );
    let snapshot = invoke(&["--snapshot", "--size", "bad"]);
    assert_eq!(snapshot.status.code(), Some(2));
    assert!(
        String::from_utf8(snapshot.stderr)
            .unwrap()
            .contains("snapshot failed:")
    );
}
