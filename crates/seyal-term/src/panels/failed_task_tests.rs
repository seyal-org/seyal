use super::*;
use serde_json::json;

fn task(id: &str, status: &str) -> RunTask {
    RunTask {
        id: id.into(),
        status: status.into(),
        ..RunTask::default()
    }
}

fn row() -> Value {
    json!({"run_id": "run-1", "summary": "Add refund endpoint", "why": "Type check failed, 3 errors",
        "retry": {"possible": true, "why": null, "text": "Add refunds"},
        "holds": [{"task": "t7", "status": "dependency_failed", "title": "Write tests", "run_id": "run-2"}]})
}

#[test]
fn the_newest_failed_task_not_dealt_with_is_picked() {
    let tasks = [
        task("t9", "running"),
        task("t8", "failed"),
        task("t3", "deadline"),
        task("t2", "done"),
    ];
    assert_eq!(pick(&tasks, &[]).map(|t| t.id.as_str()), Some("t8"));
    assert_eq!(
        pick(&tasks, &["t8".into()]).map(|t| t.id.as_str()),
        Some("t3")
    );
    assert!(pick(&tasks[..1], &[]).is_none());
    assert!(
        pick(
            &[task("t1", "cancelled"), task("t2", "dependency_failed")],
            &[]
        )
        .is_none()
    );
}

#[test]
fn the_card_reads_the_reason_core_recorded_and_the_three_choices() {
    let card = parse("t8", &row()).unwrap();
    assert_eq!(card.headline(), "Add refund endpoint failed");
    assert_eq!(card.why, "Type check failed, 3 errors");
    assert!(
        card.enabled(Choice::Retry) && card.enabled(Choice::Give) && card.enabled(Choice::Start(0))
    );
    assert!(!card.enabled(Choice::Start(1)));
    assert_eq!(card.start_label(0), "Start Write tests without it");
    let rect = [0.0, 0.0, 300.0, card.height(300.0)];
    let choices = card.choices(rect);
    assert_eq!(choices.len(), 3);
    for (_, r) in &choices {
        assert!(
            r[1] + r[3] <= rect[3] && r[0] + r[2] <= rect[2] + 0.5,
            "{r:?} inside {rect:?}"
        );
    }
    let (_, retry) = choices[0];
    assert_eq!(
        card.hit(rect, [retry[0] + 2.0, retry[1] + 2.0]),
        Some(Choice::Retry)
    );
    assert_eq!(card.hit(rect, [1.0, 1.0]), None);
}

#[test]
fn try_again_is_dimmed_with_the_reason_when_the_text_is_gone() {
    let mut gone = row();
    gone["retry"] = json!({"possible": false, "why": "Seyal restarted and no longer has the text of this task"});
    let card = parse("t8", &gone).unwrap();
    assert!(!card.enabled(Choice::Retry));
    assert!(!card.enabled(Choice::Give), "no text to hand over");
    assert!(
        card.notes(300.0)
            .iter()
            .any(|(line, quiet)| *quiet && line.contains("restarted"))
    );
    let rect = [0.0, 0.0, 300.0, card.height(300.0)];
    let (_, retry) = card.choices(rect)[0];
    assert_eq!(card.hit(rect, [retry[0] + 2.0, retry[1] + 2.0]), None);
}

#[test]
fn a_narrow_card_and_long_names_stay_inside() {
    let mut long = row();
    long["summary"] = json!("x".repeat(500));
    long["why"] = json!("reason ".repeat(100));
    let card = parse("t8", &long).unwrap();
    for width in [220.0_f32, 300.0, 600.0] {
        let rect = [0.0, 0.0, width, card.height(width)];
        for (_, r) in card.choices(rect) {
            assert!(
                r[1] + r[3] <= rect[3] + 0.5 && r[0] + r[2] <= width + 0.5,
                "{width}: {r:?}"
            );
        }
    }
    assert!(card.title.chars().count() <= 60);
}

#[test]
fn a_row_without_a_run_makes_no_card() {
    assert!(parse("t8", &json!({"summary": "x"})).is_none());
}

#[test]
fn a_task_that_waits_offers_start_now_and_says_what_it_waits_for() {
    let waiting = json!({"run_id": "run-2", "status": "waiting", "summary": "Write refund tests",
        "waits_for": ["api"]});
    let card = parse("t7", &waiting).unwrap();
    assert_eq!(card.headline(), "Next: Write refund tests");
    let said: Vec<String> = card
        .notes(300.0)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(said.join(" "), "Starts by itself when api is done.");
    let rect = [0.0, 0.0, 300.0, card.height(300.0)];
    let choices = card.choices(rect);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].0, Choice::Now);
    let r = choices[0].1;
    assert_eq!(card.hit(rect, [r[0] + 2.0, r[1] + 2.0]), Some(Choice::Now));
    assert!(!card.enabled(Choice::Retry));
    assert_eq!(
        pick_waiting(&[task("t1", "done"), task("t7", "waiting")]).map(|t| t.id.as_str()),
        Some("t7")
    );
}
