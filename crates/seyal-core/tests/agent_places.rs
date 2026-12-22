//! Where an agent works: its fixed home and the repositories its process entered.
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::process::Command;
use std::time::{Duration, Instant};

fn repo(name: &str) -> std::path::PathBuf {
    let dir = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("seyal-places-{name}-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-q", "-b", "work"])
        .status()
        .unwrap();
    assert!(status.success());
    dir
}

fn until(rt: &std::sync::Arc<Runtime>, ready: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        rt.call("panel.state", json!({})).unwrap();
        let view = rt.call("agent.get", json!({"agent": "mover"})).unwrap();
        if ready(&view) || Instant::now() > deadline {
            return view;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn an_agent_keeps_its_home_and_lists_the_repositories_it_entered() {
    let (home, away) = (repo("home"), repo("away"));
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let script = format!("sleep 1; cd '{}'; sleep 320", away.display());
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":"mover","workspace":ws,"cwd":home,"argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
    // The reading that first sees the agent's folder already carries it.
    let first = rt.call("panel.state", json!({})).unwrap();
    assert_eq!(
        first["activity"]["agents"][0]["repos"],
        json!([home.display().to_string()]),
        "{first}"
    );
    let away_text = away.display().to_string();
    let view = until(&rt, |v| {
        v["repos"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| *x == away_text))
    });
    assert_eq!(view["home"]["path"], home.display().to_string(), "{view}");
    assert_eq!(
        view["repos"],
        json!([home.display().to_string(), away_text]),
        "the home repository first, then the one entered: {view}"
    );
    // The same lists reach the activity view the sidebar reads.
    let activity = rt
        .call("activity.state", json!({"processes": false}))
        .unwrap();
    assert_eq!(activity["agents"][0]["home"]["path"], view["home"]["path"]);
    assert_eq!(activity["agents"][0]["repos"], view["repos"]);
    let _ = common::remove_own(&home);
    let _ = common::remove_own(&away);
}
