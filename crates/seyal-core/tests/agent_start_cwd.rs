//! `agent.start` honours `cwd` on every placement, including the headless one (no pane), and
//! `dir` is the split direction, never a folder.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

/// Starts `pwd -P > out` in the agent's directory and returns what it printed.
fn started_in(rt: &Arc<Runtime>, name: &str, extra: Value, cwd: &Path) -> PathBuf {
    let out = cwd.parent().unwrap().join(format!("{name}.pwd"));
    let script = format!("pwd -P > '{}'; sleep 30", out.display());
    let mut p = json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", script],
        "cwd": cwd.display().to_string()});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    let r = rt.call("agent.start", p).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let got = loop {
        if let Ok(t) = std::fs::read_to_string(&out)
            && !t.is_empty()
        {
            break t;
        }
        assert!(Instant::now() < end, "the agent never ran: {r}");
        thread::sleep(Duration::from_millis(40));
    };
    let _ = rt.call("agent.close", json!({"agent": name, "confirm": true}));
    PathBuf::from(got.trim())
}

#[test]
fn the_requested_cwd_is_where_the_agent_starts_with_and_without_a_pane() {
    let rt = Runtime::new();
    let base = common::unique_dir("agent-start-cwd");
    let want = base.join("work");
    std::fs::create_dir_all(&want).unwrap();
    let want = want.canonicalize().unwrap();
    // No placement asked and no pane: the headless path (the daemon's own directory by default).
    let headless = started_in(&rt, "headless", json!({}), &want);
    assert_eq!(headless, want, "headless start ignored cwd");
    let intab = started_in(&rt, "intab", json!({"placement": "tab"}), &want);
    assert_eq!(intab, want, "tab start ignored cwd");
    let _ = common::remove_own(&base);
}

#[test]
fn a_path_in_dir_is_refused_because_dir_is_the_split_direction() {
    let rt = Runtime::new();
    let e = rt
        .call(
            "agent.start",
            json!({"name": "wrongdir", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"],
                "dir": "/tmp"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert!(e.message.contains("cwd"), "{}", e.message);
    let e = rt
        .call(
            "agent.start",
            json!({"name": "badcwd", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"],
                "cwd": "/no/such/dir"}),
        )
        .unwrap_err();
    assert_eq!(
        e.code, "invalid_params",
        "a bad cwd is refused on the headless path too"
    );
}
