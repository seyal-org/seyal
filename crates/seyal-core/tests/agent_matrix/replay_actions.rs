//! Native action recordings replayed against the current runtime with scripted PTY children.
//! The children reproduce recorded screens. They do not re-run the provider or its model.
use super::{common, dir};

use std::{
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{agents::manifest::Store, runtime::Runtime};

fn fixture(kind: &str, file: &str) -> String {
    let path = dir(kind).join(file);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn call(runtime: &Arc<Runtime>, method: &str, params: Value) -> Value {
    runtime
        .call(method, params)
        .unwrap_or_else(|e| panic!("{method}: {} {}", e.code, e.message))
}

fn until<T>(label: &str, mut step: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(result) = step() {
            return result;
        }
        assert!(Instant::now() < deadline, "{label}: timed out");
        thread::sleep(Duration::from_millis(30));
    }
}

fn pane_text(runtime: &Arc<Runtime>, agent: &str) -> String {
    call(runtime, "agent.read", json!({"agent":agent,"redact":false}))["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

pub(super) const RESUMES: &[(&str, &str, &str, &str, Option<&str>)] = &[
    (
        "amp",
        "account-resume-80.txt",
        "Use your shell tool",
        "Removed approval-probe.txt.",
        None,
    ),
    (
        "antigravity",
        "account-resume-80.txt",
        "Do you prefer red or blue?",
        "Noted — you prefer Red.",
        None,
    ),
    (
        "claude",
        "2.1.352-resume.txt",
        "say hi",
        "Hello from the local stand-in model.",
        None,
    ),
    (
        "codex",
        "0.180.0-resume-verified.txt",
        "say hi",
        "Hello from the local stand-in model.",
        None,
    ),
    (
        "copilot",
        "1.0.129-resume.txt",
        "Wait for a recording",
        "Recorded local reply.",
        None,
    ),
    (
        "droid",
        "account-resume-80.txt",
        "The user asked me",
        "⛬  started",
        None,
    ),
    (
        "gemini",
        "review-resumed.txt",
        "C14-ORIGINAL-TURN",
        "C14 original reply from the loopback model.",
        Some("review-resume-proof.json"),
    ),
    (
        "opencode",
        "2.5.1-resume.txt",
        "parity-bg-run",
        "Recorded local reply.",
        None,
    ),
    (
        "pi",
        "review-resumed.txt",
        "C14-ORIGINAL-TURN",
        "C14 original reply from the loopback model.",
        Some("review-resume-proof.json"),
    ),
];

#[test]
fn recorded_native_resume_reopens_history_in_a_new_pane() {
    const MASKED_ID: &str = "00000000-0000-4000-8000-000000000000";
    let runtime = Runtime::new();
    let manifest = Store::default().active;
    for &(kind, screen, earlier_prompt, earlier_reply, receipt) in RESUMES {
        if let Some(receipt) = receipt {
            let receipt: Value = serde_json::from_str(&fixture(kind, receipt)).unwrap();
            assert_eq!(receipt["origin"], "stub-model");
            assert_eq!(receipt["first_provider_session"], MASKED_ID);
            assert_eq!(receipt["resumed_provider_session"], MASKED_ID);
            assert_eq!(receipt["distinct_pane_session"], true);
            assert_eq!(receipt["before_replaying_prompt"], true);
            assert_eq!(receipt["earlier_prompt"], earlier_prompt);
            assert_eq!(receipt["earlier_reply"], earlier_reply);
        }

        let recorded_screen = fixture(kind, screen);
        let work = common::unique_dir("recorded-resume");
        let argv = manifest.resume_argv(kind, MASKED_ID).unwrap();
        call(
            &runtime,
            "settings.set",
            json!({"key":"agents.command_path","value":work}),
        );
        fs::write(work.join("screen"), recorded_screen).unwrap();
        let program = work.join(&argv[0]);
        common::write_program(
            &program,
            r#"#!/bin/sh
case "$1" in --help|--version|-V|-v|-h) exit 0 ;; esac
printf '%s\n' "$@" > argv
while [ ! -f draw ]; do sleep 0.04; done
printf '\033[2J\033[H'
cat screen
exec sleep 30
"#,
        );
        let started = call(
            &runtime,
            "agent.start",
            json!({"name":kind,"kind":kind,"placement":"tab","resume":MASKED_ID,"cwd":work}),
        );
        assert!(started["pane"].is_string(), "{kind}: {started}");
        call(
            &runtime,
            "session.resize",
            json!({"session":started["session"],"cols":120,"rows":45}),
        );
        fs::write(work.join("draw"), []).unwrap();
        let text = until(kind, || {
            let text = pane_text(&runtime, kind);
            (text.contains(earlier_prompt) && text.contains(earlier_reply)).then_some(text)
        });
        assert!(
            text.find(earlier_prompt).unwrap() < text.rfind(earlier_reply).unwrap(),
            "{kind}: {text}"
        );
        let view = call(&runtime, "agent.get", json!({"agent":kind}));
        assert_eq!(view["provider_session"], MASKED_ID, "{kind}: {view}");
        let actual = fs::read_to_string(work.join("argv")).unwrap();
        let actual: Vec<_> = actual.lines().collect();
        assert_eq!(actual, argv[1..], "{kind}: resume argv");
        call(
            &runtime,
            "agent.close",
            json!({"agent":kind,"confirm":true}),
        );
        common::remove_own(work).unwrap();
    }
}

pub(super) const APPROVAL: (&str, &str) = ("pi", "pi-approve-enter.json");

#[test]
fn recorded_menu_approval_sends_enter() {
    let (kind, evidence) = APPROVAL;
    let receipt: Value = serde_json::from_str(&fixture(kind, evidence)).unwrap();
    assert_eq!(receipt["origin"], "stub-model");
    assert_eq!(receipt["route"], "agent.answer");
    assert_eq!(receipt["answer"]["choice"], "approve");
    assert_eq!(receipt["answer"]["keys"], json!(["Enter"]));
    assert_eq!(receipt["completed"], true);
    assert_eq!(receipt["marker_contents"], "sudo");
    let before = fixture(kind, "pi-approve-before.txt");
    assert!(before.contains("→ Yes"));
    let after = fixture(kind, "pi-approve-after.txt");
    assert!(after.contains("C14 approved command completed."));
    assert!(!after.contains("Allow?"));

    let work = common::unique_dir("recorded-pi-approval");
    fs::write(work.join("before"), before).unwrap();
    fs::write(work.join("after"), after).unwrap();
    let script = r#"stty -echo -icanon -icrnl min 1 time 0
while [ ! -f draw ]; do sleep 0.04; done
printf '\033[?25l\033[2J\033[H'
cat before
key=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d '[:space:]')
printf '%s' "$key" > key
if [ "$key" = '0d' ]; then
    printf '\033[2J\033[H'
    cat after
fi
exec sleep 30
"#;
    let runtime = Runtime::new();
    let started = call(
        &runtime,
        "agent.start",
        json!({"name":kind,"kind":kind,"cwd":work,"argv":["/bin/sh","-c",script]}),
    );
    call(
        &runtime,
        "session.resize",
        json!({"session":started["session"],"cols":receipt["cols"],"rows":40}),
    );
    fs::write(work.join("draw"), []).unwrap();
    let blocked = until("recorded Pi approval", || {
        let blocked = call(&runtime, "agent.blocked", json!({"agent":kind}));
        (blocked["fingerprint"].is_string() && blocked["can_approve"] == true).then_some(blocked)
    });
    assert_eq!(blocked["rule"]["id"], receipt["before"]["rule"]["id"]);
    let answered = call(
        &runtime,
        "agent.answer",
        json!({"agent":kind,"choice":"approve","fingerprint":blocked["fingerprint"],"digest":blocked["prompt_digest"]}),
    );
    assert_eq!(answered["keys"], receipt["answer"]["keys"]);
    until("recorded reply after Enter", || {
        pane_text(&runtime, kind)
            .contains("C14 approved command completed.")
            .then_some(())
    });
    assert_eq!(fs::read_to_string(work.join("key")).unwrap().trim(), "0d");
    call(
        &runtime,
        "agent.close",
        json!({"agent":kind,"confirm":true}),
    );
    common::remove_own(work).unwrap();
}
