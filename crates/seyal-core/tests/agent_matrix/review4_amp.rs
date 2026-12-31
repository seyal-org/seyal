use super::{dir, styled_screen};
use serde_json::json;
use seyal_core::{
    agents::manifest::{HookWait, Store},
    runtime::Runtime,
};
use seyal_protocol::screen::{Cell, FAINT, Screen};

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
    for file in [
        "queue-shell-80.cells.json",
        "queue-create-80.cells.json",
        "queue-create-48.cells.json",
    ] {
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
    assert_prompt_refused(9, 40);
    assert_prompt_refused(36, 24);
}

fn assert_prompt_refused(size: usize, height: usize) {
    let screen = running_queue("queue-shell-80.cells.json", size, height);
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
    let started = runtime.call(
        "agent.start",
        json!({"name":"overflow","kind":"amp","placement":"tab","cwd":work,
               "argv":["/bin/sh","-c","while [ ! -f draw ]; do sleep .03; done; cat frame; exec sleep 30"]}),
    ).unwrap();
    runtime
        .call(
            "session.resize",
            json!({"session":started["session"],"cols":80,"rows":height}),
        )
        .unwrap();
    std::fs::write(work.join("draw"), []).unwrap();
    let last = format!("{}. Approval Required", size + 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let view = runtime
            .call("agent.get", json!({"agent":"overflow"}))
            .unwrap();
        if view["text"]
            .as_str()
            .is_some_and(|text| text.contains(&last) && text.contains("Running Tools"))
        {
            assert_eq!(view["state"], "blocked", "{view}");
            assert_eq!(view["wait"]["kind"], "approval", "{view}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{view}");
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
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
        .call("session.close", json!({"session":started["session"]}))
        .unwrap();
}
