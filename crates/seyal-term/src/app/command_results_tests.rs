//! Window tests for the buttons, copy and Run Again of finished commands, with a real shell that
//! reports its commands, and the placement rule against the recorded prompts.

use super::ui_tests::{serve_for_window_tests, window_on};
use super::*;
use crate::clipboard::RealClipboard;
use seyal_core::runtime::Runtime;

fn window() -> App {
    window_on(&serve_for_window_tests(Runtime::new()))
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
    let id = items["items"][0]["id"].as_u64().unwrap();
    (session, id)
}

#[test]
fn copy_gives_the_exact_command_and_the_output_without_the_prompt() {
    RealClipboard::reset();
    let mut app = window();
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
    let mut app = window();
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
    let mut app = window();
    let (session, id) = run(&mut app, "seq 1 10000");
    app.copy_part(&session, Some(id), command_results::Part::Output);
    let text = RealClipboard::peek().unwrap();
    assert_eq!(text.lines().count(), 10_000);
    assert_eq!(text.lines().next(), Some("1"));
    assert_eq!(text.lines().last(), Some("10000"));
}

#[test]
fn run_again_types_the_command_but_never_presses_return() {
    let mut app = window();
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
    let mut app = window();
    let (session, _) = run(&mut app, "echo hello-buttons");
    let pane = app.focused.clone();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    let (screen, _) = app.rt.screen(&session).unwrap();
    let top = command_results::viewport_top(&screen);
    let items = app.command_items(&session, &screen);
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
