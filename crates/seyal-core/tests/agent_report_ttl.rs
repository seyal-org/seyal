//! `agent.report_ttl_secs`: how long an agent's own report keeps deciding its state.
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &std::sync::Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn the_report_lifetime_follows_the_setting() {
    assert!(
        std::env::var_os("SEYAL_AGENT_REPORT_TTL_SECS").is_none(),
        "run without the test override"
    );
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "rep", "kind": "fake", "argv": ["/bin/sh", "-c", "exec cat"]}),
    );
    ok(
        &r,
        "agent.report",
        json!({"agent": "rep", "state": "working", "seq": 1}),
    );
    let ttl = |r: &std::sync::Arc<Runtime>| {
        ok(r, "agent.get", json!({"agent": "rep"}))["report"]["ttl_secs"].clone()
    };
    assert_eq!(ttl(&r), json!(120), "the default");
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.report_ttl_secs", "value": 300}),
    );
    assert_eq!(ttl(&r), json!(300));
    let _ = r.call("agent.close", json!({"agent": "rep"}));
}
