//! Agent auto-detection asks the kernel about each session's foreground process; it never forks
//! `ps` (#150: the supervisor did, every second, in the daemon and in every window).

use std::time::{Duration, Instant};

use serde_json::json;

use super::Runtime;
use crate::sync::LockExt;

fn sweep(rt: &Runtime) {
    *rt.last_auto_detect.locked() = Instant::now() - Duration::from_secs(60);
    rt.sweep_auto_detect();
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..80 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("{what}");
}

#[test]
fn a_foreground_process_with_an_agent_name_is_detected_and_dropped_when_it_ends() {
    let rt = Runtime::new();
    // `sleep` stands in for an agent program: the kind's process names are data.
    rt.x_inner(|i| {
        i.manifest
            .active
            .manifest
            .kinds
            .get_mut("claude")
            .expect("claude kind")
            .process_names
            .push("sleep".into());
    });
    let sid = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sleep", "30"], "cols": 80, "rows": 24}),
        )
        .expect("session")["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the running program is observed as an agent", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&sid)
    });
    rt.call("session.close", json!({"session": sid})).ok();
    wait_until("the record goes with the process", || {
        sweep(&rt);
        rt.observed_agents.locked().is_empty()
    });
    let _ = rt.shutdown(Duration::from_secs(5));
}
