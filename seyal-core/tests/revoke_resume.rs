//! F09 residual: revoking a grant closes the program it started with `session.resume` in a
//! restored pane (the program replaces the pane's process in place).
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::runtime::Runtime;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "srr{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d
}

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn text(rt: &Arc<Runtime>, session: &str) -> String {
    rt.call("session.read", json!({"session": session}))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

fn one_tab(rt: &Arc<Runtime>, argv: &[&str]) -> String {
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let t = rt
        .call("tab.create", json!({"workspace": ws, "argv": argv}))
        .unwrap();
    let pane = t["pane"].as_str().unwrap().to_string();
    let layout = rt.call("layout.get", json!({})).unwrap();
    layout["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == pane.as_str())
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn revoking_a_grant_closes_the_program_it_resumed_in_a_restored_pane() {
    use seyal_core::access::{self, Caller};
    let dir = tmp("resume-revoke");
    let state = dir.join("layout.json");
    let session;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        session = one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    }
    let rt = Runtime::with_state(Some(state));
    rt.cold_restore();
    let t = rt
        .call(
            "token.issue",
            json!({"label": "w", "kind": "agent", "subject": "w", "scopes": ["read", "task", "control"], "ttl_secs": 600}),
        )
        .unwrap();
    let mut c = Caller::full();
    c.scopes = vec!["read".into(), "task".into(), "control".into()];
    c.token = Some(t["token_id"].as_str().unwrap().to_string());
    access::with_caller(Some(c), || {
        rt.call(
            "session.resume",
            json!({"session": session, "argv": ["/bin/sh", "-c", "echo resumed-by-grant; sleep 60"]}),
        )
    })
    .unwrap();
    wait_for("resumed run", 10, || {
        text(&rt, &session).contains("resumed-by-grant")
    });
    let out = rt
        .call("token.revoke", json!({"token_id": t["token_id"]}))
        .unwrap();
    assert_eq!(out["stopped"]["sessions_closed"], json!([session]), "{out}");
    assert!(
        rt.session(&session).is_none(),
        "the resumed program still runs"
    );
}
