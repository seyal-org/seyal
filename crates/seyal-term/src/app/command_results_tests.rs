//! Window tests for the buttons, copy and Run Again of finished commands, with a real shell that
//! reports its commands, and the placement rule against the recorded prompts.

use super::ui_tests::{serve_for_window_tests, window_on};
use super::*;
use crate::clipboard::RealClipboard;
use seyal_core::runtime::Runtime;

fn window() -> App {
    window_on(&serve_for_window_tests(Runtime::new()))
}

/// A window on a login shell that reports each command's text. zsh does; bash leaves the text out
/// by design, and Core starts a pane's shell from the login shell alone. On a machine whose login
/// shell is another, the test is reported as skipped.
fn reporting_window() -> Option<App> {
    // `SHELL` is what Core asks first.
    if !std::env::var("SHELL").is_ok_and(|shell| shell.ends_with("zsh")) {
        crate::test_support::skipped("the login shell is not zsh, the shell these tests type for");
        return None;
    }
    Some(window())
}

/// A window on a login shell that reports its finished commands, with or without their text: zsh,
/// or a bash of 4.4 or later. The bash 3.2 of macOS cannot, by design; the test is then reported as
/// skipped.
fn output_window() -> Option<App> {
    let shell = std::env::var("SHELL").unwrap_or_default();
    let reports = shell.ends_with("zsh")
        || shell.ends_with("bash")
            && std::process::Command::new(&shell)
                .args(["-c", "((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404))"])
                .status()
                .is_ok_and(|status| status.success());
    if !reports {
        crate::test_support::skipped("the login shell does not report its finished commands");
        return None;
    }
    Some(window())
}

fn wait_for(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        app.force_dirty = true;
        app.sync();
        if done(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let session = app.active_session().unwrap_or("").to_owned();
    let screen = app.call("session.read", json!({"session":session}))["text"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let listed = app.call("session.command_results", json!({"session":session}));
    let prompts = app.call("session.prompts", json!({"session":session}));
    panic!(
        "never saw {what}\n--- the screen of {session} ---\n{screen}\n--- what the service listed ---\n{listed}\n--- prompt marks ---\n{prompts}"
    );
}

fn finished(app: &mut App, session: &str) -> usize {
    app.call("session.command_results", json!({"session":session}))["items"]
        .as_array()
        .map_or(0, Vec::len)
}

/// The screen and the certain list of its commands: waits for the worker's answer for a screen
/// that stands still (drawing never asks Core itself).
fn listed(app: &mut App, session: &str) -> (Arc<Screen>, Vec<command_results::Item>) {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        app.settle_commands();
        let (screen, _) = app.rt.screen(session).expect("screen");
        let items = app.command_items(session, &screen);
        if !items.is_empty() || Instant::now() > end {
            return (screen, items);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs `line` and waits until the shell reported it finished.
fn run(app: &mut App, line: &str) -> (String, u64) {
    let session = app.active_session().expect("session").to_owned();
    let before = finished(app, &session);
    app.call(
        "session.send_text",
        json!({"session":session,"text":format!("{line}\r")}),
    );
    // Core has the command, and so has the window's own copy of the screen.
    wait_for(app, line, |a| {
        finished(a, &session) > before && finished_in_window(a, &session) as usize > before
    });
    let items = app.call("session.command_results", json!({"session":session}));
    let id = items["items"][0]["id"].as_u64().unwrap();
    (session, id)
}

#[test]
fn copy_gives_the_exact_command_and_the_output_without_the_prompt() {
    RealClipboard::reset();
    let Some(mut app) = reporting_window() else {
        return;
    };
    let (session, id) = run(&mut app, "printf 'one\\ntwo\\n'");
    app.copy_part(&session, Some(id), command_results::Part::Output);
    assert_eq!(RealClipboard::peek().as_deref(), Some("one\ntwo"));
    app.copy_part(&session, Some(id), command_results::Part::Command);
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("printf 'one\\ntwo\\n'")
    );
    app.copy_part(&session, Some(id), command_results::Part::Both);
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("printf 'one\\ntwo\\n'\none\ntwo")
    );
    assert!(
        app.notices
            .latest()
            .unwrap()
            .text
            .contains("Copied Command and Output, 3 lines")
    );
}

#[test]
fn the_keys_copy_the_last_output() {
    use keys::window::CommandCopy;
    RealClipboard::reset();
    let Some(mut app) = reporting_window() else {
        return;
    };
    run(&mut app, "echo first");
    run(&mut app, "echo second");
    assert!(app.command_copy_key(CommandCopy::Output));
    assert_eq!(RealClipboard::peek().as_deref(), Some("second"));
    assert!(app.command_copy_key(CommandCopy::Both));
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("echo second\nsecond")
    );
}

#[test]
fn ten_thousand_lines_are_copied_whole() {
    RealClipboard::reset();
    let Some(mut app) = output_window() else {
        return;
    };
    let (session, id) = run(&mut app, "seq 1 10000");
    app.copy_part(&session, Some(id), command_results::Part::Output);
    let text = RealClipboard::peek().unwrap();
    assert_eq!(text.lines().count(), 10_000);
    assert_eq!(text.lines().next(), Some("1"));
    assert_eq!(text.lines().last(), Some("10000"));
}

#[test]
fn run_again_types_the_command_but_never_presses_return() {
    let Some(mut app) = reporting_window() else {
        return;
    };
    let (session, id) = run(&mut app, "echo again-marker");
    let pane = app.focused.clone();
    let count = finished(&mut app, &session);
    app.run_again(&pane, &session, id);
    wait_for(&mut app, "the command in the prompt line", |a| {
        let text = a.call("session.read", json!({"session":session}))["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        text.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .is_some_and(|l| l.contains("echo again-marker"))
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(finished(&mut app, &session), count, "nothing ran");
}

#[test]
fn a_fresh_pane_has_no_buttons_and_no_chosen_command() {
    let mut app = window();
    let session = app.active_session().unwrap().to_owned();
    assert_eq!(finished(&mut app, &session), 0);
    assert!(app.command_target().is_none());
    assert!(!app.command_copy_key(keys::window::CommandCopy::Output));
}

#[test]
fn the_buttons_show_on_the_pointed_command_and_cover_no_text() {
    let Some(mut app) = output_window() else {
        return;
    };
    short_prompt(&mut app);
    let (session, _) = run(&mut app, "echo hello-buttons");
    let pane = app.focused.clone();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    let (screen, items) = listed(&mut app, &session);
    let top = command_results::viewport_top(&screen);
    let (first, command, _) = items[0].rows(top);
    assert!(first >= 0, "the command is in view");
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((geo.content[0] + 4.0 * cw) * app.scale),
        f64::from((geo.content[1] + (command as f32 + 0.5) * ch) * app.scale),
    ));
    let target = app.command_target().expect("pointer on a command");
    assert_eq!(target.item.id, items[0].id);
    let laid = command_results_draw::lay_out(&app, &target).expect("free place in a plain prompt");
    let cols = usize::from(screen.cols);
    for (row, cells) in screen.rows.iter().enumerate() {
        let y = geo.content[1] + row as f32 * ch;
        if y + ch <= laid.rect[1] || y >= laid.rect[1] + laid.rect[3] {
            continue;
        }
        for (col, cell) in cells.iter().enumerate().take(cols) {
            let x = geo.content[0] + col as f32 * cw;
            if x + cw > laid.rect[0] && x < laid.rect[0] + laid.rect[2] {
                assert!(
                    cell.text.trim().is_empty(),
                    "text under the buttons at {row},{col}"
                );
            }
        }
    }
    app.cursor_moved(winit::dpi::PhysicalPosition::new(1.0, 1.0));
    assert!(app.command_target().is_none());
}

#[test]
fn no_recorded_prompt_is_covered_at_any_width() {
    let rt = Runtime::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/prompts");
    let mut placed = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "vt") {
            continue;
        }
        for cols in [60u16, 80, 140] {
            let argv = [
                "/bin/sh".to_owned(),
                "-c".into(),
                format!("cat '{}'; sleep 20", path.display()),
            ];
            let s = rt
                .call("session.create", json!({"argv":argv,"cols":cols,"rows":24}))
                .unwrap();
            let id = s["session"].as_str().unwrap().to_owned();
            let session = rt.session(&id).unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            let screen = loop {
                let screen = session.snapshot().screen;
                let text: String = screen
                    .rows
                    .iter()
                    .flatten()
                    .map(|c| c.text.as_str())
                    .collect();
                if text.contains("exit") || Instant::now() > end {
                    break screen;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            for mark in &screen.marks {
                for command in i64::from(mark.row)..i64::from(mark.row) + 3 {
                    for cells in [22usize, 40] {
                        let rows = command_place::candidates(i64::from(mark.row), command);
                        if let Some((row, col)) = command_place::place(&screen, &rows, cells) {
                            placed += 1;
                            for (c, cell) in screen.rows[row]
                                .iter()
                                .enumerate()
                                .skip(col.saturating_sub(1))
                            {
                                assert!(
                                    cell.text.trim().is_empty(),
                                    "{path:?} width {cols}: text under the buttons at {row},{c}"
                                );
                            }
                        }
                    }
                }
            }
            let _ = rt.call("session.close", json!({"session":id}));
        }
    }
    assert!(placed > 0, "no recording had a free place");
}

/// The user's own prompt (a long host name) decides whether a strip fits beside the command, so
/// these tests use a short one and do not depend on the machine they run on.
fn short_prompt(app: &mut App) {
    run(app, "PROMPT='$ '; PS1='$ '");
}

fn type_now(app: &mut App, line: &str) {
    run(app, line);
}

fn pointer_on_row(app: &mut App, pane: &str, row: f32) {
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((geo.content[0] + 4.0 * cw) * app.scale),
        f64::from((geo.content[1] + (row + 0.5) * ch) * app.scale),
    ));
}

#[test]
fn a_two_line_theme_with_a_right_prompt_leaves_only_the_command_and_its_output() {
    RealClipboard::reset();
    let Some(mut app) = reporting_window() else {
        return;
    };
    type_now(&mut app, "PROMPT=$'~/shop main\\n%# '; RPROMPT='12:00'");
    let (session, id) = run(&mut app, "echo themed");
    app.copy_part(&session, Some(id), command_results::Part::Both);
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("echo themed\nthemed")
    );
    app.copy_part(&session, Some(id), command_results::Part::Output);
    assert_eq!(RealClipboard::peek().as_deref(), Some("themed"));
}

#[test]
fn a_400_letter_line_in_a_60_column_pane_comes_back_as_one_line() {
    RealClipboard::reset();
    let Some(mut app) = output_window() else {
        return;
    };
    let session = app.active_session().unwrap().to_owned();
    // Shrink the window until the pane is 60 columns or fewer wide.
    for width in (300..800).rev().step_by(8) {
        app.viewport_size = (width, 480);
        app.force_dirty = true;
        app.sync();
        std::thread::sleep(Duration::from_millis(60));
        app.sync();
        if app
            .rt
            .screen(&session)
            .is_some_and(|(s, _)| (40..=60).contains(&s.cols))
        {
            break;
        }
    }
    let cols = app.rt.screen(&session).unwrap().0.cols;
    assert!(cols <= 60, "pane is {cols} columns");
    let (session, id) = run(&mut app, "printf '%0400d\\n' 0");
    app.copy_part(&session, Some(id), command_results::Part::Output);
    assert_eq!(RealClipboard::peek().unwrap(), "0".repeat(400));
}

#[test]
fn output_above_the_scrollback_limit_says_the_beginning_is_gone() {
    RealClipboard::reset();
    let Some(mut app) = output_window() else {
        return;
    };
    app.call(
        "settings.set",
        json!({"key":"term.scrollback_bytes","value":100_000}),
    );
    let (session, id) = run(&mut app, "seq 1 20000");
    app.copy_part(&session, Some(id), command_results::Part::Output);
    let text = RealClipboard::peek().unwrap();
    assert!(text.lines().count() < 20_000);
    assert_eq!(text.lines().last(), Some("20000"));
    let notice = app.notices.latest().unwrap().text.clone();
    assert!(notice.contains("beginning is gone"), "{notice}");
    assert!(
        notice.contains(&format!("{} lines", text.lines().count())),
        "{notice}"
    );
}

#[test]
fn a_full_screen_program_shows_no_strip_and_no_key_copies() {
    let Some(mut app) = output_window() else {
        return;
    };
    run(&mut app, "echo before");
    let session = app.active_session().unwrap().to_owned();
    let pane = app.focused.clone();
    app.call(
        "session.send_text",
        json!({"session":session,"text":"printf '\\033[?1049h'; sleep 20\r"}),
    );
    wait_for(&mut app, "the alternate screen", |a| {
        a.rt.screen(&session).is_some_and(|(s, _)| s.alt_screen)
    });
    pointer_on_row(&mut app, &pane, 0.0);
    assert!(app.command_target().is_none());
    assert!(!app.command_copy_key(keys::window::CommandCopy::Output));
    app.call(
        "session.send_key",
        json!({"session":session,"key":{"Char":"c"},"mods":{"ctrl":true}}),
    );
}

#[test]
fn an_agents_own_screen_shows_no_strip() {
    let mut app = window();
    let start = app.call(
        "agent.start",
        json!({
            "name":"worker","kind":"shell","placement":"tab",
            "argv":["/bin/sh","-c","printf ready; sleep 30"]
        }),
    );
    let pane = start["pane"].as_str().unwrap().to_owned();
    app.refresh_layout();
    app.refresh_agent_status();
    app.force_dirty = true;
    app.sync();
    assert_eq!(app.focused, pane);
    pointer_on_row(&mut app, &pane, 0.0);
    assert!(app.command_target().is_none());
    assert!(app.commands.a11y.is_none());
}

#[test]
fn the_strip_is_three_named_buttons_with_a_press_action_and_the_menu_rows_too() {
    use accesskit::{Action, NodeId, Role};
    RealClipboard::reset();
    let Some(mut app) = reporting_window() else {
        return;
    };
    short_prompt(&mut app);
    let (_, _) = run(&mut app, "echo spoken");
    let pane = app.focused.clone();
    let session = app.active_session().unwrap().to_owned();
    let (screen, items) = listed(&mut app, &session);
    let top = command_results::viewport_top(&screen);
    pointer_on_row(&mut app, &pane, items[0].rows(top).1 as f32);
    app.force_dirty = true;
    app.sync();
    let geometry = app.geometry();
    let tree = |app: &App| app.accessible_tree(&mut Default::default(), &[], &geometry);
    let base = command_results_a11y::A11Y_COMMANDS;
    let update = tree(&app);
    let find = |update: &accesskit::TreeUpdate, id: u64| {
        update
            .nodes
            .iter()
            .find(|(n, _)| *n == NodeId(id))
            .map(|(_, node)| node.clone())
    };
    let names: Vec<String> = (1..=3)
        .map(|n| {
            let node = find(&update, base + n).expect("button node");
            assert_eq!(node.role(), Role::Button);
            assert!(node.supports_action(Action::Click));
            node.label().unwrap().to_owned()
        })
        .collect();
    assert!(names[0].starts_with("Copy Output, 1 line"), "{names:?}");
    assert!(names[0].contains("Shortcut"), "{names:?}");
    assert!(names[1].contains("options"), "{names:?}");
    assert!(names[2].starts_with("Run Again"), "{names:?}");
    assert!(app.command_a11y_click(NodeId(base + 2)));
    app.force_dirty = true;
    app.sync();
    let update = tree(&app);
    for (n, title) in [(4, "Output"), (5, "Command,"), (6, "Command and Output")] {
        let node = find(&update, base + n).expect("menu row");
        assert_eq!(node.role(), Role::Button);
        assert!(node.label().unwrap().starts_with(title));
    }
    assert!(app.command_a11y_click(NodeId(base + 6)));
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("echo spoken\nspoken")
    );
    assert!(app.commands.menu.is_none());
}

#[test]
fn a_chord_the_person_bound_is_not_taken_for_copying_a_command() {
    use winit::keyboard::{Key as WinitKey, ModifiersState};
    RealClipboard::reset();
    let Some(mut app) = output_window() else {
        return;
    };
    run(&mut app, "echo mine");
    let mods = if cfg!(target_os = "macos") {
        ModifiersState::SUPER | ModifiersState::ALT | ModifiersState::SHIFT
    } else {
        ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT
    };
    app.modifiers = mods;
    let chord = if cfg!(target_os = "macos") {
        "alt+shift+cmd+c"
    } else {
        "ctrl+alt+shift+c"
    };
    app.user_bindings = vec![json!({
        "default": false,
        "chord": chord,
        "action": "workspace.create"
    })];
    let key = WinitKey::Character("c".into());
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
    assert_eq!(
        RealClipboard::peek(),
        None,
        "the bound key is left to its binding"
    );
}

#[test]
fn a_key_with_nothing_to_copy_is_not_consumed() {
    let mut app = window();
    assert!(!app.command_copy_key(keys::window::CommandCopy::Both));
    assert!(!app.command_copy_key(keys::window::CommandCopy::Output));
}

#[test]
fn the_strip_never_goes_under_a_popped_out_pane() {
    let Some(mut app) = output_window() else {
        return;
    };
    short_prompt(&mut app);
    let (session, _) = run(&mut app, "echo hello-buttons");
    let pane = app.focused.clone();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    let (screen, items) = listed(&mut app, &session);
    let top = command_results::viewport_top(&screen);
    let (_, command, _) = items[0].rows(top);
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((geo.content[0] + 4.0 * cw) * app.scale),
        f64::from((geo.content[1] + (command as f32 + 0.5) * ch) * app.scale),
    ));
    wait_for(&mut app, "a free place for the strip", |a| {
        a.command_target()
            .is_some_and(|t| command_results_draw::lay_out(a, &t).is_some())
    });
    let target = app.command_target().expect("pointer on a command");
    // Another pane, popped out over this one.
    let mut card = view.clone();
    card.pane = "popped-out".into();
    card.floating = true;
    app.views.push(card);
    assert!(
        command_results_draw::lay_out(&app, &target).is_none(),
        "no strip and so no click taken under the card"
    );
    // An open dropdown with nowhere to draw closes, and takes no key or click.
    app.commands.menu = Some(command_results::Menu {
        pane: pane.clone(),
        id: target.item.id,
        selected: 0,
    });
    assert!(app.command_target().is_none());
    assert!(app.commands.menu.is_none());
    assert!(!app.command_menu_key(&WinitKey::Named(NamedKey::ArrowDown)));
}

#[test]
fn a_running_command_is_not_the_same_screen_as_the_finished_one() {
    let mut screen = Screen::default();
    screen.input_start = Some(seyal_protocol::screen::Cursor { x: 2, y: 0 });
    let at_prompt = command_results::cache_key(&screen);
    screen.input_start = None;
    assert_ne!(command_results::cache_key(&screen), at_prompt);
}

#[test]
fn a_frame_makes_no_core_call_for_the_list_and_draws_nothing_it_is_unsure_of() {
    let Some(mut app) = output_window() else {
        return;
    };
    let (session, _) = run(&mut app, "echo one");
    let (_, items) = listed(&mut app, &session);
    assert_eq!(items.len(), 1);
    command_results_sync::OWN_CALLS.with(|n| n.set(0));
    // Another command ends: frames only look; the worker fetches the new list.
    let before = finished(&mut app, &session);
    app.call(
        "session.send_text",
        json!({"session":session,"text":"echo two\r"}),
    );
    let end = Instant::now() + Duration::from_secs(15);
    let mut drawn_unsure = false;
    loop {
        app.commands_frame();
        let _ = app.command_target();
        let (screen, _) = app.rt.screen(&session).unwrap();
        let listed_now = app.command_items(&session, &screen);
        // A list is only ever the one for exactly this screen: never one command too few.
        drawn_unsure |= !listed_now.is_empty() && listed_now.len() < before.max(1);
        if finished_in_window(&mut app, &session) >= 2 && listed_now.len() >= 2 {
            break;
        }
        assert!(Instant::now() < end, "the worker never delivered the list");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!drawn_unsure);
    assert_eq!(
        command_results_sync::OWN_CALLS.with(std::cell::Cell::get),
        0,
        "no frame asked Core for the list"
    );
    // Not certain (a newer screen than the answer): nothing is listed.
    app.commands.cache.clear();
    let (screen, _) = app.rt.screen(&session).unwrap();
    assert!(app.command_items(&session, &screen).is_empty());
    assert!(app.command_target().is_none());
}

fn finished_in_window(app: &mut App, session: &str) -> u64 {
    app.rt
        .screen(session)
        .map_or(0, |(s, _)| s.commands_finished)
}
