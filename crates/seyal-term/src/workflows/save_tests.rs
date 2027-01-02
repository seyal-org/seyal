//! Tests of Save as a workflow: what it starts from, the values made from a selection, and what
//! is written. Nothing runs when it is saved.

use super::{
    save::{Focus, Kind, Save, Step, slug},
    save_draw::{Hit, Layout},
    *,
};
use crate::app::{text_edit::EditCommand, ui_tests::app_with_real_tabs};

fn step(text: &str, on: bool) -> Step {
    Step {
        text: text.to_owned(),
        edit: Default::default(),
        on,
        note: None,
    }
}

fn select(save: &mut Save, at: usize, from: usize, to: usize) {
    let step = &mut save.steps[at];
    step.edit.with_editor(&mut step.text, false, 512, |editor| {
        editor.apply(EditCommand::SetCaret(from));
        editor.apply(EditCommand::ExtendTo(to));
    });
}

#[test]
fn a_name_makes_an_id_of_letters_digits_and_dashes() {
    assert_eq!(slug("Release the shop"), "release-the-shop");
    assert_eq!(slug("  Hello,   World!  "), "hello-world");
    assert_eq!(slug("!!!"), "workflow");
    assert_eq!(slug(&"a".repeat(100)).len(), 48);
}

#[test]
fn a_selection_becomes_a_value_and_the_same_name_is_asked_once() {
    let mut save = Save::new(
        vec![
            step("./deploy.sh v2.4.1 --to staging", true),
            step("echo v2.4.1", true),
        ],
        2,
        None,
    );
    select(&mut save, 0, 12, 18);
    save.value_name = "version".into();
    assert!(save.make_value(0));
    assert_eq!(save.steps[0].text, "./deploy.sh {{version}} --to staging");
    // The other place with the same name is the same value.
    select(&mut save, 1, 5, 11);
    save.value_name = "version".into();
    assert!(save.make_value(1));
    assert_eq!(save.steps[1].text, "echo {{version}}");
    assert_eq!(save.values.len(), 1, "asked once");
    let source = save.source();
    assert_eq!(source.matches("[[prompts]]").count(), 1, "{source}");
    assert_eq!(source.matches("[[steps]]").count(), 2, "{source}");
    // Nothing selected: no value, and a word on why.
    assert!(!save.make_value(0));
    assert!(save.wrong.is_some());
}

#[test]
fn a_value_nobody_uses_any_more_is_not_saved_and_a_step_left_out_is_not_either() {
    let mut save = Save::new(vec![step("echo a", true), step("false", false)], 2, None);
    save.values.push(super::save::Value {
        name: "unused".into(),
        kind: Kind::Text,
    });
    let source = save.source();
    assert!(!source.contains("unused"), "{source}");
    assert!(
        source.contains("echo a") && !source.contains("false"),
        "{source}"
    );
    assert_eq!(save.problem(), Some("Give it a name"));
    save.name = "A".into();
    assert_eq!(save.problem(), None);
    save.steps[0].on = false;
    assert_eq!(save.problem(), Some("Tick at least one step"));
}

#[test]
fn a_value_can_be_a_secret_and_quotes_in_a_command_survive_as_toml() {
    let mut save = Save::new(vec![step("echo \"it's\" \\ {{token}}", true)], 1, None);
    save.name = "Quoting \"x\"".into();
    save.values.push(super::save::Value {
        name: "token".into(),
        kind: Kind::Text,
    });
    save.cycle_kind(0);
    assert_eq!(save.values[0].kind, Kind::Secret);
    let source = save.source();
    assert!(source.contains("kind = \"secret\""), "{source}");
    assert!(source.contains("name = \"Quoting \\\"x\\\"\""), "{source}");
    assert!(
        source.contains("command = \"echo \\\"it's\\\" \\\\ {{token}}\""),
        "{source}"
    );
}

#[test]
fn every_control_of_the_form_hits_itself_in_small_windows_and_under_a_button() {
    let mut save = Save::new(
        (0..8)
            .map(|i| step(&format!("echo step {i}"), i != 2))
            .collect(),
        8,
        Some("/tmp/p".into()),
    );
    save.values.push(super::save::Value {
        name: "version".into(),
        kind: Kind::Text,
    });
    save.focus = Focus::Text(7);
    for anchor in [None, Some([300.0, 20.0, 30.0, 30.0])] {
        for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (480.0, 400.0)] {
            let layout = Layout::new(w, h, &save, anchor);
            assert!(layout.card[1] + layout.card[3] <= h + 0.5, "{w}x{h}");
            for (rect, hit) in &layout.controls {
                let [x, y, rw, rh] = *rect;
                let at = [x + rw / 2.0, y + rh / 2.0];
                assert_eq!(layout.hit(at).as_ref(), Some(hit), "{hit:?} at {w}x{h}");
            }
            assert!(layout.controls.iter().any(|(_, h)| *h == Hit::Save));
        }
    }
}

#[test]
fn the_form_draws_its_parts_and_says_that_nothing_runs() {
    let mut app = crate::app::ui_tests::empty_app();
    let mut save = Save::new(
        vec![step("git pull", true), step("npm tset", false)],
        2,
        None,
    );
    save.steps[1].note = Some("Failed, left out");
    save.name = "Release the shop".into();
    app.workflows.save = Some(save);
    app.overlay = Overlay::Workflows;
    let mut scene = crate::app::gpu::UiScene::default();
    app.workflows_draw(&mut scene, 1280.0, 760.0);
    let drawn: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    let has = |want: &str| drawn.iter().any(|t| t == want);
    assert!(
        has("Save as a workflow") && has("Name") && has("Steps"),
        "{drawn:?}"
    );
    assert!(
        has("Failed, left out") && has("Nothing runs when you save."),
        "{drawn:?}"
    );
    assert!(has("Ask each time") && has("Keep it in"), "{drawn:?}");
    assert!(has("Cancel") && has("Save"), "{drawn:?}");
    let spoken = format!("{:?}", app.workflows_accessible().rows);
    assert!(spoken.contains("Step 2, off"), "{spoken}");
}

#[cfg(feature = "embedded")]
mod window {
    use super::*;

    fn runs(app: &App) -> usize {
        app.rt
            .call("workflow.runs", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    }

    fn typed(app: &mut App, text: &str) {
        app.workflows_save_text(text);
    }

    #[test]
    fn an_empty_form_saves_a_workflow_and_nothing_runs() {
        let (mut app, _) = app_with_real_tabs(1);
        app.open_workflows(None);
        app.workflows_new();
        assert!(app.workflows.save.is_some());
        typed(&mut app, "Say hi");
        assert!(app.workflows_save_key(&WinitKey::Named(NamedKey::Tab), None));
        assert!(app.workflows_save_key(&WinitKey::Named(NamedKey::Tab), None));
        typed(&mut app, "printf hi");
        app.workflows_save();
        assert!(app.workflows.save.is_none(), "{:?}", app.workflows.message);
        assert_eq!(
            app.workflows.message.as_deref(),
            Some("Saved. Nothing ran.")
        );
        let got = app
            .rt
            .call("workflow.get", json!({"id": "say-hi"}))
            .expect("saved");
        assert_eq!(got["name"], "Say hi");
        assert_eq!(got["steps"][0]["command"], "printf hi");
        assert_eq!(runs(&app), 0);
        assert_eq!(app.workflows.items.len(), 1, "the list shows it");
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number_and_nothing_is_overwritten() {
        let (mut app, _) = app_with_real_tabs(1);
        for command in ["echo one", "echo two"] {
            app.open_workflows(None);
            app.workflows_new();
            typed(&mut app, "Same name");
            app.workflows.save.as_mut().unwrap().steps[0].text = command.to_owned();
            app.workflows_save();
            assert!(app.workflows.save.is_none(), "{:?}", app.workflows.message);
            app.overlay = Overlay::None;
            app.popover_transition = None;
        }
        let first = app
            .rt
            .call("workflow.get", json!({"id": "same-name"}))
            .unwrap();
        let second = app
            .rt
            .call("workflow.get", json!({"id": "same-name-2"}))
            .unwrap();
        assert_eq!(first["steps"][0]["command"], "echo one");
        assert_eq!(second["steps"][0]["command"], "echo two");
    }

    #[test]
    fn a_selected_part_is_saved_as_a_value_to_ask_for() {
        let (mut app, _) = app_with_real_tabs(1);
        app.open_workflows(None);
        app.workflows_new();
        typed(&mut app, "Show a version");
        {
            let save = app.workflows.save.as_mut().unwrap();
            save.steps[0].text = "printf %s v2.4.1".to_owned();
            select(save, 0, 10, 16);
            save.last_text = Some(0);
            save.value_name = "version".into();
            assert!(save.make_value(0));
        }
        app.workflows_save();
        assert!(app.workflows.save.is_none(), "{:?}", app.workflows.message);
        let got = app
            .rt
            .call("workflow.get", json!({"id": "show-a-version"}))
            .unwrap();
        assert_eq!(got["prompts"][0]["name"], "version");
        assert_eq!(got["steps"][0]["command"], "printf %s {{version}}");
    }

    #[test]
    fn it_starts_from_the_finished_commands_of_the_pane_and_leaves_a_failed_one_out() {
        let mut app = crate::app::ui_tests::empty_app();
        let dir = crate::test_support::unique_dir("wf-save");
        std::fs::create_dir_all(&dir).unwrap();
        let session = crate::app::workflows::ask_tests::type_it::shell_tab(&mut app, &dir);
        let wait = |app: &mut App, what: &str, mut done: Box<dyn FnMut(&mut App) -> bool>| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !done(app) {
                assert!(std::time::Instant::now() < end, "timed out: {what}");
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        };
        for (command, marker) in [
            ("echo first-ok", "first-ok"),
            ("false", ""),
            ("echo third-ok", "third-ok"),
        ] {
            let before = app.rt.screen(&session).map_or(0, |(s, _)| s.rows.len());
            let _ = before;
            wait(
                &mut app,
                "the prompt",
                Box::new({
                    let session = session.clone();
                    move |app: &mut App| {
                        app.rt
                            .call(
                                "session.wait",
                                json!({"session": session, "contains": "$ ", "timeout_ms": 200}),
                            )
                            .is_ok_and(|r| r["matched"] == true)
                    }
                }),
            );
            app.rt
                .call(
                    "session.type_text",
                    json!({"session": session, "text": format!("{command}\n")}),
                )
                .unwrap();
            if !marker.is_empty() {
                app.rt
                    .call(
                        "session.wait",
                        json!({"session": session, "contains": marker, "timeout_ms": 20000}),
                    )
                    .unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        app.open_workflows(None);
        app.workflows.session = Some(session);
        app.workflows_new();
        let save = app.workflows.save.as_ref().expect("a form");
        let texts: Vec<(&str, bool)> = save.steps.iter().map(|s| (s.text.as_str(), s.on)).collect();
        let at = |t: &str| texts.iter().position(|(s, _)| *s == t);
        assert!(
            at("echo first-ok").is_some() && at("echo third-ok").is_some(),
            "{texts:?}"
        );
        assert!(
            at("echo first-ok").unwrap() < at("echo third-ok").unwrap(),
            "in the order they ran"
        );
        assert_eq!(
            texts[at("false").expect("the failed one is listed")].1,
            false
        );
        assert!(texts.iter().filter(|(_, on)| *on).count() >= 2);
        crate::test_support::remove_own(dir).unwrap();
    }
}
