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
        ("claude", "claude-question.txt", "blocked"),
        ("claude", "claude-working.txt", "working"),
        ("codex", "codex-first.txt", "idle"),
        ("codex", "codex-working.txt", "working"),
        ("opencode", "opencode-idle.txt", "idle"),
        ("opencode", "opencode-working.txt", "working"),
        ("copilot", "copilot-1.0.129-trust.txt", "blocked"),
        ("copilot", "copilot-1.0.129-working.txt", "working"),
        ("copilot", "copilot-1.0.129-ready.txt", "idle"),
        ("gemini", "gemini-0.74.1-trust.txt", "blocked"),
        ("gemini", "gemini-0.74.1-working.txt", "working"),
        ("gemini", "gemini-0.74.1-ready.txt", "idle"),
    ] {
        let got = manifest.detect(kind, &screen(file));
        assert_eq!(got.state, want, "{kind} {file}: {:?}", got.evidence);
    }
}

#[test]
fn the_empty_composer_does_not_depend_on_a_recognized_footer() {
    let manifest = Store::default().active;
    let (kind, _) = manifest
        .manifest
        .kinds
        .iter()
        .find(|(_, profile)| {
            profile
                .rules
                .iter()
                .any(|rule| rule.id == "background-terminal")
        })
        .unwrap();
    let idle = screen(&format!("{kind}-narrow-idle.txt"));
    assert_eq!(manifest.detect(kind, &idle).state, "idle");
    let with_different_hint = idle.replace("← for agents", "unrecognized hint");
    assert_eq!(manifest.detect(kind, &with_different_hint).state, "idle");
    let interruptible = idle.replace("← for agents", "esc to interrupt");
    assert_eq!(manifest.detect(kind, &interruptible).state, "working");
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

#[test]
fn only_the_selected_one_time_command_approval_can_send_keys() {
    let manifest = Store::default().active;
    for (kind, file, selected, other) in [
        (
            "copilot",
            "copilot-1.0.129-approval.txt",
            "│ ❯ 1. Yes",
            "│   1. Yes",
        ),
        (
            "gemini",
            "gemini-0.74.1-approval.txt",
            "│ ● 1. Allow once",
            "│   1. Allow once",
        ),
    ] {
        let once = screen(file);
        let detected = manifest.detect(kind, &once);
        assert_eq!(detected.state, "blocked");
        let rule = detected.rule.unwrap();
        assert_eq!(rule.approve_keys, ["Enter"]);
        assert_eq!(rule.deny_keys, ["Escape"]);
        assert!(!rule.auto);

        let other = if kind == "copilot" {
            screen("copilot-1.0.129-persistent-choice.txt")
        } else {
            once.replace(selected, other)
                .replace("│   2. Allow", "│ ● 2. Allow")
        };
        let detected = manifest.detect(kind, &other);
        assert_eq!(detected.state, "blocked");
        let rule = detected.rule.unwrap();
        assert!(rule.approve_keys.is_empty());
        assert!(rule.deny_keys.is_empty());

        let generic = manifest.detect(kind, "press enter to confirm");
        assert_eq!(
            generic.state, "unknown",
            "{kind} must not borrow generic keys"
        );
    }
}

#[test]
fn foreground_process_names_identify_each_provider_without_a_launch_record() {
    use seyal_core::agents::identify::{Via, kind_of};
    let loaded = Store::default().active;
    let fixture = [
        (
            "node",
            vec!["node", "/fixture/@google/gemini-cli/bundle/gemini.js"],
            "gemini",
            Via::Script,
        ),
        (
            "npx",
            vec!["npx", "@google/gemini-cli@0.74.1"],
            "gemini",
            Via::Package,
        ),
        ("copilot-darwin-arm64", vec![], "copilot", Via::Name),
    ];
    for (program, args, kind, via) in fixture {
        let result = kind_of(
            &loaded.manifest,
            program,
            || Some(args.into_iter().map(str::to_owned).collect()),
            None,
        )
        .unwrap();
        assert_eq!(result.kind, kind);
        assert_eq!(result.via, via);
    }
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
    let (target_row, col) = match kind {
        "claude" if file.ends_with("idle.txt") => (21, 2),
        "codex" => (19, 2),
        "opencode" => (18, 4),
        _ => (0, 0),
    };
    let reposition = if target_row > 0 {
        format!("printf '\\033[{};{}H'", target_row, col)
    } else {
        ":".into()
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

/// A command shown above a menu can quote the menu's own first row. That must not lend the
/// approve key to whichever choice is really highlighted.
#[test]
fn a_quoted_menu_row_never_lends_its_approve_key_to_another_choice() {
    let manifest = Store::default().active;
    let approve = |kind: &str, text: &str| {
        let found = manifest.detect(kind, text);
        assert_eq!(found.state, "blocked", "{kind}: {text}");
        found.rule.unwrap().approve_keys
    };
    let recorded = |path: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/agents")
                .join(path),
        )
        .unwrap()
    };
    for (kind, file, command, cursor) in [
        (
            "claude",
            "2.1.352-approval-bash.txt",
            "echo recorded-run > ran.txt",
            "❯",
        ),
        (
            "copilot",
            "1.0.129-approval-80.txt",
            "touch parity-evidence.txt",
            "❯",
        ),
    ] {
        let menu = recorded(&format!("{kind}/{file}"));
        assert_eq!(approve(kind, &menu), ["Enter"], "{kind}");
        assert!(menu.contains(command), "{kind}");
        let first = format!("{cursor} 1. Yes");
        let second = menu
            .replace(&first, "  1. Yes")
            .replace("  2. Yes", &format!("{cursor} 2. Yes"));
        assert_ne!(second, menu, "{kind}");
        for quoted in [command.to_owned(), first.clone(), format!("echo '{first}'")] {
            let screen = second.replace(command, &quoted);
            assert!(approve(kind, &screen).is_empty(), "{kind}: {quoted}");
        }
        let two = menu.replace(command, &first);
        assert!(approve(kind, &two).is_empty(), "{kind}: two cursors");
    }
}

#[test]
fn a_question_needs_input_only_while_its_footer_is_active() {
    let manifest = Store::default().active;
    let question = screen("claude-question.txt");
    let padded = format!("{}\n\n  \n", question.trim_end());
    for active in [&question, &padded] {
        let detected = manifest.detect("claude", active);
        assert_eq!(
            detected.rule.unwrap().wait,
            Some(seyal_core::agents::manifest::HookWait::Input)
        );
    }
    let idle = format!("{question}\n{}", screen("claude-idle.txt"));
    assert_eq!(manifest.detect("claude", &idle).state, "idle");
}
