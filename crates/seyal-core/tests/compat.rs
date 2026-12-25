//! Compatibility with real programs through the PTY + VT engine. Each test skips (loudly) when its
//! program is not installed, so the gate never silently passes on a missing tool.
mod common;

use std::time::{Duration, Instant};

use serde_json::json;
use seyal_core::runtime::Runtime;

fn have(p: &str) -> bool {
    std::process::Command::new("sh")
        .args(["-c", &format!("command -v {p} >/dev/null")])
        .status()
        .is_ok_and(|s| s.success())
}

fn run(argv: &[&str]) -> std::sync::Arc<seyal_core::runtime::Runtime> {
    let rt = Runtime::new();
    rt.call("session.create", json!({"argv":argv,"cols":80,"rows":24}))
        .unwrap();
    rt
}

fn wait(rt: &std::sync::Arc<Runtime>, text: &str) -> serde_json::Value {
    rt.call(
        "session.wait",
        json!({"session":"s1","contains":text,"timeout_ms":15000}),
    )
    .unwrap()
}

fn send(rt: &std::sync::Arc<Runtime>, text: &str) {
    rt.call("session.send_text", json!({"session":"s1","text":text}))
        .unwrap();
}

fn wait_alt_screen(rt: &std::sync::Arc<Runtime>, expected: bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let screen = rt.call("session.screen", json!({"session":"s1"})).unwrap();
        if screen["alt_screen"] == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "expected alternate screen to be {expected}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn screen_text(rt: &std::sync::Arc<Runtime>) -> String {
    rt.call("session.read", json!({"session":"s1"})).unwrap()["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn wait_screen(rt: &std::sync::Arc<Runtime>, what: &str, mut ready: impl FnMut(&str) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let text = screen_text(rt);
        if ready(&text) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn vim_uses_the_alternate_screen_and_restores_the_shell() {
    let vim = if have("nvim") {
        "nvim"
    } else if have("vim") {
        "vim"
    } else {
        common::skipped("no vim/nvim");
        return;
    };
    let rt = run(&["/bin/sh"]);
    wait(&rt, "$");
    send(&rt, &format!("echo before-edit; {vim} -u NONE -N -n\n"));
    wait_alt_screen(&rt, true);
    send(&rt, "ihello vim 世界 é");
    assert_eq!(wait(&rt, "hello vim 世界 é")["matched"], true);
    send(&rt, "\x1b");
    // `:` right after Esc is read as Alt-: if the editor has not left insert mode yet.
    wait_screen(&rt, "normal mode", |text| !text.contains("-- INSERT --"));
    send(&rt, ":q!\n");
    wait_alt_screen(&rt, false);
    send(&rt, "echo after-edit\n");
    let w = wait(&rt, "after-edit");
    assert_eq!(
        w["matched"],
        true,
        "screen:\n{}",
        w["text"].as_str().unwrap_or("")
    );
    let text = w["text"].as_str().unwrap();
    assert!(
        text.contains("before-edit"),
        "primary screen content is restored after the editor exits:\n{text}"
    );
    assert!(
        !text.contains("hello vim"),
        "editor content must not leak into the shell screen"
    );
}

#[test]
fn less_pages_and_quits() {
    if !have("less") {
        common::skipped("no less");
        return;
    }
    let rt = run(&["/bin/sh", "-c", "seq 1 200 | less"]);
    assert_eq!(wait(&rt, "\n2\n")["matched"], true);
    let first = rt.call("session.read", json!({"session":"s1"})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(first.lines().next().unwrap().trim() == "1", "{first}");
    send(&rt, " "); // page down
    assert_eq!(wait(&rt, "\n25\n")["matched"], true);
    std::thread::sleep(Duration::from_millis(300));
    let second = rt.call("session.read", json!({"session":"s1"})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(first, second, "space must scroll the pager");
    send(&rt, "q");
    assert_eq!(
        rt.call(
            "session.wait",
            json!({"session":"s1","timeout_ms":5000,"contains":"\u{0}never"})
        )
        .unwrap()["exited"],
        true
    );
}

#[test]
fn git_and_pipelines_and_unicode_and_exit_status() {
    if !have("git") {
        common::skipped("no git");
        return;
    }
    let rt = run(&["/bin/sh"]);
    wait(&rt, "$");
    send(
        &rt,
        "git --version | tr a-z A-Z; printf 'ünï 日本語 🙂\\n'; false; echo status=$?\n",
    );
    let w = wait(&rt, "status=1");
    let t = w["text"].as_str().unwrap();
    assert!(t.contains("GIT VERSION"), "{t}");
    assert!(t.contains("ünï 日本語 🙂"), "{t}");
}

#[test]
fn interactive_prompt() {
    let rt = run(&[
        "/bin/sh",
        "-c",
        "printf 'name? '; read n; echo hi-$n; sleep 0.2; stty size; sleep 3",
    ]);
    assert_eq!(wait(&rt, "name?")["matched"], true);
    send(&rt, "bob\n");
    assert_eq!(wait(&rt, "hi-bob")["matched"], true);
    rt.call(
        "session.resize",
        json!({"session":"s1","cols":100,"rows":30}),
    )
    .unwrap();
}
