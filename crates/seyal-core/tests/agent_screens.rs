//! Recorded screens of installed agent programs are read by the built-in manifest rules: the
//! state each shows, and no more. A screen with no rule stays `unknown`.
mod common;

use seyal_core::agents::manifest::Store;

fn screen(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/screens")
            .join(name),
    )
    .unwrap()
}

#[test]
fn recorded_screens_read_as_what_they_show() {
    let manifest = Store::default().active;
    for (kind, file, want) in [
        ("claude", "claude-first.txt", "blocked"),
        ("claude", "claude-idle.txt", "idle"),
        ("claude", "claude-working.txt", "working"),
        ("codex", "codex-first.txt", "idle"),
        ("codex", "codex-working.txt", "working"),
        ("opencode", "opencode-idle.txt", "idle"),
        ("opencode", "opencode-working.txt", "working"),
    ] {
        let got = manifest.detect(kind, &screen(file));
        assert_eq!(got.state, want, "{kind} {file}: {:?}", got.evidence);
    }
}

#[test]
fn a_screen_no_rule_reads_stays_unknown_and_other_kinds_do_not_borrow_rules() {
    let manifest = Store::default().active;
    // Not claimed as an idle composer: no kind rule applies to a kind with none.
    for kind in [
        "gemini",
        "amp",
        "pi",
        "droid",
        "copilot",
        "bob",
        "some-new-kind",
    ] {
        let got = manifest.detect(kind, &screen("opencode-idle.txt"));
        assert_eq!(got.state, "unknown", "{kind}");
        let got = manifest.detect(kind, &screen("claude-idle.txt"));
        assert_eq!(got.state, "unknown", "{kind}");
    }
    assert_eq!(manifest.detect("claude", "$ ls\nfile\n").state, "unknown");
}

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// Shows a recorded screen in a pane of `kind`, as the program itself would draw it.
fn show(r: &Arc<Runtime>, name: &str, kind: &str, file: &str, extra: Value) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/screens")
        .join(file);
    let contents = screen(file);
    let (target_row, col) = match kind {
        "claude" if file.ends_with("idle.txt") => (
            contents
                .lines()
                .position(|line| line.trim() == "❯")
                .unwrap_or(0)
                + 1,
            2,
        ),
        "codex" => (
            contents
                .lines()
                .position(|line| line.contains("› Ask Codex"))
                .unwrap_or(0)
                + 1,
            2,
        ),
        "opencode" => (
            contents
                .lines()
                .position(|line| line.contains("┃"))
                .unwrap_or(0)
                + 1,
            4,
        ),
        _ => (0, 0),
    };
    let up = contents
        .lines()
        .count()
        .saturating_add(1)
        .saturating_sub(target_row);
    let reposition = if target_row > 0 {
        format!("printf '\\033[{}A\\033[{}G'", up, col)
    } else {
        String::new()
    };
    let mut p = json!({"name": name, "kind": kind, "argv": ["sh", "-c", format!("cat '{}'; {}; sleep 60", path.display(), reposition)]});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    ok(r, "agent.start", p)
}

fn until_state(r: &Arc<Runtime>, name: &str, want: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let v = ok(r, "agent.get", json!({"agent": name}));
        if v["lifecycle_state"] == want {
            return v;
        }
        assert!(
            Instant::now() < end,
            "{name}: wanted {want}, got {}",
            v["lifecycle_state"]
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_ready_agent_is_ready_and_a_trust_prompt_is_blocked_with_its_text() {
    let r = Runtime::new();
    // The same readiness path for every kind that has a recorded idle screen.
    for (kind, file) in [
        ("claude", "claude-idle.txt"),
        ("codex", "codex-first.txt"),
        ("opencode", "opencode-idle.txt"),
    ] {
        let n = format!("ready-{kind}");
        let started = show(
            &r,
            &n,
            kind,
            file,
            json!({"wait_ready": true, "ready_timeout_ms": 20000}),
        );
        assert_eq!(started["ready"]["ready"], true, "{kind}: {started}");
        until_state(&r, &n, "idle");
    }
    // A startup trust prompt is blocked, never answered, and says what it asks.
    let started = show(
        &r,
        "trust",
        "claude",
        "claude-first.txt",
        json!({"wait_ready": true, "ready_timeout_ms": 20000}),
    );
    assert_eq!(started["ready"]["ready"], false, "{started}");
    assert_eq!(started["ready"]["reason"], "blocked", "{started}");
    let lines = started["ready"]["prompt"]["lines"].to_string();
    assert!(lines.contains("trust this folder"), "{lines}");
    let got = until_state(&r, "trust", "blocked");
    assert!(
        got["blocked_prompt"]["lines"]
            .to_string()
            .contains("No, exit"),
        "{got}"
    );
    assert!(
        got["blocked_prompt"]["answer"]
            .as_str()
            .unwrap()
            .contains("never answers")
    );
    // Nothing was typed into it.
    let screen = ok(&r, "agent.read", json!({"agent": "trust"}));
    assert!(
        screen["text"].as_str().unwrap().contains("❯ No, exit"),
        "{screen}"
    );
}
