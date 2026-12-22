//! `activity.state`: agents with claimed subagents, and background work seen in the process table.
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;
use std::time::{Duration, Instant};

#[test]
fn background_process_and_subagents_are_listed() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","set -m; sleep 307 & wait"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    let deadline = Instant::now() + Duration::from_secs(5);
    let state = loop {
        let s = rt.call("activity.state", json!({})).unwrap();
        let found = s["background"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["label"] == "sleep");
        if found || Instant::now() > deadline {
            break s;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        state["background"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "process" && b["label"] == "sleep"),
        "the program name only by default: {state}"
    );
    assert_eq!(state["processes_available"], true, "{state}");
    rt.call(
        "settings.set",
        json!({"key":"activity.show_args","value":true}),
    )
    .unwrap();
    let s = rt.call("activity.state", json!({})).unwrap();
    assert!(
        s["background"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["label"].as_str().is_some_and(|l| l.contains("sleep 307"))),
        "{s}"
    );

    for id in ["a", "b"] {
        rt.call(
            "pane.subagent",
            json!({"pane":pane,"event":"start","id":id,"kind":"explore"}),
        )
        .unwrap();
    }
    rt.call(
        "pane.subagent",
        json!({"pane":pane,"event":"stop","id":"a"}),
    )
    .unwrap();
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["counts"]["agents"], 1, "{s}");
    assert_eq!(s["agents"][0]["subagents"][0]["id"], "b");
    assert_eq!(s["counts"]["subagents"], 1);
    assert_eq!(
        s["counts"]["background"], 0,
        "processes:false skips the scan"
    );
    let bad = rt.call("pane.subagent", json!({"pane":pane,"event":"x","id":"c"}));
    assert!(bad.is_err());
    let _ = rt.call("tab.close", json!({"tab": tab["tab"]}));
}

#[test]
fn blocked_agents_come_first_with_a_place_to_go() {
    let rt = Runtime::new();
    for name in ["calm", "stuck"] {
        rt.call(
            "agent.start",
            json!({"kind":"worker","name":name,"placement":"tab","argv":["/bin/sh","-c","sleep 313"]}),
        )
        .unwrap();
    }
    rt.call(
        "agent.report",
        json!({"agent":"stuck","state":"blocked","message":"approve?"}),
    )
    .unwrap();
    rt.call("agent.report", json!({"agent":"calm","state":"idle"}))
        .unwrap();
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["agents"][0]["agent"], "stuck", "{s}");
    assert_eq!(s["counts"]["blocked"], 1);
    for a in s["agents"].as_array().unwrap() {
        assert!(
            a["pane"].is_string() && a["tab"].is_string() && a["workspace"].is_string(),
            "{a}"
        );
    }
    assert!(s["active"]["tab"].is_string());
}

fn agent(rt: &std::sync::Arc<Runtime>, name: &str) -> serde_json::Value {
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":name,"placement":"tab","argv":["/bin/sh","-c","sleep 317"]}),
    )
    .unwrap()
}

#[test]
fn cap_ranks_before_truncating_and_counts_cover_everything() {
    let rt = Runtime::new();
    for name in ["aaa", "mmm", "zzz"] {
        agent(&rt, name);
    }
    rt.call("agent.report", json!({"agent":"zzz","state":"blocked"}))
        .unwrap();
    rt.call("agent.report", json!({"agent":"aaa","state":"idle"}))
        .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"activity.max_items","value":1}),
    )
    .unwrap();
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["agents"].as_array().unwrap().len(), 1, "{s}");
    assert_eq!(s["agents"][0]["agent"], "zzz", "the blocked one survives");
    assert_eq!(s["counts"]["agents"], 3, "{s}");
    assert_eq!(s["counts"]["blocked"], 1);
    assert_eq!(s["shown"]["agents"], 1);
    assert!(s["processes_available"].is_null(), "not asked: {s}");
}

#[test]
fn reading_never_marks_seen_and_an_observed_turn_between_reads_counts() {
    let rt = Runtime::new();
    // Working on the screen for a moment, then a recognised idle prompt that holds still.
    let a = rt
        .call(
            "agent.start",
            json!({"kind":"worker","name":"turn","placement":"tab","argv":["/bin/sh","-c",
                "echo 'esc to interrupt'; sleep 2; clear; printf '> '; sleep 317"]}),
        )
        .unwrap();
    let pane = a["pane"].as_str().unwrap().to_owned();
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let s = rt
            .call("activity.state", json!({"processes":false}))
            .unwrap();
        if s["agents"][0]["unseen"] == true {
            break;
        }
        assert!(Instant::now() < end, "the finished turn never counted: {s}");
        std::thread::sleep(Duration::from_millis(100));
    }
    // The pane is focused (just created), yet no amount of reading clears the mark.
    for _ in 0..3 {
        let s = rt
            .call("activity.state", json!({"processes":false}))
            .unwrap();
        assert_eq!(s["agents"][0]["unseen"], true, "{s}");
        assert_eq!(s["counts"]["unseen"], 1);
    }
    let r = rt.call("activity.seen", json!({"pane":pane})).unwrap();
    assert_eq!(r["cleared"], true, "{r}");
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["agents"][0]["unseen"], false, "{s}");
    let again = rt.call("activity.seen", json!({"pane":pane})).unwrap();
    assert_eq!(again["cleared"], false);
    let none = rt.call("activity.seen", json!({"pane":"no-such"})).unwrap();
    assert!(none["agent"].is_null());
}

#[test]
fn a_stamped_turn_between_reads_counts_and_reading_never_marks_it_seen() {
    let rt = Runtime::new();
    let a = agent(&rt, "stamped");
    let pane = a["pane"].as_str().unwrap().to_owned();
    let stamp = rt
        .call("agent.prompt", json!({"agent":"stamped","text":"go"}))
        .unwrap()["submission"]
        .clone();
    for (state, seq) in [("working", 1), ("idle", 2)] {
        rt.call(
            "agent.report",
            json!({"agent":"stamped","state":state,"submission":stamp,"seq":seq}),
        )
        .unwrap();
    }
    // The pane is focused (just created), yet no amount of reading clears the mark.
    for _ in 0..3 {
        let s = rt
            .call("activity.state", json!({"processes":false}))
            .unwrap();
        assert_eq!(s["agents"][0]["unseen"], true, "{s}");
        assert_eq!(s["counts"]["unseen"], 1);
    }
    let r = rt.call("activity.seen", json!({"pane":pane})).unwrap();
    assert_eq!(r["cleared"], true, "{r}");
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["agents"][0]["unseen"], false, "{s}");
}

#[test]
fn rejected_and_unmatched_events_change_nothing() {
    let rt = Runtime::new();
    let a = agent(&rt, "host");
    let pane = a["pane"].as_str().unwrap().to_owned();
    rt.call(
        "pane.subagent",
        json!({"pane":pane,"event":"start","id":"keep"}),
    )
    .unwrap();
    // An invalid event naming an existing claim does not remove it.
    assert!(
        rt.call(
            "pane.subagent",
            json!({"pane":pane,"event":"explode","id":"keep"})
        )
        .is_err()
    );
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["counts"]["subagents"], 1, "{s}");
    // A stop with nothing to stop, in a pane that has no agent, registers nothing.
    let bare = rt
        .call(
            "tab.create",
            json!({"workspace":rt.call("workspace.create", json!({"name":"w2"})).unwrap()["workspace"],
            "argv":["/bin/sh","-c","sleep 319"]}),
        )
        .unwrap();
    let before = rt.call("agent.list", json!({})).unwrap();
    let r = rt
        .call(
            "pane.subagent",
            json!({"pane":bare["pane"],"event":"stop","id":"ghost"}),
        )
        .unwrap();
    assert_eq!(r["applied"], false, "{r}");
    assert_eq!(rt.call("agent.list", json!({})).unwrap(), before);
}

#[test]
fn claims_follow_the_session_not_the_name() {
    let rt = Runtime::new();
    let a = agent(&rt, "reuse");
    let pane = a["pane"].as_str().unwrap().to_owned();
    rt.call(
        "pane.subagent",
        json!({"pane":pane,"event":"start","id":"old"}),
    )
    .unwrap();
    rt.call("agent.close", json!({"agent":"reuse","confirm":true}))
        .unwrap();
    let b = agent(&rt, "reuse");
    assert_ne!(a["session"], b["session"]);
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(
        s["counts"]["subagents"], 0,
        "the new occupant starts clean: {s}"
    );
}

#[test]
fn the_program_in_front_of_a_pane_is_listed_as_running() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"activity.min_age_secs","value":0}),
    )
    .unwrap();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call("tab.create", json!({"workspace":ws,"argv":["sleep","309"]}))
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    let deadline = Instant::now() + Duration::from_secs(8);
    let found = loop {
        std::thread::sleep(Duration::from_millis(100));
        let s = rt.call("activity.state", json!({})).unwrap();
        let hit =
            s["background"].as_array().unwrap().iter().find(|b| {
                b["kind"] == "process" && b["label"] == "sleep" && b["foreground"] == true
            });
        if let Some(b) = hit {
            break b.clone();
        }
        assert!(Instant::now() < deadline, "no foreground row: {s}");
    };
    assert_eq!(found["pane"], pane);
    assert_eq!(found["program"], "sleep");
    assert_eq!(found["workspace"], ws);
}

#[test]
fn every_agent_in_every_workspace_is_listed_and_its_pane_is_never_a_foreground_process() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"activity.min_age_secs","value":0}),
    )
    .unwrap();
    let w2 = rt.call("workspace.create", json!({"name":"two"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    // One top-level agent per kind, one in another workspace, and one started by another agent
    // (it has a parent): all are agents.
    for (name, kind) in [
        ("a-one", "worker"),
        ("a-two", "other"),
        ("a-three", "third"),
    ] {
        rt.call(
            "agent.start",
            json!({"kind":kind,"name":name,"placement":"tab","argv":["sleep","331"]}),
        )
        .unwrap();
    }
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":"a-far","workspace":w2,"placement":"tab","argv":["sleep","332"]}),
    )
    .unwrap();
    let child = rt
        .call(
            "agent.start",
            json!({"kind":"worker","name":"a-child","parent":"a-one","placement":"tab",
                "argv":["sleep","333"]}),
        )
        .unwrap();
    assert_eq!(child["parent"], "a-one", "{child}");
    std::thread::sleep(Duration::from_millis(500));
    let s = rt.call("activity.state", json!({})).unwrap();
    let names: Vec<&str> = s["agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["agent"].as_str())
        .collect();
    for want in ["a-one", "a-two", "a-three", "a-far", "a-child"] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let pane_of = |name: &str| {
        s["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["agent"] == name)
            .map(|a| a["pane"].clone())
            .unwrap()
    };
    for b in s["background"].as_array().unwrap() {
        if b["foreground"] == true {
            for name in ["a-one", "a-two", "a-three", "a-far", "a-child"] {
                assert_ne!(b["pane"], pane_of(name), "{name}'s pane is a process: {b}");
            }
        }
    }
}

#[test]
fn the_cap_keeps_an_agents_processes_ahead_of_a_tabs_own() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"activity.min_age_secs","value":0}),
    )
    .unwrap();
    // A plain tab first (its program sorts first by session), then an agent with a background job.
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-c","set -m; sleep 341 & wait"]}),
    )
    .unwrap();
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":"own","placement":"tab",
            "argv":["/bin/sh","-c","set -m; sleep 342 & wait"]}),
    )
    .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"activity.max_items","value":1}),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let s = rt.call("activity.state", json!({})).unwrap();
        // The tab's shell and sleep, and the agent's sleep: all seen before the cap is judged.
        if s["counts"]["background"].as_u64().unwrap_or(0) >= 3 {
            assert_eq!(s["background"].as_array().unwrap().len(), 1, "{s}");
            assert_eq!(s["background"][0]["agent"], "own", "{s}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "both processes never listed: {s}"
        );
    }
}

#[test]
fn a_job_started_from_an_agents_pane_names_that_agent_and_a_persons_own_job_names_none() {
    let rt = Runtime::new();
    let started = rt
        .call(
            "agent.start",
            json!({"kind":"worker","name":"own","placement":"tab","argv":["sleep","371"]}),
        )
        .unwrap();
    let (session, pane) = (
        started["session"].as_str().unwrap().to_owned(),
        started["pane"].as_str().unwrap().to_owned(),
    );
    // What a connection from inside that pane carries (the server stamps it from where the peer
    // process runs); only the pane is confined there, the job itself is a plain call.
    let inside = json!({"client":"c9","origin":"socket","session":session,"pane":pane});
    let agents_job = seyal_core::runtime::state::with_ctx(inside, || {
        rt.call("job.start", json!({"argv":["sleep","372"]}))
    })
    .unwrap();
    let persons_job = rt
        .call("job.start", json!({"argv":["sleep","373"]}))
        .unwrap();
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    let job = |id: &serde_json::Value| {
        s["background"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["kind"] == "job" && b["id"] == *id)
            .cloned()
            .unwrap_or_else(|| panic!("job {id} not listed: {s}"))
    };
    let mine = job(&agents_job["job"]);
    assert_eq!(mine["agent"], "own", "{mine}");
    assert_eq!(mine["pane"], pane.as_str());
    assert!(
        mine["workspace"].is_string() && mine["tab"].is_string(),
        "{mine}"
    );
    let theirs = job(&persons_job["job"]);
    assert!(
        theirs["agent"].is_null(),
        "a person's job has no agent: {theirs}"
    );
    assert!(theirs["pane"].is_null(), "{theirs}");
    // Core's cap keeps the agent's job ahead of the person's, jobs ahead of processes.
    rt.call(
        "settings.set",
        json!({"key":"activity.max_items","value":1}),
    )
    .unwrap();
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(s["background"].as_array().unwrap().len(), 1);
    assert_eq!(s["background"][0]["agent"], "own", "{s}");
}

/// Over the real socket. A program inside an agent's pane holds a pane credential (read and
/// input only, whatever it presents), so Core refuses its `job.start`: no job is attributed to the
/// pane's agent, and none is listed. A client outside every pane may start one, and it names no
/// agent. (An agent's job therefore only reaches the list through a grant that may start jobs;
/// the context stamping itself is covered by the test above.)
#[test]
fn over_the_socket_a_pane_program_cannot_start_a_job_and_an_outside_client_names_no_agent() {
    let rt = Runtime::new();
    let sock = common::unique_socket("act");
    let (r, s) = (rt.clone(), sock.clone());
    std::thread::spawn(move || seyal_core::server::serve_with(r, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let dir = std::env::temp_dir().join(format!("syact-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rc = dir.join("rc");
    let script = format!(
        "export SEYAL_SOCKET={sock}; {ctl} job.start '{{\"argv\":[\"sleep\",\"374\"]}}' >{out}/inside.out 2>&1; echo $? >{rc}; sleep 60",
        sock = sock.display(),
        out = dir.display(),
        rc = rc.display(),
    );
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":"hosted","placement":"tab","argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while std::fs::read_to_string(&rc).unwrap_or_default().is_empty() {
        assert!(Instant::now() < deadline, "the pane never ran its call");
        std::thread::sleep(Duration::from_millis(50));
    }
    let said = std::fs::read_to_string(dir.join("inside.out")).unwrap_or_default();
    assert_ne!(std::fs::read_to_string(&rc).unwrap().trim(), "0", "{said}");
    assert!(said.contains("scope task"), "{said}");
    let outside = std::process::Command::new(ctl)
        .env("SEYAL_SOCKET", &sock)
        .env_remove("SEYAL_PANE_TOKEN")
        .args(["job.start", r#"{"argv":["sleep","375"]}"#])
        .output()
        .unwrap();
    assert!(outside.status.success(), "{outside:?}");
    let s = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    let jobs: Vec<_> = s["background"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["kind"] == "job")
        .collect();
    assert_eq!(jobs.len(), 1, "{s}");
    assert!(
        jobs[0]["agent"].is_null() && jobs[0]["pane"].is_null(),
        "{s}"
    );
    let _ = common::remove_own(&dir);
}
