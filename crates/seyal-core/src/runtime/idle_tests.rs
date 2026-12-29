//! Agent auto-detection asks the kernel about each session's foreground process; it never forks
//! `ps` (#150: the supervisor did, every second, in the daemon and in every window).

use std::time::{Duration, Instant};

use rustix::process::Signal;
use serde_json::json;

use super::Runtime;
use crate::agents::discover::COMM_READS;
use crate::sync::LockExt;

pub(crate) type AgentStartAfterPlace = std::sync::Arc<dyn Fn(&str) + Send + Sync>;
pub(crate) type AgentDetectAfterInsert = std::sync::Arc<dyn Fn(&str, &str) + Send + Sync>;

fn sweep(rt: &Runtime) {
    *rt.last_auto_detect.locked() = Instant::now() - Duration::from_secs(60);
    rt.sweep_auto_detect();
}

#[test]
fn a_tentative_adoption_does_not_run_supervisor_passes_before_commit() {
    let dir = crate::test_support::unique_dir("adoption-supervisor-gate");
    std::fs::create_dir_all(&dir).unwrap();
    let rt = Runtime::try_with_state_for_adoption(Some(dir.join("layout.json"))).unwrap();
    rt.supervisor_tick(1);
    assert!(rt.supervisor_ran.locked().is_empty());
    rt.finish_adoption_startup();
    rt.supervisor_tick(1);
    assert!(!rt.supervisor_ran.locked().is_empty());
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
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

/// The program the launcher link points to and its arguments. `sleep` where it is a program of its
/// own; a shell where it is only one applet of a multicall binary (a Rust coreutils), because that
/// binary refuses to run under the link's name. The shell keeps a `sleep` child in front of the
/// terminal for 30 seconds and stays the foreground program itself.
fn link_target() -> (std::path::PathBuf, Vec<&'static str>) {
    static OWN_PROGRAM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let sleep = std::path::Path::new("/bin/sleep");
    // Asked by running it: its path (`/usr/lib/cargo/bin/coreutils/sleep`) does not say.
    let own_program = *OWN_PROGRAM.get_or_init(|| {
        let dir = crate::test_support::unique_dir("autodetect-probe");
        let probe = dir.join("claude");
        let ran = std::fs::create_dir_all(&dir).is_ok()
            && std::os::unix::fs::symlink(sleep, &probe).is_ok()
            && std::process::Command::new(&probe)
                .arg("0")
                .output()
                .is_ok_and(|out| out.status.success());
        let _ = crate::test_support::remove_own(&dir);
        ran
    });
    if own_program {
        (sleep.to_path_buf(), vec!["30"])
    } else {
        ("/bin/sh".into(), vec!["-c", "sleep 30; :"])
    }
}

/// A launcher link the shipped manifest knows by name, the way installers lay out their launchers.
fn known_program_link(dir: &std::path::Path) -> std::path::PathBuf {
    named_program_link(dir, "claude")
}

fn named_program_link(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let link = dir.join(name);
    std::os::unix::fs::symlink(link_target().0, &link).unwrap();
    link
}

fn known_program_argv(link: &std::path::Path) -> serde_json::Value {
    program_argv(link)
}

fn program_argv(link: &std::path::Path) -> serde_json::Value {
    let mut argv = vec![link.to_str().unwrap()];
    argv.extend(link_target().1);
    json!(argv)
}

#[test]
fn an_agent_started_through_a_link_is_detected_by_its_link_name_and_dropped_with_its_session() {
    let rt = Runtime::new();
    // The agent is started through a link, the way installers lay out their launchers: the real
    // file has another name, the name it is run under is `zeta`.
    let dir = crate::test_support::unique_dir("autodetect-link");
    std::fs::create_dir_all(&dir).unwrap();
    let link = named_program_link(&dir, "zeta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {
            "command": [link.to_string_lossy()],
            "process_names": ["zeta"],
        }}}).to_string()}),
    )
    .expect("load the synthetic detection kind");
    let sid = rt
        .call(
            "session.create",
            json!({"argv": program_argv(&link), "cols": 80, "rows": 24}),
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
    let program = std::fs::canonicalize(link_target().0)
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
fn a_detected_agent_that_exits_leaves_no_mail_for_the_next_one_of_its_name() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("autodetect-mail");
    std::fs::create_dir_all(&dir).unwrap();
    let link = named_program_link(&dir, "zeta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {
            "command": [link.to_string_lossy()],
            "process_names": ["zeta"],
        }}}).to_string()}),
    )
    .expect("load the synthetic detection kind");
    // macOS sh needs interactive job control to take the terminal back from a stopped job.
    // A second foreground job keeps the shell alive and lets it reap the first job when killed.
    let mut argv = vec![
        "/usr/bin/env",
        "ENV=/dev/null",
        "/bin/sh",
        "-ic",
        "\"$0\" \"$@\"; sleep 30; :",
    ];
    argv.push(link.to_str().unwrap());
    argv.extend(link_target().1);
    let sid = rt
        .call(
            "session.create",
            json!({"argv": argv, "cols": 80, "rows": 24}),
        )
        .expect("session")["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the program is observed as an agent", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&sid)
    });
    let name = rt.observed_agents.locked()[&sid].clone();
    rt.call(
        "agent.mail_send",
        json!({"to": name, "body": "for the first"}),
    )
    .expect("mail");
    let projection = rt
        .call("agent.get", json!({"agent": name}))
        .expect("agent.get");
    assert_eq!(projection["mail"]["unread_count"], 1);
    assert_eq!(projection["mail"]["unwoken_count"], 1);
    assert_eq!(projection["mail"]["last_unwoken_reason"], "hook_event_only");
    assert!(projection["mail"].get("body").is_none());
    let listed = rt.call("agent.list", json!({})).expect("agent.list");
    let listed_mail = listed
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["agent"] == name))
        .expect("recipient remains in agent.list");
    assert_eq!(listed_mail["mail"], projection["mail"]);
    let (shell, foreground) = rt.get(&sid).unwrap().pids();
    let shell = i32::try_from(shell.expect("shell PID")).expect("valid shell PID");
    let program = foreground.expect("foreground job");
    assert_ne!(program, shell, "agent runs in its own foreground group");

    // The live, suspended group moves out of the foreground and keeps its record and mail.
    crate::platform::sys::signal_group(program, Signal::STOP).expect("suspend the agent job");
    wait_until("the suspended agent gives up the foreground", || {
        rt.get(&sid)
            .unwrap()
            .pids()
            .1
            .is_some_and(|fg| fg != program)
    });
    for _ in 0..3 {
        sweep(&rt);
    }
    let kept = rt
        .call("agent.mail_read", json!({"agent": name}))
        .expect("the suspended agent is still there");
    assert!(
        kept.to_string().contains("for the first"),
        "a suspended agent keeps its mail: {kept}"
    );
    let id = kept["messages"][0]["id"].clone();
    rt.call("agent.mail_ack", json!({"agent": name, "ids": [id]}))
        .expect("acknowledge the exact mail");
    let acknowledged = rt
        .call("agent.get", json!({"agent": name}))
        .expect("agent.get");
    assert_eq!(acknowledged["mail"]["unread_count"], 0);
    assert_eq!(acknowledged["mail"]["unwoken_count"], 0);
    crate::platform::sys::signal_group(program, Signal::KILL).expect("end the agent job");
    wait_until("the record goes with the program", || {
        sweep(&rt);
        !rt.agents.locked().contains_key(&name)
    });
    assert!(rt.get(&sid).is_ok(), "the session outlives the program");
    rt.call(
        "agent.start",
        json!({"name": name, "kind": "custom", "argv": ["/bin/sleep", "30"]}),
    )
    .expect("a later agent of the same name");
    let mail = rt
        .call("agent.mail_read", json!({"agent": name}))
        .expect("mail_read");
    assert!(
        !mail.to_string().contains("for the first"),
        "the later agent inherited the mailbox: {mail}"
    );
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_changed_recognized_foreground_keeps_ambiguous_approval_until_teardown() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "agents.detect_interval_ms", "value": 60_000}),
    )
    .expect("slow background detection for a manually swept session");
    let dir = crate::test_support::unique_dir("autodetect-foreground-replacement");
    std::fs::create_dir_all(&dir).unwrap();
    let first = named_program_link(&dir, "zeta");
    let second = named_program_link(&dir, "eta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {
            "zeta": {"command": [first.to_string_lossy()], "process_names": ["zeta"]},
            "eta": {"command": [second.to_string_lossy()], "process_names": ["eta"]},
        }}).to_string()}),
    )
    .expect("load two synthetic detection kinds");
    let mut argv = vec![
        "/usr/bin/env".to_owned(),
        "ENV=/dev/null".to_owned(),
        format!("ETA={}", second.display()),
        "/bin/sh".to_owned(),
        "-ic".to_owned(),
        "\"$0\" \"$@\"; \"$ETA\" \"$@\"; sleep 30; :".to_owned(),
        first.to_string_lossy().into_owned(),
    ];
    argv.extend(link_target().1.into_iter().map(str::to_owned));
    let pane = rt.call("pane.new", json!({"argv": argv})).expect("pane");
    let sid = pane["session"].as_str().unwrap().to_owned();
    let pane_id = pane["pane"].as_str().unwrap().to_owned();
    wait_until("the first program is observed", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&sid)
    });
    let old_name = rt.observed_agents.locked()[&sid].clone();
    assert!(old_name.starts_with("zeta-"), "{old_name}");
    let old_pid = i32::from_str_radix(old_name.rsplit_once('-').unwrap().1, 16).unwrap();
    crate::platform::sys::signal_group(old_pid, Signal::STOP).expect("suspend the first program");
    let manifest = rt.x_inner(|inner| inner.manifest.active.clone());
    wait_until("the next program is a recognized eta foreground", || {
        let Some(fg) = rt.get(&sid).ok().and_then(|session| session.pids().1) else {
            return false;
        };
        if fg == old_pid {
            return false;
        }
        let Some(comm) = rt.foreground_name(&sid, fg) else {
            return false;
        };
        crate::agents::identify::kind_of(
            &manifest.manifest,
            &comm,
            || crate::agents::discover::process_args(fg),
            None,
        )
        .is_some_and(|identified| identified.kind == "eta")
    });

    sweep(&rt);
    assert_eq!(rt.observed_agents.locked().get(&sid), Some(&old_name));
    assert!(
        rt.agents.locked().contains_key(&old_name),
        "the suspended observed process still owns its identity"
    );
    let ambiguous = rt
        .call(
            "pane.report",
            json!({"pane": pane_id, "state": "blocked", "wait": {"kind": "approval"}}),
        )
        .expect("approval from a changed foreground is held as ambiguous");
    assert_eq!(ambiguous["applied"], false);
    assert!(
        rt.agents.locked()[&old_name]
            .approval_guard
            .is_some_and(|guard| guard.ambiguous)
    );
    let no_clear = rt
        .call("pane.report", json!({"pane": pane_id, "state": "working"}))
        .expect("ordinary replacement report remains untrusted");
    assert_eq!(no_clear["applied"], false);
    assert!(
        rt.agents.locked()[&old_name]
            .approval_guard
            .is_some_and(|guard| guard.ambiguous)
    );
    crate::platform::sys::signal_group(old_pid, Signal::KILL).expect("end the suspended program");
    wait_until("the suspended process is gone", || {
        !crate::platform::sys::exists(old_pid)
    });

    sweep(&rt);
    assert!(
        rt.agents.locked()[&old_name]
            .approval_guard
            .is_some_and(|guard| guard.ambiguous)
    );
    assert_eq!(rt.observed_agents.locked().get(&sid), Some(&old_name));
    // The ambiguity remains sticky while the pane is alive, even after the old PID exits.
    // The exact-pane fixture below covers explicit teardown of this retained state.
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_live_observed_process_keeps_its_identity_when_the_manifest_reclassifies_it() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("autodetect-live-reclassification");
    std::fs::create_dir_all(&dir).unwrap();
    let link = named_program_link(&dir, "zeta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {
            "command": [link.to_string_lossy()], "process_names": ["zeta"]
        }}}).to_string()}),
    )
    .expect("load the first synthetic kind");
    let sid = rt
        .call(
            "session.create",
            json!({"argv": program_argv(&link), "cols": 80, "rows": 24}),
        )
        .expect("session")["session"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_until("the zeta process is observed", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&sid)
    });
    let old_name = rt.observed_agents.locked()[&sid].clone();
    let live_pid = old_name.rsplit_once('-').unwrap().1;
    let live_pid = i32::from_str_radix(live_pid, 16).unwrap();
    assert!(crate::platform::sys::exists(live_pid));

    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"eta": {
            "command": [link.to_string_lossy()], "process_names": ["zeta"]
        }}}).to_string()}),
    )
    .expect("reclassify the same live process under the updated profile");
    sweep(&rt);
    assert_eq!(rt.observed_agents.locked().get(&sid), Some(&old_name));
    let records = rt
        .agents
        .locked()
        .values()
        .filter(|agent| agent.session == sid)
        .map(|agent| agent.name.clone())
        .collect::<Vec<_>>();
    assert_eq!(records, [old_name], "a live process keeps its authority");
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn an_observed_process_exit_keeps_its_guard_and_rejects_reports_from_the_replacement() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("autodetect-hook-approval");
    std::fs::create_dir_all(&dir).unwrap();
    let link = named_program_link(&dir, "zeta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {
            "command": [link.to_string_lossy()], "process_names": ["zeta"]
        }}}).to_string()}),
    )
    .expect("load the synthetic detection kind");
    let mut argv = vec![
        "/usr/bin/env".to_owned(),
        "ENV=/dev/null".to_owned(),
        "/bin/sh".to_owned(),
        "-ic".to_owned(),
        "\"$0\" \"$@\"; sleep 30; :".to_owned(),
        link.to_string_lossy().into_owned(),
    ];
    argv.extend(link_target().1.into_iter().map(str::to_owned));
    let pane = rt
        .call("pane.new", json!({"argv": argv}))
        .expect("create a pane with a live synthetic program");
    let sid = pane["session"].as_str().unwrap().to_owned();
    let pane_id = pane["pane"].as_str().unwrap().to_owned();
    wait_until("the zeta process is observed", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&sid)
    });
    let observed_name = rt.observed_agents.locked()[&sid].clone();
    let observed_pid = i32::from_str_radix(observed_name.rsplit_once('-').unwrap().1, 16).unwrap();
    let accepted = rt
        .call(
            "pane.report",
            json!({"pane": pane_id, "state": "working", "seq": 9}),
        )
        .expect("the discovered process can report its own working state");
    assert_eq!(accepted["applied"], true);
    assert!(rt.agents.locked()[&observed_name].approval_guard.is_none());
    crate::platform::sys::signal_group(observed_pid, Signal::KILL).expect("end the agent process");
    wait_until("the shell remains after the agent process exits", || {
        rt.get(&sid)
            .ok()
            .is_some_and(|session| session.pids().1 != Some(observed_pid))
            && !crate::platform::sys::exists(observed_pid)
    });
    let stale = rt
        .call(
            "pane.report",
            json!({
                "pane": pane_id,
                "state": "blocked",
                "wait": {"kind": "approval"},
                "submission": {"session": sid, "generation": 1}
            }),
        )
        .expect("a stale submission cannot create an ambiguous veto");
    assert_eq!(stale["reason"], "stale submission");
    assert!(rt.agents.locked()[&observed_name].approval_guard.is_none());
    let rejected = rt
        .call(
            "pane.report",
            json!({
                "pane": pane_id,
                "state": "blocked",
                "seq": 1,
                "wait": {"kind": "approval"}
            }),
        )
        .expect("a scoped replacement approval only installs an ambiguous veto");
    assert_eq!(rejected["applied"], false);
    assert_eq!(rejected["reason"], "discovered foreground changed");
    {
        let agents = rt.agents.locked();
        let observed = &agents[&observed_name];
        let guard = observed
            .approval_guard
            .expect("ambiguous approval is retained");
        assert!(guard.ambiguous);
        let prior_report = observed.report.as_ref().unwrap();
        assert_eq!(prior_report.seq, 9);
        assert_eq!(prior_report.state, crate::agent::State::Working);
        assert!(observed.provider_session.is_none());
        assert_eq!(observed.submission_generation, 0);
    }
    let marker = "replacement-foreground-marker";
    rt.get(&sid)
        .unwrap()
        .write_raw(format!("{marker}\n").into_bytes());
    wait_until("replacement foreground text is visible in the PTY", || {
        rt.get(&sid).ok().is_some_and(|session| {
            crate::runtime::screen_text(&session.snapshot().screen).contains(marker)
        })
    });

    sweep(&rt);
    assert_eq!(rt.observed_agents.locked().get(&sid), Some(&observed_name));
    assert!(
        rt.agents.locked()[&observed_name]
            .approval_guard
            .is_some_and(|guard| guard.ambiguous)
    );
    let ordinary = rt
        .call("pane.report", json!({"pane": pane_id, "state": "idle"}))
        .expect("a later report from the mismatched foreground stays rejected");
    assert_eq!(ordinary["applied"], false);
    assert!(
        rt.agents.locked()[&observed_name]
            .approval_guard
            .is_some_and(|guard| guard.ambiguous)
    );
    let readiness = rt
        .call("agent.get", json!({"agent": observed_name}))
        .expect("the observed record stays visible as unknown");
    assert_eq!(readiness["state"], "unknown");
    assert_eq!(readiness["approval_pending"], true);
    assert_eq!(readiness["text"], "");
    assert_eq!(readiness["text_withheld"], "foreground_changed");
    assert!(!readiness["text"].as_str().unwrap().contains(marker));
    assert_eq!(readiness["process"]["exited"], false);
    assert!(
        rt.call("agent.list", json!({}))
            .expect("the unknown observed record remains listed")
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["agent"] == observed_name)
    );
    let managed = rt
        .call(
            "agent.prompt",
            json!({"agent": observed_name, "text": "must remain queued"}),
        )
        .unwrap_err();
    assert_eq!(managed.code, "foreground_changed");
    rt.call("pane.terminate", json!({"pane": pane_id, "confirm": true}))
        .expect("manual pane teardown remains available");
    assert!(!rt.agents.locked().contains_key(&observed_name));
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_session_that_already_holds_an_agent_gets_no_second_record_from_detection() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("autodetect-occupant");
    std::fs::create_dir_all(&dir).unwrap();
    let link = known_program_link(&dir);
    let argv = known_program_argv(&link);
    // One agent started on purpose, and one program that only detection will see.
    let mine = rt
        .call(
            "agent.start",
            json!({"name": "mine", "kind": "claude", "argv": argv}),
        )
        .expect("agent.start")["session"]
        .as_str()
        .unwrap()
        .to_string();
    let other = rt
        .call(
            "session.create",
            json!({"argv": argv, "cols": 80, "rows": 24}),
        )
        .expect("session")["session"]
        .as_str()
        .unwrap()
        .to_string();
    // Detection has run when it has found the second program.
    wait_until("the unclaimed program is detected", || {
        sweep(&rt);
        rt.observed_agents.locked().contains_key(&other)
    });
    for _ in 0..3 {
        sweep(&rt);
    }
    let records = |sid: &str| {
        rt.agents
            .locked()
            .values()
            .filter(|a| a.session == sid)
            .map(|a| a.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        records(&mine),
        ["mine"],
        "the started agent is the only record"
    );
    assert!(
        !rt.observed_agents.locked().contains_key(&mine),
        "the started agent is not tracked as detected"
    );
    assert_eq!(
        records(&other).len(),
        1,
        "the detected program has one record"
    );
    // Closing the started agent is not undone or doubled by the next sweep.
    rt.call("agent.close", json!({"agent": "mine"})).ok();
    sweep(&rt);
    assert!(records(&mine).is_empty());
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn an_agent_started_on_a_known_program_is_not_detected_a_second_time() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("autodetect-dup");
    std::fs::create_dir_all(&dir).unwrap();
    let link = known_program_link(&dir);
    rt.call(
        "agent.start",
        json!({"name": "helper", "kind": "custom", "argv": known_program_argv(&link)}),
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

#[test]
fn a_forced_start_and_discovery_publication_race_shares_one_session() {
    use std::{
        sync::{Arc, Mutex, mpsc},
        thread,
    };

    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "agents.detect_interval_ms", "value": 60_000}),
    )
    .expect("slow background detection for a manually gated sweep");
    let dir = crate::test_support::unique_dir("autodetect-start-race");
    std::fs::create_dir_all(&dir).unwrap();
    let link = named_program_link(&dir, "zeta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {
            "command": [link.to_string_lossy()],
            "process_names": ["zeta"],
        }}}).to_string()}),
    )
    .expect("load the synthetic detection kind");
    let anchor = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .expect("create a real anchor pane")["pane"]
        .as_str()
        .unwrap()
        .to_owned();

    let (start_entered_tx, start_entered_rx) = mpsc::channel();
    let (start_release_tx, start_release_rx) = mpsc::channel();
    let start_release_rx = Arc::new(Mutex::new(start_release_rx));
    *rt.agent_start_after_place.lock().unwrap() = Some(Arc::new({
        let start_release_rx = start_release_rx.clone();
        move |session| {
            start_entered_tx.send(session.to_owned()).unwrap();
            start_release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .expect("release explicit start after discovery inserts its record");
        }
    }));
    let start_rt = rt.clone();
    let start = thread::spawn(move || {
        start_rt.call(
            "agent.start",
            json!({
                "name": "purposeful",
                "kind": "zeta",
                "argv": program_argv(&link),
                "placement": "split",
                "anchor": anchor,
            }),
        )
    });
    let session = start_entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("explicit start reached the post-placement checkpoint");

    let (detect_entered_tx, detect_entered_rx) = mpsc::channel();
    let (detect_release_tx, detect_release_rx) = mpsc::channel();
    let detect_release_rx = Arc::new(Mutex::new(detect_release_rx));
    *rt.agent_detect_after_insert.lock().unwrap() = Some(Arc::new({
        let detect_release_rx = detect_release_rx.clone();
        move |detected_session, name| {
            detect_entered_tx
                .send((detected_session.to_owned(), name.to_owned()))
                .unwrap();
            detect_release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .expect("release sweep after explicit start inspects the pending mapping");
        }
    }));
    let detect_rt = rt.clone();
    let detect = thread::spawn(move || sweep(&detect_rt));
    let (detected_session, detected_name) = detect_entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("discovery inserted an observed record for the explicit session");
    assert_eq!(detected_session, session);
    assert!(detected_name.starts_with("zeta-"), "{detected_name}");
    let pane = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|pane| pane.session == session)
        .map(|pane| pane.id.clone())
        .expect("the explicit session has a pane");
    rt.call(
        "pane.report",
        json!({"pane": pane, "state": "blocked", "wait": {"kind": "approval"}, "message": "wait for review"}),
    )
    .expect("a pane report attaches to the same provisional occupant");
    let provisional_run = rt.agents.locked()[&detected_name].run.id.clone();
    start_release_tx.send(()).unwrap();
    let started = start
        .join()
        .expect("agent.start thread did not panic")
        .expect("explicit start completes while discovery publication is gated");
    assert_eq!(started["session"], session);

    detect_release_tx.send(()).unwrap();
    detect.join().expect("discovery sweep did not panic");
    let records = rt
        .agents
        .locked()
        .values()
        .filter(|agent| agent.session == session)
        .map(|agent| agent.name.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        records,
        ["purposeful"],
        "explicit identity wins: {records:?}"
    );
    assert!(!rt.observed_agents.locked().contains_key(&session));
    assert_eq!(rt.agent_of_session(&session).as_deref(), Some("purposeful"));
    assert_eq!(
        rt.call("agent.get", json!({"agent": "purposeful"}))
            .expect("explicit agent remains addressable")["report"]["state"],
        "blocked",
        "the report on the provisional same-session record survives promotion"
    );
    assert!(
        rt.agents.locked()["purposeful"].approval_guard.is_some(),
        "the same occupant keeps its pending approval guard after promotion"
    );
    assert_eq!(
        started["run_id"], provisional_run,
        "the same occupant keeps the identity already used for the pending approval"
    );
    let rows = rt.call("run.list", json!({})).unwrap();
    let runs = rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["session"] == session)
        .collect::<Vec<_>>();
    assert_eq!(runs.len(), 1, "no phantom run remains after promotion");
    assert_eq!(runs[0]["agent"], "purposeful");
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_pane_report_record_is_promoted_without_losing_its_report() {
    use std::{
        sync::{Arc, Mutex, mpsc},
        thread,
    };

    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "agents.detect_interval_ms", "value": 60_000}),
    )
    .expect("slow background detection while the explicit start is gated");
    let dir = crate::test_support::unique_dir("pane-report-start-race");
    std::fs::create_dir_all(&dir).unwrap();
    let link = named_program_link(&dir, "zeta");
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {
            "command": [link.to_string_lossy()],
            "process_names": ["zeta"],
        }}}).to_string()}),
    )
    .expect("load the synthetic agent kind");
    let anchor = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .expect("create a real anchor pane")["pane"]
        .as_str()
        .unwrap()
        .to_owned();

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    *rt.agent_start_after_place.lock().unwrap() = Some(Arc::new({
        let release_rx = release_rx.clone();
        move |session| {
            entered_tx.send(session.to_owned()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .expect("release explicit start after the pane reports");
        }
    }));
    let start_rt = rt.clone();
    let start = thread::spawn(move || {
        start_rt.call(
            "agent.start",
            json!({
                "name": "purposeful",
                "kind": "zeta",
                "argv": program_argv(&link),
                "placement": "split",
                "anchor": anchor,
            }),
        )
    });
    let session = entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("explicit start reached the post-placement checkpoint");
    let pane = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|pane| pane.session == session)
        .map(|pane| pane.id.clone())
        .expect("the explicit session has a pane");
    let (report_entered_tx, report_entered_rx) = mpsc::channel();
    let (report_release_tx, report_release_rx) = mpsc::channel();
    let report_release_rx = Arc::new(Mutex::new(report_release_rx));
    *rt.pane_report_after_identity.lock().unwrap() = Some(Arc::new({
        let report_release_rx = report_release_rx.clone();
        move || {
            report_entered_tx.send(()).unwrap();
            report_release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .expect("release pane report after explicit promotion");
        }
    }));
    let report_rt = rt.clone();
    let report_pane = pane.clone();
    let report = thread::spawn(move || {
        report_rt.call(
            "pane.report",
            json!({
                "pane": report_pane,
                "state": "blocked",
                "wait": {"kind": "approval"},
                "message": "wait for review",
            }),
        )
    });
    report_entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("pane report resolved the provisional occupant before its final commit");
    release_tx.send(()).unwrap();
    let started = start
        .join()
        .expect("agent.start thread did not panic")
        .expect("explicit start promotes the pane record while its report is in flight");
    assert_eq!(started["session"], session);
    report_release_tx.send(()).unwrap();
    let applied = report
        .join()
        .expect("pane report thread did not panic")
        .expect("the exact pane occupant survives the name promotion");
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["agent"], "purposeful");
    let records = rt
        .agents
        .locked()
        .values()
        .filter(|agent| agent.session == session)
        .map(|agent| agent.name.clone())
        .collect::<Vec<_>>();
    assert_eq!(records, ["purposeful"]);
    assert_eq!(rt.agent_of_session(&session).as_deref(), Some("purposeful"));
    assert_eq!(
        rt.call("agent.get", json!({"agent": "purposeful"}))
            .expect("the promoted explicit record retains the report")["report"]["state"],
        "blocked"
    );
    assert_eq!(
        rt.call("agent.get", json!({"agent": "purposeful"}))
            .expect("the promoted explicit record retains its approval wait")["report"]["wait"]["kind"],
        "approval"
    );
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);
}

impl Runtime {
    pub(crate) fn checkpoint_agent_start_after_place(&self, session: &str) {
        let hook = self
            .agent_start_after_place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook(session);
        }
    }

    pub(crate) fn checkpoint_agent_detect_after_insert(&self, session: &str, name: &str) {
        let hook = self
            .agent_detect_after_insert
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook(session, name);
        }
    }
}

#[test]
fn a_panic_in_one_supervisor_pass_is_a_fault_and_the_other_passes_still_run() {
    let rt = Runtime::new();
    *rt.supervisor_panic.locked() = Some("expire closed".into());
    for _ in 0..2 {
        rt.supervisor_ran.locked().clear();
        rt.supervisor_tick(50);
        let ran = rt.supervisor_ran.locked().clone();
        assert!(ran.contains(&"retry failed saves".to_string()), "{ran:?}");
        assert!(ran.contains(&"pack tick".to_string()), "{ran:?}");
    }
    let h = rt.call("core.health", json!({})).unwrap();
    let faults = h["faults"].to_string();
    assert!(faults.contains("expire closed"), "{faults}");
    assert!(faults.contains("injected supervisor panic"), "{faults}");
    assert_eq!(h["status"], "degraded");
    // With no injection every pass runs and nothing new is recorded.
    *rt.supervisor_panic.locked() = None;
    let before = h["faults"].as_array().map(Vec::len);
    rt.supervisor_tick(50);
    let after = rt.call("core.health", json!({})).unwrap()["faults"]
        .as_array()
        .map(Vec::len);
    assert_eq!(before, after);
}

#[test]
fn the_session_cap_is_a_validated_bounded_setting_with_the_old_default() {
    let rt = Runtime::new();
    assert_eq!(rt.max_sessions(), 256);
    assert_eq!(rt.limit_overrides(), (None, None));
    for bad in [0, 1025] {
        let e = rt
            .call(
                "settings.set",
                json!({"key":"core.max_sessions","value":bad}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{bad}");
    }
    rt.call("settings.set", json!({"key":"core.max_sessions","value":1}))
        .unwrap();
    rt.call("settings.set", json!({"key":"core.max_waiting","value":7}))
        .unwrap();
    assert_eq!(rt.max_sessions(), 1);
    assert_eq!(rt.limit_overrides(), (None, Some(7)));
    rt.call(
        "session.create",
        json!({"argv":["/bin/sh","-c","exec sleep 30"]}),
    )
    .unwrap();
    let e = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","exec sleep 30"]}),
        )
        .unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("busy", "too many sessions")
    );
    let _ = rt.shutdown(Duration::from_secs(1));
}
