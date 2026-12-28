#[cfg(test)]
use super::*;

#[test]
fn prompt_failure_settlement_requires_the_full_current_binding() {
    let profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
    let runtime = Runtime::new();
    let binding = Binding {
        run_id: "a4b7c8d9e0f112233445566778899abc".into(),
        connection_id: "connection-current".into(),
        session: "acp-current".into(),
        provider_session: "provider-current".into(),
        generation: 9,
    };
    let identity = Identity::new(binding.run_id.clone(), None);
    runtime.acp.lock().unwrap().by_run.insert(
        binding.run_id.clone(),
        Managed {
            name: "structured".into(),
            run: identity,
            session: binding.session.clone(),
            connection_id: binding.connection_id.clone(),
            pane_task: None,
            provider_session: binding.provider_session.clone(),
            cancel: driver.cancel_handle(),
            control: Arc::new(std::sync::Mutex::new(())),
            driver,
            generation: binding.generation,
            status: Status::Working,
            stop_reason: None,
            reply: "partial provider text".into(),
            reply_truncated: false,
            reply_message_id: Some("message-1".into()),
            seen_reply_message_ids: HashSet::from(["message-1".into()]),
            events: VecDeque::new(),
            updated_ms: 0,
        },
    );

    for stale in [
        Binding {
            generation: binding.generation - 1,
            ..binding.clone()
        },
        Binding {
            connection_id: "replacement-connection".into(),
            ..binding.clone()
        },
        Binding {
            session: "replacement-session".into(),
            ..binding.clone()
        },
        Binding {
            provider_session: "replacement-provider".into(),
            ..binding.clone()
        },
    ] {
        assert!(!runtime.settle_prompt_failed(&stale));
    }
    assert!(runtime.settle_prompt_failed(&binding));
    let registry = runtime.acp.lock().unwrap();
    let managed = &registry.by_run[&binding.run_id];
    assert_eq!(managed.status, Status::PromptFailed);
    assert!(managed.status.terminal());
    assert!(managed.status.submission_settled());
    assert!(!managed.status.can_prompt());
    assert_eq!(managed.stop_reason.as_deref(), Some("prompt_error"));
    assert!(managed.reply.is_empty());
    assert!(managed.reply_message_id.is_none());
    assert!(managed.seen_reply_message_ids.is_empty());
    drop(registry);
    assert!(!runtime.settle_prompt_failed(&binding));
}
