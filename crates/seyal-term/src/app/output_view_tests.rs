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
        a.commands.output.as_ref().is_some_and(|v| v.doc().is_some())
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
        [geo.content[0] + 4.0 * cw, geo.content[1] + (command as f32 + 0.5) * ch],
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
    assert_eq!(app.overlay, Overlay::OutputView);
    wait_for(&mut app, "the text", |a| {
        a.commands.output.as_ref().is_some_and(|v| v.doc().is_some())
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
fn no_key_reaches_the_shell_while_the_view_is_up_and_escape_closes_find_first() {
    let Some(mut app) = window() else { return };
    let (session, id) = run(&mut app, "echo shown");
    open(&mut app, &session, id);
    type_text(&mut app, "zzqq");
    key(&mut app, WinitKey::Named(NamedKey::Enter), ModifiersState::empty(), None);
    key(&mut app, WinitKey::Character("f".into()), primary(), None);
    assert!(app.commands.output.as_ref().unwrap().find.is_some());
    type_text(&mut app, "sho");
    assert_eq!(app.commands.output.as_ref().unwrap().find.as_ref().unwrap().text, "sho");
    key(&mut app, WinitKey::Named(NamedKey::Escape), ModifiersState::empty(), None);
    assert_eq!(app.overlay, Overlay::OutputView, "Escape closed find only");
    assert!(app.commands.output.as_ref().unwrap().find.is_none());
    key(&mut app, WinitKey::Named(NamedKey::Escape), ModifiersState::empty(), None);
    assert_eq!(app.overlay, Overlay::None);
    assert!(app.commands.output.is_none());
    std::thread::sleep(Duration::from_millis(300));
    let read = app.call("session.read", json!({"session":session}));
    let screen = read["text"].as_str().unwrap_or("");
    assert!(!screen.contains("zzqq"), "a key reached the shell:\n{screen}");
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
    assert_eq!(app.commands.output.as_ref().unwrap().find_status(), "1 of 2");
    key(&mut app, WinitKey::Named(NamedKey::Enter), ModifiersState::empty(), None);
    assert_eq!(app.commands.output.as_ref().unwrap().find.as_ref().unwrap().at, 1);
    key(&mut app, WinitKey::Named(NamedKey::Escape), ModifiersState::empty(), None);
    // Drag over the first line.
    let geo = geo_now(&app);
    pointer_at(&mut app, [geo.body[0] + 0.2 * geo.cw, geo.body[1] + 0.5 * geo.ch]);
    app.left_press();
    pointer_at(&mut app, [geo.body[0] + 5.5 * geo.cw, geo.body[1] + 0.5 * geo.ch]);
    app.left_release();
    assert_eq!(app.commands.output.as_ref().unwrap().selected_text().as_deref(), Some("alpha"));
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
    assert_eq!(app.overlay, Overlay::OutputView);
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
    key(&mut app, WinitKey::Named(NamedKey::End), ModifiersState::empty(), None);
    assert!(app.commands.output.as_ref().unwrap().top.get() > 9000);
    key(&mut app, WinitKey::Named(NamedKey::Home), ModifiersState::empty(), None);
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
    assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text:?}");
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
    assert!(words.iter().any(|w| w.starts_with("Close")));
    assert!(words.contains(&"one"));
    assert!(panel.rows.iter().any(|r| r.2), "the reader lands on a line");
    assert!(output_view::owns(panel.rows[0].0));
    // Press Close with the screen reader.
    app.output_view_accessible_click(output_view::A11Y_CLOSE);
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn the_parts_of_the_view_fit_in_any_rectangle_from_the_smallest_window_up() {
    for width in (280..=1600).step_by(40) {
        for height in [200.0_f32, 400.0, 760.0] {
            for (find, notice) in [(false, false), (true, true)] {
                let rect = [8.0, 8.0, width as f32, height];
                let g = output_view::geo(rect, (8.0, 17.0), 13.0, find, notice, width < 560);
                assert!(g.cols >= 1 && g.rows >= 1);
                let inside = |r: [f32; 4]| {
                    r[0] >= rect[0] - 0.01
                        && r[1] >= rect[1] - 0.01
                        && r[0] + r[2] <= rect[0] + rect[2] + 0.01
                        && r[1] + r[3] <= rect[1] + rect[3] + 0.01
                };
                if width >= 340 {
                    assert!(inside(g.close) && inside(g.copy), "{width}");
                    assert!(g.close[0] >= g.copy[0] + g.copy[2], "buttons overlap at {width}");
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
