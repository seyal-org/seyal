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

fn task(id: &str, status: &str) -> panels::RunTask {
    panels::RunTask {
        id: id.into(),
        status: status.into(),
        ..Default::default()
    }
}

#[test]
fn a_task_core_says_was_retried_is_passed_over_and_reported() {
    let tasks = vec![task("t1", "deadline"), task("t2", "deadline")];
    let row = |id: &str| match id {
        "t1" => json!({"retried_as": "t9"}),
        _ => json!({"run_id": "run-2", "title": "Second", "retry": {"possible": true}}),
    };
    let read = read_failed_card(&tasks, vec![], &row);
    assert_eq!(read.retried, ["t1"]);
    assert_eq!(read.card.unwrap().task, "t2");
}

#[test]
fn a_read_that_failed_is_not_taken_for_a_task_that_was_dealt_with() {
    let tasks = vec![task("t1", "failed")];
    let read = read_failed_card(&tasks, vec![], &|_: &str| Value::Null);
    assert!(read.failed && read.card.is_none());
    let mut app = super::ui_tests::app_with_real_tabs(1).0;
    app.panels.run_evidence = Some(panels::RunEvidence {
        run_id: "run-1".into(),
        tasks,
        failure_read: vec![],
        ..Default::default()
    });
    let key = vec![("t1".to_owned(), "failed".to_owned())];
    app.failed_card_read("run-1", key, read);
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(
        run.failure_read.is_empty(),
        "it is read again at the next change"
    );
}

#[test]
fn the_card_is_read_again_only_when_task_ids_or_statuses_change() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.panels.run_evidence = Some(panels::RunEvidence {
        run_id: "run-1".into(),
        tasks: vec![task("t1", "running")],
        ..Default::default()
    });
    app.refresh_failed_card(false);
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.failure_read, [("t1".to_owned(), "running".to_owned())]);
    // Marked as not read: an unchanged list must not read (and so not mark) it again.
    app.panels.run_evidence.as_mut().unwrap().failure_read = vec![("t1".into(), "seen".into())];
    app.panels.run_evidence.as_mut().unwrap().failure_read = vec![("t1".into(), "running".into())];
    app.panels
        .run_evidence
        .as_mut()
        .unwrap()
        .failure_handled
        .push("marker".into());
    app.refresh_failed_card(false);
    assert!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .failure_reading
            .is_empty(),
        "nothing was asked for an unchanged list"
    );
}

#[test]
fn tasks_that_could_not_start_again_are_named_in_plain_words() {
    let done = json!({"still_held": [{"task": "t4", "why": "another task may write in the folder of t4 now"}]});
    assert_eq!(
        still_held_text(&done).unwrap(),
        "1 waiting task stays stopped: another task may write in the folder of t4 now"
    );
    assert!(still_held_text(&json!({"still_held": []})).is_none());
}
