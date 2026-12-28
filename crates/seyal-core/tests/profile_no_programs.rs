//! Owner decision 2026-12-23: the default `mcp` profile neither runs a program of the caller's
//! choosing nor closes a pane, tab or session. A person, and a grant that names the action, still do.
mod common;

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    profiles::{self, ARBITRARY_PROGRAM, DESTRUCTIVE_CLOSE},
    runtime::Runtime,
};

fn mcp() -> Caller {
    let mut c = Caller::full();
    c.token = Some(profiles::OPT_IN_TOKEN.into());
    profiles::find("mcp").unwrap().narrow(&mut c);
    c
}

/// A grant a person issued by naming scope and actions, without a profile.
fn named(actions: &[&str]) -> Caller {
    let mut c = Caller::full();
    c.token = Some("t1".into());
    c.scopes = vec![
        "read".into(),
        "input".into(),
        "task".into(),
        "control".into(),
    ];
    c.actions = Some(actions.iter().map(|s| s.to_string()).collect());
    c
}

fn as_caller(rt: &std::sync::Arc<Runtime>, c: &Caller, m: &str, p: Value) -> Result<Value, String> {
    access::with_caller(Some(c.clone()), || rt.call(m, p))
        .map_err(|e| format!("{}: {}", e.code, e.message))
}

fn listed() -> Vec<&'static str> {
    ARBITRARY_PROGRAM
        .iter()
        .chain(DESTRUCTIVE_CLOSE)
        .copied()
        .collect()
}

#[test]
fn the_mcp_profile_reaches_none_of_them_and_the_preview_says_so() {
    let p = profiles::find("mcp").unwrap();
    let have = p.actions_for(true);
    for n in listed() {
        assert!(!have.iter().any(|a| a == n), "{n} is in the mcp profile");
    }
    let v = p.view(false);
    let (prog, close) = (
        v["excluded_programs"].to_string(),
        v["excluded_closing"].to_string(),
    );
    for n in ARBITRARY_PROGRAM {
        assert!(prog.contains(n), "{n} missing from {prog}");
    }
    for n in DESTRUCTIVE_CLOSE {
        assert!(close.contains(n), "{n} missing from {close}");
    }
    let runs = v["runs_programs"].to_string();
    assert!(
        !runs.contains("pane.new") && !runs.contains("fan.start"),
        "{runs}"
    );
    assert!(v["excluded_note"].as_str().unwrap().contains("token.issue"));
    // Starting an agent by registered kind stays.
    for keep in ["agent.start", "agent.close"] {
        assert!(have.iter().any(|a| a == keep), "{keep} left the profile");
    }
}

#[test]
fn an_mcp_caller_is_denied_each_action_but_a_person_and_a_named_grant_are_not() {
    let rt = Runtime::new();
    let m = mcp();
    for n in listed() {
        let e = as_caller(&rt, &m, n, json!({})).expect_err(n);
        assert!(
            e.starts_with("denied") && e.contains("not among the actions"),
            "{n}: {e}"
        );
        // A person (an unrestricted caller) passes the gate: the call fails on its parameters.
        let e = as_caller(
            &rt,
            &Caller::full(),
            n,
            json!({"session": "nope", "pane": "nope", "confirm": true}),
        );
        assert!(
            !e.as_ref()
                .is_err_and(|e| e.contains("not among the actions")),
            "{n}: {e:?}"
        );
        let g = named(&[n]);
        let e = as_caller(
            &rt,
            &g,
            n,
            json!({"session": "nope", "pane": "nope", "confirm": true}),
        );
        assert!(
            !e.as_ref()
                .is_err_and(|e| e.contains("not among the actions")),
            "{n}: {e:?}"
        );
    }
}

#[test]
fn a_program_of_the_callers_own_is_refused_to_an_agent_start_but_not_a_kind_by_name() {
    let rt = Runtime::new();
    let m = mcp();
    for (n, p) in [
        (
            "agent.start",
            json!({"name": "x", "kind": "k", "argv": ["/bin/sh"]}),
        ),
        (
            "agent.handover",
            json!({"task": "t", "new": {"argv": ["/bin/sh"]}}),
        ),
        (
            "agent.task",
            json!({"task": "t", "new": {"kind": "k"}, "verify": {"command": "true"}}),
        ),
    ] {
        let e = as_caller(&rt, &m, n, p).expect_err(n);
        assert!(e.contains("not a program of its own"), "{n}: {e}");
    }
    let no_program_fan = named(&["fan.start"]);
    let e = as_caller(
        &rt,
        &no_program_fan,
        "fan.start",
        json!({"id":"restricted-fan", "repo":"/not/a/repo", "prompt":"p",
            "attempts":[{"kind":"k", "argv":["/bin/sh"]}]}),
    )
    .expect_err("fan caller argv requires the arbitrary-program grant");
    assert!(e.contains("not a program of its own"), "{e}");
    // By kind name the gate lets it through (it fails later: no such kind installed here).
    let e = as_caller(
        &rt,
        &m,
        "agent.start",
        json!({"name": "x", "kind": "no-such-kind"}),
    );
    assert!(
        !e.as_ref()
            .is_err_and(|e| e.contains("not a program of its own")),
        "{e:?}"
    );
    // A grant that names pane.new holds the program-running action and may pass an argv.
    let g = named(&["agent.start", "pane.new"]);
    let e = as_caller(
        &rt,
        &g,
        "agent.start",
        json!({"name": "x", "kind": "k", "argv": ["/bin/nonexistent-x"]}),
    );
    assert!(
        !e.as_ref()
            .is_err_and(|e| e.contains("not a program of its own")),
        "{e:?}"
    );
}

#[test]
fn closing_an_agent_still_ends_its_pane_for_an_mcp_caller() {
    // `agent.close` ends the agent's own pane through the internal step `pane.terminate`, which the
    // profile does not list: the stored step is lifted, the caller's choice of target is not.
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let a = rt
        .call(
            "agent.start",
            json!({"name": "a", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 60"], "placement": "tab", "workspace": ws}),
        )
        .unwrap();
    let pane = a["pane"].as_str().unwrap().to_string();
    let m = mcp();
    let e = as_caller(
        &rt,
        &m,
        "pane.terminate",
        json!({"pane": pane, "confirm": true}),
    )
    .expect_err("direct");
    assert!(e.contains("not among the actions"), "{e}");
    as_caller(
        &rt,
        &m,
        "agent.close",
        json!({"agent": "a", "confirm": true}),
    )
    .expect("agent.close");
    let panes = rt.call("layout.get", json!({})).unwrap().to_string();
    assert!(!panes.contains(&pane), "the agent's pane is gone: {panes}");
}

#[test]
fn a_pane_token_keeps_the_actions_its_own_spawn_tree_gate_confines() {
    // The adapter inside an agent's pane holds the mcp profile with that pane's token (scope
    // `spawn`): it still opens and closes panes in its own tree, which the spawn gate enforces.
    let mut c = Caller::full();
    c.token = Some("pane-token".into());
    c.scopes.push(seyal_core::access::SPAWN_SCOPE.into());
    profiles::find("mcp").unwrap().narrow(&mut c);
    for n in ["pane.new", "pane.split", "pane.terminate", "session.close"] {
        assert!(c.allows_action(n), "{n}");
    }
    for n in ["fan.start", "tab.close", "pane.close_others", "job.start"] {
        assert!(!c.allows_action(n), "{n}");
    }
}
