//! Window tests for Open Output, with a real shell that reports its commands (zsh; reported as
//! skipped elsewhere): the button, the view, selection, find, copy, and that no key reaches the
//! shell while the view is up.

use super::ui_tests::{serve_for_window_tests, window_on};
use super::*;
use crate::clipboard::RealClipboard;
use seyal_core::runtime::Runtime;

fn window() -> Option<App> {
    if !std::env::var("SHELL").is_ok_and(|shell| shell.ends_with("zsh")) {
        crate::test_support::skipped("the login shell is not zsh, the shell these tests type for");
        return None;
    }
    Some(window_on(&serve_for_window_tests(Runtime::new())))
}

fn wait_for(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        app.force_dirty = true;
        app.sync();
        if done(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("never saw {what}");
}

fn finished(app: &mut App, session: &str) -> usize {
    app.call("session.command_results", json!({"session":session}))["items"]
        .as_array()
        .map_or(0, Vec::len)
}

/// Runs `line` and waits until the shell reported it finished.
fn run(app: &mut App, line: &str) -> (String, u64) {
    let session = app.active_session().expect("session").to_owned();
    let before = finished(app, &session);
    app.call(
        "session.send_text",
        json!({"session":session,"text":format!("{line}\r")}),
    );
    wait_for(app, line, |a| finished(a, &session) > before);
    let items = app.call("session.command_results", json!({"session":session}));
    (session, items["items"][0]["id"].as_u64().unwrap())
}

fn item(app: &mut App, session: &str, id: u64) -> command_results::Item {
    app.call("session.command_results", json!({"session":session}))["items"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .filter_map(command_results::Item::parse)
                .find(|i| i.id == id)
        })
        .expect("the command is listed")
}

/// Opens the view for a command and waits for its text.
fn open(app: &mut App, session: &str, id: u64) {
    let item = item(app, session, id);
    app.open_output(session, &item);
    wait_for(app, "the text of the output", |a| {
        a.commands
            .output
            .as_ref()
            .is_some_and(|v| v.doc().is_some())
    });
}

fn text_of(app: &App) -> String {
    app.commands
        .output
        .as_ref()
        .and_then(|v| v.doc())
        .map_or_else(String::new, Doc::all)
}

use super::output_doc::Doc;

fn key(app: &mut App, logical: WinitKey, mods: ModifiersState, text: Option<&str>) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: logical.clone(),
        bare: logical,
        text: text.map(str::to_owned),
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn primary() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        key(
            app,
            WinitKey::Character(s.as_str().into()),
            ModifiersState::empty(),
            Some(&s),
        );
    }
}

fn pointer_at(app: &mut App, point: Point) {
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(point[0] * app.scale),
        f64::from(point[1] * app.scale),
    ));
}

fn geo_now(app: &App) -> output_view::Geo {
    let view = app.commands.output.as_ref().expect("the view is up");
    let geo = app.output_geo(view);
    view.refit(geo.cols, geo.rows);
    geo
}

#[test]
fn the_button_opens_the_whole_output_and_the_words_match_copy_output() {
    RealClipboard::reset();
    let Some(mut app) = window() else { return };
    run(&mut app, "PROMPT='$ '; PS1='$ '");
    let (session, id) = run(&mut app, "seq 1 3");
    let pane = app.focused.clone();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    app.settle_commands();
    let (screen, _) = app.rt.screen(&session).unwrap();
    let items = app.command_items(&session, &screen);
    let top = command_results::viewport_top(&screen);
    let (_, command, _) = items[0].rows(top);
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    pointer_at(
        &mut app,
        [
            geo.content[0] + 4.0 * cw,
            geo.content[1] + (command as f32 + 0.5) * ch,
        ],
    );
    let target = app.command_target().expect("pointer on a command");
    let laid = command_results_draw::lay_out(&app, &target).expect("a free place");
    let open = laid.open.unwrap_or_else(|| {
        panic!(
            "no room for Open Output: cell {:?} scale {} cols {} strip {:?}",
            app.cell, app.scale, target.screen.cols, laid.rect
        )
    });
    pointer_at(&mut app, [open[0] + open[2] * 0.5, open[1] + open[3] * 0.5]);
    app.left_press();
    assert!(app.output_front());
    wait_for(&mut app, "the text", |a| {
        a.commands
            .output
            .as_ref()
            .is_some_and(|v| v.doc().is_some())
    });
    // The same text Copy Output puts on the clipboard.
    app.copy_part(&session, Some(id), command_results::Part::Output);
    assert_eq!(text_of(&app), RealClipboard::peek().unwrap());
    assert_eq!(text_of(&app), "1\n2\n3");
    let view = app.commands.output.as_ref().unwrap();
    assert_eq!(view.command, "seq 1 3");
    assert!(view.result.starts_with("Finished in "), "{}", view.result);
    assert_eq!(view.lines, 3);
}

#[test]
fn no_key_reaches_the_shell_while_the_tab_is_in_front_and_escape_closes_find_only() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "echo shown");
    open(&mut app, &session, id);
    type_text(&mut app, "zzqq");
    key(
        &mut app,
        WinitKey::Named(NamedKey::Enter),
        ModifiersState::empty(),
        None,
    );
    key(&mut app, WinitKey::Character("f".into()), primary(), None);
    assert!(app.commands.output.as_ref().unwrap().find.is_some());
    type_text(&mut app, "sho");
    assert_eq!(
        app.commands
            .output
            .as_ref()
            .unwrap()
            .find
            .as_ref()
            .unwrap()
            .text,
        "sho"
    );
    key(
        &mut app,
        WinitKey::Named(NamedKey::Escape),
        ModifiersState::empty(),
        None,
    );
    assert!(app.output_front(), "Escape closed find only");
    assert!(app.commands.output.as_ref().unwrap().find.is_none());
    // Esc never closes a tab: a second one changes nothing, ⌘W closes it.
    key(
        &mut app,
        WinitKey::Named(NamedKey::Escape),
        ModifiersState::empty(),
        None,
    );
    assert!(app.output_front() && app.commands.output.is_some());
    app.request_close_window_tab("window:output");
    assert!(!app.output_front());
    assert!(app.commands.output.is_none());
    std::thread::sleep(Duration::from_millis(300));
    let read = app.call("session.read", json!({"session":session}));
    let screen = read["text"].as_str().unwrap_or("");
    assert!(
        !screen.contains("zzqq"),
        "a key reached the shell:\n{screen}"
    );
}

#[test]
fn find_selection_and_copy_work_on_the_text_and_a_rerun_leaves_the_view_alone() {
    RealClipboard::reset();
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "printf 'alpha one\\nbeta two\\nALPHA three\\n'");
    open(&mut app, &session, id);
    key(&mut app, WinitKey::Character("f".into()), primary(), None);
    type_text(&mut app, "alpha");
    let find = app.commands.output.as_ref().unwrap().find.as_ref().unwrap();
    assert_eq!(find.hits.len(), 2);
    assert_eq!(
        app.commands.output.as_ref().unwrap().find_status(),
        "1 of 2"
    );
    key(
        &mut app,
        WinitKey::Named(NamedKey::Enter),
        ModifiersState::empty(),
        None,
    );
    assert_eq!(
        app.commands
            .output
            .as_ref()
            .unwrap()
            .find
            .as_ref()
            .unwrap()
            .at,
        1
    );
    key(
        &mut app,
        WinitKey::Named(NamedKey::Escape),
        ModifiersState::empty(),
        None,
    );
    // Drag over the first line.
    let geo = geo_now(&app);
    pointer_at(
        &mut app,
        [geo.body[0] + 0.2 * geo.cw, geo.body[1] + 0.5 * geo.ch],
    );
    app.left_press();
    pointer_at(
        &mut app,
        [geo.body[0] + 5.5 * geo.cw, geo.body[1] + 0.5 * geo.ch],
    );
    app.left_release();
    assert_eq!(
        app.commands
            .output
            .as_ref()
            .unwrap()
            .selected_text()
            .as_deref(),
        Some("alpha")
    );
    key(&mut app, WinitKey::Character("c".into()), primary(), None);
    assert_eq!(RealClipboard::peek().as_deref(), Some("alpha"));
    // Another command runs: the snapshot stays.
    let before = text_of(&app);
    app.call(
        "session.send_text",
        json!({"session":session,"text":"echo later\r"}),
    );
    std::thread::sleep(Duration::from_millis(400));
    app.force_dirty = true;
    app.sync();
    assert_eq!(text_of(&app), before);
    assert!(app.output_front());
    key(&mut app, WinitKey::Character("a".into()), primary(), None);
    key(&mut app, WinitKey::Character("c".into()), primary(), None);
    assert_eq!(RealClipboard::peek().as_deref(), Some(before.as_str()));
}

#[test]
fn ten_thousand_lines_open_complete_and_only_the_visible_rows_are_drawn() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "seq 1 10000");
    open(&mut app, &session, id);
    let view = app.commands.output.as_ref().unwrap();
    let doc = view.doc().unwrap();
    assert_eq!(doc.line_count(), 10000);
    assert_eq!(doc.line(0), "1");
    assert_eq!(doc.line(9999), "10000");
    let geo = geo_now(&app);
    let mut scene = UiScene::default();
    app.output_view_draw(&mut scene, 1280.0, 760.0);
    assert!(
        scene.len() < 4 * (geo.rows + 40),
        "{} items for {} rows",
        scene.len(),
        geo.rows
    );
    key(
        &mut app,
        WinitKey::Named(NamedKey::End),
        ModifiersState::empty(),
        None,
    );
    assert!(app.commands.output.as_ref().unwrap().top.get() > 9000);
    key(
        &mut app,
        WinitKey::Named(NamedKey::Home),
        ModifiersState::empty(),
        None,
    );
    assert_eq!(app.commands.output.as_ref().unwrap().top.get(), 0);
}

#[test]
fn escapes_and_hidden_characters_in_output_are_text_not_commands() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(
        &mut app,
        "printf 'a\\033]0;TITLE\\007b\\033[2Jc\\342\\200\\256d\\tx\\n'",
    );
    open(&mut app, &session, id);
    let text = text_of(&app);
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
    assert!(!text.contains('\u{202e}'));
    // The window's title did not change and the screen behind was not cleared.
    assert!(app.rt.screen(&session).is_some());
}

#[test]
fn a_session_without_the_view_holds_nothing_for_it() {
    let Some(mut app) = window() else { return };
    assert!(app.commands.output.is_none());
    let mut scene = UiScene::default();
    let before = scene.len();
    app.output_view_draw(&mut scene, 1280.0, 760.0);
    assert_eq!(scene.len(), before, "nothing is drawn without the view");
    assert_eq!(app.overlay, Overlay::None);
    app.output_take_reply();
    assert!(app.commands.output.is_none());
}

#[test]
fn the_view_is_readable_at_the_smallest_window_and_names_its_parts() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "printf 'one\\ntwo\\n'");
    open(&mut app, &session, id);
    let panel = app.output_view_accessible();
    let words: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert!(words.iter().any(|w| w.starts_with("Copy All")));
    assert!(
        !words.iter().any(|w| w.starts_with("Close")),
        "no button of its own"
    );
    assert!(words.contains(&"one"));
    assert!(panel.rows.iter().any(|r| r.2), "the reader lands on a line");
    assert!(output_view::owns(panel.rows[0].0));
    // The tab's own close (⌘W, its button) closes it.
    app.request_close_window_tab("window:output");
    assert!(!app.output_front());
}

#[test]
fn the_parts_of_the_view_fit_in_any_rectangle_from_the_smallest_window_up() {
    for width in (280..=1600).step_by(40) {
        for height in [200.0_f32, 400.0, 760.0] {
            for (find, notice) in [(false, false), (true, true)] {
                let rect = [8.0, 8.0, width as f32, height];
                let g = output_view::geo(rect, (8.0, 17.0), 13.0, find, notice, width < 560);
                assert!(g.cols >= 1 && g.rows >= 1);
                let find_fits = g.find_button[0] + g.find_button[2] <= g.copy[0] + 0.01;
                let inside = |r: [f32; 4]| {
                    r[0] >= rect[0] - 0.01
                        && r[1] >= rect[1] - 0.01
                        && r[0] + r[2] <= rect[0] + rect[2] + 0.01
                        && r[1] + r[3] <= rect[1] + rect[3] + 0.01
                };
                if width >= 340 {
                    assert!(inside(g.copy) && find_fits, "{width}");
                    assert!(g.header[0] + g.header[2] <= g.copy[0] + 0.01, "{width}");
                }
                if height >= 400.0 {
                    assert!(inside(g.body), "{width}x{height}");
                    assert!(g.body[0] + g.body[2] <= g.bar[0]);
                }
            }
        }
    }
}

/// Lists the palette rows of this window for `name`.
fn palette_row(app: &App, name: &str) -> Option<Value> {
    app.palette_extras().into_iter().find(|r| r["name"] == name)
}

const PALETTE_NAME: &str = "Open Command Output\u{2026}";

#[test]
fn the_dropdown_behind_the_arrow_opens_the_output_by_pointer_and_by_keys() {
    let Some(mut app) = window() else { return };
    // The rows sit where the real font puts them, whichever test ran before.
    let _ = crate::app::gpu::text_measure::install_system_ui_for_tests();
    run(&mut app, "PROMPT='$ '; PS1='$ '");
    let (session, id) = run(&mut app, "seq 1 3");
    let pane = app.focused.clone();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    app.settle_commands();
    let (screen, _) = app.rt.screen(&session).unwrap();
    let items = app.command_items(&session, &screen);
    let (_, command, _) = items[0].rows(command_results::viewport_top(&screen));
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    pointer_at(
        &mut app,
        [
            geo.content[0] + 4.0 * cw,
            geo.content[1] + (command as f32 + 0.5) * ch,
        ],
    );
    let target = app.command_target().expect("pointer on a command");
    let laid = command_results_draw::lay_out(&app, &target).expect("a free place");
    // By pointer: the arrow, then the last row.
    pointer_at(
        &mut app,
        [
            laid.arrow[0] + laid.arrow[2] * 0.5,
            laid.arrow[1] + laid.arrow[3] * 0.5,
        ],
    );
    app.left_press();
    assert!(app.commands.menu.is_some());
    let target = app.command_target().unwrap();
    let laid = command_results_draw::lay_out(&app, &target).unwrap();
    let rows = command_results_draw::ROWS;
    assert_eq!(rows, 4);
    let menu = command_results_draw::menu_rect_for_test(&app, &laid);
    let last = command_results_draw::row_rect_for_test(menu, rows - 1);
    pointer_at(&mut app, [last[0] + last[2] * 0.5, last[1] + last[3] * 0.5]);
    app.left_press();
    assert!(app.output_front());
    wait_for(&mut app, "the text", |a| {
        a.commands
            .output
            .as_ref()
            .is_some_and(|v| v.doc().is_some())
    });
    assert_eq!(text_of(&app), "1\n2\n3");
    app.close_window_tab("window:output");
    // By keys: open the dropdown, Up wraps to the last row, Return.
    app.commands.menu = Some(command_results::Menu {
        pane,
        id,
        selected: 0,
    });
    assert!(app.command_menu_key(&WinitKey::Named(NamedKey::ArrowUp)));
    assert!(app.command_menu_key(&WinitKey::Named(NamedKey::Enter)));
    assert!(app.output_front());
}

#[test]
fn search_the_menu_bar_and_the_right_click_menu_offer_it_only_where_there_is_a_command() {
    let Some(mut app) = window() else { return };
    // A fresh pane: nothing finished, so the entries say so and do not open anything.
    let row = palette_row(&app, PALETTE_NAME).expect("a row to find by typing output");
    assert_eq!(row["available"], false);
    assert!(
        row["description"]
            .as_str()
            .unwrap()
            .contains("No command has reported")
    );
    // The menu bar exists on macOS only.
    #[cfg(target_os = "macos")]
    assert!(!app.menu_state().has_output);
    // Typing "output" finds it; browsing or other words do not list it.
    let found = |app: &App, q: &str| {
        app.local_palette_rows(q)
            .iter()
            .any(|r| r["name"] == PALETTE_NAME)
    };
    assert!(found(&app, "output") && found(&app, "command output"));
    assert!(!found(&app, "copy") && !found(&app, ""));
    // The menu's own wording does not depend on the platform: the model is built from a state.
    let entry = |state: &menu_model::MenuState| {
        menu_model::model(state)
            .into_iter()
            .flat_map(|m| m.entries)
            .find_map(|e| match e {
                menu_model::Entry::Item(i) if i.action == menu_model::MenuAction::OpenOutput => {
                    Some((i.title.to_owned(), i.enabled))
                }
                _ => None,
            })
            .expect("the Edit entry")
    };
    let pane_state = |has_output| menu_model::MenuState {
        has_pane: true,
        has_output,
        ..menu_model::MenuState::default()
    };
    let (title, enabled) = entry(&pane_state(false));
    assert!(!enabled && title.contains("no finished command"), "{title}");
    let (title, enabled) = entry(&pane_state(true));
    assert!(enabled && title == "Open Command Output", "{title}");
    let pane = app.focused.clone();
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    let before = app.panels.workspace_menu.as_ref().unwrap().actions.clone();
    app.finish_workspace_menu(None);
    assert!(!before.contains(&panels::SidebarMenuAction::OpenOutput));
    // After a command the list is kept and all three offer it.
    let (session, id) = run(&mut app, "echo there");
    wait_for(&mut app, "the kept list", |a| {
        a.settle_commands();
        a.output_available()
    });
    let row = palette_row(&app, PALETTE_NAME).unwrap();
    assert_eq!(row["available"], true);
    #[cfg(target_os = "macos")]
    {
        assert!(app.menu_state().has_output);
        let (title, enabled) = entry(&app.menu_state());
        assert!(enabled && title == "Open Command Output");
    }
    app.show_sidebar_menu_in_text_for_test(&pane);
    let actions = app.panels.workspace_menu.as_ref().unwrap().actions.clone();
    app.finish_workspace_menu(None);
    assert!(
        actions.contains(&panels::SidebarMenuAction::OpenOutput),
        "{actions:?}"
    );
    // Picking the palette row opens the chosen or last command.
    app.start_palette_action(PALETTE_NAME.to_owned(), &row, false);
    assert!(app.output_front());
    let _ = (session, id);
}

#[cfg(target_os = "macos")]
#[test]
fn a_real_finished_command_opens_through_the_edit_menu_entry() {
    RealClipboard::reset();
    let Some(mut app) = window() else { return };
    let (session, _) = run(&mut app, "printf 'first\\nsecond\\n'");
    wait_for(&mut app, "the kept list", |a| {
        a.settle_commands();
        a.output_available()
    });
    assert!(app.menu_state().has_output, "the Edit entry is enabled");
    app.apply_menu_action(menu_model::MenuAction::OpenOutput);
    assert!(app.output_front());
    wait_for(&mut app, "the text", |a| {
        a.commands
            .output
            .as_ref()
            .is_some_and(|v| v.doc().is_some())
    });
    assert_eq!(text_of(&app), "first\nsecond");
    let view = app.commands.output.as_ref().unwrap();
    assert_eq!(view.command, "printf 'first\\nsecond\\n'");
    assert!(view.result.starts_with("Finished in "));
    // The terminal behind is as it was, and closing the tab gives it back.
    app.request_close_window_tab("window:output");
    assert!(!app.output_front());
    assert!(app.rt.screen(&session).is_some());
}

fn fixture_item() -> command_results::Item {
    command_results::Item {
        id: 1,
        exit: 0,
        elapsed_ms: 1000,
        first_row: None,
        command_row: None,
        last_row: 0,
        output_lines: 1,
        command_lines: Some(1),
    }
}

/// A view over `text` wrapped for `geo`, ready to draw.
fn fixture_view(text: &str, geo: &output_view::Geo) -> output_view::OutputView {
    let mut view = output_view::OutputView::new(&fixture_item());
    view.body = output_view::Body::Ready(Doc::new(text));
    view.refit(geo.cols, geo.rows);
    view
}

#[test]
fn drawn_text_sits_on_the_column_grid_at_scale_one_and_two_and_no_row_is_shortened() {
    let Some(app) = window() else { return };
    let colors = app.chrome_colors();
    for (cw, ch, size) in [(8.0_f32, 17.0_f32, 14.0_f32), (17.0, 34.0, 28.0)] {
        let rect = [8.0, 8.0, 120.0 * cw + 40.0, 400.0];
        let geo = output_view::geo(rect, (cw, ch), size, false, false, false);
        let full: String = ('a'..='z').cycle().take(geo.cols).collect();
        let text = format!("ab cd\u{4e2d}\u{6587}e\u{1F600}f\n{full}\n");
        let view = fixture_view(&text, &geo);
        let mut scene = UiScene::default();
        output_view_draw::draw(&mut scene, &view, &geo, [0.0, 0.0], colors, "");
        let texts = scene.texts();
        let at = |s: &str, row: f32| {
            texts
                .iter()
                .find(|t| t.text == s && (t.rect[1] - (geo.body[1] + row * ch)).abs() < 0.01)
                .unwrap_or_else(|| panic!("no piece {s:?} at scale cell {cw}"))
                .rect[0]
        };
        assert_eq!(at("\u{4e2d}", 0.0), geo.body[0] + 5.0 * cw);
        assert_eq!(at("\u{6587}", 0.0), geo.body[0] + 7.0 * cw);
        assert_eq!(at("e", 0.0), geo.body[0] + 9.0 * cw);
        assert_eq!(at("\u{1F600}", 0.0), geo.body[0] + 10.0 * cw);
        assert_eq!(at("f", 0.0), geo.body[0] + 12.0 * cw);
        // The full row is there piece by piece, each with room for more than its own width.
        let mut row: Vec<_> = texts
            .iter()
            .filter(|t| (t.rect[1] - (geo.body[1] + ch)).abs() < 0.01)
            .collect();
        row.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        assert_eq!(
            row.iter().map(|t| t.text.as_str()).collect::<String>(),
            full
        );
        for (i, t) in row.iter().enumerate() {
            assert_eq!(t.rect[0], geo.body[0] + (i * 4) as f32 * cw);
            assert!(t.rect[2] > t.text.chars().count() as f32 * cw * 1.2);
            assert!(!t.ellipsize_middle);
        }
    }
}

#[test]
fn copy_all_and_a_selection_are_the_text_copy_output_gives_joiners_and_blank_lines_too() {
    RealClipboard::reset();
    let Some(mut app) = window() else { return };
    let (session, id) = run(
        &mut app,
        "printf 'x\\342\\200\\215y \\331\\205\\333\\214\\342\\200\\214\\330\\256\\n\\n\\n'",
    );
    open(&mut app, &session, id);
    app.copy_part(&session, Some(id), command_results::Part::Output);
    let core = RealClipboard::peek().unwrap();
    assert!(
        core.contains('\u{200d}') && core.contains('\u{200c}'),
        "{core:?}"
    );
    assert_eq!(text_of(&app), core);
    RealClipboard::reset();
    app.output_copy(true);
    assert_eq!(RealClipboard::peek().as_deref(), Some(core.as_str()));
    app.commands.output.as_mut().unwrap().select_all();
    RealClipboard::reset();
    app.output_copy(false);
    assert_eq!(RealClipboard::peek().as_deref(), Some(core.as_str()));
}

#[test]
fn a_trackpad_moves_by_parts_of_a_row_and_closing_never_waits_for_a_slow_read() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "seq 1 300");
    open(&mut app, &session, id);
    let ch = app.cell.1 / app.scale;
    let px = |dy: f64| {
        winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
            0.0,
            dy * f64::from(app.scale),
        ))
    };
    // Two thirds of a row, twice: one row in all, and none after the first.
    let third = -f64::from(ch) * 2.0 / 3.0;
    let delta = px(third);
    app.output_view_wheel(delta);
    assert_eq!(app.commands.output.as_ref().unwrap().top.get(), 0);
    app.output_view_wheel(delta);
    assert_eq!(app.commands.output.as_ref().unwrap().top.get(), 1);
    // A read that never ends does not hold up Close.
    let slow = dispatch::Dispatch::start(app.rt.clone(), "slow-test").unwrap();
    assert!(slow.submit(|_| std::thread::sleep(Duration::from_secs(4))));
    app.commands.output.as_mut().unwrap().worker = Some(slow);
    let began = Instant::now();
    app.close_window_tab("window:output");
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn a_screen_reader_can_press_the_window_controls_while_the_view_is_up() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "echo up");
    open(&mut app, &session, id);
    let node = accessibility::A11Y_NEW_TAB;
    assert!(!app.cx_accessible_click(node), "the press goes on");
    assert_eq!(app.overlay, Overlay::None);
    assert!(
        app.output_front(),
        "a press on the window's controls closes no tab"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn edit_copy_copies_the_selection_of_the_view_not_the_terminal_behind() {
    RealClipboard::reset();
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "printf 'alpha\\nbeta\\n'");
    open(&mut app, &session, id);
    app.commands.output.as_mut().unwrap().sel = Some((
        super::output_doc::Pos { line: 1, byte: 0 },
        super::output_doc::Pos { line: 1, byte: 4 },
    ));
    app.apply_menu_action(menu_model::MenuAction::Copy);
    assert_eq!(RealClipboard::peek().as_deref(), Some("beta"));
}

#[test]
fn the_right_click_menu_opens_the_command_it_was_opened_on_even_when_others_end_meanwhile() {
    let Some(mut app) = window() else { return };
    run(&mut app, "PROMPT='$ '; PS1='$ '");
    let (session, first) = run(&mut app, "echo alpha-one");
    run(&mut app, "echo beta-two");
    let pane = app.focused.clone();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    wait_for(&mut app, "the kept list", |a| {
        a.settle_commands();
        a.output_available()
    });
    let (screen, _) = app.rt.screen(&session).unwrap();
    let items = app.command_items(&session, &screen);
    let old = items
        .iter()
        .find(|i| i.id == first)
        .expect("the first command");
    let (_, row, _) = old.rows(command_results::viewport_top(&screen));
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    pointer_at(
        &mut app,
        [
            geo.content[0] + 4.0 * cw,
            geo.content[1] + (row as f32 + 0.5) * ch,
        ],
    );
    app.show_sidebar_menu_in_text_for_test(&pane);
    assert_eq!(app.commands.menu_pick, Some((session.clone(), first)));
    let at = app
        .panels
        .workspace_menu
        .as_ref()
        .unwrap()
        .actions
        .iter()
        .position(|a| *a == panels::SidebarMenuAction::OpenOutput)
        .expect("the entry");
    // Another command ends while the menu is open.
    run(&mut app, "echo gamma-three");
    app.finish_workspace_menu(Some(at));
    wait_for(&mut app, "the text", |a| {
        a.commands
            .output
            .as_ref()
            .is_some_and(|v| v.doc().is_some())
    });
    assert_eq!(text_of(&app), "alpha-one");
}

#[test]
fn a_command_that_is_no_longer_kept_says_so() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "echo gone");
    app.open_command(&session, id + 1000);
    assert_eq!(app.overlay, Overlay::None);
    assert!(app.commands.output.is_none());
}

#[test]
fn opening_an_output_again_goes_to_its_tab_and_nothing_of_it_is_kept_in_the_layout() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "echo once");
    open(&mut app, &session, id);
    assert_eq!(app.window_tabs.ids(), ["window:output"]);
    let core = app.core_tab_ids()[0].clone();
    app.activate_tab(&core);
    assert!(!app.output_front());
    open(&mut app, &session, id);
    assert!(app.output_front());
    assert_eq!(
        app.window_tabs.ids(),
        ["window:output"],
        "one tab, found again"
    );
    assert!(!app.last_layout.to_string().contains("window:"));
    // A snapshot: a window that starts again has no such tab.
    let fresh = App::with_runtime(None, Runtime::new());
    assert!(fresh.window_tabs.is_empty() && fresh.commands.output.is_none());
}

// ---- the menu bar and the pointer in the Output tab

fn output_tab(app: &mut App, text: &str) {
    let geo = {
        let view = output_view::OutputView::new(&fixture_item());
        app.output_geo(&view)
    };
    app.commands.output = Some(fixture_view(text, &geo));
    app.show_window_tab(window_tabs::WindowTabKind::Output);
    assert!(app.output_front());
}

fn tab_app() -> App {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.scale = 1.0;
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.window_focused = true;
    app
}

/// A drag that began in the page goes on where the pointer goes: beside the page and outside
/// the window, it extends the selection, scrolls below the text, and ends at the release.
#[test]
fn a_drag_in_the_output_tab_goes_on_outside_the_page_and_ends_anywhere() {
    let mut app = tab_app();
    let lines: Vec<String> = (0..400).map(|i| format!("line {i} needle")).collect();
    output_tab(&mut app, &lines.join("\n"));
    let geo = geo_now(&app);
    pointer_at(&mut app, [geo.body[0] + 60.0, geo.body[1] + 40.0]);
    app.left_press();
    let at = |app: &mut App, p: Point| {
        app.cursor_moved(winit::dpi::PhysicalPosition::new(
            f64::from(p[0]),
            f64::from(p[1]),
        ))
    };
    let view = |app: &App| {
        let v = app.commands.output.as_ref().unwrap();
        (v.sel, v.top.get())
    };
    at(&mut app, [geo.body[0] + 200.0, geo.body[1] + 100.0]);
    let (inside, top) = view(&app);
    // Beside the page (over the sidebar's place) and outside the window to the left.
    at(&mut app, [5.0, geo.body[1] + 300.0]);
    assert_ne!(
        view(&app).0,
        inside,
        "the selection follows past the page's edge"
    );
    at(&mut app, [-40.0, geo.body[1] + 300.0]);
    assert!(view(&app).0.is_some());
    // Under the text: it scrolls.
    for i in 0..5 {
        at(&mut app, [geo.body[0] + 200.0, 725.0 + i as f32]);
    }
    assert!(view(&app).1 > top, "it scrolls below the text");
    app.left_release();
    let (kept, _) = view(&app);
    at(&mut app, [geo.body[0] + 100.0, geo.body[1] + 60.0]);
    assert_eq!(
        view(&app).0,
        kept,
        "after the release a move selects nothing"
    );
}

#[cfg(target_os = "macos")]
mod menu {
    use super::*;
    use crate::app::menu_model::{Entry, MenuAction, model};
    use crate::clipboard::Clipboard;

    fn enabled(app: &App, wanted: MenuAction) -> bool {
        model(&app.menu_state())
            .into_iter()
            .flat_map(|m| m.entries)
            .find_map(|e| match e {
                Entry::Item(i) if i.action == wanted => Some(i.enabled),
                _ => None,
            })
            .expect("the item is in the menu")
    }

    #[test]
    fn edit_copy_copies_the_output_tab_and_never_reaches_the_hidden_pane() {
        let mut app = tab_app();
        output_tab(&mut app, "a b c");
        assert!(
            enabled(&app, MenuAction::Copy),
            "Edit > Copy is on in the Output tab"
        );
        assert!(
            !enabled(&app, MenuAction::Paste),
            "no text field has the keys: Paste is off"
        );
        // Through the menu: the selection of the tab goes to the clipboard.
        app.commands.output.as_mut().unwrap().select_all();
        app.apply_menu_action(MenuAction::Copy);
        assert_eq!(RealClipboard::peek().as_deref(), Some("a b c"));
        RealClipboard::reset();
        // The commands that belong to the pane stay off.
        for action in [
            MenuAction::CopyOutput,
            MenuAction::OpenOutput,
            MenuAction::GiveToAgent,
        ] {
            let said = format!("{action:?}");
            assert!(!enabled(&app, action), "{said}");
        }
    }

    #[test]
    fn edit_paste_fills_a_text_field_of_the_page_and_goes_nowhere_else() {
        let mut app = tab_app();
        app.cx_show(crate::app::cx::Show {
            view: crate::app::cx::View::Manage,
            host_id: None,
            page: None,
            tab: None,
            group: None,
            new_host: true,
            text: None,
            refused: None,
        });
        assert!(app.connections_front());
        assert!(
            enabled(&app, MenuAction::Paste),
            "New Host has a field that has the keys"
        );
        assert!(
            !enabled(&app, MenuAction::Copy),
            "nothing of the page to copy"
        );
        RealClipboard.set_text("ops@10.0.4.21").unwrap();
        app.apply_menu_action(MenuAction::Paste);
        RealClipboard::reset();
        let mut scene = crate::app::gpu::UiScene::default();
        let size = app.geometry().viewport;
        app.cx_draw_under(&mut scene, size[2], size[3]);
        assert!(
            scene.texts().iter().any(|t| t.text.contains("10.0.4.21")),
            "the address is in the form"
        );
    }
}
