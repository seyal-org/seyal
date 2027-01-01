use super::*;
use crate::app::panels::failed_task::FailedTask;

fn card() -> FailedTask {
    FailedTask {
        task: "t1".into(),
        run_id: "run-x".into(),
        title: "Add refunds".into(),
        why: "Type check failed".into(),
        ask: "Add refunds. Write tests when the endpoint is ready.".into(),
        ..FailedTask::default()
    }
}

#[test]
fn give_to_another_agent_opens_the_handover_form_with_the_task_text() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.handover_fill = Some(card().ask);
    let search = app.call(
        "actions.search",
        json!({"query": "agent.handover", "limit": 30}),
    );
    app.finish_palette_action(
        "agent.handover".into(),
        json!({"name": "agent.handover", "title": "Give to Another Agent"}),
        false,
        json!({"search": search}),
    );
    let form = app.form.as_ref().expect("the hand-over form is open");
    let task = form
        .fields
        .iter()
        .find(|f| f.key == "task")
        .expect("a task field");
    assert_eq!(
        task.text,
        "Add refunds. Write tests when the endpoint is ready."
    );
    assert!(app.handover_fill.is_none(), "the text is used once");
}

#[test]
fn a_choice_core_refuses_says_why_and_keeps_the_card() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.panels.run_evidence = Some(panels::RunEvidence {
        failure: Some(card()),
        ..Default::default()
    });
    app.failed_choice(panels::failed_task::Choice::Retry);
    assert!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .failure_handled
            .is_empty(),
        "nothing moved on, so the task is not marked as dealt with"
    );
}

#[test]
fn the_keys_follow_the_card_and_only_while_it_shows() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    let key = WinitKey::Character("a".into());
    assert!(!app.failed_card_key(&key), "no run open");
    app.panels.run_evidence = Some(panels::RunEvidence {
        failure: Some(card()),
        ..Default::default()
    });
    assert!(app.failed_card_key(&key));
    assert!(!app.failed_card_key(&WinitKey::Character("x".into())));
}
