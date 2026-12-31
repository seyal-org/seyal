//! Draws a recorded approval in a real PTY and captures the bytes passed to its child.

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::{
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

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
        assert!(Instant::now() < deadline, "timed out: {label}");
        thread::sleep(Duration::from_millis(30));
    }
}

pub fn replay(
    runtime: &Arc<Runtime>,
    kind: &str,
    label: &str,
    cols: u16,
    drawing: &str,
    choice: &str,
    keys: &[String],
) {
    let dir = crate::common::unique_dir("approval-replay");
    fs::write(dir.join("picture"), drawing).unwrap();
    let agent = "approval-replay";
    let script = r#"stty -echo -icanon -icrnl min 1 time 0
while [ ! -f draw ]; do sleep 0.04; done
printf '\033[?25l'
cat picture
dd bs=1 count=1 of=key-bytes 2>/dev/null
stty min 0 time 1
dd bs=64 count=1 2>/dev/null >> key-bytes
: > key-read
exec sleep 30"#;
    let started = call(
        runtime,
        "agent.start",
        json!({"kind":kind,"name":agent,"cwd":dir,"argv":["/bin/sh","-c",script]}),
    );
    call(
        runtime,
        "session.resize",
        json!({"session":started["session"],"cols":cols,"rows":40}),
    );
    fs::write(dir.join("draw"), []).unwrap();

    let (view, blocked) = until(label, || {
        let view = call(runtime, "agent.get", json!({"agent":agent}));
        let blocked = call(runtime, "agent.blocked", json!({"agent":agent}));
        (view["state"] == "blocked" && blocked["fingerprint"].is_string())
            .then_some((view, blocked))
    });
    assert_eq!(view["lifecycle_state"], "blocked", "{label}: {view}");
    assert_eq!(view["wait"]["kind"], "approval", "{label}: {view}");
    assert_eq!(view["detection"]["rule"], blocked["rule"]["id"], "{label}");
    assert_eq!(blocked["blocked"], true, "{label}: {blocked}");
    let capability = if choice == "approve" {
        "can_approve"
    } else {
        "can_deny"
    };
    assert_eq!(blocked[capability], !keys.is_empty(), "{label}: {blocked}");
    let result = runtime.call(
        "agent.answer",
        json!({"agent":agent,"choice":choice,"fingerprint":blocked["fingerprint"],"digest":blocked["prompt_digest"]}),
    );
    let capture = dir.join("key-bytes");
    if keys.is_empty() {
        assert_eq!(result.unwrap_err().code, "no_keys", "{label}/{choice}");
        assert!(
            fs::read(&capture).unwrap_or_default().is_empty(),
            "{label}/{choice}"
        );
    } else {
        assert_eq!(result.unwrap()["keys"], json!(keys), "{label}/{choice}");
        let expected = match keys {
            [key] if key == "Enter" => b'\r',
            [key] if key == "Escape" => 0x1b,
            _ => panic!("{label}: replay must declare the expected bytes for {keys:?}"),
        };
        until(label, || dir.join("key-read").is_file().then_some(()));
        assert_eq!(fs::read(capture).unwrap(), [expected], "{label}/{choice}");
    }
    call(
        runtime,
        "agent.close",
        json!({"agent":agent,"confirm":true}),
    );
    crate::common::remove_own(dir).unwrap();
}
