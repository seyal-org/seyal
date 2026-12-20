use super::*;

#[test]
fn a_same_turn_approval_revokes_a_sample_before_input_or_checkpointing() {
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name":"review","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
    )
    .unwrap();
    let sent = rt
        .call("agent.prompt", json!({"agent":"review","text":"work"}))
        .unwrap();
    let stamp = &sent["submission"];
    rt.call(
        "agent.report",
        json!({"agent":"review","state":"idle","submission":stamp,"seq":1}),
    )
    .unwrap();
    let ready = rt.agent_state("review", None).unwrap();
    assert_eq!(ready.lifecycle.0, State::Idle);
    rt.call(
        "agent.report",
        json!({"agent":"review","state":"blocked","submission":stamp,"seq":2,
               "wait":{"kind":"approval"}}),
    )
    .unwrap();
    {
        let agents = rt.agents.locked();
        let agent = &agents["review"];
        assert_eq!(agent.submission_generation, ready.evidence.generation);
        assert_eq!(
            ready.evidence.check_agent(agent).unwrap_err().code,
            "report_changed"
        );
    }
    let send = || -> Result<(), crate::proto::ErrorBody> {
        panic!("stale readiness allowed automatic input");
    };
    let denied = rt
        .submit_agent_input("review", &ready.session, ready.evidence, send)
        .unwrap_err();
    assert_eq!(denied.code, "not_ready");
    let current = rt.agent_state("review", Some(&ready.session)).unwrap();
    assert_eq!(current.lifecycle.0, State::Blocked);
}

#[test]
fn direct_sampling_retries_and_applies_the_queued_in_band_approval() {
    use std::{cell::Cell, sync::mpsc};

    let rt = Runtime::new();
    let script = r#"stty -echo; echo '>'; read trigger
printf '\033]7501;{"token":"%s","seq":1,"state":"blocked","wait":{"kind":"approval"}}\007' "$SEYAL_AGENT_TOKEN"
sleep 60"#;
    let agent = rt
        .call(
            "agent.start",
            json!({
                "name":"initial", "kind":"generic",
                "argv":["/bin/sh","-c",script],
            }),
        )
        .unwrap();
    let sid = agent["session"].as_str().unwrap();
    let session = rt.get(sid).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if rt
            .agent_state("initial", Some(sid))
            .is_ok_and(|view| view.lifecycle.0 == State::Idle)
        {
            break;
        }
        assert!(Instant::now() < deadline, "initial prompt did not settle");
        session.wait_change(session.generation(), Duration::from_millis(20));
    }
    let (pending, received) = mpsc::channel();
    let (unblock, resume) = mpsc::channel();
    session.set_tap(Some(Box::new(move |_| {
        let _ = pending.send(());
        let _ = resume.recv();
        false
    })));
    session.write_raw(b"trigger\n".to_vec());
    received.recv_timeout(Duration::from_secs(10)).unwrap();
    let release = Cell::new(Some(unblock));
    let retries = Cell::new(0);
    let state = rt
        .sample_prompt_state(
            "initial",
            sid,
            false,
            Instant::now() + Duration::from_secs(10),
            |duration| {
                retries.set(retries.get() + 1);
                let generation = session.generation();
                if let Some(unblock) = release.take() {
                    unblock.send(()).unwrap();
                }
                session.wait_change(generation, duration);
            },
        )
        .unwrap();
    assert!(retries.get() >= 1);
    assert_eq!(state.lifecycle.0, State::Blocked);
}
