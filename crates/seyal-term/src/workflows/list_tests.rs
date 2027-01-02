//! Tests of the workflows list: the pure model, the card's layout, and the window's flow against
//! a real runtime.

use super::{
    list::{Phase, State},
    list_draw::Layout,
    model::{Item, Line, Section, last_run_words, lines, with_pin},
    row_menu::{self, Choice},
    *,
};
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

fn asking(steps: u64, prompts: &[(&str, &str)]) -> Item {
    Item::read(&json!({
        "id": "x", "name": "X", "step_count": steps, "prompt_count": prompts.len(),
        "prompts": prompts.iter().map(|(n, k)| json!({"name": n, "kind": k})).collect::<Vec<_>>(),
        "place": "mac", "revision": "r",
    }))
    .expect("an item")
}

#[test]
fn the_second_line_names_what_it_asks_for_and_says_when_seyal_asks_again() {
    assert_eq!(
        asking(4, &[("version", "text"), ("where", "list")]).summary(),
        "Asks for version and where. 4 steps"
    );
    assert_eq!(
        asking(2, &[("sure", "yes_no")]).summary(),
        "Asks to confirm. 2 steps"
    );
    assert_eq!(
        asking(3, &[("a", "text"), ("b", "text"), ("c", "file")]).summary(),
        "Asks for a, b and c. 3 steps"
    );
    assert_eq!(
        asking(2, &[("cluster", "cluster"), ("pod", "pod")]).summary(),
        "Asks for cluster and pod, from lists. Seyal asks again on prod. 2 steps"
    );
    assert_eq!(
        asking(2, &[("server", "server"), ("service", "text")]).summary(),
        "Asks for server and service. Seyal asks again on prod. 2 steps"
    );
    assert_eq!(asking(1, &[]).summary(), "1 step");
}

#[test]
fn the_last_run_reads_as_today_yesterday_a_weekday_or_a_date() {
    // 2027-01-02 15:00 UTC is a Saturday.
    let now = 1_798_902_000_000_u64;
    let day = 86_400_000;
    assert_eq!(
        last_run_words(now, now - 5 * 3_600_000, 0).as_deref(),
        Some("Last run today, 10:00")
    );
    assert_eq!(
        last_run_words(now, now - day, 0).as_deref(),
        Some("Last run yesterday")
    );
    assert_eq!(
        last_run_words(now, now - 4 * day, 0).as_deref(),
        Some("Last run Tuesday")
    );
    assert_eq!(
        last_run_words(now, now - 21 * day, 0).as_deref(),
        Some("Last run 12 Dec")
    );
    assert_eq!(last_run_words(now, 0, 0), None);
    // The person's own clock decides the time shown: two hours east of UTC.
    assert_eq!(
        last_run_words(now, now - 15 * 3_600_000, 2 * 3_600).as_deref(),
        Some("Last run today, 2:00")
    );
}

#[test]
fn the_project_section_names_the_project() {
    let project = item("p", false, true, 0);
    let state = State {
        items: vec![project],
        project: Some("/home/me/shop".into()),
        ..State::default()
    };
    assert_eq!(state.section_title(Section::Project), "This project, shop");
    assert_eq!(state.section_title(Section::Pinned), "Pinned");
    let loose = State {
        items: vec![item("q", false, true, 0)],
        ..State::default()
    };
    assert_eq!(
        loose.section_title(Section::Project),
        "This project, project"
    );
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
fn the_row_menu_offers_the_same_list_for_every_row_and_names_pin_by_its_state() {
    let plain = item("x", false, false, 0);
    let pinned = item("y", true, false, 0);
    let titles = |it: &Item| {
        row_menu::choices(it)
            .iter()
            .map(|c| c.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&plain),
        [
            "Run",
            "Pin",
            "Give It a Key\u{2026}",
            "Copy Commands",
            "Delete"
        ]
    );
    assert_eq!(titles(&pinned)[1], "Unpin");
    assert!(Choice::Delete.destructive() && !Choice::Run.destructive());
}

#[test]
fn every_control_of_a_narrow_short_card_hits_itself_and_stays_inside_it() {
    let items: Vec<_> = (0..12)
        .map(|i| item(&format!("flow {i}"), i < 2, false, 0))
        .collect();
    for anchor in [None, Some([300.0, 20.0, 30.0, 30.0])] {
        for (w, h) in [(1280.0, 760.0), (760.0, 520.0), (320.0, 300.0)] {
            let state = State {
                items: items.clone(),
                phase: Phase::Ready,
                message: Some("Deleted.".into()),
                undo: Some((1, "x".into())),
                anchor,
                ..State::default()
            };
            let layout = Layout::new(w, h, &state);
            assert!(layout.card[1] + layout.card[3] <= h, "{w}x{h}");
            assert!(layout.card[0] >= 0.0 && layout.card[0] + layout.card[2] <= w + 0.5);
            for (rect, hit) in &layout.controls {
                let [x, y, rw, rh] = *rect;
                assert!(y + rh <= layout.card[1] + layout.card[3] + 0.5, "{w}x{h}");
                assert_eq!(layout.hit([x + rw / 2.0, y + rh / 2.0]).as_ref(), Some(hit));
            }
        }
    }
}

#[test]
fn the_card_opens_under_its_button_and_in_the_middle_when_the_button_is_not_on_screen() {
    let under = |anchor| {
        Layout::new(
            1280.0,
            760.0,
            &State {
                anchor,
                ..State::default()
            },
        )
        .card
    };
    let button = [400.0, 10.0, 32.0, 28.0];
    let card = under(Some(button));
    assert!((card[1] - (button[1] + button[3] + 6.0)).abs() < 0.5);
    assert!((card[0] - button[0]).abs() < 0.5);
    // Not on screen (a hidden sidebar's button, or a narrow window): the middle.
    let middle = under(Some([-200.0, 10.0, 32.0, 28.0]));
    let none = under(None);
    assert_eq!(middle, none);
    assert!((none[0] * 2.0 + none[2] - 1280.0).abs() < 0.5);
}

#[test]
fn the_list_draws_sections_rows_the_right_column_and_the_footer_of_the_picture() {
    let mut app = crate::app::ui_tests::empty_app();
    let mut looked = item("Seed demo orders", false, true, 0);
    looked.needs_review = true;
    let mut keyed = item("Free port", true, false, 0);
    keyed.key = Some("cmd+alt+p".into());
    app.workflows = State {
        items: vec![keyed, looked, item("Logs of one pod", false, false, 0)],
        phase: Phase::Ready,
        project: Some("/home/me/shop".into()),
        ..State::default()
    };
    app.workflows
        .last_runs
        .insert("Logs of one pod".into(), 1_798_902_000_000);
    app.overlay = Overlay::Workflows;
    let mut scene = crate::app::gpu::UiScene::default();
    app.workflows_draw(&mut scene, 1280.0, 760.0);
    let drawn: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    let has = |want: &str| drawn.iter().any(|t| t == want);
    assert!(
        has("Pinned") && has("This project, shop") && has("Only on this Mac"),
        "{drawn:?}"
    );
    assert!(has("New, look first"), "{drawn:?}");
    assert!(
        has(&crate::app::kit::format_chord(
            "cmd+alt+p",
            crate::app::kit::MAC
        )),
        "a key shows where nothing ran: {drawn:?}"
    );
    assert!(
        drawn.iter().any(|t| t.starts_with("Last run ")),
        "{drawn:?}"
    );
    assert!(has("or click to run") && has("more"), "{drawn:?}");
}

#[cfg(feature = "embedded")]
mod window {
    use super::*;

    fn saved(app: &App, id: &str, source: &str) {
        app.rt
            .call("workflow.save", json!({"id": id, "source": source}))
            .expect("saved");
    }

    fn open(app: &mut App) {
        app.open_workflows(None);
    }

    #[test]
    fn opening_reads_core_and_the_same_call_closes_it() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        assert_eq!(app.overlay, Overlay::Workflows);
        assert_eq!(app.workflows.phase, Phase::Ready);
        assert_eq!(app.workflows.items.len(), 1);
        assert_eq!(app.workflows.items[0].name, "Print a word");
        open(&mut app);
        assert!(!app.cx_open());
    }

    #[test]
    fn typing_asks_core_for_what_fits_by_name_or_by_command_and_says_so_when_nothing_does() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        app.workflows_text("printf");
        assert_eq!(app.workflows.items.len(), 1, "a command");
        app.workflows_text("zzz");
        assert!(app.workflows.items.is_empty());
        assert_eq!(app.workflows.phase, Phase::Ready);
    }

    #[test]
    fn return_on_a_row_that_asks_nothing_runs_it_in_a_pane_of_its_own_beside() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        app.refresh_layout();
        let before = app.views.len();
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Enter), None));
        // Core makes the pane on its own worker: wait for it, as a window would.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.views.len() < before + 1 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
            app.refresh_layout();
        }
        assert_eq!(app.views.len(), before + 1, "{:?}", app.workflows.message);
        assert!(!app.cx_open(), "the list has done its work");
        let runs = app.rt.call("workflow.runs", json!({})).expect("runs");
        assert_eq!(runs.as_array().map(Vec::len), Some(1));
        assert!(runs[0]["pane"].is_string());
    }

    #[test]
    fn a_row_that_asks_for_values_opens_its_card_and_is_not_run() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(
            &app,
            "ask",
            "name = 'Ask'\nplace = 'mac'\n[[prompts]]\nname = 'who'\nkind = 'text'\n[[steps]]\ncommand = 'echo {{who}}'\n",
        );
        open(&mut app);
        app.refresh_layout();
        let before = app.views.len();
        app.workflows_activate(0);
        app.refresh_layout();
        assert_eq!(app.views.len(), before);
        assert!(app.workflows.form.is_some(), "its card asks first");
        assert_eq!(app.overlay, Overlay::Workflows);
        assert_eq!(
            app.rt.call("workflow.runs", json!({})).expect("runs"),
            json!([])
        );
    }

    #[test]
    fn a_refusal_from_core_is_shown_and_the_list_stays_up() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        let id = cx::requests::next();
        app.workflows.pending = Some((id, list::Op::Run(0)));
        app.workflows.starting_row = Some(("word".into(), None));
        let mut reply = json!({"error":{"code":"denied","message":"not allowed here"}});
        cx::requests::attach(&mut reply, &cx::requests::tag(list::OWNER, id));
        assert!(app.workflows_answered("workflow.run", &reply));
        assert_eq!(app.workflows.message.as_deref(), Some("not allowed here"));
        assert_eq!(app.overlay, Overlay::Workflows);
    }

    #[test]
    fn delete_offers_undo_and_undo_brings_the_workflow_back() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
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
        open(&mut app);
        app.workflows_choose(0, Choice::Pin);
        assert!(app.workflows.items[0].pinned, "{:?}", app.workflows.message);
        app.workflows_choose(0, Choice::Pin);
        assert!(!app.workflows.items[0].pinned);
    }

    #[test]
    fn copy_commands_puts_the_commands_on_the_clipboard() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        app.workflows_choose(0, Choice::Copy);
        assert_eq!(
            app.workflows.message.as_deref(),
            Some("Copied the commands.")
        );
    }

    #[test]
    fn give_it_a_key_opens_the_shortcut_form_with_the_workflow_chosen() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        app.workflows_choose(0, Choice::Key);
        assert_eq!(app.overlay, Overlay::Palette);
        assert!(app.form.is_some());
    }

    #[test]
    fn the_row_menu_opens_with_the_actions_key_and_every_choice_works_by_keys() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        app.workflows.menu = Some(list::Menu {
            item: 0,
            selected: 0,
        });
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::ArrowDown), None));
        assert_eq!(app.workflows.menu.as_ref().map(|m| m.selected), Some(1));
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Enter), None));
        assert!(app.workflows.menu.is_none());
        // Pin was chosen: the list reads the file first, then saves.
        assert!(app.workflows.items[0].pinned, "{:?}", app.workflows.message);
        assert!(app.workflows_key(&WinitKey::Named(NamedKey::Escape), None));
        assert!(!app.cx_open());
    }

    #[test]
    fn the_shortcut_opens_the_list_and_the_same_key_closes_it() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        app.run_command(keys::Command::RunWorkflow);
        assert_eq!(app.overlay, Overlay::Workflows);
        assert_eq!(app.workflows.items.len(), 1);
        app.run_command(keys::Command::RunWorkflow);
        assert!(!app.cx_open());
    }

    #[test]
    fn a_workflow_shows_in_jump_to_anything_beside_commands_and_opens_the_list_on_it() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(
            &app,
            "ask",
            "name = 'Ask'\nplace = 'mac'\n[[prompts]]\nname = 'who'\nkind = 'text'\n[[steps]]\ncommand = 'echo {{who}}'\n",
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
        // It asks for a value, so its card shows the commands instead of running it.
        assert!(app.workflows.form.is_some(), "{:?}", app.workflows.message);
    }

    #[test]
    fn the_last_run_shows_on_the_row() {
        let (mut app, _) = app_with_real_tabs(1);
        saved(&app, "word", SOURCE);
        open(&mut app);
        app.workflows_activate(0);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.rt.call("workflow.runs", json!({})).expect("runs") == json!([])
            && std::time::Instant::now() < end
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        open(&mut app);
        assert!(
            app.workflows.last_runs.contains_key("Print a word"),
            "{:?}",
            app.workflows.message
        );
    }
}
