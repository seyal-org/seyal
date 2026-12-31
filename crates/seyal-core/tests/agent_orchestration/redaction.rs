//! Current privacy patterns apply when task data is read or forwarded later.
use super::*;

#[test]
fn current_privacy_patterns_scrub_retained_results_and_forwarded_context() {
    let runtime = Runtime::new();
    worker(&runtime, "redact-lead", "echo \"got: $l\"");
    // Without the terminal's echo: under load it lands in the middle of the replies read below.
    let token = worker(&runtime, "redact-child", "stty -echo; echo \"got: $l\"");
    let task = ok(
        &runtime,
        "agent.handover",
        json!({"from":"redact-lead","to":"redact-child","task":"report one value","access":"read"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_owned();
    until("handover delivered", || {
        (ok(&runtime, "agent.handovers", json!({"task":task}))["delivery"] == "delivered")
            .then_some(())
    });
    until("child idle", || {
        (ok(&runtime, "agent.get", json!({"agent":"redact-child"}))["state"] == "idle")
            .then_some(())
    });
    let secret = "late-added-result-secret";
    ok(
        &runtime,
        "agent.result",
        json!({"task":task,"token":token,"result":secret}),
    );
    let settled = ok(
        &runtime,
        "agent.await",
        json!({"tasks":[task],"timeout_ms":5000}),
    );
    assert_eq!(settled["done"][0]["status"], "done", "{settled}");

    ok(&runtime, "privacy.config", json!({"redact":[secret]}));
    let awaited = ok(
        &runtime,
        "agent.await",
        json!({"tasks":[task],"timeout_ms":1}),
    );
    let result = awaited["done"][0]["result"]["text"].as_str().unwrap();
    assert!(!result.contains(secret), "{awaited}");
    assert!(result.contains("***"), "{awaited}");
    let listed = ok(&runtime, "agent.handovers", json!({"task":task}));
    let result = listed["result"]["text"].as_str().unwrap();
    assert!(!result.contains(secret), "{listed}");
    assert!(result.contains("***"), "{listed}");

    let follow = ok(
        &runtime,
        "agent.task",
        json!({"from":"redact-lead","to":"redact-child","task":"use the earlier result",
            "access":"read","context":{"results":[task]}}),
    );
    let follow_id = follow["task"].as_str().unwrap();
    until("redacted context delivery", || {
        let text = screen(&runtime, "redact-child");
        (text.contains(&format!("got: Task {follow_id}")) && text.contains("***")).then_some(())
    });
    let text = screen(&runtime, "redact-child");
    assert!(
        !text.contains(secret),
        "the later worker prompt leaked a cached result: {text}"
    );
}
