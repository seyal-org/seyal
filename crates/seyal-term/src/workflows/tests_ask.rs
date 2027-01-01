//! Tests of the asking card and of a run's card: the pure parts, the layout at several sizes, and
//! the window against a real runtime.

use super::ask::{Form, Kind};
use super::model::Item;
use super::runs::{Run, StepState, Tone, ago};
use super::*;

fn get_body() -> Value {
    json!({
        "name": "Release the shop", "id": "rel", "revision": "r1", "needs_review": false,
        "prompts": [
            {"name": "version", "kind": "text", "choices": []},
            {"name": "where", "kind": "list", "choices": ["staging", "prod"]},
            {"name": "sure", "kind": "yes_no", "choices": []},
            {"name": "token", "kind": "secret", "choices": []},
        ],
        "steps": [{"line": 1, "command": "git pull"}, {"line": 2, "command": "./deploy.sh {version}"}],
        "last_answers": {"version": "v2.4.1", "where": "prod", "sure": "yes", "token": "LEAKED"},
    })
}

fn form() -> Form {
    Form::read(json!({"id": "rel"}), &get_body())
}

#[test]
fn every_field_is_filled_with_the_last_answer_but_a_secret_never_is() {
    let form = form();
    let values: Vec<_> = form.fields.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(values, ["v2.4.1", "prod", "yes", ""]);
    assert_eq!(form.fields[0].last.as_deref(), Some("v2.4.1"));
    assert_eq!(form.fields[3].last, None);
    // Without a last answer a list starts at its first choice and a yes or no at no.
    let mut body = get_body();
    body["last_answers"] = json!({});
    let fresh = Form::read(json!({"id": "rel"}), &body);
    assert_eq!(fresh.fields[1].value, "staging");
    assert_eq!(fresh.fields[2].value, "no");
    assert_eq!(fresh.fields[0].value, "");
}

#[test]
fn a_secret_goes_in_its_own_object_and_never_in_the_answers() {
    let mut form = form();
    form.fields[3].value = "hunter2".into();
    let answers = form.answers();
    assert!(answers.get("token").is_none());
    assert!(!answers.to_string().contains("hunter2"));
    let params = form.run_params("s1", false);
    assert_eq!(params["secrets"], json!({"token": "hunter2"}));
    assert_eq!(params["answers"]["version"], "v2.4.1");
    assert_eq!(params["revision"], "r1");
    assert_eq!(params["session"], "s1");
    assert!(params.get("type_only").is_none());
    // What is shown of it is dots, and the screen reader is told nothing of its length.
    assert_eq!(form.fields[3].shown(), "\u{2022}".repeat(7));
    let panel = ask_draw::accessible(&form);
    let all: String = panel.rows.iter().map(|r| r.1.clone()).collect();
    assert!(!all.contains("hunter2") && !all.contains("LEAKED"), "{all}");
    assert!(all.contains("token, secret, hidden"));
}

#[test]
fn type_it_is_offered_for_one_step_without_a_secret_and_says_so_to_core() {
    let mut form = form();
    assert!(!form.can_type, "two steps and a secret");
    let mut body = get_body();
    body["steps"] = json!([{"line": 1, "command": "echo {version}"}]);
    body["prompts"] = json!([{"name": "version", "kind": "text", "choices": []}]);
    form = Form::read(json!({"id": "rel", "project": "/p"}), &body);
    assert!(form.can_type);
    let params = form.run_params("s1", true);
    assert_eq!(params["type_only"], true);
    assert_eq!(params["project"], "/p");
    body["prompts"] = json!([{"name": "t", "kind": "secret", "choices": []}]);
    assert!(!Form::read(json!({"id": "rel"}), &body).can_type);
}

#[test]
fn the_run_button_names_what_will_happen() {
    let mut form = form();
    assert_eq!(form.run_label(), "Run");
    form.needs_review = true;
    assert_eq!(form.run_label(), "Run After Reading");
    assert!(form.run_params("s", false)["review_revision"] == "r1");
    form.protected = vec!["orders-db".into()];
    assert_eq!(form.run_label(), "Run on orders-db");
    assert!(form.sentence().expect("a sentence").0.contains("orders-db"));
    form.token = Some("tok".into());
    assert_eq!(form.run_label(), "Yes, Run on orders-db");
    assert_eq!(form.run_params("s", false)["confirm_target"], "tok");
    // Typing something else ends the question: the token is bound to what was asked.
    form.edited();
    assert_eq!(form.run_label(), "Run on orders-db");
    assert!(form.run_params("s", false).get("confirm_target").is_none());
}

#[test]
fn an_empty_field_is_named_and_a_choice_never_is() {
    let mut form = form();
    assert_eq!(form.first_empty(), Some(3));
    form.fields[3].value = "x".into();
    assert_eq!(form.first_empty(), None);
    form.fields[0].value.clear();
    assert_eq!(form.first_empty(), Some(0));
}

#[test]
fn the_card_fits_and_every_control_hits_itself_at_any_size() {
    for fields in [0usize, 1, 3, 9] {
        let mut body = get_body();
        body["prompts"] = json!(
            (0..fields)
                .map(|i| json!({"name": format!("f{i}"), "kind": "text", "choices": []}))
                .collect::<Vec<_>>()
        );
        body["steps"] = json!(
            (0..7)
                .map(|i| json!({"line": i, "command": format!("echo {i}")}))
                .collect::<Vec<_>>()
        );
        let form = Form::read(json!({"id": "x"}), &body);
        for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (320.0, 300.0)] {
            let layout = ask_draw::Layout::new(w, h, &form).expect("a layout");
            assert!(
                layout.card[1] + layout.card[3] <= h + 0.5,
                "{fields} {w}x{h}"
            );
            assert!(
                layout.code[1] + layout.code[3] <= layout.foot[1] + 0.5,
                "{fields} {w}x{h}"
            );
            assert!(layout.fields.len() <= fields.max(1));
            for (rect, hit) in &layout.controls {
                let [x, y, rw, rh] = *rect;
                assert!(
                    y + rh <= layout.card[1] + layout.card[3] + 0.5,
                    "{hit:?} {w}x{h}"
                );
                assert_eq!(layout.hit([x + rw / 2.0, y + rh / 2.0]).as_ref(), Some(hit));
            }
        }
    }
}

fn run(steps: &[&str], active: bool, stopped: bool) -> Run {
    Run::read(&json!({
        "run_id": "r", "name": "Release the shop", "steps": steps, "active": active,
        "stopped": stopped, "created_ms": 1000, "needs_answers": false,
    }))
    .expect("a run")
}

#[test]
fn a_run_says_what_ran_what_failed_and_what_did_not_start() {
    let failed = run(&["Passed", "Passed", "Failed", "NotStarted"], false, false);
    assert_eq!(failed.failed_at(), Some(3));
    assert_eq!(failed.verdict().1, Tone::Bad);
    assert!(failed.verdict().0.contains("step 3"));
    assert_eq!(
        failed.steps,
        [
            StepState::Passed,
            StepState::Passed,
            StepState::Failed,
            StepState::NotStarted
        ]
    );
    let going = run(&["Passed", "Running", "NotStarted"], true, false);
    assert_eq!(
        going.verdict(),
        ("Running step 2 of 3".to_owned(), Tone::Run)
    );
    assert_eq!(
        run(&["Passed", "Passed"], false, false).verdict().1,
        Tone::Good
    );
    // A restored run whose step was running when Core ended is not called a success.
    assert_eq!(
        run(&["Passed", "Unknown"], false, false).failed_at(),
        Some(2)
    );
}

#[test]
fn the_activity_line_names_the_run_and_how_far_it_got_and_nothing_else() {
    let failed = run(&["Passed", "Passed", "Failed", "NotStarted"], false, false);
    let row = failed.row(1000 + 120_000);
    assert_eq!(row.name, "Release the shop");
    assert_eq!(row.key.as_deref(), Some("workflow:r"));
    assert_eq!(row.chip.as_ref().map(|c| c.0.as_str()), Some("Failed"));
    assert_eq!(row.sub, "Stopped at step 3 of 4 \u{b7} 2 min ago");
    assert_eq!(ago(10_000, 0), None);
    assert_eq!(ago(10_000, 9_000).as_deref(), Some("just now"));
    assert_eq!(ago(4 * 3_600_000 + 1, 1).as_deref(), Some("4 h ago"));
}

#[test]
fn a_run_card_fits_and_its_buttons_hit_themselves() {
    for count in [1usize, 4, 40] {
        let mut runs = runs::Runs::default();
        let steps: Vec<&str> = (0..count)
            .map(|i| {
                if i + 1 == count.min(3) {
                    "Failed"
                } else if i + 1 < count.min(3) {
                    "Passed"
                } else {
                    "NotStarted"
                }
            })
            .collect();
        runs.rows.push(run(&steps, false, false));
        runs.shown = Some("r".into());
        for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (320.0, 300.0)] {
            let layout = run_draw::Layout::new(w, h, &runs).expect("a layout");
            assert!(
                layout.card[1] >= 0.0 && layout.card[1] + layout.card[3] <= h + 0.5,
                "{count} {w}x{h}"
            );
            assert!(
                layout
                    .controls
                    .iter()
                    .any(|(_, h)| *h == run_draw::Hit::Again)
            );
            for (rect, hit) in &layout.controls {
                let [x, y, rw, rh] = *rect;
                assert_eq!(layout.hit([x + rw / 2.0, y + rh / 2.0]).as_ref(), Some(hit));
            }
            // The failed step is among the rows listed.
            assert!(layout.rows.iter().any(|(at, _)| *at == 2.min(count - 1)));
        }
    }
}

#[test]
fn the_kinds_are_read_as_core_names_them() {
    let kinds: Vec<_> = [
        "text", "list", "yes_no", "file", "folder", "server", "cluster", "pod", "secret",
    ]
    .iter()
    .map(|k| {
        let body = json!({"prompts": [{"name": "a", "kind": k, "choices": ["x"]}], "steps": []});
        Form::read(json!({"id": "x"}), &body).fields[0].kind
    })
    .collect();
    assert_eq!(
        kinds,
        [
            Kind::Text,
            Kind::List,
            Kind::YesNo,
            Kind::File,
            Kind::Folder,
            Kind::Server,
            Kind::Cluster,
            Kind::Pod,
            Kind::Secret
        ]
    );
}

#[cfg(feature = "embedded")]
mod window {
    use super::*;
    use crate::app::ui_tests::app_with_real_tabs;

    const ASK: &str = "name = 'Say'\nplace = 'mac'\n[[prompts]]\nname = 'who'\nkind = 'text'\n[[steps]]\ncommand = 'printf %s {{who}}'\n";

    fn opened(source: &str) -> App {
        let (mut app, _) = app_with_real_tabs(1);
        app.rt
            .call("workflow.save", json!({"id": "say", "source": source}))
            .expect("saved");
        app.run_command(keys::Command::RunWorkflow);
        app.workflows_activate(0);
        assert!(app.workflows.form.is_some(), "{:?}", app.workflows.message);
        app
    }

    /// A shell Core can render commands for; without one these tests say so and stop.
    fn shell_ready(app: &App) -> bool {
        let form = app.workflows.form.as_ref().expect("form");
        if form.unavailable.is_some() {
            eprintln!("not run: no supported shell here ({:?})", form.unavailable);
        }
        form.unavailable.is_none()
    }

    /// Return on the card. A pane opened a moment ago may not have become its shell yet, and Core
    /// says so; the person presses Run again, and so does this.
    fn press_run(app: &mut App) {
        for _ in 0..40 {
            app.workflows_form_run(false);
            let early = app.workflows.form.as_ref().is_some_and(|f| {
                f.wrong
                    .as_ref()
                    .is_some_and(|w| w.1.contains("workflow shell"))
            });
            if !early {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    /// Return on a workflow that asks nothing; repeated while a new pane is not yet its shell.
    fn start(app: &mut App) {
        for _ in 0..40 {
            app.workflows_activate(0);
            let early =
                app.workflows.message.as_ref().is_some_and(|m| {
                    m.contains("workflow shell") || m.contains("empty shell prompt")
                });
            if !early {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn texts(app: &App) -> Vec<String> {
        let mut scene = UiScene::default();
        app.workflows_draw(&mut scene, 1280.0, 760.0);
        scene.texts().iter().map(|t| t.text.clone()).collect()
    }

    fn wait_for(app: &App, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        for _ in 0..200 {
            let runs = app.rt.call("workflow.runs", json!({})).expect("runs");
            let list = runs.as_array().cloned().unwrap_or_default();
            if done(&list) {
                return list;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("Core never reached the state waited for");
    }

    #[test]
    fn typing_shows_the_exact_commands_and_a_value_stays_one_piece() {
        let mut app = opened(ASK);
        if !shell_ready(&app) {
            return;
        }
        app.workflows_form_text("a b; $(x)");
        let form = app.workflows.form.as_ref().expect("form");
        assert_eq!(
            form.commands.as_deref(),
            Some(&["printf %s 'a b; $(x)'".to_owned()][..])
        );
        assert!(form.fresh);
        // The drawn card shows the same commands, and the prompt's name.
        let shown = texts(&app);
        assert!(
            shown.iter().any(|t| t.contains("printf %s 'a b; $(x)'")),
            "{shown:?}"
        );
        assert!(shown.iter().any(|t| t == "who"));
        // A quote in the value cannot end the quoting.
        app.workflows_form_text("'; echo hi; '");
        let cmd = &app
            .workflows
            .form
            .as_ref()
            .expect("form")
            .commands
            .as_ref()
            .expect("commands")[0];
        assert!(cmd.starts_with("printf %s "), "{cmd}");
        assert_eq!(cmd.matches("printf").count(), 1, "{cmd}");
    }

    #[test]
    fn an_empty_field_is_named_and_nothing_is_sent() {
        let mut app = opened(ASK);
        app.workflows_form_run(false);
        let form = app.workflows.form.as_ref().expect("form");
        assert_eq!(form.wrong, Some((Some(0), "Needs a value".to_owned())));
        assert!(app.workflows.runs.shown.is_none());
        assert!(
            app.rt
                .call("workflow.runs", json!({}))
                .expect("runs")
                .as_array()
                .expect("list")
                .is_empty()
        );
        // It is drawn beside the field.
        assert!(texts(&app).iter().any(|t| t == "Needs a value"));
    }

    #[test]
    fn a_run_keeps_its_answer_for_next_time_and_the_card_shows_what_it_was_given() {
        let mut app = opened(ASK);
        if !shell_ready(&app) {
            return;
        }
        app.workflows_form_text("world");
        press_run(&mut app);
        assert!(app.workflows.form.is_none(), "{:?}", app.workflows.message);
        let id = app.workflows.runs.shown.clone().expect("the run's card");
        assert_eq!(
            app.workflows.runs.started(&id).map(|s| s.values.as_str()),
            Some("world")
        );
        wait_for(&app, |runs| runs.iter().all(|r| r["active"] == false));
        // Close and reopen: the answer is filled in, beside "last time".
        app.close_workflows();
        app.run_command(keys::Command::RunWorkflow);
        app.workflows_activate(0);
        let field = &app.workflows.form.as_ref().expect("form").fields[0];
        assert_eq!(field.value, "world");
        assert_eq!(field.last.as_deref(), Some("world"));
        assert!(texts(&app).iter().any(|t| t == "last time world"));
    }

    #[test]
    fn a_secret_is_typed_hidden_and_is_nowhere_after_the_run() {
        const SECRET: &str = "s3cr3t-value-77";
        let mut app = opened(
            "name = 'Vault'\nplace = 'mac'\n[[prompts]]\nname = 'tok'\nkind = 'secret'\n[[steps]]\ncommand = 'test -n {{tok}}'\n",
        );
        if !shell_ready(&app) {
            return;
        }
        for c in SECRET.chars() {
            app.workflows_form_text(&c.to_string());
        }
        let shown = texts(&app);
        assert!(shown.iter().all(|t| !t.contains(SECRET)), "{shown:?}");
        assert!(shown.iter().any(|t| t.contains('\u{2022}')), "{shown:?}");
        let form = app.workflows.form.as_ref().expect("form");
        assert!(
            form.commands
                .as_ref()
                .expect("commands")
                .iter()
                .all(|c| !c.contains(SECRET))
        );
        let panel = app.workflows_accessible();
        assert!(panel.rows.iter().all(|r| !r.1.contains(SECRET)));
        press_run(&mut app);
        assert!(
            app.workflows.form.is_none(),
            "{:?}",
            app.workflows.form.as_ref().map(|f| f.wrong.clone())
        );
        wait_for(&app, |runs| {
            !runs.is_empty() && runs.iter().all(|r| r["active"] == false)
        });
        app.workflows_runs_refresh();
        let all = [
            app.rt
                .call("workflow.runs", json!({}))
                .expect("runs")
                .to_string(),
            app.rt
                .call("workflow.get", json!({"id": "say"}))
                .expect("get")
                .to_string(),
            format!("{:?}", app.panels.workflow_rows),
            format!("{:?}", texts(&app)),
            format!("{:?}", app.workflows_accessible().rows),
            format!("{:?}", app.workflows.runs.started),
        ]
        .join("\n");
        assert!(!all.contains(SECRET), "{all}");
        // A reopened card starts empty: a secret is never filled in.
        app.close_workflows();
        app.run_command(keys::Command::RunWorkflow);
        app.workflows_activate(0);
        let form = app.workflows.form.as_ref().expect("form");
        assert_eq!(form.fields[0].value, "");
    }

    #[test]
    fn type_it_never_starts_a_run_and_return_without_it_is_only_run() {
        let mut app = opened(ASK);
        if !shell_ready(&app) {
            return;
        }
        app.workflows_form_text("hi");
        assert!(app.workflows.form.as_ref().expect("form").can_type);
        app.workflows_form_run(true);
        // Core typed it (the window closes) or said why not (the card stays); either way no run.
        assert!(app.workflows.runs.shown.is_none());
        assert!(
            app.rt
                .call("workflow.runs", json!({}))
                .expect("runs")
                .as_array()
                .expect("list")
                .is_empty()
        );
    }

    #[test]
    fn a_protected_place_is_named_and_asked_once_with_the_token_core_gave() {
        let mut app = opened(ASK);
        app.workflows_form_text("x");
        app.workflows_checked(&json!({
            "preview": {"commands": ["printf %s x"]}, "review": "ask_production",
            "protected_targets": [{"target": "orders-db", "environment": {}}],
            "needs_review": false, "revision": "r",
        }));
        let form = app.workflows.form.as_ref().expect("form");
        assert_eq!(form.run_label(), "Run on orders-db");
        assert!(texts(&app).iter().any(|t| t.contains("orders-db")));
        app.workflows_form_ran(&json!({
            "review": "ask_production", "confirm_target": "tok-1",
            "protected_targets": [{"target": "orders-db"}],
        }));
        let form = app.workflows.form.as_ref().expect("still the card");
        assert_eq!(form.run_label(), "Yes, Run on orders-db");
        assert_eq!(form.run_params("s", false)["confirm_target"], "tok-1");
        assert!(app.workflows.runs.shown.is_none(), "nothing ran yet");
    }

    #[test]
    fn a_project_workflow_shows_its_commands_first_and_again_after_it_changes() {
        let (mut app, _) = app_with_real_tabs(1);
        let dir = std::env::temp_dir().join(format!("seyal-wf-project-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("project folder");
        let project = dir.to_str().expect("utf8").to_owned();
        let source = "name = 'Build'\nplace = 'project'\n[[steps]]\ncommand = 'true'\n";
        app.rt
            .call(
                "workflow.save",
                json!({"id": "build", "project": project, "source": source}),
            )
            .expect("saved in the project");
        app.run_command(keys::Command::RunWorkflow);
        app.workflows.project = Some(project.clone());
        app.workflows_list();
        assert!(
            app.workflows.items[0].needs_review,
            "{:?}",
            app.workflows.items
        );
        // Return shows the commands and does not run.
        app.workflows_activate(0);
        let form = app.workflows.form.as_ref().expect("its commands first");
        assert!(form.needs_review);
        assert_eq!(form.template, vec!["true".to_owned()]);
        assert_eq!(form.run_label(), "Run After Reading");
        assert!(form.sentence().expect("a sentence").0.contains("project"));
        assert!(app.workflows.runs.shown.is_none());
        // Reading and running accepts them: the next time it is just a workflow.
        press_run(&mut app);
        app.workflows.form = None;
        app.workflows.runs.shown = None;
        app.workflows_list();
        assert!(!app.workflows.items[0].needs_review, "accepted by running");
        // Somebody changes the file: it has to be looked at again.
        let revision = app.workflows.items[0].revision.clone();
        app.rt
            .call(
                "workflow.save",
                json!({"id": "build", "project": project, "revision": revision,
                "source": source.replace("'true'", "'true && true'")}),
            )
            .expect("changed");
        app.workflows_list();
        assert!(
            app.workflows.items[0].needs_review,
            "changed after it was trusted"
        );
        app.workflows_activate(0);
        let form = app.workflows.form.as_ref().expect("the commands again");
        assert_eq!(form.template, vec!["true && true".to_owned()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A window whose one pane is a real zsh that reports its commands, in a throwaway home with no
    /// personal configuration and a short prompt, so the steps of a run are visible in the pane.
    /// `None` (and a note) where this machine has no zsh.
    fn zsh_app() -> Option<(App, std::path::PathBuf)> {
        if !std::path::Path::new("/bin/zsh").exists() {
            eprintln!("not run: no /bin/zsh here");
            return None;
        }
        let home = std::env::temp_dir().join(format!(
            "seyal-wf-zsh-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos())
        ));
        std::fs::create_dir_all(&home).expect("home");
        std::fs::write(home.join(".zshrc"), "PROMPT='%% '\nRPROMPT=\n").expect("zshrc");
        let mut app = crate::app::ui_tests::empty_app();
        let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
            .as_str()
            .expect("workspace")
            .to_owned();
        app.call(
            "tab.create",
            json!({"workspace": ws, "name": "t0", "cwd": home, "env": {
                "SHELL": "/bin/zsh", "HOME": home, "INPUTRC": "/dev/null",
                "SEYAL_SHELL_INTEGRATION": "1",
                "HISTFILE": home.join("history"),
            }}),
        );
        app.refresh_layout();
        Some((app, home))
    }

    /// A window with one pane running `script` and the card of a run Core reported as `run`.
    fn card_of(run: Value, script: &str) -> App {
        let mut app = crate::app::ui_tests::empty_app();
        app.viewport_size = (1280, 760);
        let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
            .as_str()
            .expect("workspace")
            .to_owned();
        app.call(
            "tab.create",
            json!({"workspace": ws, "name": "t0", "argv": ["/bin/sh", "-c", script]}),
        );
        app.refresh_layout();
        app.workflows.pane = app.views.first().expect("a pane").pane.clone();
        // The card sits below the last line, so it waits until the pane has shown its first line.
        let session = app.views.first().expect("a pane").session.clone();
        for _ in 0..100 {
            if app
                .rt
                .screen(&session)
                .is_some_and(|(s, _)| s.cursor.is_some_and(|c| c.y > 0))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        app.workflows
            .runs
            .rows
            .push(Run::read(&run).expect("a run"));
        app.workflows.runs.shown = Some("r".into());
        app
    }

    fn run_json(state: Value) -> Value {
        let mut run = json!({
            "run_id": "r", "name": "Release", "steps": ["Passed", "Running", "NotStarted"],
            "active": true, "durations_ms": [1500, null, null],
        });
        for (key, value) in state.as_object().expect("an object") {
            run[key] = value.clone();
        }
        run
    }

    #[test]
    fn a_run_waiting_for_the_prompt_says_so_in_its_card_and_can_be_stopped() {
        let app = card_of(run_json(json!({"waiting": true})), "echo first; sleep 30");
        let words = texts(&app);
        assert!(
            words.iter().any(|t| t == "Waiting for the prompt"),
            "{words:?}"
        );
        assert!(words.iter().any(|t| t == "Stop"), "{words:?}");
        assert!(words.iter().any(|t| t == "1 s"), "{words:?}");
        let layout = run_draw::Layout::for_app(&app).expect("a card");
        assert!(!layout.compact);
    }

    #[test]
    fn a_joined_run_lists_its_steps_as_sent_and_says_it_cannot_see_them() {
        let app = card_of(
            run_json(json!({
                "steps": ["Unknown", "Unknown", "Unknown"], "active": false, "mode": "joined",
                "durations_ms": [null, null, null],
            })),
            "echo first; sleep 30",
        );
        let words = texts(&app);
        assert!(words.iter().any(|t| t == "Sent as one line"), "{words:?}");
        assert_eq!(
            words.iter().filter(|t| *t == "Sent").count(),
            3,
            "{words:?}"
        );
        assert!(words.iter().any(|t| t.contains("cannot see")), "{words:?}");
        assert!(
            !words.iter().any(|t| t.starts_with("Run Again")),
            "{words:?}"
        );
        assert!(!words.iter().any(|t| t == "Stop"), "{words:?}");
    }

    #[test]
    fn a_run_whose_pane_was_closed_says_so_and_offers_only_close() {
        let app = card_of(
            run_json(json!({
                "steps": ["Passed", "Unknown", "NotStarted"], "active": false,
                "ended": "The pane was closed",
            })),
            "echo first; sleep 30",
        );
        let words = texts(&app);
        assert!(
            words.iter().any(|t| t.contains("The pane was closed")),
            "{words:?}"
        );
        assert!(words.iter().any(|t| t == "Close"), "{words:?}");
        assert!(!words.iter().any(|t| t == "Stop"), "{words:?}");
    }

    #[test]
    fn a_pane_with_no_room_gets_one_line_in_its_header_and_a_click_opens_the_card() {
        let mut app = card_of(
            run_json(json!({"steps": ["Passed", "Failed", "NotStarted"], "active": false})),
            "i=0; while [ $i -lt 120 ]; do echo line $i; i=$((i+1)); done; sleep 30",
        );
        let session = app.views.first().expect("view").session.clone();
        for _ in 0..100 {
            let low = app.rt.screen(&session).is_some_and(|(screen, _)| {
                screen
                    .cursor
                    .is_some_and(|c| usize::from(c.y) + 2 >= screen.rows.len())
            });
            if low {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let layout = run_draw::Layout::for_app(&app).expect("a line");
        assert!(layout.compact, "{:?}", layout.card);
        let words = texts(&app);
        assert!(words.iter().any(|t| t == "Release"), "{words:?}");
        assert!(!words.iter().any(|t| t == "Close"), "{words:?}");
        let [x, y, w, h] = layout.card;
        assert_eq!(
            layout.hit([x + w / 2.0, y + h / 2.0]),
            Some(run_draw::Hit::Open)
        );
        app.workflows.runs.expanded = true;
        let words = texts(&app);
        assert!(words.iter().any(|t| t == "Close"), "{words:?}");
    }

    #[test]
    fn values_show_in_the_card_head_and_each_step_shows_its_command() {
        let mut app = card_of(
            run_json(json!({"active": false, "steps": ["Passed", "Passed", "Passed"]})),
            "echo first; sleep 30",
        );
        app.workflows.runs.started.push(runs::Started {
            run_id: "r".into(),
            values: "v2.4.2, staging".into(),
            commands: vec!["make".into(), "deploy v2.4.2".into(), "notify".into()],
            place: String::new(),
        });
        let words = texts(&app);
        assert!(words.iter().any(|t| t == "v2.4.2, staging"), "{words:?}");
        assert!(words.iter().any(|t| t == "deploy v2.4.2"), "{words:?}");
    }

    /// What the pane shows, as one string.
    fn pane_text(app: &App) -> String {
        let session = app.views.first().expect("view").session.clone();
        app.rt
            .screen(&session)
            .map(|(screen, _)| {
                screen
                    .rows
                    .iter()
                    .flat_map(|row| row.iter().map(|cell| cell.text.as_str()))
                    .collect::<String>()
            })
            .unwrap_or_default()
    }

    fn pane_has(app: &App, needle: &str) -> bool {
        for _ in 0..60 {
            if pane_text(app).contains(needle) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn while_a_run_is_going_every_key_reaches_the_pane_and_the_card_has_them_only_after_a_click() {
        use winit::keyboard::NamedKey;
        let mut app = card_of(run_json(json!({})), "echo first; cat");
        // Typed text and keys answer the program in the pane (`read`, sudo, [y/N]).
        assert!(app.workflows_key(&WinitKey::Character("y".into()), Some("y")));
        app.workflows_text("es");
        assert!(
            pane_has(&app, "yesyes") || pane_has(&app, "yes"),
            "{}",
            pane_text(&app)
        );
        // Escape and Return are the program's too: the card stays and nothing runs again.
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(
            app.workflows.runs.shown.is_some(),
            "Escape did not close the card"
        );
        assert!(app.workflows.runs.pending.is_none());
        // Ctrl-C reaches the shell even after the card was clicked.
        app.workflows.runs.focus = true;
        app.modifiers = winit::keyboard::ModifiersState::CONTROL;
        assert!(app.workflows_key(&WinitKey::Character("c".into()), Some("\u{3}")));
        assert!(!app.workflows.runs.focus);
        app.modifiers = winit::keyboard::ModifiersState::empty();
        // Clicked, the card has the keys: Escape closes it and the pane gets nothing.
        app.workflows.runs.focus = true;
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(app.workflows.runs.shown.is_none());
    }

    #[test]
    fn a_finished_run_keeps_its_card_keys_and_sends_nothing_to_the_pane() {
        use winit::keyboard::NamedKey;
        let mut app = card_of(
            run_json(json!({"active": false, "steps": ["Passed", "Passed", "Passed"]})),
            "echo first; cat",
        );
        assert!(app.workflows_key(&WinitKey::Character("z".into()), Some("z")));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!pane_text(&app).contains('z'));
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(app.workflows.runs.shown.is_none());
    }

    fn three_steps(app: &App, gate: &std::path::Path) {
        let source = format!(
            "name = 'Three'\nplace = 'mac'\n[[steps]]\ncommand = 'true'\n[[steps]]\ncommand = 'test -e {}'\n[[steps]]\ncommand = 'true'\n",
            gate.display()
        );
        app.rt
            .call("workflow.save", json!({"id": "three", "source": source}))
            .expect("saved");
    }

    #[test]
    fn a_failed_run_shows_what_ran_and_runs_again_from_the_step_that_failed() {
        let Some((mut app, home)) = zsh_app() else {
            return;
        };
        let gate = std::env::temp_dir().join(format!("seyal-wf-gate-{}", std::process::id()));
        let _ = std::fs::remove_file(&gate);
        three_steps(&app, &gate);
        app.run_command(keys::Command::RunWorkflow);
        start(&mut app);
        let Some(id) = app.workflows.runs.shown.clone() else {
            eprintln!("not run here: {:?}", app.workflows.message);
            return;
        };
        wait_for(&app, |runs| runs.iter().all(|r| r["active"] == false));
        app.workflows_event(&json!({"kind": "workflow.changed", "data": {}}));
        let run = app.workflows.runs.find(&id).expect("the run").clone();
        assert_eq!(
            run.steps,
            [StepState::Passed, StepState::Failed, StepState::NotStarted]
        );
        assert_eq!(run.failed_at(), Some(2));
        assert!(
            texts(&app).iter().any(|t| t == "Run Again From Step 2"),
            "{:?}",
            texts(&app)
        );
        assert!(texts(&app).iter().any(|t| t == "Not started"));
        // One line in Activity, and it says nothing of output or values.
        let row = &app.panels.workflow_rows[0];
        assert_eq!(row.name, "Three");
        assert_eq!(row.chip.as_ref().map(|c| c.0.as_str()), Some("Failed"));
        // Closing the window loses nothing: Core has the run, and reopening shows it.
        app.close_workflows();
        assert!(app.workflows.runs.shown.is_none());
        app.open_workflow_run(&id);
        assert_eq!(app.workflows.runs.shown.as_deref(), Some(id.as_str()));
        // The file the step waits for appears; Run Again From Here finishes it.
        std::fs::write(&gate, "x").expect("gate");
        app.workflows_run_again();
        wait_for(&app, |runs| {
            runs.iter().all(|r| r["active"] == false) && runs[0]["steps"][2] == "Passed"
        });
        app.workflows_event(&json!({"kind": "workflow.changed", "data": {}}));
        assert!(app.workflows.runs.find(&id).expect("run").done());
        assert_eq!(
            app.workflows.runs.shown_run().expect("shown").verdict().1,
            Tone::Good
        );
        let _ = std::fs::remove_file(&gate);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn stop_ends_the_running_step_and_leaves_the_rest_not_started() {
        let Some((mut app, home)) = zsh_app() else {
            return;
        };
        app.rt
            .call("workflow.save", json!({"id": "slow", "source":
                "name = 'Slow'\nplace = 'mac'\n[[steps]]\ncommand = 'sleep 20'\n[[steps]]\ncommand = 'true'\n"}))
            .expect("saved");
        app.run_command(keys::Command::RunWorkflow);
        start(&mut app);
        let Some(id) = app.workflows.runs.shown.clone() else {
            eprintln!("not run here: {:?}", app.workflows.message);
            return;
        };
        wait_for(&app, |runs| runs.iter().any(|r| r["steps"][0] == "Running"));
        app.workflows_event(&json!({"kind": "workflow.changed", "data": {}}));
        assert!(app.workflows.runs.find(&id).expect("run").active);
        app.workflows_run_stop();
        wait_for(&app, |runs| runs.iter().all(|r| r["active"] == false));
        app.workflows_event(&json!({"kind": "workflow.changed", "data": {}}));
        let run = app.workflows.runs.find(&id).expect("run");
        assert!(!run.active && run.stopped);
        assert_eq!(run.steps[1], StepState::NotStarted);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_change_event_reads_the_runs_and_nothing_else_does() {
        let (mut app, _) = app_with_real_tabs(1);
        app.workflows_runs_seed();
        assert!(app.workflows.runs.loaded);
        assert!(app.panels.workflow_rows.is_empty());
        app.rt
            .call("workflow.save", json!({"id": "say", "source": "name = 'T'\nplace = 'mac'\n[[steps]]\ncommand = 'true'\n"}))
            .expect("saved");
        let started = app.rt.call("workflow.run", json!({"id": "say", "session": app.active_session().map(str::to_owned).expect("session")}));
        // Other events are not about runs.
        app.workflows_event(&json!({"kind": "session.output", "data": {}}));
        assert!(app.panels.workflow_rows.is_empty());
        if started.is_ok() {
            wait_for(&app, |runs| !runs.is_empty());
            app.workflows_event(&json!({"kind": "workflow.changed", "data": {}}));
            assert_eq!(app.panels.workflow_rows.len(), 1);
            assert_eq!(app.panels.workflow_rows[0].name, "T");
        }
    }
}

#[test]
fn a_row_names_what_it_asks_for() {
    let item = |names: Value| {
        Item::read(&json!({
            "id": "x", "name": "X", "pinned": false, "step_count": 4, "prompt_count": names.as_array().map_or(0, Vec::len),
            "prompt_names": names, "place": "mac", "revision": "r", "needs_review": false,
        }))
        .expect("an item")
    };
    assert_eq!(item(json!([])).summary(), "4 steps");
    assert_eq!(
        item(json!(["version"])).summary(),
        "Asks for version. 4 steps"
    );
    assert_eq!(
        item(json!(["version", "where"])).summary(),
        "Asks for version and where. 4 steps"
    );
    assert_eq!(
        item(json!(["cluster", "namespace", "pod"])).summary(),
        "Asks for cluster, namespace and pod. 4 steps"
    );
}

fn shown(json: Value) -> runs::Runs {
    let mut runs = runs::Runs::default();
    runs.rows.push(Run::read(&json).expect("a run"));
    runs.shown = Some("r".into());
    runs
}

#[test]
fn a_step_shows_the_time_it_took_and_a_run_waiting_says_so() {
    assert_eq!(run_draw::took_word(0), "<1 s");
    assert_eq!(run_draw::took_word(400), "<1 s");
    assert_eq!(run_draw::took_word(1_400), "1 s");
    assert_eq!(run_draw::took_word(36_000), "36 s");
    assert_eq!(run_draw::took_word(125_000), "2 min 5 s");
    let waiting = Run::read(&json!({
        "run_id": "r", "name": "Release", "steps": ["Passed", "Running"], "active": true,
        "waiting": true, "durations_ms": [1000, null],
    }))
    .expect("a run");
    assert_eq!(
        waiting.verdict(),
        ("Waiting for the prompt".to_owned(), Tone::Run)
    );
    assert_eq!(waiting.took, [Some(1000), None]);
}

#[test]
fn a_joined_run_and_a_run_outside_the_pane_say_what_they_cannot_show() {
    let joined = Run::read(&json!({
        "run_id": "r", "name": "Release", "steps": ["Unknown", "Unknown"], "active": false,
        "mode": "joined",
    }))
    .expect("a run");
    assert_eq!(joined.failed_at(), None);
    assert_eq!(joined.verdict().0, "Sent as one line");
    assert!(joined.remark().expect("a remark").contains("cannot see"));
    let outside = Run::read(&json!({
        "run_id": "r", "name": "Login", "steps": ["Passed", "Passed"], "active": false,
        "outside": [false, true],
    }))
    .expect("a run");
    assert!(outside.remark().expect("a remark").contains("Step 2"));
    let ended = Run::read(&json!({
        "run_id": "r", "name": "Login", "steps": ["Passed", "Unknown"], "active": false,
        "ended": "The pane was closed",
    }))
    .expect("a run");
    assert!(ended.remark().expect("a remark").contains("closed"));
}

#[test]
fn the_card_sits_inside_its_pane_and_a_full_pane_gets_one_line_in_its_header() {
    let runs = shown(json!({
        "run_id": "r", "name": "Release", "steps": ["Passed", "Failed", "NotStarted"],
        "active": false,
    }));
    let pane = [300.0, 20.0, 900.0, 700.0];
    let layout = run_draw::Layout::within(pane, 300.0, &runs).expect("a card");
    assert!(!layout.compact);
    let [x, y, w, h] = layout.card;
    assert!(
        x >= pane[0] && x + w <= pane[0] + pane[2],
        "{:?}",
        layout.card
    );
    assert!(
        y >= pane[1] && y + h <= pane[1] + pane[3] - 15.0,
        "{:?}",
        layout.card
    );
    for (rect, _) in &layout.controls {
        assert!(rect[1] >= y && rect[1] + rect[3] <= y + h);
    }
    let header = [300.0, 20.0, 900.0, 40.0];
    let strip = run_draw::Layout::strip(header, &runs).expect("a line");
    assert!(strip.compact && strip.rows.is_empty());
    let [sx, sy, sw, sh] = strip.card;
    assert!(sx >= header[0] && sx + sw <= header[0] + header[2]);
    assert!(sy >= header[1] && sy + sh <= header[1] + header[3]);
    assert_eq!(
        strip.hit([sx + sw / 2.0, sy + sh / 2.0]),
        Some(run_draw::Hit::Open)
    );
    // A header with no width for it leaves the card to the window.
    assert!(run_draw::Layout::strip([0.0, 0.0, 400.0, 40.0], &runs).is_none());
}

#[test]
fn a_folder_is_shown_as_the_person_knows_it() {
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() {
        assert_eq!(runs::short_path(&format!("{home}/shop")), "~/shop");
    }
    let long = "/private/var/folders/ab/cdef0123456789/T/workflow-fixture/shop/service";
    let shown = runs::short_path(long);
    assert!(shown.ends_with("/shop/service"), "{shown}");
    assert!(shown.chars().count() < 40, "{shown}");
}
