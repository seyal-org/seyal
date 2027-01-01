//! Tests of the workflows list: the pure model, the card's layout, and the window's flow against
//! a real runtime.

use super::card::{Hit, Layout};
use super::model::{Item, Line, Section, lines, with_pin};
use super::*;
use crate::app::ui_tests::app_with_real_tabs;

const SOURCE: &str = "name = 'Print a word'\nplace = 'mac'\n[[steps]]\ncommand = 'printf word'\n";

fn item(name: &str, pinned: bool, project: bool, prompts: u64) -> Item {
    Item::read(&json!({
        "id": name, "project": project.then_some("/tmp/project"), "name": name,
        "pinned": pinned, "key": null, "step_count": 2, "prompt_count": prompts,
        "place": if project { "project" } else { "mac" }, "revision": "r", "needs_review": false,
    }))
    .expect("an item")
}

#[test]
fn items_are_grouped_as_pinned_project_then_this_mac_with_one_header_each() {
    let items = [
        item("a", true, false, 0),
        item("b", true, true, 0),
        item("c", false, true, 0),
        item("d", false, false, 0),
        item("e", false, false, 0),
    ];
    assert_eq!(
        lines(&items),
        vec![
            Line::Header(Section::Pinned),
            Line::Row(0),
            Line::Row(1),
            Line::Header(Section::Project),
            Line::Row(2),
            Line::Header(Section::Mac),
            Line::Row(3),
            Line::Row(4),
        ]
    );
    assert!(lines(&[]).is_empty());
}

#[test]
fn a_row_says_what_it_asks_and_only_one_that_asks_nothing_runs_at_once() {
    assert_eq!(item("x", false, false, 0).summary(), "2 steps");
    assert_eq!(
        item("x", false, false, 1).summary(),
        "Asks for 1 value. 2 steps"
    );
    assert_eq!(
        item("x", false, false, 3).summary(),
        "Asks for 3 values. 2 steps"
    );
    assert!(item("x", false, false, 0).runs_at_once());
    assert!(!item("x", false, false, 1).runs_at_once());
    let mut new = item("x", false, true, 0);
    new.needs_review = true;
    assert!(!new.runs_at_once());
    assert_eq!(new.selector(), json!({"id":"x","project":"/tmp/project"}));
    assert_eq!(item("x", false, false, 0).selector(), json!({"id":"x"}));
}

#[test]
fn pinning_changes_only_the_pinned_line_and_keeps_the_rest() {
    let source = "# mine\nname = 'A'\nplace = 'mac'\n\n[[steps]]\ncommand = 'ls'\n";
    let pinned = with_pin(source, true);
    assert_eq!(
        pinned,
        "# mine\nname = 'A'\nplace = 'mac'\n\npinned = true\n[[steps]]\ncommand = 'ls'\n"
    );
    assert_eq!(
        with_pin(&pinned, false),
        "# mine\nname = 'A'\nplace = 'mac'\n\npinned = false\n[[steps]]\ncommand = 'ls'\n"
    );
    // A `pinned` inside a step is not the workflow's.
    let inner = "name = 'A'\nplace = 'mac'\n[[steps]]\ncommand = 'ls'\npinned = 'x'\n";
    assert!(with_pin(inner, true).contains("pinned = true\n[[steps]]"));
}

#[test]
fn every_control_of_a_narrow_short_card_hits_itself_and_stays_inside_it() {
    let items: Vec<_> = (0..12)
        .map(|i| item(&format!("flow {i}"), i < 2, false, 0))
        .collect();
    for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (320.0, 300.0)] {
        let state = State {
            items: items.clone(),
            phase: Phase::Ready,
            message: Some("Deleted.".into()),
            undo: Some((1, "x".into())),
            ..State::default()
        };
        let layout = Layout::new(w, h, &state);
        assert!(layout.card[1] + layout.card[3] <= h, "{w}x{h}");
        for (rect, hit) in &layout.controls {
            let [x, y, rw, rh] = *rect;
            assert!(y + rh <= layout.card[1] + layout.card[3] + 0.5, "{w}x{h}");
            assert_eq!(layout.hit([x + rw / 2.0, y + rh / 2.0]).as_ref(), Some(hit));
        }
        assert!(
            layout
                .controls
                .iter()
                .any(|(_, h)| matches!(h, Hit::Row(_)))
                || h < 400.0
        );
    }
}

fn ask(app: &mut App, command: keys::Command) {
    app.run_command(command);
}

#[cfg(feature = "embedded")]
mod window {
    use super::*;

    fn saved(app: &App, id: &str, source: &str) {
        app.rt
            .call("workflow.save", json!({"id": id, "source": source}))
            .expect("saved");
    }

    #[test]
    fn the_shortcut_opens_the_list_from_core_and_the_same_key_closes_it() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        assert_eq!(app.overlay, Overlay::Workflows);
        assert_eq!(app.workflows.phase, Phase::Ready);
        assert_eq!(app.workflows.items.len(), 1);
        assert_eq!(app.workflows.items[0].name, "Print a word");
        ask(&mut app, keys::Command::RunWorkflow);
        assert!(!app.cx_open());
    }

    #[test]
    fn typing_asks_core_for_what_fits_and_an_empty_result_says_so() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        // A command, not the name.
        app.workflows_text("printf");
        assert_eq!(app.workflows.items.len(), 1);
        app.workflows_text("zzz");
        assert!(app.workflows.items.is_empty());
        assert_eq!(app.workflows.phase, Phase::Ready);
    }

    #[test]
    fn a_workflow_that_asks_for_values_is_not_run_and_its_card_shows_the_commands() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(
            &app,
            "ask",
            "name = 'Ask'\nplace = 'mac'\n[[prompts]]\nname = 'who'\nkind = 'text'\n[[steps]]\ncommand = 'echo {who}'\n",
        );
        ask(&mut app, keys::Command::RunWorkflow);
        app.workflows_activate(0);
        let form = app.workflows.form.as_ref().expect("a card");
        assert_eq!(form.fields.len(), 1);
        assert_eq!(form.fields[0].name, "who");
        assert_eq!(form.template, vec!["echo {who}".to_owned()]);
        assert_eq!(app.overlay, Overlay::Workflows);
        // Esc goes back to the list, a second Esc closes it.
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(app.workflows.form.is_none());
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(!app.cx_open());
    }

    #[test]
    fn a_refusal_from_core_is_shown_and_the_list_stays_up() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        app.workflows_run_reply_for_test(
            json!({"error":{"code":"denied","message":"not allowed here"}}),
        );
        assert_eq!(app.workflows.message.as_deref(), Some("not allowed here"));
        assert_eq!(app.overlay, Overlay::Workflows);
        app.workflows_run_reply_for_test(
            json!({"review":"show_commands","steps":[{"line":3,"command":"printf word"}]}),
        );
        // Project commands to read: the card shows them instead of running.
        assert!(app.workflows.form.is_some());
        app.workflows.form = None;
        app.workflows_run_reply_for_test(
            json!({"run_id":"r1","name":"Print a word","steps":["Running"],"active":true}),
        );
        // It started: the run's card is up, and nothing of the list is.
        assert_eq!(app.workflows.runs.shown.as_deref(), Some("r1"));
        assert!(app.workflows.form.is_none());
    }

    #[test]
    fn delete_offers_undo_and_undo_brings_the_workflow_back() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        app.workflows_choose(0, Choice::Delete);
        assert!(app.workflows.items.is_empty());
        assert!(app.workflows.undo.is_some());
        assert!(
            app.workflows
                .message
                .as_deref()
                .is_some_and(|m| m.contains("Deleted"))
        );
        app.workflows_undo();
        assert_eq!(app.workflows.items.len(), 1);
        assert!(app.workflows.undo.is_none());
    }

    #[test]
    fn pin_moves_a_workflow_to_the_pinned_section_and_unpin_moves_it_back() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        app.workflows_choose(0, Choice::Pin);
        assert!(app.workflows.items[0].pinned, "{:?}", app.workflows.message);
        app.workflows_choose(0, Choice::Pin);
        assert!(!app.workflows.items[0].pinned);
    }

    #[test]
    fn the_play_button_and_the_title_bar_name_carry_the_key() {
        let (app, _) = app_with_real_tabs(1);
        let toolbar = Toolbar::new(&app, app.geometry().viewport[2]);
        let run = toolbar.control_rect(&Tool::Run).expect("the play button");
        let search = toolbar.control_rect(&Tool::Jump).expect("search");
        let bell = toolbar.control_rect(&Tool::Attention).expect("bell");
        assert!(search[0] < run[0] && run[0] < bell[0]);
        assert!(app.workflows_button_name().starts_with("Run a workflow"));
    }

    fn pane_count(app: &mut App) -> usize {
        app.refresh_layout();
        app.views.len()
    }

    #[test]
    fn a_program_in_the_pane_gets_the_workflow_in_a_new_pane_and_an_idle_shell_keeps_the_pane() {
        // `sleep` is a program in front of the shell: the workflow must not go there.
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        let before = pane_count(&mut app);
        app.workflows_activate(0);
        assert_eq!(
            pane_count(&mut app),
            before + 1,
            "{:?}",
            app.workflows.message
        );
        // Whatever Core answered for the new pane, the person sees it: the list closed because
        // the run started, or it shows Core's own words.
        assert!(
            app.workflows.runs.shown.is_some()
                || app.workflows.message.is_some()
                || app.workflows.form.is_some()
        );
    }

    #[test]
    fn with_no_tab_it_says_so_and_runs_nothing() {
        let mut app = crate::app::ui_tests::empty_app();
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        app.workflows_activate(0);
        assert_eq!(
            app.workflows.message.as_deref(),
            Some("Open a terminal tab first.")
        );
    }

    #[test]
    fn a_shell_at_its_prompt_runs_the_workflow_without_a_new_pane() {
        let mut app = crate::app::ui_tests::empty_app();
        let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
            .as_str()
            .expect("workspace")
            .to_owned();
        app.call("tab.create", json!({"workspace": ws}));
        app.refresh_layout();
        saved(&app, "word", SOURCE);
        ask(&mut app, keys::Command::RunWorkflow);
        let before = pane_count(&mut app);
        app.workflows_activate(0);
        assert_eq!(pane_count(&mut app), before, "{:?}", app.workflows.message);
        // Core started it, so the run's card shows; or Core said why not, in its own words.
        assert!(
            app.workflows.runs.shown.is_some() || app.workflows.message.is_some(),
            "neither started nor explained"
        );
    }

    #[test]
    fn a_workflow_shows_in_jump_to_anything_beside_commands_and_opens_the_list_on_it() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(
            &app,
            "ask",
            "name = 'Ask'\nplace = 'mac'\n[[prompts]]\nname = 'who'\nkind = 'text'\n[[steps]]\ncommand = 'echo {who}'\n",
        );
        let found = app
            .rt
            .call("workflow.list", json!({"query": "echo"}))
            .expect("listed");
        app.palette_hook = Some(std::sync::Arc::new(
            move |_| json!({"search": {"results": []}, "agents": [], "workflows": found.clone()}),
        ));
        app.open_palette_list("");
        app.query = "echo".into();
        app.refilter_now();
        app.settle_palette();
        let at = app
            .filtered
            .iter()
            .position(|row| row["kind"] == "workflow")
            .expect("a workflow row");
        assert_eq!(app.filtered[at]["section"], "Workflows");
        assert_eq!(app.filtered[at]["title"], "Ask");
        app.run_palette_entry(at);
        assert_eq!(app.overlay, Overlay::Workflows);
        // It asks for a value, so the card shows its commands instead of running it.
        assert!(
            app.workflows.form.is_some(),
            "{:?}",
            app.workflows.message
        );
    }

    #[test]
    fn the_play_button_never_pushes_out_search_or_a_title_bar_tab() {
        let (mut app, _) = app_with_real_tabs(1);
        app.panels.tabs_titlebar = true;
        for width in (420..1500).step_by(20) {
            let toolbar = Toolbar::new(&app, width as f32);
            if let Some(run) = toolbar.control_rect(&Tool::Run) {
                let search = toolbar.control_rect(&Tool::Jump).expect("search stays");
                let bell = toolbar.control_rect(&Tool::Attention).expect("bell stays");
                assert!(
                    search[0] + search[2] <= run[0] && run[0] + run[2] <= bell[0],
                    "{width}"
                );
            }
        }
    }
}
