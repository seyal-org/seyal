use super::{dir, styled_screen};
use serde_json::json;
use seyal_core::{
    agents::manifest::{HookWait, Store},
    runtime::Runtime,
};
use seyal_protocol::screen::{Cell, FAINT, Screen};

const QUEUE_SCREENS: [&str; 3] = [
    "queue-shell-80.cells.json",
    "queue-create-80.cells.json",
    "queue-create-48.cells.json",
];

pub(super) fn recorded_queue(file: &str) -> Screen {
    styled_screen(&std::fs::read_to_string(dir("amp").join(file)).unwrap())
}

pub(super) fn set_queue_row(row: &mut [Cell], content: &str) {
    let style = row.iter().find(|cell| cell.flags == FAINT).unwrap().clone();
    for (col, cell) in row.iter_mut().enumerate() {
        *cell = Cell {
            text: " ".into(),
            flags: if col < 2 { 0 } else { FAINT },
            ..style.clone()
        };
    }
    for (cell, glyph) in row[2..].iter_mut().zip(content.chars()) {
        cell.text = glyph.to_string();
    }
}

pub(super) fn running_queue(file: &str, size: usize, height: usize) -> Screen {
    let mut screen = recorded_queue(file);
    let header = screen
        .rows
        .iter()
        .position(|row| {
            row.iter()
                .map(|cell| cell.text.as_str())
                .collect::<String>()
                .starts_with("  Up next")
        })
        .unwrap();
    set_queue_row(&mut screen.rows[header], &format!("Up next ({size})"));
    let template = screen.rows[header + 1].clone();
    screen.rows.splice(
        header + 2..header + 2,
        (3..=size + 1).map(|index| {
            let mut row = template.clone();
            set_queue_row(&mut row, &format!("{index}. Approval Required"));
            row
        }),
    );
    screen
        .rows
        .drain(..screen.rows.len().saturating_sub(height));
    screen.cursor = None;
    screen
}

#[test]
fn review4_amp_overflow_keeps_approval_blocked_without_keys() {
    let manifest = Store::default().active;
    for (size, height) in [(1, 48), (8, 48), (9, 48), (12, 48), (36, 24)] {
        let found = manifest.detect_live(
            "amp",
            &running_queue("queue-shell-80.cells.json", size, height),
        );
        assert_eq!(found.state, "blocked", "queue={size}: {:?}", found.rule);
        let rule = found.rule.unwrap();
        assert_eq!(rule.wait, Some(HookWait::Approval));
        assert_eq!(
            rule.approve_keys,
            if size <= 8 { &["Enter"][..] } else { &[] }
        );
        assert_eq!(
            rule.deny_keys,
            if size <= 8 { &["Escape"][..] } else { &[] }
        );
    }
}

#[test]
fn review4_amp_indented_quote_stays_working() {
    let mut screen = running_queue("queue-shell-80.cells.json", 1, 48);
    screen.cols += 2;
    let composer = screen.rows.len() - 5;
    for (y, row) in screen.rows.iter_mut().enumerate() {
        if y < composer {
            row.splice(0..0, [Cell::default(), Cell::default()]);
        } else {
            row.extend([Cell::default(), Cell::default()]);
        }
    }
    let found = Store::default().active.detect_live("amp", &screen);
    assert_eq!(found.state, "working", "{:?}", found.rule);
    let rule = found.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
}

#[test]
fn review4_amp_recorded_queues_and_damaged_borders() {
    let runtime = Runtime::new();
    for file in QUEUE_SCREENS {
        let mut screen = recorded_queue(file);
        let manifest = Store::default().active;
        let native = manifest.detect_live("amp", &screen).rule.unwrap();
        assert_eq!(native.wait, Some(HookWait::Approval), "{file}");
        assert_eq!(native.approve_keys, ["Enter"], "{file}");
        assert_eq!(native.deny_keys, ["Escape"], "{file}");
        let cells: super::recorded_cells::RecordedCells =
            serde_json::from_str(&std::fs::read_to_string(dir("amp").join(file)).unwrap()).unwrap();
        let drawing = cells.ansi();
        for (choice, key) in [("approve", "Enter"), ("deny", "Escape")] {
            crate::approval_replay::replay(
                &runtime,
                "amp",
                file,
                cells.cols,
                &drawing,
                choice,
                &[key.to_owned()],
            );
        }

        let selected = screen
            .rows
            .iter()
            .position(|row| row.iter().any(|cell| cell.text == "‣"))
            .unwrap();
        screen.rows[selected].last_mut().unwrap().fg.0 ^= 1;
        let changed = manifest.detect_live("amp", &screen);
        assert_eq!(changed.state, "blocked", "{file}");
        let rule = changed.rule.unwrap();
        assert!(
            rule.approve_keys.is_empty() && rule.deny_keys.is_empty(),
            "{file}"
        );
        screen.rows[selected].last_mut().unwrap().text = " ".into();
        let broken = manifest.detect_live("amp", &screen);
        assert_eq!(broken.state, "blocked", "{file}");
        let rule = broken.rule.unwrap();
        assert!(
            rule.approve_keys.is_empty() && rule.deny_keys.is_empty(),
            "{file}"
        );
    }
}

#[test]
fn review4_amp_damaged_queue_and_quoted_choice_cannot_supply_keys() {
    let manifest = Store::default().active;
    let mut screen = running_queue("queue-shell-80.cells.json", 1, 48);
    screen.rows.last_mut().unwrap()[2].text = "≃".into();
    let summary = screen.rows.len() - 6;
    screen.rows.insert(summary + 1, vec![Cell::default(); 80]);
    let blocked = manifest.detect_live("amp", &screen);
    assert_eq!(blocked.state, "blocked", "{:?}", blocked.rule);
    let rule = blocked.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());

    let mut screen = recorded_queue("queue-shell-80.cells.json");
    let selected = screen
        .rows
        .iter()
        .position(|row| row[2].text == "‣")
        .unwrap();
    let quoted = screen.rows[selected].clone();
    screen.rows[selected][2].text = " ".into();
    screen.rows[selected + 1][2].text = "‣".into();
    screen.rows.insert(selected - 1, quoted);
    let blocked = manifest.detect_live("amp", &screen);
    assert_eq!(blocked.state, "blocked", "{:?}", blocked.rule);
    let rule = blocked.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
}

#[test]
fn review4_amp_clipped_queue_needs_native_summaries() {
    let manifest = Store::default().active;
    let mut clipped = running_queue("queue-shell-80.cells.json", 1, 7);
    let blocked = manifest.detect_live("amp", &clipped);
    assert_eq!(blocked.state, "blocked");
    let rule = blocked.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());

    clipped = running_queue("queue-shell-80.cells.json", 36, 24);
    let first = clipped.rows.first_mut().unwrap();
    set_queue_row(first, "19. Approval Required 文");
    let wide = first.iter_mut().find(|cell| cell.text == "文").unwrap();
    wide.flags |= seyal_protocol::screen::WIDE;
    assert_eq!(manifest.detect_live("amp", &clipped).state, "blocked");

    for (index, row) in clipped.rows[..19].iter_mut().enumerate() {
        set_queue_row(row, &format!("{}. Ordinary output", index + 19));
    }
    assert_eq!(manifest.detect_live("amp", &clipped).state, "working");
}

#[test]
fn review4_amp_prompt_cannot_type_through_an_overflowing_queue() {
    for (size, height) in [(9, 40), (36, 24)] {
        let screen = running_queue(QUEUE_SCREENS[0], size, height);
        assert_prompt_refused(&screen, height, &format!("{}. Approval Required", size + 1));
    }
}

fn draw_in_pane(
    screen: &Screen,
    height: usize,
    script: &str,
) -> (std::sync::Arc<Runtime>, String, std::path::PathBuf) {
    let rows: Vec<_> = screen
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    let (fg, bg) = (cell.fg, cell.bg);
                    json!([cell.text, fg.0, fg.1, fg.2, bg.0, bg.1, bg.2, cell.flags])
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let recorded: super::recorded_cells::RecordedCells =
        serde_json::from_value(json!({"cols":screen.cols, "rows":rows})).unwrap();
    let work = super::common::unique_dir("amp-overflow");
    let frame = work.join("frame");
    std::fs::write(&frame, recorded.ansi()).unwrap();
    let runtime = Runtime::new();
    let started = runtime
        .call(
            "agent.start",
            json!({"name":"overflow","kind":"amp","placement":"tab","cwd":work,
               "argv":["/bin/sh","-c",script]}),
        )
        .unwrap();
    runtime
        .call(
            "session.resize",
            json!({"session":started["session"],"cols":screen.cols,"rows":height}),
        )
        .unwrap();
    std::fs::write(work.join("draw"), []).unwrap();
    (
        runtime,
        started["session"].as_str().unwrap().to_owned(),
        work,
    )
}

fn await_frame(runtime: &std::sync::Arc<Runtime>, last: &str) -> serde_json::Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let view = runtime
            .call("agent.get", json!({"agent":"overflow"}))
            .unwrap();
        if view["text"]
            .as_str()
            .is_some_and(|text| text.contains(last) && text.contains("Running Tools"))
        {
            return view;
        }
        assert!(std::time::Instant::now() < deadline, "{view}");
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

fn assert_prompt_refused(screen: &Screen, height: usize, last: &str) {
    let (runtime, session, _) = draw_in_pane(
        screen,
        height,
        "while [ ! -f draw ]; do sleep .03; done; cat frame; exec sleep 30",
    );
    let view = await_frame(&runtime, last);
    assert_eq!(view["state"], "blocked", "{view}");
    assert_eq!(view["wait"]["kind"], "approval", "{view}");
    for force in [false, true] {
        let rejected = runtime
            .call(
                "agent.prompt",
                json!({"agent":"overflow","text":"must not type","force":force}),
            )
            .unwrap_err();
        assert_eq!(rejected.code, "blocked");
    }
    runtime
        .call("session.close", json!({"session":session}))
        .unwrap();
}

#[test]
fn review5_amp_retains_approval_with_damaged_or_clipped_frames() {
    let manifest = Store::default().active;
    let mut failures = Vec::new();
    for file in QUEUE_SCREENS {
        let screen = recorded_queue(file);
        let bottom = screen.rows.len() - 1;
        let top = bottom - 4;
        let right = usize::from(screen.cols) - 1;
        let check = |screen: &Screen, label: &str, failures: &mut Vec<_>| {
            let found = manifest.detect_live("amp", screen);
            let rule = found.rule.as_ref();
            if found.state != "blocked"
                || rule.is_none_or(|r| {
                    r.wait != Some(HookWait::Approval)
                        || !r.approve_keys.is_empty()
                        || !r.deny_keys.is_empty()
                })
            {
                failures.push(format!("{file}, {label}: {} {rule:?}", found.state));
            }
        };
        for (row, col) in [
            (top, 0),
            (top, right),
            (bottom, 0),
            (bottom, right),
            (bottom - 1, 0),
            (bottom - 1, right),
            (top, 1),
            (top, right - 1),
        ] {
            let mut damaged = screen.clone();
            damaged.rows[row][col] = Cell::default();
            check(&damaged, &format!("cell {row},{col}"), &mut failures);
        }
        let mut cropped = screen.clone();
        let footer = top - 3;
        for cell in &mut cropped.rows[footer][right - 10..right] {
            *cell = Cell::default();
        }
        check(&cropped, "short menu footer", &mut failures);
        let mut cropped = screen.clone();
        let option = cropped
            .rows
            .iter()
            .position(|row| row[2].text == "‣")
            .unwrap();
        for cell in &mut cropped.rows[option][7..right] {
            *cell = Cell::default();
        }
        check(&cropped, "short option label", &mut failures);
        for size in [1, 2] {
            check(
                &running_queue(file, size, 6),
                &format!("six rows, {size} queued"),
                &mut failures,
            );
        }
        let mut cropped = running_queue(file, 1, 6);
        set_queue_row(&mut cropped.rows[0], "1. Approval Required");
        cropped.rows[0].rotate_right(2);
        cropped.rows[0][..2].fill(Cell::default());
        let found = manifest.detect_live("amp", &cropped);
        assert_eq!(
            found.state, "working",
            "{file}, six rows with indented item"
        );
        let rule = found.rule.unwrap();
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
        let text = cropped
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            manifest.detect("amp", &text).state,
            "working",
            "{file}, text-only crop"
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn review5_amp_single_cell_damage_and_every_crop_hold_input() {
    let manifest = Store::default().active;
    for file in QUEUE_SCREENS {
        let mut screen = recorded_queue(file);
        let rows = screen.rows.len();
        let right = usize::from(screen.cols) - 1;
        let composer = rows - 5;
        let header = composer - 2;
        for y in 0..rows {
            let option = screen.rows[y][0].text == "│" && (header - 6..header - 2).contains(&y);
            for x in 0..=right {
                let saved = screen.rows[y][x].clone();
                // Damage the border, native queue metadata, and option text, but
                // allow keys if only the command preview or a dynamic label changed.
                let edge = (y < header || y >= composer) && (x == 0 || x == right);
                let rail = matches!(y, 0) || y == header - 1 || y == composer || y == rows - 1;
                let header_text = y == header && (2..13).contains(&x);
                let item_label =
                    y == header + 1 && (2..2 + "2. Approval Required".len()).contains(&x);
                let critical = edge
                    || (rail && saved.text == "─")
                    || header_text
                    || item_label
                    || (option && !saved.text.trim().is_empty());
                let mut replacements = vec![
                    Cell {
                        fg: seyal_protocol::screen::Rgb(saved.fg.0 ^ 1, saved.fg.1, saved.fg.2),
                        ..saved.clone()
                    },
                    Cell {
                        text: if saved.text == "x" { "y" } else { "x" }.into(),
                        ..saved.clone()
                    },
                ];
                if rail && saved.text == "─" {
                    replacements.push(Cell::default());
                }
                for (damage, replacement) in replacements.into_iter().enumerate() {
                    screen.rows[y][x] = replacement;
                    let found = manifest.detect_live("amp", &screen);
                    assert_eq!(
                        found.state, "blocked",
                        "{file} cell {y},{x}, damage={damage}"
                    );
                    let rule = found.rule.unwrap();
                    assert_eq!(rule.wait, Some(HookWait::Approval));
                    if critical && (damage != 0 || !saved.text.trim().is_empty()) {
                        assert!(
                            rule.approve_keys.is_empty() && rule.deny_keys.is_empty(),
                            "{file} critical cell {y},{x}, damage={damage}, was {saved:?}"
                        );
                    }
                    screen.rows[y][x] = saved.clone();
                }
            }
        }
        for height in 4..=rows {
            let mut cropped = screen.clone();
            cropped.rows.drain(..rows - height);
            let found = manifest.detect_live("amp", &cropped);
            if height > rows - composer {
                assert_eq!(found.state, "blocked", "{file} crop of {height} rows");
                let rule = found.rule.unwrap();
                assert_eq!(rule.wait, Some(HookWait::Approval));
                if height < rows {
                    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
                }
            } else {
                assert_ne!(found.state, "blocked", "{file} composer-only crop");
            }
        }
    }
}

#[test]
fn review5_amp_recoloured_menu_requires_exact_columns_and_style_for_keys() {
    let mut screen = recorded_queue(QUEUE_SCREENS[0]);
    let composer = screen.rows.len() - 5;
    for row in &mut screen.rows[..composer] {
        for cell in row {
            cell.fg.0 ^= 1;
        }
    }
    let manifest = Store::default().active;
    for ordinal_cells in [false, true] {
        if ordinal_cells {
            screen.rows[composer - 1][2].fg.0 ^= 1;
            screen.rows[composer - 1][3].fg.0 ^= 1;
        }
        let found = manifest.detect_live("amp", &screen);
        assert_eq!(found.state, "blocked", "{:?}", found.rule);
        let rule = found.rule.unwrap();
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    }
    indent_evidence(&mut screen, composer, 1);
    assert_eq!(manifest.detect_live("amp", &screen).state, "working");
}

#[test]
fn review5_amp_prompt_cannot_type_through_a_damaged_frame() {
    let mut screen = recorded_queue(QUEUE_SCREENS[0]);
    screen.rows.last_mut().unwrap()[0] = Cell::default();
    assert_prompt_refused(&screen, 24, "2. Approval Required");
}

#[test]
fn review6_amp_uses_dialog_or_approval_item_evidence() {
    let manifest = Store::default().active;
    let mut failures = Vec::new();
    for file in QUEUE_SCREENS {
        let screen = recorded_queue(file);
        let composer = screen.rows.len() - 5;
        let header = composer - 2;

        let mut dialog_only = screen.clone();
        dialog_only.rows.drain(header..composer);
        let mut ordinary_queue = screen.clone();
        set_queue_row(
            &mut ordinary_queue.rows[header + 1],
            "2. Fix the failing tests",
        );
        ordinary_queue.rows.drain(..header);
        let mut unstyled_approval = screen.clone();
        unstyled_approval.rows.drain(..=header);
        for cell in &mut unstyled_approval.rows[0] {
            cell.flags &= !FAINT;
            cell.fg.0 ^= 1;
        }
        for (name, case, expected) in [
            ("dialog without a queue", dialog_only, "blocked"),
            (
                "header and ordinary item without a dialog",
                ordinary_queue,
                "working",
            ),
            (
                "normal-colored approval item without a dialog",
                unstyled_approval,
                "blocked",
            ),
        ] {
            let got = manifest.detect_live("amp", &case);
            if got.state != expected {
                failures.push(format!(
                    "{file}: {name} expected {expected}, got {}",
                    got.state
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Approval,
    Ordinary,
    Absent,
}

fn indent_evidence(screen: &mut Screen, composer: usize, indent: usize) {
    screen.cols += indent as u16;
    for (i, row) in screen.rows.iter_mut().enumerate() {
        let padding = std::iter::repeat_n(Cell::default(), indent);
        if i < composer {
            row.splice(..0, padding);
        } else {
            row.extend(padding);
        }
    }
}

#[test]
fn review6_amp_state_table() {
    let manifest = Store::default().active;
    let mut cases = 0;
    for file in QUEUE_SCREENS {
        let capture = recorded_queue(file);
        let top = capture.rows.len() - 5;
        let header = top - 2;
        for dialog in [false, true] {
            for item in [Item::Approval, Item::Ordinary, Item::Absent] {
                for has_header in [false, true] {
                    for faint in [false, true] {
                        for same_color in [false, true] {
                            for intact in [false, true] {
                                for indent in [0, 1, 4] {
                                    let mut screen = capture.clone();
                                    let mut evidence = Vec::new();
                                    if dialog {
                                        evidence.extend_from_slice(&screen.rows[..header]);
                                    }
                                    if has_header {
                                        evidence.push(screen.rows[header].clone());
                                    }
                                    match item {
                                        Item::Approval => {
                                            evidence.push(screen.rows[header + 1].clone())
                                        }
                                        Item::Ordinary => {
                                            let mut row = screen.rows[header + 1].clone();
                                            set_queue_row(&mut row, "2. Fix the failing tests");
                                            evidence.push(row);
                                        }
                                        Item::Absent => {}
                                    }
                                    for cell in evidence.iter_mut().flatten() {
                                        if !faint {
                                            cell.flags &= !FAINT;
                                        }
                                        if !same_color {
                                            cell.fg.0 ^= 1;
                                        }
                                    }
                                    let composer = evidence.len();
                                    evidence.extend_from_slice(&screen.rows[top..]);
                                    screen.rows = evidence;
                                    if !intact {
                                        screen.rows[composer + 2][0] = Cell::default();
                                    }
                                    indent_evidence(&mut screen, composer, indent);

                                    let expected_state =
                                        if indent == 0 && (dialog || item == Item::Approval) {
                                            "blocked"
                                        } else {
                                            "working"
                                        };
                                    let expected_keys = dialog
                                        && item == Item::Approval
                                        && has_header
                                        && faint
                                        && same_color
                                        && intact
                                        && indent == 0;
                                    let label = format!(
                                        "{file} dialog={dialog} item={item:?} header={has_header} faint={faint} same_color={same_color} intact={intact} indent={indent}"
                                    );
                                    let found = manifest.detect_live("amp", &screen);
                                    assert_eq!(found.state, expected_state, "{label}");
                                    let rule = found.rule.unwrap();
                                    assert_eq!(
                                        rule.wait,
                                        (expected_state == "blocked").then_some(HookWait::Approval),
                                        "{label}"
                                    );
                                    assert_eq!(
                                        rule.approve_keys,
                                        if expected_keys { &["Enter"][..] } else { &[] },
                                        "{label}"
                                    );
                                    assert_eq!(
                                        rule.deny_keys,
                                        if expected_keys { &["Escape"][..] } else { &[] },
                                        "{label}"
                                    );
                                    cases += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 864);
}

#[test]
fn review6_amp_ordinary_queue_accepts_a_prompt() {
    let mut screen = recorded_queue(QUEUE_SCREENS[0]);
    let item = screen.rows.len() - 6;
    set_queue_row(&mut screen.rows[item], "2. Fix the failing tests");
    screen.rows.drain(..item - 1);
    assert_prompt_delivered(&screen, "2. Fix the failing tests");
}

fn assert_prompt_delivered(screen: &Screen, evidence: &str) {
    let (runtime, session, work) = draw_in_pane(
        screen,
        screen.rows.len().max(24),
        "stty -echo; while [ ! -f draw ]; do sleep .03; done; cat frame; IFS= read -r prompt; printf '%s' \"$prompt\" > received; exec sleep 30",
    );
    let view = await_frame(&runtime, evidence);
    assert_eq!(view["state"], "working", "{view}");
    runtime
        .call(
            "agent.prompt",
            json!({"agent":"overflow","text":"ordinary work"}),
        )
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        if std::fs::read_to_string(work.join("received")).is_ok_and(|text| text == "ordinary work")
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "prompt bytes never reached the pane"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    runtime
        .call("session.close", json!({"session":session}))
        .unwrap();
}

#[test]
fn review6_amp_dialog_evidence_crosses_queue_wraps_but_not_unrelated_output() {
    let mut screen = recorded_queue(QUEUE_SCREENS[0]);
    let top = screen.rows.len() - 5;
    let item = top - 1;
    set_queue_row(&mut screen.rows[item], "2. Fix the failing tests");
    let mut continuation = screen.rows[item].clone();
    set_queue_row(&mut continuation, "diagnostic text continuing that item");
    screen.rows.insert(top, continuation);
    screen.wrapped = vec![false; screen.rows.len()];
    screen.wrapped[item] = true;
    let manifest = Store::default().active;
    let wrapped = manifest.detect_live("amp", &screen);
    assert_eq!(wrapped.state, "blocked");
    let rule = wrapped.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    screen.wrapped[item] = false;
    let aligned = manifest.detect_live("amp", &screen);
    assert_eq!(aligned.state, "blocked");
    let rule = aligned.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    screen.rows[top].rotate_left(2);
    assert_eq!(manifest.detect_live("amp", &screen).state, "working");
}

#[test]
fn review6_amp_two_aligned_options_establish_approval_without_footer_text() {
    let manifest = Store::default().active;
    for file in QUEUE_SCREENS {
        let mut screen = recorded_queue(file);
        let composer = screen.rows.len() - 5;
        let footer = composer - 3;
        let right = usize::from(screen.cols) - 1;
        screen.rows.drain(composer - 2..composer);
        screen.rows[footer][1..right].fill(Cell::default());
        let options: Vec<_> = screen.rows[..footer]
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let text = row
                    .iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>();
                [
                    "Allow Once",
                    "Reject with feedback",
                    "Allow All for This Session",
                    "Allow All for Every Session",
                ]
                .iter()
                .any(|name| text.contains(name))
                .then_some(index)
            })
            .collect();
        assert_eq!(options.len(), 4);
        screen.rows[options[0]][1..right].fill(Cell::default());
        // A missing left rail cannot count as a label or hide the intact rows above it.
        screen.rows[options[3]][0] = Cell::default();
        let found = manifest.detect_live("amp", &screen);
        assert_eq!(found.state, "blocked", "{file}");
        let rule = found.rule.unwrap();
        assert!(
            rule.approve_keys.is_empty() && rule.deny_keys.is_empty(),
            "{file}"
        );
        screen.rows[options[2]][1..right].fill(Cell::default());
        assert_eq!(
            manifest.detect_live("amp", &screen).state,
            "working",
            "{file}"
        );
    }
}

#[test]
fn review6_amp_wrapped_approval_item_preserves_the_separator() {
    let mut screen = running_queue(QUEUE_SCREENS[0], 1, 6);
    set_queue_row(&mut screen.rows[0], "2. Approval");
    screen.rows[0].truncate("  2. Approval".len());
    let mut continuation = vec![Cell::default(); usize::from(screen.cols)];
    for (cell, glyph) in continuation.iter_mut().zip(" Required".chars()) {
        cell.text = glyph.to_string();
    }
    screen.rows.insert(1, continuation);
    screen.wrapped = vec![false; screen.rows.len()];
    screen.wrapped[0] = true;
    let found = Store::default().active.detect_live("amp", &screen);
    assert_eq!(found.state, "blocked");
    let rule = found.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
}

fn extend_composer(screen: &mut Screen, sides: usize) {
    let lower = screen.rows.len() - 1;
    let side = screen.rows[lower - 1].clone();
    screen
        .rows
        .splice(lower..lower, std::iter::repeat_n(side, sides - 3));
}

#[test]
fn review7_amp_damaged_tall_composer_retains_approval() {
    let manifest = Store::default().active;
    for file in QUEUE_SCREENS {
        for extra in [1, 2, 4] {
            let mut screen = recorded_queue(file);
            extend_composer(&mut screen, 3 + extra);
            let lower = screen.rows.len() - 1;
            for glyph in ["", "╭"] {
                screen.rows[lower - 1][0].text = glyph.into();
                let found = manifest.detect_live("amp", &screen);
                assert_eq!(
                    found.state, "blocked",
                    "{file}, {extra} extra rows, edge={glyph:?}"
                );
                let rule = found.rule.unwrap();
                assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
            }
        }
    }
}

#[test]
fn review7_amp_approval_item_survives_a_misleading_wrap_flag() {
    let mut screen = running_queue(QUEUE_SCREENS[0], 1, 6);
    let mut unrelated = screen.rows[0].clone();
    set_queue_row(&mut unrelated, "Older unrelated text");
    screen.rows.insert(0, unrelated);
    screen.wrapped = vec![false; screen.rows.len()];
    screen.wrapped[0] = true;
    let found = Store::default().active.detect_live("amp", &screen);
    assert_eq!(found.state, "blocked");
    let rule = found.rule.unwrap();
    assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
}

#[test]
fn review7_amp_cursor_does_not_reopen_an_old_queue() {
    let mut screen = recorded_queue(QUEUE_SCREENS[0]);
    let old_bottom = screen.rows.len() - 1;
    let mut unrelated = vec![Cell::default(); usize::from(screen.cols)];
    for (cell, ch) in unrelated.iter_mut().zip("New pane output".chars()) {
        cell.text = ch.to_string();
    }
    screen.rows.push(unrelated);
    let mut idle = recorded_queue("animated-welcome-idle-80.cells.json");
    // Keep a genuine composer at the cursor but remove the old running rail
    // as independent evidence for the ordinary working rule.
    screen.rows[old_bottom] = idle.rows.last().unwrap().clone();
    screen.rows.extend(idle.rows.drain(idle.rows.len() - 5..));
    screen.cursor = Some(seyal_protocol::screen::Cursor {
        x: 2,
        y: old_bottom as u16,
    });
    let manifest = Store::default().active;
    let mut control = screen.clone();
    for row in &mut control.rows[..old_bottom - 4] {
        row.fill(Cell::default());
    }
    // A cursor reported in the wrong frame can leave the idle status
    // unconfirmed, independently of the historical queue.
    let without_old_queue = manifest.detect_live("amp", &control).state;
    assert_ne!(without_old_queue, "blocked");
    assert_eq!(
        manifest.detect_live("amp", &screen).state,
        without_old_queue
    );
    screen.cursor = None;
    assert_eq!(manifest.detect_live("amp", &screen).state, "idle");
}

#[test]
fn review7_amp_unflagged_wrap_can_complete_an_approval_label() {
    let mut screen = running_queue(QUEUE_SCREENS[0], 1, 6);
    let mut continuation = screen.rows[0].clone();
    set_queue_row(&mut screen.rows[0], "2. Approval");
    set_queue_row(&mut continuation, "Required");
    screen.rows.insert(1, continuation);
    let mut ordinary = screen.rows[0].clone();
    set_queue_row(&mut ordinary, "1. Ordinary work");
    screen.rows.insert(0, ordinary);
    screen.wrapped = vec![false; screen.rows.len()];
    let manifest = Store::default().active;
    for wraps in [false, true] {
        screen.wrapped[0] = wraps;
        let found = manifest.detect_live("amp", &screen);
        assert_eq!(found.state, "blocked", "older item wrap={wraps}");
        let rule = found.rule.unwrap();
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    }
}

#[test]
fn review7_amp_height_wrap_and_cursor_table() {
    let manifest = Store::default().active;
    for file in QUEUE_SCREENS {
        let source = recorded_queue(file);
        let header = source.rows.len() - 7;
        for height in 3..=12 {
            for damaged in [false, true] {
                for layout in [
                    "exact",
                    "damaged-header",
                    "unflagged-item",
                    "footer",
                    "options",
                ] {
                    let mut screen = source.clone();
                    match layout {
                        "exact" => {}
                        "damaged-header" => {
                            set_queue_row(&mut screen.rows[header], "Up nex? (1)");
                            set_queue_row(&mut screen.rows[header + 1], "2. Fix the failing tests");
                        }
                        "unflagged-item" => {
                            screen.rows.drain(..=header);
                            let mut continuation = screen.rows[0].clone();
                            set_queue_row(&mut screen.rows[0], "2. Approval");
                            set_queue_row(&mut continuation, "Required");
                            screen.rows.insert(1, continuation);
                        }
                        "footer" => {
                            screen.rows.drain(header..header + 2);
                            screen.rows.drain(..header - 1);
                            // A misleading wrap can point from the real footer to an older ordinary item.
                            let mut older = source.rows[header + 1].clone();
                            set_queue_row(&mut older, "2. Ordinary output");
                            screen.rows.insert(0, older);
                        }
                        "options" => {
                            let left = header - 6;
                            let right = usize::from(screen.cols) - 1;
                            screen.rows[header - 1][1..right].fill(Cell::default());
                            screen.rows.drain(header..header + 2);
                            screen.rows.drain(..left);
                        }
                        _ => unreachable!(),
                    }
                    extend_composer(&mut screen, height);
                    let bottom = screen.rows.len() - 1;
                    if damaged {
                        let right = usize::from(screen.cols) - 1;
                        for (index, row) in screen.rows[bottom - height - 1..=bottom]
                            .iter_mut()
                            .enumerate()
                        {
                            row[if index % 2 == 0 { 0 } else { right }] = Cell::default();
                        }
                    }
                    for cursor in [
                        None,
                        Some(seyal_protocol::screen::Cursor {
                            x: 2,
                            y: (bottom - 1) as u16,
                        }),
                    ] {
                        screen.cursor = cursor;
                        for baseline in [false, true] {
                            for toggle in 0..=bottom + 1 {
                                screen.wrapped = vec![baseline; bottom + 1];
                                if toggle <= bottom {
                                    screen.wrapped[toggle] = !baseline;
                                }
                                let found = manifest.detect_live("amp", &screen);
                                let label = format!(
                                    "{file} {layout}, height={height}, damaged={damaged}, cursor={cursor:?}, flags={baseline}, toggle={toggle}"
                                );
                                assert_eq!(found.state, "blocked", "{label}");
                                let rule = found.rule.unwrap();
                                assert_eq!(rule.wait, Some(HookWait::Approval), "{label}");
                                let keys = layout == "exact" && !damaged;
                                assert_eq!(
                                    rule.approve_keys,
                                    if keys { &["Enter"][..] } else { &[] },
                                    "{label}"
                                );
                                assert_eq!(
                                    rule.deny_keys,
                                    if keys { &["Escape"][..] } else { &[] },
                                    "{label}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn review7_amp_only_twelve_unrecognised_rows_may_separate_a_dialog() {
    let manifest = Store::default().active;
    for file in QUEUE_SCREENS {
        for output in ["2. Ordinary item", "Up next (incomplete)", "More item text"] {
            for length in [12, 13] {
                let mut screen = recorded_queue(file);
                let composer = screen.rows.len() - 5;
                let mut ordinary = screen.rows[composer - 1].clone();
                set_queue_row(&mut ordinary, output);
                screen.rows.splice(
                    composer - 2..composer,
                    std::iter::repeat_n(ordinary.clone(), length),
                );
                if output == "More item text" {
                    set_queue_row(&mut ordinary, "2. Ordinary item");
                    screen.rows.insert(composer - 2, ordinary);
                }
                let found = manifest.detect_live("amp", &screen);
                assert_eq!(
                    found.state,
                    if length == 12 || output != "Up next (incomplete)" {
                        "blocked"
                    } else {
                        "working"
                    },
                    "{file}, {length} rows reading {output:?}"
                );
                let rule = found.rule.unwrap();
                assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
                if output == "Up next (incomplete)" {
                    screen.rows.drain(..composer - 2);
                    let mut approval = screen.rows[0].clone();
                    set_queue_row(&mut approval, "2. Approval Required");
                    screen.rows.insert(0, approval);
                    let found = manifest.detect_live("amp", &screen);
                    assert_eq!(
                        found.state,
                        if length == 12 { "blocked" } else { "working" },
                        "{file}, {length} unrecognized headers after an approval item"
                    );
                }
            }
        }
    }
}

#[test]
fn review8_amp_large_drafts_keep_the_approval_hold() {
    let manifest = Store::default().active;
    for sides in [13, 16, 20, 30] {
        for text in ["", "draft text"] {
            for damaged in [false, true] {
                let mut screen = running_queue(QUEUE_SCREENS[0], 1, 24);
                extend_composer(&mut screen, sides);
                let row = screen.rows.len() - 2;
                for (cell, ch) in screen.rows[row][2..].iter_mut().zip(text.chars()) {
                    cell.text = ch.into();
                }
                if damaged {
                    screen.rows[row][0].text.clear();
                }
                assert_prompt_refused(&screen, screen.rows.len(), "2. Approval Required");
                let detected = manifest.detect_live("amp", &screen);
                let rule = detected.rule.unwrap();
                assert_eq!(rule.wait, Some(HookWait::Approval), "{sides} rows");
                assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
            }
        }
    }
}

#[test]
fn review8_amp_approval_before_a_long_ordinary_queue_refuses_a_prompt() {
    for length in [13, 16, 20] {
        let mut screen = running_queue(QUEUE_SCREENS[0], length + 1, 50);
        let first = screen.rows.len() - 5 - length - 1;
        // Keep the queue and composer so the item is the only approval evidence.
        screen.rows.drain(..first - 1);
        for (i, row) in screen.rows[2..=length + 1].iter_mut().enumerate() {
            set_queue_row(row, &format!("{}. Ordinary work", i + 3));
        }
        let newest = format!("{}. Ordinary work", length + 2);
        assert_prompt_refused(&screen, screen.rows.len().max(24), &newest);
        if length == 20 {
            let mut tall = screen.clone();
            extend_composer(&mut tall, 30);
            assert_prompt_refused(&tall, tall.rows.len(), &newest);
        }
        set_queue_row(&mut screen.rows[0], &format!("Up next ({length})"));
        set_queue_row(&mut screen.rows[1], "2. Ordinary work");
        screen.rows.remove(length + 1);
        assert_prompt_delivered(&screen, &format!("{}. Ordinary work", length + 1));
    }
}

#[test]
fn review7_amp_ordinary_output_accepts_prompts_at_several_indents() {
    let source = recorded_queue(QUEUE_SCREENS[0]);
    let composer = source.rows.len() - 5;
    for (indent, text) in [
        (0, "Ordinary output"),
        (1, "2. Fix the failing tests"),
        (2, "Ordinary output"),
        (4, "2. Fix the failing tests"),
        (12, "Ordinary output"),
    ] {
        let mut screen = source.clone();
        screen.rows.drain(..composer);
        let mut row = vec![Cell::default(); usize::from(screen.cols)];
        for (cell, ch) in row[indent..].iter_mut().zip(text.chars()) {
            cell.text = ch.to_string();
        }
        screen.rows.insert(0, row);
        assert_prompt_delivered(&screen, text);
    }
}

#[test]
fn review7_amp_dialog_does_not_cross_an_unrelated_pipe() {
    let mut screen = recorded_queue(QUEUE_SCREENS[0]);
    let header = screen.rows.len() - 7;
    screen.rows.drain(header..header + 2);
    let footer = header - 1;
    let right = usize::from(screen.cols) - 1;
    screen.rows[footer][1..right].fill(Cell::default());
    let mut unrelated = vec![Cell::default(); usize::from(screen.cols)];
    for (cell, ch) in unrelated.iter_mut().zip("Ordinary output │".chars()) {
        cell.text = ch.into();
    }
    screen.rows.insert(footer, unrelated);
    let found = Store::default().active.detect_live("amp", &screen);
    assert_eq!(found.state, "working");
}
