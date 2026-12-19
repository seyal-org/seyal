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
    // The agent is first seen between the fork and the exec of the new session, while the
    // foreground process still runs the host's own executable under the link's name. The exec
    // that follows legitimately changes the program and costs one more lookup, so the baseline is
    // taken once the cache holds the executable the link points to.
    let program = std::fs::canonicalize("/bin/sleep")
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    wait_until("the program the link points to is the one observed", || {
        sweep(&rt);
        rt.detect_names
            .locked()
            .get(&sid)
            .is_some_and(|(_, exe, _)| *exe == program)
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

#[test]
fn an_agent_started_on_a_known_program_is_not_detected_a_second_time() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("autodetect-dup");
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("claude");
    std::os::unix::fs::symlink("/bin/sleep", &link).unwrap();
    rt.call(
        "agent.start",
        json!({"name": "helper", "kind": "custom", "argv": [link.to_str().unwrap(), "30"]}),
    )
    .expect("agent");
    // Long enough for the program to exec under its known name and be seen from the foreground.
    for _ in 0..15 {
        sweep(&rt);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        rt.observed_agents.locked().is_empty(),
        "the registered agent is the only record for its pane"
    );
    let names: Vec<String> = rt.agents.locked().keys().cloned().collect();
    assert_eq!(names, ["helper"]);
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}
