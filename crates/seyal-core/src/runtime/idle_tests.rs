//! Agent auto-detection asks the kernel about each session's foreground process; it never forks
//! `ps` (#150: the supervisor did, every second, in the daemon and in every window).

use std::time::{Duration, Instant};

use serde_json::json;

use super::Runtime;
use crate::agents::discover::COMM_READS;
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
fn an_agent_started_through_a_link_is_detected_by_its_link_name_and_dropped_with_its_session() {
    let rt = Runtime::new();
    // The agent is started through a link, the way installers lay out their launchers: the real
    // file is called `sleep`, the name it is run under is `claude`.
    let dir = crate::test_support::unique_dir("autodetect-link");
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("claude");
    std::os::unix::fs::symlink("/bin/sleep", &link).unwrap();
    let sid = rt
        .call(
            "session.create",
            json!({"argv": [link.to_str().unwrap(), "30"], "cols": 80, "rows": 24}),
        )
        .expect("session")["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the running program is observed as an agent", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&sid)
    });
    // The same foreground program on the next sweeps costs no more forks.
    let reads = COMM_READS.with(|n| n.get());
    for _ in 0..3 {
        sweep(&rt);
    }
    assert_eq!(
        COMM_READS.with(|n| n.get()),
        reads,
        "an unchanged foreground program is not looked up again"
    );
    rt.call("session.close", json!({"session": sid})).ok();
    wait_until("the record goes with the process", || {
        sweep(&rt);
        rt.observed_agents.locked().is_empty()
    });
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}
