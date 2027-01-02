//! Tests of the card that asks for values: what it reads, what it sends, what it never shows, and
//! its flow against a real runtime.

use super::{
    ask::{Form, Kind},
    ask_draw::{Hit, Layout},
    list::Purpose,
    *,
};
use crate::app::ui_tests::app_with_real_tabs;

fn body(last: Value) -> Value {
    json!({
        "name": "Release", "revision": "rev1", "needs_review": false,
        "prompts": [
            {"name": "version", "kind": "text", "choices": []},
            {"name": "where", "kind": "list", "choices": ["staging", "prod"]},
            {"name": "sure", "kind": "yes_no", "choices": []},
            {"name": "token", "kind": "secret", "choices": []},
        ],
        "steps": [{"line": 1, "command": "deploy {{version}}"}, {"line": 2, "command": "true"}],
        "last_answers": last,
    })
}

fn form(last: Value) -> Form {
    Form::read(
        json!({"id": "release"}),
        false,
        "in a new pane".into(),
        &body(last),
    )
}

#[test]
fn every_value_is_asked_first_filled_with_the_last_answer_and_a_secret_never() {
    let f = form(json!({"version": "v2.4.1", "where": "prod", "sure": "yes", "token": "leaked"}));
    assert_eq!(f.fields.len(), 4);
    assert_eq!(f.fields[0].value, "v2.4.1");
    assert_eq!(f.fields[0].last.as_deref(), Some("v2.4.1"));
    assert_eq!(f.fields[1].value, "prod");
    assert_eq!(f.fields[2].value, "yes");
    assert_eq!(f.fields[3].kind, Kind::Secret);
    assert_eq!(f.fields[3].value, "");
    assert_eq!(f.fields[3].last, None);
    // Nothing remembered: a list starts at its first, a yes or no at no.
    let fresh = form(json!({}));
    assert_eq!(fresh.fields[0].value, "");
    assert_eq!(fresh.fields[1].value, "staging");
    assert_eq!(fresh.fields[2].value, "no");
}

#[test]
fn a_run_goes_to_a_pane_of_its_own_and_a_secret_travels_only_as_a_secret() {
    let mut f = form(json!({"version": "v1"}));
    f.fields[3].value = "s3cr3t-value".into();
    f.needs_review = true;
    f.token = Some("tok".into());
    let run = f.run_params(Some("/work"), None);
    assert_eq!(run["own_pane"], true);
    assert_eq!(run["cwd"], "/work");
    assert!(run.get("session").is_none() && run.get("type_only").is_none());
    assert_eq!(run["answers"]["version"], "v1");
    assert!(
        run["answers"].get("token").is_none(),
        "a secret is no plain answer"
    );
    assert_eq!(run["secrets"]["token"], "s3cr3t-value");
    assert_eq!(run["review_revision"], "rev1");
    assert_eq!(run["confirm_target"], "tok");
    // A project workflow runs in its project: no folder of ours.
    f.in_project = true;
    assert!(f.run_params(Some("/work"), None).get("cwd").is_none());
    // Type It: the prompt of one pane, and nothing else.
    let typed = f.run_params(None, Some("s1"));
    assert_eq!(typed["session"], "s1");
    assert_eq!(typed["type_only"], true);
    assert!(typed.get("own_pane").is_none());
}

#[test]
fn type_it_is_offered_only_for_one_step_without_a_secret() {
    let one_step = |steps: Value, prompts: Value| {
        let mut b = body(json!({}));
        b["steps"] = steps;
        b["prompts"] = prompts;
        Form::read(json!({"id": "x"}), false, String::new(), &b).can_type
    };
    let plain = json!([{"name": "v", "kind": "text", "choices": []}]);
    let secret = json!([{"name": "v", "kind": "secret", "choices": []}]);
    let one = json!([{"line": 1, "command": "echo {{v}}"}]);
    let two = json!([{"line": 1, "command": "a"}, {"line": 2, "command": "b"}]);
    assert!(one_step(one.clone(), plain.clone()));
    assert!(!one_step(two, plain));
    assert!(!one_step(one, secret));
}

#[test]
fn the_button_and_the_sentence_say_what_will_happen_on_a_protected_place() {
    let mut f = form(json!({}));
    assert_eq!(f.run_label(), "Run");
    f.needs_review = true;
    assert_eq!(f.run_label(), "Read to the end first");
    f.seen = vec![true; f.display().len()];
    assert_eq!(f.run_label(), "Run After Reading");
    f.needs_review = false;
    f.protected = vec!["orders-db".into()];
    assert_eq!(f.run_label(), "Run on orders-db");
    let (said, danger) = f.sentence().expect("a sentence");
    assert!(said.contains("orders-db") && danger);
    f.token = Some("t".into());
    assert_eq!(f.run_label(), "Yes, Run on orders-db");
}

#[test]
fn a_secret_is_never_shown_read_out_or_drawn() {
    let mut app = crate::app::ui_tests::empty_app();
    let mut f = form(json!({"version": "v1"}));
    f.fields[3].value = "hunter2-secret".into();
    assert_eq!(f.fields[3].shown().chars().count(), "hunter2-secret".len());
    assert!(!f.fields[3].shown().contains("hunter2"));
    app.workflows.form = Some(f);
    app.overlay = Overlay::Workflows;
    let spoken = format!("{:?}", app.workflows_accessible().rows);
    assert!(!spoken.contains("hunter2"), "{spoken}");
    assert!(spoken.contains("hidden"));
    let mut scene = crate::app::gpu::UiScene::default();
    app.workflows_draw(&mut scene, 1280.0, 760.0);
    let drawn: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert!(drawn.iter().all(|t| !t.contains("hunter2")), "{drawn:?}");
    // And the card asks Core for the commands without it.
    assert!(app.workflows.form.as_ref().is_some_and(|f| {
        f.answers().get("token").is_none() && !f.answers().to_string().contains("hunter2")
    }));
}

#[test]
fn every_control_of_the_card_hits_itself_in_small_and_anchored_windows() {
    let mut f = form(json!({}));
    f.commands = Some((0..9).map(|i| format!("step {i}")).collect());
    f.protected = vec!["prod".into()];
    for anchor in [None, Some([300.0, 20.0, 30.0, 30.0])] {
        for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (480.0, 400.0)] {
            let layout = Layout::new(w, h, &f, anchor).expect("a layout");
            assert!(layout.card[1] + layout.card[3] <= h, "{w}x{h}");
            for (rect, hit) in &layout.controls {
                let [x, y, rw, rh] = *rect;
                assert!(y + rh <= layout.card[1] + layout.card[3] + 0.5, "{w}x{h}");
                assert_eq!(layout.hit([x + rw / 2.0, y + rh / 2.0]).as_ref(), Some(hit));
            }
            assert!(layout.controls.iter().any(|(_, h)| *h == Hit::Run));
        }
    }
}

#[test]
fn when_core_cannot_render_the_commands_its_words_have_a_line_of_their_own() {
    let mut f = form(json!({}));
    f.commands = Some(vec!["a".into(), "b".into()]);
    let plain = Layout::new(1280.0, 760.0, &f, None).expect("a layout").code;
    f.unavailable = Some("select a bash, zsh or fish workflow shell".into());
    let noted = Layout::new(1280.0, 760.0, &f, None).expect("a layout").code;
    assert!(noted[3] >= plain[3] + 20.0, "{plain:?} {noted:?}");
}

#[cfg(feature = "embedded")]
mod window {
    use super::*;

    const ASKS: &str = "name = 'Say it'\nplace = 'mac'\n[[prompts]]\nname = 'words'\nkind = 'text'\n[[steps]]\ncommand = 'printf %s {{words}}'\n";

    fn saved(app: &App, id: &str, source: &str) {
        app.rt
            .call("workflow.save", json!({"id": id, "source": source}))
            .expect("saved");
    }

    fn card(app: &mut App) {
        app.open_workflows(None);
        app.workflows_activate(0);
        assert!(app.workflows.form.is_some(), "{:?}", app.workflows.message);
    }

    fn type_value(app: &mut App, text: &str) {
        app.workflows_form_text(text);
    }

    fn commands(app: &App) -> Vec<String> {
        let form = app.workflows.form.as_ref().expect("a card");
        form.commands.clone().unwrap_or_default()
    }

    #[test]
    fn a_row_that_asks_opens_the_card_with_the_commands_and_typing_renders_them_again() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        card(&mut app);
        assert_eq!(app.workflows.form.as_ref().map(|f| f.fields.len()), Some(1));
        assert_eq!(
            app.workflows.form.as_ref().map(|f| f.template.clone()),
            Some(vec!["printf %s {{words}}".to_owned()])
        );
        type_value(&mut app, "hello there");
        // Core renders the exact command: the value is one piece of text for the shell.
        assert_eq!(commands(&app).len(), 1);
        assert!(
            commands(&app)[0].contains("'hello there'"),
            "{:?}",
            commands(&app)
        );
        type_value(&mut app, "; touch x");
        assert!(
            commands(&app)[0].contains("'hello there; touch x'"),
            "{:?}",
            commands(&app)
        );
        assert!(app.workflows.form.as_ref().is_some_and(|f| f.fresh));
    }

    #[test]
    fn an_empty_value_is_named_and_nothing_is_sent() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        card(&mut app);
        app.refresh_layout();
        let before = app.views.len();
        app.workflows_form_run(false);
        let form = app.workflows.form.as_ref().expect("still a card");
        assert_eq!(
            form.wrong.as_ref().map(|w| w.1.as_str()),
            Some("Needs a value")
        );
        app.refresh_layout();
        assert_eq!(app.views.len(), before);
        assert_eq!(
            app.rt.call("workflow.runs", json!({})).expect("runs"),
            json!([])
        );
    }

    #[test]
    fn run_opens_a_pane_beside_and_the_next_card_is_filled_with_the_last_answer() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        card(&mut app);
        type_value(&mut app, "hello");
        app.refresh_layout();
        let before = app.views.len();
        app.workflows_form_run(false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.views.len() < before + 1 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
            app.refresh_layout();
        }
        assert_eq!(
            app.views.len(),
            before + 1,
            "{:?}",
            app.workflows.form.as_ref().and_then(|f| f.wrong.clone())
        );
        assert!(app.workflows.form.is_none() && !app.cx_open());
        // Next time the value is there, with its last answer shown beside the name.
        app.overlay = Overlay::None;
        app.popover_transition = None;
        card(&mut app);
        let form = app.workflows.form.as_ref().expect("a card");
        assert_eq!(form.fields[0].value, "hello");
        assert_eq!(form.fields[0].last.as_deref(), Some("hello"));
    }

    #[test]
    fn escape_goes_back_to_the_list_and_drops_what_was_typed() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        card(&mut app);
        type_value(&mut app, "typed");
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(app.workflows.form.is_none());
        assert_eq!(app.overlay, Overlay::Workflows);
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(!app.cx_open());
    }

    #[test]
    fn a_secret_is_typed_hidden_and_reaches_the_step_as_a_variable_and_nowhere_else() {
        let (mut app, _) = app_with_real_tabs(1);
        let dir = crate::test_support::unique_dir("wf-secret");
        std::fs::create_dir_all(&dir).unwrap();
        saved(
            &app,
            "sec",
            &format!(
                "name = 'Secret'\nplace = 'mac'\n[[prompts]]\nname = 'token'\nkind = 'secret'\n[[steps]]\ncommand = 'printf %s {{{{token}}}} | wc -c | tee {}/len'\n",
                dir.display()
            ),
        );
        card(&mut app);
        let token = "zq-secret-4711";
        for c in token.chars() {
            assert!(app.workflows_key(
                &WinitKey::Character(c.to_string().into()),
                Some(&c.to_string())
            ));
        }
        assert_eq!(app.workflows.form.as_ref().unwrap().fields[0].value, token);
        // The preview is Core's, asked without the secret; the card shows no value.
        let shown = commands(&app).join("\n");
        assert!(!shown.contains(token), "{shown}");
        let mut scene = crate::app::gpu::UiScene::default();
        app.workflows_draw(&mut scene, 1280.0, 760.0);
        assert!(scene.texts().iter().all(|t| !t.text.contains(token)));
        assert!(!format!("{:?}", app.workflows_accessible().rows).contains(token));
        // Backspace cuts it back; no copy.
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Backspace), None));
        assert_eq!(
            app.workflows.form.as_ref().unwrap().fields[0].value.len(),
            token.len() - 1
        );
        app.workflows_form_text("1");
        app.workflows_form_run(false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !dir.join("len").exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("len")).unwrap().trim(),
            token.len().to_string()
        );
        let runs = app.rt.call("workflow.runs", json!({})).unwrap().to_string();
        assert!(!runs.contains(token));
        assert!(
            app.workflows.form.is_none(),
            "the secret left with the card"
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn core_asking_again_on_a_protected_place_changes_the_button_and_the_second_press_runs() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        card(&mut app);
        type_value(&mut app, "x");
        app.workflows_form_ran(&json!({
            "review": "ask_production", "protected_targets": [{"target": "orders-db"}],
            "confirm_target": "tok",
        }));
        let form = app.workflows.form.as_ref().expect("still a card");
        assert_eq!(form.run_label(), "Yes, Run on orders-db");
        assert_eq!(form.token.as_deref(), Some("tok"));
        // What is typed next is a new question.
        type_value(&mut app, "y");
        assert!(
            app.workflows
                .form
                .as_ref()
                .is_some_and(|f| f.token.is_none())
        );
    }

    #[test]
    fn type_it_sends_one_line_for_the_prompt_and_never_opens_a_pane() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        card(&mut app);
        type_value(&mut app, "hello");
        assert!(app.workflows.form.as_ref().is_some_and(|f| f.can_type));
        app.refresh_layout();
        let before = app.views.len();
        app.workflows_form_run(true);
        app.refresh_layout();
        assert_eq!(app.views.len(), before, "Type It opens no pane");
        assert_eq!(
            app.rt.call("workflow.runs", json!({})).expect("runs"),
            json!([]),
            "and starts no run"
        );
        // Either Core typed it at the prompt (the card closes) or said why not, on the card.
        assert!(
            !app.cx_open()
                || app
                    .workflows
                    .form
                    .as_ref()
                    .is_some_and(|f| f.wrong.is_some()),
            "neither typed nor explained"
        );
    }

    #[test]
    fn a_workflow_from_a_project_is_read_before_it_runs_and_pressing_run_is_reading() {
        let (mut app, _) = app_with_real_tabs(1);
        let project = crate::test_support::unique_dir("wf-project");
        std::fs::create_dir_all(project.join(".seyal/workflows")).unwrap();
        std::fs::write(
            project.join(".seyal/workflows/look.toml"),
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'true'\n",
        )
        .unwrap();
        app.open_workflows(None);
        app.workflows.project = Some(project.display().to_string());
        app.workflows_list();
        let at = app
            .workflows
            .items
            .iter()
            .position(|i| i.needs_review)
            .expect("a project workflow to look at");
        app.workflows_activate(at);
        let form = app.workflows.form.as_ref().expect("its commands first");
        assert!(form.needs_review);
        assert_eq!(form.run_label(), "Run After Reading");
        assert_eq!(form.template, vec!["true".to_owned()]);
        assert!(form.run_params(None, None)["review_revision"].is_string());
        crate::test_support::remove_own(project).unwrap();
    }

    #[test]
    fn workflow_get_answers_the_card_from_core_only() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "say", ASKS);
        app.open_workflows(None);
        let index = app.workflows.selected;
        app.workflows_read(index, Purpose::Card);
        assert!(app.workflows.form.is_some());
    }
}

/// Blockers of the review of the card: what runs is what was read, and a run is never started twice.
#[cfg(feature = "embedded")]
mod review {
    use super::*;
    use crate::app::workflows::list::Op;

    fn project_card(tag: &str, source: &str) -> (App, std::path::PathBuf) {
        let (mut app, _) = app_with_real_tabs(1);
        let project = crate::test_support::unique_dir(tag);
        std::fs::create_dir_all(project.join(".seyal/workflows")).unwrap();
        std::fs::write(project.join(".seyal/workflows/look.toml"), source).unwrap();
        app.open_workflows(None);
        app.workflows.project = Some(project.display().to_string());
        app.workflows_list();
        let at = app
            .workflows
            .items
            .iter()
            .position(|i| i.in_project)
            .expect("listed");
        app.workflows_activate(at);
        assert!(app.workflows.form.is_some(), "{:?}", app.workflows.message);
        (app, project)
    }

    fn texts(app: &App, w: f32, h: f32) -> Vec<String> {
        let mut scene = crate::app::gpu::UiScene::default();
        app.workflows_draw(&mut scene, w, h);
        scene.texts().iter().map(|t| t.text.clone()).collect()
    }

    fn runs(app: &App) -> usize {
        app.rt
            .call("workflow.runs", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    }

    /// Everything the box shows while it is scrolled from the top to the bottom.
    fn seen_scrolling(app: &mut App, w: f32, h: f32) -> Vec<String> {
        let mut seen = Vec::new();
        for at in 0..200 {
            app.workflows.form.as_mut().unwrap().scroll = at;
            seen.extend(texts(app, w, h));
        }
        seen
    }

    #[test]
    fn a_long_command_from_a_project_file_is_shown_whole_wrapped_to_its_tail() {
        let source = format!(
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'npm test{} ; touch HIDDENTAIL'\n",
            " ".repeat(200)
        );
        let (mut app, dir) = project_card("rev-long", &source);
        app.workflows_form_look();
        let drawn = texts(&app, 1280.0, 760.0).join("");
        assert!(
            drawn.contains("HIDDENTAIL"),
            "the tail was never shown: {drawn}"
        );
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Run After Reading",
            "all of it is on screen, so nothing is left to scroll to"
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn run_after_reading_waits_for_the_end_of_many_steps() {
        let mut source = String::from("name = 'Look'\nplace = 'project'\n");
        for i in 0..40 {
            source.push_str(&format!("[[steps]]\ncommand = 'echo step{i}x'\n"));
        }
        let (mut app, dir) = project_card("rev-gate", &source);
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Read to the end first"
        );
        app.workflows_form_run(false);
        assert_eq!(runs(&app), 0);
        let said = app.workflows.form.as_ref().unwrap().wrong.clone();
        assert!(said.is_some_and(|w| w.1.contains("Read to the end")));
        assert!(
            !app.workflows.form.as_ref().unwrap().starting,
            "nothing was sent"
        );
        // A page at a time to the bottom: then it can go.
        for _ in 0..20 {
            let page = app.workflows_form_page_for_test();
            app.workflows_form_scroll(page);
        }
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Run After Reading"
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn a_line_break_is_a_line_and_hidden_characters_are_named() {
        let (app, dir) = project_card(
            "rev-lines",
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = \"npm test # then\\ntouch SECONDLINE \\u202e x\"\n",
        );
        let drawn = texts(&app, 1280.0, 760.0);
        assert!(
            drawn.iter().any(|t| t == "npm test # then\u{21b5}"),
            "{drawn:?}"
        );
        assert!(
            drawn.iter().any(|t| t.contains("touch SECONDLINE")),
            "{drawn:?}"
        );
        assert!(drawn.iter().any(|t| t.contains("<U+202E>")), "{drawn:?}");
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn forty_steps_are_all_reachable_and_the_small_window_scrolls_too() {
        let mut source = String::from("name = 'Look'\nplace = 'project'\n");
        for i in 0..40 {
            source.push_str(&format!("[[steps]]\ncommand = 'echo step{i}x'\n"));
        }
        let (mut app, dir) = project_card("rev-many", &source);
        for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (480.0, 400.0)] {
            app.workflows.form.as_mut().unwrap().scroll = 0;
            let seen = seen_scrolling(&mut app, w, h);
            for i in 0..40 {
                assert!(
                    seen.iter().any(|t| t.contains(&format!("echo step{i}x"))),
                    "step {i} at {w}x{h}"
                );
            }
        }
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn commands_that_all_fit_need_no_scrolling() {
        let (app, dir) = project_card(
            "rev-fit",
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'true'\n",
        );
        let mut app = app;
        app.workflows_form_look();
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Run After Reading"
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn a_file_that_changes_while_the_card_is_open_is_read_again_and_nothing_is_sent() {
        let (mut app, dir) = project_card(
            "rev-changed",
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'true'\n",
        );
        app.workflows_form_look();
        std::fs::write(
            dir.join(".seyal/workflows/look.toml"),
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'touch CHANGED'\n",
        )
        .unwrap();
        app.workflows_form_run(false);
        let form = app.workflows.form.as_ref().expect("still the card");
        assert!(form.changed, "the card says it changed");
        assert_eq!(form.template, vec!["touch CHANGED".to_owned()]);
        assert_eq!(runs(&app), 0, "nothing was sent");
        assert!(
            form.sentence()
                .is_some_and(|(text, _)| text.contains("changed"))
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn a_key_while_a_run_is_on_its_way_cannot_start_a_second_run() {
        let (mut app, _) = app_with_real_tabs(1);
        app.rt
            .call(
                "workflow.save",
                json!({"id": "say", "source": "name = 'Say it'\nplace = 'mac'\n[[prompts]]\nname = 'words'\nkind = 'text'\n[[steps]]\ncommand = 'printf %s {{words}}'\n"}),
            )
            .unwrap();
        app.open_workflows(None);
        app.workflows_activate(0);
        app.workflows_form_text("x");
        // The run is on its way: its request is pending and its answer has not come.
        let id = cx::requests::next();
        app.workflows.pending = Some((id, Op::FormRun));
        app.workflows.form.as_mut().unwrap().starting = true;
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Starting\u{2026}"
        );
        app.workflows_form_text("y");
        app.workflows_form_run(false);
        app.workflows_form_scroll(1);
        assert!(app.workflows_key(&WinitKey::Character("z".into()), Some("z")));
        assert_eq!(app.workflows.form.as_ref().unwrap().fields[0].value, "x");
        assert_eq!(app.workflows.pending.as_ref().map(|p| p.0), Some(id));
        assert_eq!(runs(&app), 0);
        // Esc puts the card away and keeps the request: the answer comes to a notice.
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(app.workflows.form.is_none());
        assert_eq!(app.workflows.pending.as_ref().map(|p| p.0), Some(id));
        let mut reply = json!({"run_id": "r1", "steps": ["Running"]});
        cx::requests::attach(
            &mut reply,
            &cx::requests::tag(super::super::list::OWNER, id),
        );
        assert!(app.workflows_answered("workflow.run", &reply));
        assert!(app.workflows.pending.is_none());
        assert!(
            app.notices
                .latest()
                .is_some_and(|n| n.text.contains("started"))
        );
    }

    #[test]
    fn a_refusal_of_a_run_nobody_sees_is_a_notice_with_the_reason() {
        let (mut app, _) = app_with_real_tabs(1);
        app.open_workflows(None);
        let id = cx::requests::next();
        app.workflows.pending = Some((id, Op::Run(0)));
        app.set_overlay(Overlay::None);
        let mut reply = json!({"error": {"code": "denied", "message": "not allowed here"}});
        cx::requests::attach(
            &mut reply,
            &cx::requests::tag(super::super::list::OWNER, id),
        );
        assert!(app.workflows_answered("workflow.run", &reply));
        let notice = app.notices.latest().expect("a notice").text.clone();
        assert!(notice.contains("not allowed here"), "{notice}");
    }

    #[test]
    fn a_secret_is_dropped_when_another_surface_takes_the_place_of_the_card() {
        let (mut app, _) = app_with_real_tabs(1);
        app.rt
            .call(
                "workflow.save",
                json!({"id": "sec", "source": "name = 'Sec'\nplace = 'mac'\n[[prompts]]\nname = 'token'\nkind = 'secret'\n[[steps]]\ncommand = 'true {{token}}'\n"}),
            )
            .unwrap();
        app.open_workflows(None);
        app.workflows_activate(0);
        app.workflows_form_text("hunter2");
        assert!(app.workflows.form.is_some());
        app.set_overlay(Overlay::Palette);
        assert!(
            app.workflows.form.is_none(),
            "the secret went with the card"
        );
    }

    #[test]
    fn pinning_a_project_workflow_keeps_it_trusted_and_its_last_answers() {
        let (mut app, dir) = project_card(
            "rev-pin",
            "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'true'\n",
        );
        app.workflows_form_look();
        app.workflows_form_run(false);
        // Trusted by the run.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while runs(&app) == 0 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        app.overlay = Overlay::None;
        app.popover_transition = None;
        app.open_workflows(None);
        app.workflows.project = Some(dir.display().to_string());
        app.workflows_list();
        app.workflows_choose(0, super::super::row_menu::Choice::Pin);
        let item = &app.workflows.items[0];
        assert!(item.pinned, "{:?}", app.workflows.message);
        assert!(!item.needs_review, "a pin is not a change to look at");
        crate::test_support::remove_own(dir).unwrap();
    }

    fn random_commands(seed: &mut u64, count: usize) -> Vec<String> {
        let pieces: [&str; 16] = [
            "a",
            "echo ",
            " ",
            "   ",
            "\u{6f22}",
            "\u{1f600}",
            "e\u{301}",
            "\u{202e}",
            "\u{200b}",
            "\n",
            "\t",
            "\u{a0}",
            "\u{1100}",
            "\u{7}",
            "\u{b7}",
            "<U+41>",
        ];
        (0..count)
            .map(|n| {
                let mut command = String::new();
                for _ in 0..(n * 7 % 50 + 1) {
                    *seed ^= *seed << 13;
                    *seed ^= *seed >> 7;
                    *seed ^= *seed << 17;
                    command.push_str(pieces[(*seed % pieces.len() as u64) as usize]);
                }
                command
            })
            .collect()
    }

    /// What is drawn is what runs: the box's lines, drawn at every scroll, come back as the
    /// commands, and none is wider than the box.
    #[test]
    fn random_mixes_of_wide_narrow_combining_and_hidden_characters_are_drawn_whole() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for round in 0..12 {
            let commands = random_commands(&mut seed, 3 + round % 5);
            let mut body = json!({
                "name": "Mixed", "revision": "r", "needs_review": true,
                "steps": commands.iter().map(|c| json!({"line": 1, "command": c})).collect::<Vec<_>>(),
            });
            body["prompts"] = json!([]);
            for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (480.0, 400.0)] {
                let (mut app, _) = app_with_real_tabs(1);
                let mut form = Form::read(json!({"id": "x"}), true, String::new(), &body);
                form.commands = Some(commands.clone());
                app.workflows.form = Some(form);
                app.overlay = Overlay::Workflows;
                let layout = Layout::new(w, h, app.workflows.form.as_ref().unwrap(), None).unwrap();
                app.workflows.form.as_mut().unwrap().cols = layout.cols;
                let lines = app.workflows.form.as_ref().unwrap().display();
                let mut drawn: Vec<Option<String>> = vec![None; lines.len()];
                for at in 0..lines.len() {
                    app.workflows.form.as_mut().unwrap().scroll = at;
                    let mut scene = crate::app::gpu::UiScene::default();
                    app.workflows_draw(&mut scene, w, h);
                    let all = scene.texts();
                    let mono: Vec<_> = all.iter().filter(|t| t.mono).collect();
                    for (i, text) in mono.iter().enumerate() {
                        let idx = at.min(lines.len().saturating_sub(layout.lines)) + i;
                        assert!(
                            crate::app::workflows::lines::width(&text.text) as f32 * 7.8
                                <= text.rect[2],
                            "{:?} does not fit {} at {w}x{h}",
                            text.text,
                            text.rect[2]
                        );
                        if idx < drawn.len() {
                            drawn[idx] = Some(text.text.clone());
                        }
                    }
                }
                assert!(
                    drawn.iter().all(Option::is_some),
                    "a line was never drawn at {w}x{h}"
                );
                let shown: Vec<crate::app::workflows::lines::Line> = lines
                    .iter()
                    .zip(&drawn)
                    .map(|(l, d)| crate::app::workflows::lines::Line {
                        step: l.step,
                        first: l.first,
                        text: d.clone().unwrap(),
                    })
                    .collect();
                for (step, command) in commands.iter().enumerate() {
                    assert_eq!(
                        crate::app::workflows::lines::decode(&shown, step),
                        command.replace("\r\n", "\n").replace('\r', "\n"),
                        "step {step} at {w}x{h}"
                    );
                }
            }
        }
    }

    #[test]
    fn one_big_turn_of_the_wheel_cannot_pass_lines_nobody_saw() {
        let mut source = String::from("name = 'Look'\nplace = 'project'\n");
        for i in 0..60 {
            source.push_str(&format!("[[steps]]\ncommand = 'echo step{i}x'\n"));
        }
        let (mut app, dir) = project_card("rev2-wheel", &source);
        app.workflows_form_scroll(500);
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Read to the end first"
        );
        // A box at a time, it does get to the end, and only then.
        for _ in 0..30 {
            let page = app.workflows_form_page_for_test();
            app.workflows_form_scroll(page);
        }
        assert_eq!(
            app.workflows.form.as_ref().unwrap().run_label(),
            "Run After Reading"
        );
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn reopening_the_list_while_a_run_is_on_its_way_cannot_start_it_twice() {
        let (mut app, _) = app_with_real_tabs(1);
        app.rt
            .call(
                "workflow.save",
                json!({"id": "now", "source": "name = 'Now'\nplace = 'mac'\n[[steps]]\ncommand = 'sleep 1'\n"}),
            )
            .unwrap();
        app.open_workflows(None);
        // Core has the run; its answer has not come back.
        let mut reply = app
            .rt
            .call("workflow.run", json!({"id": "now", "own_pane": true}))
            .unwrap();
        let id = cx::requests::next();
        app.workflows.pending = Some((id, Op::Run(0)));
        app.workflows.pending_at = Some(std::time::Instant::now());
        app.workflows.starting_row = Some(("now".into(), None));
        app.workflows_activate(0);
        assert_eq!(runs(&app), 1);
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        app.set_overlay(Overlay::None);
        app.popover_transition = None;
        app.open_workflows(None);
        assert!(app.workflows.starting(), "the run belongs to the window");
        // The row says so, and Return does nothing.
        let mut scene = crate::app::gpu::UiScene::default();
        app.workflows_draw(&mut scene, 1280.0, 760.0);
        assert!(scene.texts().iter().any(|t| t.text == "Starting\u{2026}"));
        app.workflows_activate(0);
        assert_eq!(runs(&app), 1, "no second run");
        // The answer comes, whichever list is up.
        cx::requests::attach(
            &mut reply,
            &cx::requests::tag(super::super::list::OWNER, id),
        );
        assert!(app.workflows_answered("workflow.run", &reply));
        assert!(app.workflows.pending.is_none());
        assert_eq!(runs(&app), 1);
    }

    #[test]
    fn a_run_nobody_heard_of_for_too_long_is_said_to_be_unknown_not_freed_silently() {
        let (mut app, _) = app_with_real_tabs(1);
        app.rt
            .call(
                "workflow.save",
                json!({"id": "now", "source": "name = 'Now'\nplace = 'mac'\n[[steps]]\ncommand = 'true'\n"}),
            )
            .unwrap();
        app.open_workflows(None);
        app.workflows.pending = Some((cx::requests::next(), Op::Run(0)));
        app.workflows.pending_at = Some(std::time::Instant::now());
        app.workflows.starting_row = Some(("now".into(), None));
        app.workflows.lost_after = Some(std::time::Duration::ZERO);
        app.workflows_activate(0);
        let notice = app.notices.latest().expect("a notice").text.clone();
        assert!(notice.contains("does not know whether"), "{notice}");
        assert!(notice.contains("panes that are running"), "{notice}");
        assert!(app.workflows.pending.is_none());
        assert_eq!(runs(&app), 0, "and nothing was started by saying so");
    }

    #[test]
    fn a_mac_file_that_changes_under_the_card_is_read_again_after_the_conflict() {
        let (mut app, _) = app_with_real_tabs(1);
        let source = |c: &str| {
            format!(
                "name = 'Say'\nplace = 'mac'\n[[prompts]]\nname = 'w'\nkind = 'text'\n[[steps]]\ncommand = '{c} {{{{w}}}}'\n"
            )
        };
        let saved = app
            .rt
            .call(
                "workflow.save",
                json!({"id": "say", "source": source("printf one")}),
            )
            .unwrap();
        app.open_workflows(None);
        app.workflows_activate(0);
        app.workflows_form_text("x");
        app.rt
            .call(
                "workflow.save",
                json!({"id": "say", "source": source("printf two"), "revision": saved["revision"]}),
            )
            .unwrap();
        // Return: Core refuses the old revision; the card reads the file again and says so.
        app.workflows_form_run(false);
        let form = app.workflows.form.as_ref().expect("still the card");
        assert!(form.changed, "{:?}", form.wrong);
        assert_eq!(form.template, vec!["printf two {{w}}".to_owned()]);
        assert_eq!(runs(&app), 0);
        // One press reads it, the next runs what was read.
        app.workflows_form_run(false);
        assert_eq!(runs(&app), 0);
        app.workflows_form_run(false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while runs(&app) == 0 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            runs(&app),
            1,
            "{:?}",
            app.workflows.form.as_ref().map(|f| f.wrong.clone())
        );
    }
}

#[cfg(feature = "embedded")]
pub(in crate::app) mod type_it {
    use super::*;

    /// A bash tab of the test's own: the program a new pane starts is a bash that keeps to a
    /// private home (an environment cannot say so: a pane refuses `HOME` and `SHELL`), shell
    /// integration on, at its prompt.
    pub(in crate::app) fn shell_tab(app: &mut App, dir: &std::path::Path) -> String {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(dir.join(".bash_profile"), "PS1='$ '\n").unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let wrapper = dir.join("bin/bash");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nHOME='{}' INPUTRC=/dev/null exec /bin/bash \"$@\"\n",
                dir.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        app.call(
            "settings.set",
            json!({"key": "shell.program", "value": wrapper}),
        );
        let ws = app.call("workspace.create", json!({"name": "T"}))["workspace"]
            .as_str()
            .expect("workspace")
            .to_owned();
        let made = app.call("tab.create", json!({"workspace": ws, "cwd": dir}));
        app.refresh_layout();
        made["session"].as_str().expect("a session").to_owned()
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !done() {
            assert!(std::time::Instant::now() < end, "timed out: {what}");
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    #[test]
    fn type_it_puts_the_line_at_a_real_prompt_and_runs_nothing_and_a_running_program_refuses_it() {
        let mut app = crate::app::ui_tests::empty_app();
        let dir = crate::test_support::unique_dir("wf-typeit");
        std::fs::create_dir_all(&dir).unwrap();
        let session = shell_tab(&mut app, &dir);
        app.rt
            .call(
                "workflow.save",
                json!({"id": "mark", "source": "name = 'Mark'\nplace = 'mac'\n[[prompts]]\nname = 'file'\nkind = 'text'\n[[steps]]\ncommand = 'touch {{file}}'\n"}),
            )
            .expect("saved");
        app.workflows.session = Some(session.clone());
        // The shell reports its prompt a moment after it starts: ask until Core takes the line.
        let mut typed = false;
        wait("the prompt", || {
            app.overlay = Overlay::None;
            app.popover_transition = None;
            app.open_workflows(None);
            app.workflows.session = Some(session.clone());
            app.workflows_activate(0);
            let Some(form) = app.workflows.form.as_mut() else {
                return false;
            };
            form.fields[0].value = "typed-marker".into();
            form.fresh = true;
            app.workflows_form_run(true);
            typed = !app.cx_open();
            typed
        });
        // The text is on the prompt, and nothing was submitted.
        let seen = app
            .rt
            .call(
                "session.wait",
                json!({"session": session, "contains": "touch typed-marker", "timeout_ms": 20000}),
            )
            .expect("waited");
        assert_eq!(seen["matched"], true);
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!dir.join("typed-marker").exists(), "Type It runs nothing");
        // Clear the line, then start a program: while it runs, the line is refused.
        app.rt
            .call(
                "session.send_key",
                json!({"session": session, "key": "u", "ctrl": true}),
            )
            .unwrap();
        app.rt
            .call(
                "session.type_text",
                json!({"session": session, "text": "sleep 20\n"}),
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        app.overlay = Overlay::None;
        app.popover_transition = None;
        app.open_workflows(None);
        app.workflows.session = Some(session.clone());
        app.workflows_activate(0);
        app.workflows.form.as_mut().expect("a card").fields[0].value = "refused-marker".into();
        app.workflows.form.as_mut().expect("a card").fresh = true;
        app.workflows_form_run(true);
        let wrong = app.workflows.form.as_ref().and_then(|f| f.wrong.clone());
        assert!(wrong.is_some(), "a program in the pane refuses Type It");
        app.rt
            .call(
                "session.send_key",
                json!({"session": session, "key": "c", "ctrl": true}),
            )
            .unwrap();
        crate::test_support::remove_own(dir).unwrap();
    }
}
