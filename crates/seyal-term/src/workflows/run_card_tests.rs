//! Tests of the run card: its words, where it sits, and a real run that fails, is stopped and is
//! run again from the step that failed.

use super::run_card::{Hit, Run, StepState, Tone};
use super::*;
use crate::app::ui_tests::app_with_real_tabs;

fn run(steps: &[&str], active: bool, stopped: bool) -> Run {
    Run::read(&json!({
        "run_id": "r1", "name": "Release", "steps": steps, "active": active,
        "stopped": stopped, "pane": "p1",
    }))
    .expect("a run")
}

#[test]
fn the_card_says_where_the_run_is_and_where_it_stopped() {
    let running = run(
        &["Passed", "Running", "NotStarted", "NotStarted"],
        true,
        false,
    );
    assert_eq!(
        running.verdict(),
        ("Running step 2 of 4".to_owned(), Tone::Run)
    );
    let failed = run(&["Passed", "Passed", "Failed", "NotStarted"], false, false);
    assert_eq!(
        failed.verdict(),
        ("Stopped at step 3".to_owned(), Tone::Bad)
    );
    assert_eq!(failed.problem_at(), Some(3));
    let unknown = run(&["Passed", "Unknown", "NotStarted"], false, true);
    assert_eq!(unknown.verdict(), ("Ended at step 2".to_owned(), Tone::Bad));
    let done = run(&["Passed", "Passed"], false, false);
    assert_eq!(done.verdict(), ("Done".to_owned(), Tone::Good));
    assert_eq!(done.steps, vec![StepState::Passed; 2]);
    assert!(Run::read(&json!({"name": "x"})).is_none());
}

#[test]
fn a_card_sits_at_the_bottom_of_its_pane_and_every_button_hits_itself() {
    let (mut app, _) = app_with_real_tabs(1);
    app.refresh_layout();
    let pane = app.views[0].pane.clone();
    let mut failed = run(&["Passed", "Failed", "NotStarted"], false, false);
    failed.pane = Some(pane.clone());
    app.workflows.runs.rows = vec![failed];
    let cards = app.workflows_cards();
    assert_eq!(cards.len(), 1);
    let geometry = app.geometry();
    let content = geometry.view(&app.views[0]).content;
    let card = &cards[0];
    assert!(card.rect[1] >= content[1] && card.rect[1] + card.rect[3] <= content[1] + content[3]);
    let labels: Vec<_> = card.buttons.iter().map(|(_, h)| h.clone()).collect();
    assert_eq!(
        labels,
        vec![
            Hit::Again("r1".into()),
            Hit::Agent("r1".into()),
            Hit::Hide("r1".into())
        ]
    );
    // A run that passed has no card, and neither has a run of a pane that is not here.
    app.workflows.runs.rows = vec![{
        let mut done = run(&["Passed"], false, false);
        done.pane = Some(pane);
        done
    }];
    assert!(app.workflows_cards().is_empty());
    app.workflows.runs.rows = vec![run(&["Failed"], false, false)];
    assert!(app.workflows_cards().is_empty());
}

#[test]
fn the_card_draws_its_steps_with_the_commands_it_was_started_with() {
    let (mut app, _) = app_with_real_tabs(1);
    app.refresh_layout();
    let mut failed = run(&["Passed", "Failed", "NotStarted"], false, false);
    failed.pane = Some(app.views[0].pane.clone());
    app.workflows.runs.rows = vec![failed];
    app.workflows.runs.remember(
        "r1",
        vec!["git pull".into(), "npm test".into(), "./deploy.sh".into()],
    );
    let mut scene = crate::app::gpu::UiScene::default();
    let colors = app.chrome_colors();
    app.workflows_run_draw(&mut scene, colors);
    let drawn: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    let has = |want: &str| drawn.iter().any(|t| t == want);
    assert!(has("Release") && has("Stopped at step 2"), "{drawn:?}");
    assert!(
        has("git pull") && has("npm test") && has("./deploy.sh"),
        "{drawn:?}"
    );
    assert!(has("Failed") && has("Not started"), "{drawn:?}");
    assert!(
        has("Run Again From Step 2") && has("Give to Agent\u{2026}"),
        "{drawn:?}"
    );
}

#[cfg(feature = "embedded")]
mod window {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn rows(app: &mut App) -> Vec<Run> {
        app.workflows_runs_read();
        app.workflows.runs.rows.clone()
    }

    #[test]
    fn a_failed_run_shows_where_it_stopped_and_run_again_goes_on_from_there() {
        let (mut app, _) = app_with_real_tabs(1);
        let dir = crate::test_support::unique_dir("wf-card");
        std::fs::create_dir_all(&dir).unwrap();
        app.rt
            .call(
                "workflow.save",
                json!({"id": "gate", "source": format!("name = 'Gate'\nplace = 'mac'\n[[steps]]\ncommand = 'touch {d}/one'\n[[steps]]\ncommand = 'test -f {d}/ready'\n[[steps]]\ncommand = 'touch {d}/three'\n", d = dir.display())}),
            )
            .expect("saved");
        app.open_workflows(None);
        app.workflows_activate(0);
        wait("the run to stop", || {
            rows(&mut app)
                .first()
                .is_some_and(|r| !r.active && r.problem_at().is_some())
        });
        app.refresh_layout();
        let row = app.workflows.runs.rows[0].clone();
        assert_eq!(row.verdict().0, "Stopped at step 2");
        assert!(row.pane.is_some());
        // The commands the list started it with are on the card.
        wait("its commands", || {
            app.workflows_runs_read();
            let id = app.workflows.runs.rows[0].id.clone();
            app.workflows.runs.commands_known(&id)
        });
        let cards = app.workflows_cards();
        assert_eq!(cards.len(), 1, "a card for the stopped run");
        // Fix what failed, and run again from there.
        std::fs::write(dir.join("ready"), "").unwrap();
        app.workflows_run_act(Hit::Again(row.id.clone()));
        wait("the run to finish", || {
            rows(&mut app).first().is_some_and(|r| r.done_for_test())
        });
        assert!(dir.join("three").exists());
        assert!(
            app.workflows_cards().is_empty(),
            "a run that passed has no card"
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn stop_on_the_card_ends_the_running_step_and_starts_nothing_after_it() {
        let (mut app, _) = app_with_real_tabs(1);
        let dir = crate::test_support::unique_dir("wf-card-stop");
        std::fs::create_dir_all(&dir).unwrap();
        app.rt
            .call(
                "workflow.save",
                json!({"id": "slow", "source": format!("name = 'Slow'\nplace = 'mac'\n[[steps]]\ncommand = 'touch {d}/started; sleep 30'\n[[steps]]\ncommand = 'touch {d}/after'\n", d = dir.display())}),
            )
            .expect("saved");
        app.open_workflows(None);
        app.workflows_activate(0);
        wait("the step to run", || dir.join("started").exists());
        app.workflows_runs_read();
        app.refresh_layout();
        let id = rows(&mut app)[0].id.clone();
        app.workflows_run_act(Hit::Stop(id));
        wait("the run to stop", || {
            rows(&mut app).first().is_some_and(|r| !r.active)
        });
        assert!(!dir.join("after").exists());
        assert_eq!(app.workflows.runs.rows[0].steps[1], StepState::NotStarted);
        crate::test_support::remove_own(dir).unwrap();
    }
}
