//! The agent support matrix, generated from evidence. Each built-in kind has
//! `tests/fixtures/agents/<kind>/cases.toml` (format: the README beside it). A state is supported
//! only when a file recorded from the real program replays to it through the code that reads live
//! agents; anything else needs a stated limit. Rewrite the docs table with
//! `SEYAL_WRITE_AGENT_MATRIX=1 scripts/test.sh --release --locked -p seyal-core --test agent_matrix`.
#[path = "common/approval_replay.rs"]
mod approval_replay;
mod common;
#[path = "agent_matrix/droid_byok.rs"]
mod droid_byok;
#[path = "agent_matrix/live.rs"]
mod live;
use common::recorded_cells;
#[path = "agent_matrix/replay_acp.rs"]
mod replay_acp;
#[path = "agent_matrix/replay_actions.rs"]
mod replay_actions;
#[path = "agent_matrix/replay_answer.rs"]
mod replay_answer;
#[path = "agent_matrix/replay_droid_rejection.rs"]
mod replay_droid_rejection;
#[path = "agent_matrix/replay_handover.rs"]
mod replay_handover;
#[path = "agent_matrix/replay_hooks.rs"]
mod replay_hooks;
#[path = "agent_matrix/replay_mcp.rs"]
mod replay_mcp;
#[path = "agent_matrix/replay_settlement.rs"]
mod replay_settlement;
#[path = "agent_matrix/replay_transcript.rs"]
mod replay_transcript;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};
use seyal_core::engine::api::{Cell, Cursor, Rgb, Screen, ScrollState};
use seyal_core::{
    agents::{
        manifest::{Draft, GENERIC, HookWait, Loaded, Store},
        profile,
    },
    hooks::map_event,
    runtime::Runtime,
};

const STATES: [&str; 8] = [
    "working",
    "approval",
    "input",
    "failed",
    "done",
    "background",
    "idle",
    "unknown",
];
const ACTIONS: [&str; 14] = [
    "start",
    "resume",
    "wait",
    "answer",
    "handover",
    "result",
    "reply",
    "transcript",
    "acp",
    "hooks",
    "mcp",
    "mail",
    "worktree",
    "access",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cases {
    /// `<program> <version>` the files were recorded from.
    recorded_with: String,
    evidence_note: Option<String>,
    #[serde(default, rename = "case")]
    cases: Vec<Case>,
    #[serde(default)]
    limits: BTreeMap<String, Limit>,
    #[serde(default)]
    actions: BTreeMap<String, Action>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    state: String,
    file: String,
    /// `account`: a signed-in account. `stub-model`: the real program against a local model
    /// stand-in. `no-account`: the real program before sign-in.
    origin: String,
    /// The hook event of a JSON payload; absent for a screen.
    event: Option<String>,
    /// Masked provider JSONL when settlement joins the hook to the transcript.
    transcript: Option<String>,
    /// 1-based row and column: draw the screen in a pane with the cursor there and read it live.
    cursor: Option<[u16; 2]>,
    #[serde(rename = "answer")]
    _answer: Option<toml::Value>,

    /// Replay the recorded session.screen cells directly through live detection.
    #[serde(default)]
    styled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    /// `partial`, `blocked` (could not be recorded) or `none` (the program has no such signal).
    status: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    /// `tested`, `recorded`, `stand-in`, `partial`, `blocked` or `none`.
    status: String,
    /// A fixture in this folder or the named shell stand-in test.
    evidence: Option<String>,
    replay: Option<String>,
    origin: Option<String>,
    reason: Option<String>,
}

fn dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/agents")
        .join(kind)
}

fn kinds() -> Vec<String> {
    let m = profile::bundled();
    let mut k: Vec<_> = m.kinds.iter().filter(|(n, _)| *n != GENERIC).collect();
    k.sort_by_key(|(n, p)| (p.order, (*n).clone()));
    k.into_iter().map(|(n, _)| n.clone()).collect()
}

fn load(kind: &str) -> Option<Cases> {
    let path = dir(kind).join("cases.toml");
    let text = std::fs::read_to_string(&path).ok()?;
    Some(toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

fn wait_name(state: &str, wait: &Value) -> String {
    match (state, wait["kind"].as_str()) {
        ("blocked", Some(k @ ("approval" | "input"))) => k.into(),
        ("blocked", _) => "blocked without a wait kind".into(),
        ("idle", Some("background")) => "background".into(),
        (s, _) => s.into(),
    }
}

fn read_text(manifest: &Loaded, kind: &str, text: &str) -> String {
    let got = manifest.detect(kind, text);
    match (got.state, got.rule.and_then(|r| r.wait)) {
        ("blocked", Some(HookWait::Approval)) => "approval".into(),
        ("blocked", Some(HookWait::Input)) => "input".into(),
        ("blocked", None) => "blocked without a wait kind".into(),
        ("idle", Some(HookWait::Background)) => "background".into(),
        (s, _) => s.into(),
    }
}

fn read_hook(manifest: &Loaded, kind: &str, event: &str, text: &str) -> String {
    let Some(hooks) = manifest.kind(kind).and_then(|k| k.hooks.as_ref()) else {
        return "no hooks in the profile".into();
    };
    let Some(row) = hooks.events.iter().find(|e| e.event == event) else {
        return format!("{event} is not installed");
    };
    if row.report != "hook" {
        return row.report.clone();
    }
    let payload: Value = serde_json::from_str(text).expect("hook payload is JSON");
    match map_event(hooks, event, &payload) {
        None => "unknown".into(),
        Some(m) => {
            let state = serde_json::to_value(m.state).unwrap();
            let name = wait_name(state.as_str().unwrap(), &m.wait.unwrap_or_default());
            // The end of a turn is what the window shows as done until the person looks.
            if name == "idle" { "done".into() } else { name }
        }
    }
}

fn read_transcript_hook(
    runtime: &Arc<Runtime>,
    manifest: &Loaded,
    name: &str,
    kind: &str,
    case: &Case,
    contents: &str,
    invalidate: bool,
) -> String {
    use seyal_core::access::{Caller, with_caller};

    let event = case.event.as_deref().unwrap();
    let fixture = dir(kind).join(case.transcript.as_ref().unwrap());
    let profile = manifest.kind(kind).unwrap();
    let root = profile.transcript.as_ref().unwrap().roots[0]
        .strip_prefix("~/")
        .unwrap();
    let base = PathBuf::from(std::env::var_os("HOME").unwrap()).join(root);
    std::fs::create_dir_all(&base).unwrap();
    let path = base.join(format!("{name}.jsonl"));
    let mut fields: Value = serde_json::from_str(contents).unwrap();
    let path_field = profile
        .hooks
        .as_ref()
        .unwrap()
        .transcript_field
        .as_ref()
        .unwrap();
    fields[path_field] = json!(path);
    let call = |method, args| runtime.call(method, args).unwrap();
    let agent = call(
        "agent.start",
        json!({"name":name,"kind":kind,"placement":"tab",
        "argv":["/bin/sh","-c","exec sleep 30"]}),
    );
    let caller = Caller {
        scopes: vec!["read".into(), "input".into()],
        sessions: Some(vec![agent["session"].as_str().unwrap().into()]),
        panes: Some(vec![agent["pane"].as_str().unwrap().into()]),
        ..Caller::full()
    };
    let working = || {
        with_caller(Some(caller.clone()), || {
            assert_eq!(
                call(
                    "pane.report",
                    json!({"pane":agent["pane"],"state":"working"})
                )["applied"],
                true
            );
        });
        call("agent.get", json!({"agent":name}))["report"]["id"].clone()
    };
    let initial = invalidate.then(working);
    let response = with_caller(Some(caller.clone()), || {
        call(
            "pane.report",
            json!({
                "pane":agent["pane"], "hook":{"kind":kind,"event":event,"fields":fields}
            }),
        )
    });
    assert_eq!(response["reason"], "transcript outcome pending");
    if let Some(initial) = initial {
        assert_eq!(
            working(),
            initial,
            "the second working report reuses its ID"
        );
    } else {
        assert!(call("agent.get", json!({"agent":name}))["report"].is_null());
    }
    // The provider can only write its final outcome after the synchronous hook returns.
    std::fs::write(&path, std::fs::read(fixture).unwrap()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let observed = loop {
        let view = call("agent.get", json!({"agent":name}));
        match view["report"]["state"].as_str() {
            Some("idle") => break "done",
            Some("failed") => break "failed",
            Some("working") if Instant::now() >= deadline => break "working",
            _ if Instant::now() >= deadline => break "unknown",
            _ => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    call("agent.close", json!({"agent":name,"confirm":true}));
    std::fs::remove_file(path).unwrap();
    observed.into()
}

fn read_pane(r: &Arc<Runtime>, name: &str, kind: &str, path: &Path, c: &Case) -> String {
    let [row, col] = c.cursor.unwrap();
    let call = |m: &str, p: Value| {
        r.call(m, p)
            .unwrap_or_else(|e| panic!("{m}: {}", e.message))
    };
    let cursor = if [row, col] == [0, 0] {
        "\\033[?25l".to_string()
    } else {
        format!("\\033[{row};{col}H")
    };
    let script = format!(
        "if [ \"$2\" = failed ]; then stty -echo; printf 'fixture ready\n'; IFS= read -r prompt || exit 1; fi; printf '\\033[2J\\033[H'; printf '%s' \"$(cat \"$1\")\"; printf '{cursor}'; sleep 60"
    );
    call(
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["/bin/sh", "-c", script, "fixture", path, c.state]}),
    );
    if c.state == "failed" {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !call("agent.read", json!({"agent":name}))["text"]
            .as_str()
            .unwrap_or("")
            .contains("fixture ready")
        {
            assert!(
                Instant::now() < deadline,
                "{kind}: PTY was not ready for the fixture submission"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let submitted = call(
            "agent.prompt",
            json!({"agent":name,"text":"fixture turn","timeout_ms":100}),
        );
        assert!(
            submitted["submission"]["generation"]
                .as_u64()
                .is_some_and(|n| n > 0),
            "{kind}: replay did not submit a turn: {submitted}"
        );
    }
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let v = call("agent.get", json!({"agent": name}));
        let got = wait_name(v["lifecycle_state"].as_str().unwrap_or(""), &v["wait"]);
        if got == c.state || Instant::now() > end {
            call("agent.close", json!({"agent": name}));
            return got;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn styled_screen(text: &str) -> Screen {
    type RecordedCell = (String, u8, u8, u8, u8, u8, u8, u8);
    #[derive(Deserialize)]
    struct RecordedScreen {
        cols: u16,
        cursor: Option<Cursor>,
        scroll: ScrollState,
        rows: Vec<Vec<RecordedCell>>,
    }
    let recorded: RecordedScreen =
        serde_json::from_str(text).expect("recorded session.screen JSON");
    Screen {
        cols: recorded.cols,
        cursor: recorded.cursor,
        scroll: recorded.scroll,
        rows: recorded
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|(text, r, g, b, bg_r, bg_g, bg_b, flags)| Cell {
                        text,
                        fg: Rgb(r, g, b),
                        bg: Rgb(bg_r, bg_g, bg_b),
                        flags,
                    })
                    .collect()
            })
            .collect(),
        ..Screen::default()
    }
}

#[test]
fn a_failed_pane_case_replays_after_a_submission() {
    let r = Runtime::new();
    let scratch = common::unique_dir("matrix-failed-pane");
    let path = scratch.join("failure.txt");
    std::fs::write(
        &path,
        "\x1b[38;2;180;35;60m■ You’ve hit your usage limit. Try again at 9:30 PM.\x1b[0m\n\n› Ask Codex to do anything\n\n  ? for shortcuts",
    )
    .unwrap();
    let case = Case {
        state: "failed".into(),
        file: "failure.txt".into(),
        origin: "synthetic".into(),
        event: None,
        transcript: None,
        cursor: Some([3, 3]),
        _answer: None,
        styled: false,
    };
    assert_eq!(read_pane(&r, "failure", "codex", &path, &case), "failed");
    common::remove_own(&scratch).unwrap();
}

#[test]
fn an_outcome_from_an_older_turn_cannot_replace_a_newer_report() {
    let manifest = Store::default().active;
    let runtime = Runtime::new();
    let (kind, _) = manifest
        .manifest
        .kinds
        .iter()
        .find(|(_, k)| k.transcript.as_ref().is_some_and(|p| p.outcome.is_some()))
        .unwrap();
    let case = load(kind)
        .unwrap()
        .cases
        .into_iter()
        .find(|case| case.state == "done" && case.transcript.is_some())
        .unwrap();
    let body = std::fs::read_to_string(dir(kind).join(&case.file)).unwrap();
    assert_eq!(
        read_transcript_hook(
            &runtime,
            &manifest,
            "outcome-race",
            kind,
            &case,
            &body,
            true
        ),
        "working"
    );
}

#[test]
fn every_recorded_case_reads_as_the_state_it_shows() {
    let manifest = Store::default().active;
    let r = Runtime::new();
    let mut wrong = vec![];
    for kind in kinds() {
        let Some(cases) = load(&kind) else { continue };
        for (i, c) in cases.cases.iter().enumerate() {
            assert!(
                STATES.contains(&c.state.as_str()),
                "{kind}: state {}",
                c.state
            );
            assert!(
                ["account", "stub-model", "no-account"].contains(&c.origin.as_str()),
                "{kind}: origin {}",
                c.origin
            );
            let path = dir(&kind).join(&c.file);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let got = match (&c.event, c.cursor, c.styled) {
                (Some(event), None, false) => {
                    if c.transcript.is_some() {
                        read_transcript_hook(
                            &r,
                            &manifest,
                            &format!("{kind}-{i}"),
                            &kind,
                            c,
                            &text,
                            false,
                        )
                    } else {
                        read_hook(&manifest, &kind, event, &text)
                    }
                }
                (None, Some(_), false) => read_pane(&r, &format!("{kind}-{i}"), &kind, &path, c),
                (None, None, false) if c.file.ends_with(".cells.json") => {
                    let cells: recorded_cells::RecordedCells = serde_json::from_str(&text)
                        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                    read_text(&manifest, &kind, &cells.text())
                }
                (None, None, false) => read_text(&manifest, &kind, &text),
                (None, None, true) => {
                    let got = manifest.detect_live(&kind, &styled_screen(&text));
                    match (got.state, got.rule.and_then(|r| r.wait)) {
                        ("blocked", Some(HookWait::Approval)) => "approval".into(),
                        ("blocked", Some(HookWait::Input)) => "input".into(),
                        ("idle", Some(HookWait::Background)) => "background".into(),
                        (state, _) => state.into(),
                    }
                }
                _ => panic!("conflicting replay modes in {}", c.file),
            };
            if got != c.state {
                wrong.push(format!("{kind} {}: wanted {}, read {got}", c.file, c.state));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn kind_with_painted_fixture(manifest: &Loaded, file: &str, blank: bool) -> String {
    kinds()
        .into_iter()
        .find(|kind| {
            dir(kind).join(file).is_file()
                && manifest
                    .manifest
                    .input_for(kind)
                    .rendered_cursor
                    .is_some_and(|profile| profile.blank == blank)
        })
        .expect("a recorded screen for this painted composer")
}

#[test]
fn every_recorded_case_protects_plain_and_wrapped_drafts() {
    let manifest = Store::default().active;
    let kind = kind_with_painted_fixture(&manifest, "wrapped80.cells.json", true);
    for (file, draft, state) in [
        ("empty80.cells.json", Draft::Absent, "idle"),
        ("draft80.cells.json", Draft::Present, "unknown"),
        ("wrapped80.cells.json", Draft::Present, "unknown"),
    ] {
        let text = std::fs::read_to_string(dir(&kind).join(file)).unwrap();
        let screen = styled_screen(&text);
        assert_eq!(manifest.draft(&kind, &screen), draft, "{file}");
        assert_eq!(manifest.detect_live(&kind, &screen).state, state, "{file}");
    }
}

#[test]
fn every_recorded_case_requires_current_error_colors_and_an_empty_composer() {
    let manifest = Store::default().active;
    for (blank, notice, error, editor) in [
        (
            false,
            "This request failed.",
            "[API Error:",
            "Type your message",
        ),
        (true, "If this looks like", "Error:", ""),
    ] {
        let kind = kind_with_painted_fixture(&manifest, "failed80.cells.json", blank);
        let text = std::fs::read_to_string(dir(&kind).join("failed80.cells.json")).unwrap();
        let original = styled_screen(&text);
        let row_with = |needle: &str| {
            original
                .rows
                .iter()
                .position(|row| {
                    row.iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<String>()
                        .contains(needle)
                })
                .unwrap()
        };
        assert_eq!(manifest.detect_live(&kind, &original).state, "failed");

        let notice_row = row_with(notice);
        let mut prose = original.clone();
        for cell in prose.rows[row_with(error)..notice_row].iter_mut().flatten() {
            cell.fg = Rgb(95, 95, 95);
        }
        assert_eq!(manifest.detect_live(&kind, &prose).state, "idle");

        let mut other_notice = original.clone();
        other_notice.rows[notice_row][0].text = "unrelated output".into();
        assert_eq!(manifest.detect_live(&kind, &other_notice).state, "idle");

        let edit_row = if editor.is_empty() {
            original.rows.len() - 4
        } else {
            row_with(editor)
        };
        let mut newer_output = original.clone();
        let row = newer_output.rows[notice_row + 1..edit_row - 1]
            .iter_mut()
            .find(|row| row.iter().all(|cell| cell.text.trim().is_empty()))
            .expect("a spacer between the notice and composer");
        row[0].text = "newer output".into();
        row[0].fg = Rgb(95, 95, 95);
        assert_eq!(manifest.detect_live(&kind, &newer_output).state, "idle");

        let mut draft = original.clone();
        draft.rows[edit_row][0].text = "draft".into();
        assert_eq!(manifest.detect_live(&kind, &draft).state, "unknown");

        let mut scrolled = original;
        scrolled.scroll.offset = 1;
        assert_ne!(manifest.detect_live(&kind, &scrolled).state, "failed");
    }
}

#[test]
fn review_c1_a_dialog_in_history_cannot_arm_an_empty_composer() {
    let manifest = Store::default().active;
    let mut checked = 0;
    let mut failures = vec![];
    for kind in kinds() {
        let cases = load(&kind).unwrap();
        let read = |case: &Case| {
            let path = dir(&kind).join(&case.file);
            let body = std::fs::read_to_string(path).unwrap();
            if case.file.ends_with(".cells.json") {
                serde_json::from_str::<recorded_cells::RecordedCells>(&body)
                    .unwrap()
                    .text()
            } else {
                body
            }
        };
        let approval = cases
            .cases
            .iter()
            .find(|c| c.state == "approval" && c.event.is_none());
        let idle = cases
            .cases
            .iter()
            .filter(|c| c.state == "idle" && c.event.is_none())
            .map(read)
            .find(|text| manifest.detect(&kind, text).state == "idle");
        let (approval, idle) = if let Some(approval) = approval.map(read) {
            (approval, idle.unwrap())
        } else {
            // Before sign-in this kind has no native composer or approval dialog. Exercise
            // inherited matchers with another provider's captured dialog and its own sign-in.
            assert!(idle.is_none());
            let sample = kinds()
                .into_iter()
                .find_map(|other| {
                    load(&other)?
                        .cases
                        .into_iter()
                        .find(|case| {
                            case.state == "approval"
                                && case.event.is_none()
                                && case.file.ends_with(".txt")
                        })
                        .map(|case| std::fs::read_to_string(dir(&other).join(case.file)).unwrap())
                })
                .unwrap();
            let gate = cases
                .cases
                .iter()
                .find(|c| c.state == "input" && c.event.is_none())
                .unwrap();
            (sample, read(gate))
        };
        for cols in [48, 80, 120] {
            let wrapped = |text: &str| {
                text.lines()
                    .flat_map(|line| {
                        let cells: Vec<_> = line.chars().collect();
                        if cells.is_empty() {
                            return vec![String::new()];
                        }
                        cells
                            .chunks(cols)
                            .map(|chunk| chunk.iter().collect())
                            .collect()
                    })
                    .collect::<Vec<String>>()
                    .join("\n")
            };
            let rows: Vec<_> = idle.trim_end_matches('\n').lines().rev().take(6).collect();
            let footer = rows.into_iter().rev().collect::<Vec<_>>().join("\n");
            let quoted = format!("{}\n{}", wrapped(approval.trim_end()), wrapped(&footer));
            let screen = Screen {
                cols: cols as u16,
                rows: quoted
                    .lines()
                    .map(|line| {
                        line.chars()
                            .map(|ch| Cell {
                                text: ch.to_string(),
                                ..Cell::default()
                            })
                            .chain(std::iter::repeat_with(Cell::default))
                            .take(cols)
                            .collect()
                    })
                    .collect(),
                ..Screen::default()
            };
            for found in [
                manifest.detect(&kind, &quoted),
                manifest.detect_live(&kind, &screen),
            ] {
                if found.rule.as_ref().is_some_and(|r| {
                    r.state == "blocked" && matches!(r.wait, Some(HookWait::Approval) | None)
                }) {
                    failures.push((kind.clone(), cols, found.rule.unwrap().id));
                }
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 10);
    assert!(failures.is_empty(), "quoted approvals {failures:?}");
}

#[test]
fn review_running_and_idle_rails_do_not_arm_a_quoted_approval() {
    let manifest = Store::default().active;
    let kind = "amp";
    let read = |file| std::fs::read_to_string(dir(kind).join(file)).unwrap();
    let dialog = read("amp-deny-prompt.txt");
    let running = read("account-approval-80.txt");
    let idle = serde_json::from_str::<recorded_cells::RecordedCells>(&read(
        "animated-welcome-idle-80.cells.json",
    ))
    .unwrap()
    .text();
    for positive in [&dialog, &running] {
        let found = manifest.detect(kind, positive);
        assert_eq!(found.rule.unwrap().approve_keys, ["Enter"]);
    }
    let working_box = running.trim_end().lines().rev().take(5).collect::<Vec<_>>();
    let working_box = working_box.into_iter().rev().collect::<Vec<_>>().join("\n");
    let idle_box = idle.trim_end().lines().rev().take(5).collect::<Vec<_>>();
    let idle_box = idle_box.into_iter().rev().collect::<Vec<_>>().join("\n");

    // Synthetic history is separated by ordinary output that puts its footer outside the
    // queue scan. A nearby menu without a provable queue holds the pane without answering it.
    let old_output = "Ordinary tool output\n".repeat(12);
    for (wanted, text) in [
        (
            "working",
            format!("{}\n{old_output}{working_box}", dialog.trim_end()),
        ),
        ("idle", format!("{}\n{idle_box}", dialog.trim_end())),
        ("blocked", format!("{}\n{working_box}", dialog.trim_end())),
        (
            "blocked",
            format!("Up next (1)\n{}\n{working_box}", dialog.trim_end()),
        ),
    ] {
        let found = manifest.detect(kind, &text);
        assert_eq!(found.state, wanted, "{:?}", found.rule);
        let rule = found.rule.unwrap();
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    }
}

#[test]
fn synthetic_running_approval_queue_tracks_composer_and_fails_closed() {
    let manifest = Store::default().active;
    let kind = "amp";
    for (cols, file, size, taller) in [
        (80, "account-approval-80.txt", 2, false),
        (80, "account-approval-80.txt", 3, true),
        (48, "account-approval-create-48.txt", 3, true),
    ] {
        let capture = std::fs::read_to_string(dir(kind).join(file)).unwrap();
        let mut rows: Vec<_> = capture.trim_end().lines().map(str::to_owned).collect();
        let queue = rows
            .iter()
            .position(|row| row.trim_start().starts_with("Up next ("))
            .unwrap();
        rows[queue] = format!("  Up next ({size})");
        rows.splice(
            queue + 2..queue + 2,
            (3..=size + 1).map(|index| format!("  {index}. Approval Required")),
        );
        if taller {
            let draft_line = |text: &str| format!("│  {text:<width$}│", width = cols - 4);
            let lower = rows.len() - 1;
            rows.splice(
                lower..lower,
                [
                    draft_line("first draft line"),
                    draft_line("second draft line"),
                ],
            );
        }
        let screen = |lines: &[String]| Screen {
            cols: cols as u16,
            rows: lines
                .iter()
                .map(|line| {
                    line.chars()
                        .map(|c| Cell {
                            text: c.to_string(),
                            ..Cell::default()
                        })
                        .chain(std::iter::repeat_with(Cell::default))
                        .take(cols)
                        .collect()
                })
                .collect(),
            ..Screen::default()
        };
        let found = manifest.detect_live(kind, &screen(&rows));
        assert_eq!(
            found.state, "blocked",
            "{file}, queue={size}, taller={taller}"
        );
        let rule = found.rule.unwrap();
        assert_eq!(rule.approve_keys, ["Enter"]);
        assert_eq!(rule.deny_keys, ["Escape"]);

        rows[queue] = "  Up next (incomplete)".into();
        let found = manifest.detect_live(kind, &screen(&rows));
        assert_eq!(found.state, "blocked");
        let rule = found.rule.unwrap();
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    }
}

#[test]
fn synthetic_running_queue_cannot_take_its_selection_from_an_older_menu() {
    let manifest = Store::default().active;
    let read = |file| std::fs::read_to_string(dir("amp").join(file)).unwrap();
    let old = read("amp-deny-prompt.txt");
    let current = read("account-approval-80.txt");
    for option in ["Reject with feedback", "Allow All for Every Session"] {
        let active = current
            .replace("│ ‣ Allow Once", "│   Allow Once")
            .replace(&format!("│   {option}"), &format!("│ ‣ {option}"));
        let history = format!("{}\n{active}", old.trim_end());
        let found = manifest.detect("amp", &history);
        assert_eq!(found.state, "blocked");
        let rule = found.rule.unwrap();
        assert!(
            rule.approve_keys.is_empty() && rule.deny_keys.is_empty(),
            "{option}"
        );
    }
}

#[test]
fn review_subscription_refusal_requires_current_native_output() {
    let manifest = Store::default().active;
    let kind = "droid";
    let text =
        std::fs::read_to_string(dir(kind).join("account-no-subscription.cells.json")).unwrap();
    let body = styled_screen(&text);
    assert_eq!(manifest.detect_live(kind, &body).state, "failed");

    let glyph = |row: &Vec<Cell>| row.first().is_some_and(|cell| cell.text == "●");
    let mut quoted = body.clone();
    let report = quoted.rows.iter_mut().find(|row| glyph(row)).unwrap();
    report[0].flags = 0;
    assert_eq!(manifest.detect_live(kind, &quoted).state, "idle");

    let mut new_turn = body;
    let frame = new_turn
        .rows
        .iter()
        .position(|row| row[0].text == "╭")
        .unwrap();
    for (cell, ch) in new_turn.rows[frame - 2]
        .iter_mut()
        .zip("A new prompt".chars())
    {
        cell.text = ch.to_string();
    }
    assert_eq!(manifest.detect_live(kind, &new_turn).state, "idle");
}

#[test]
fn review_live_composer_and_spinner_cases() {
    let manifest = Store::default().active;
    for kind in kinds() {
        for (file, state) in [
            ("spinner-loading.cells.json", "working"),
            ("spinner-command.cells.json", "working"),
            ("spinner-model.cells.json", "working"),
            ("spinner-ended.cells.json", "idle"),
            ("boxed-rotating-hint.cells.json", "idle"),
            ("account-off-failed-80.cells.json", "failed"),
        ] {
            if !load(&kind)
                .unwrap()
                .cases
                .iter()
                .any(|case| case.file == file && case.styled)
            {
                continue;
            }
            let text = std::fs::read_to_string(dir(&kind).join(file)).unwrap();
            let screen = styled_screen(&text);
            assert_eq!(manifest.detect_live(&kind, &screen).state, state, "{file}");
            if file == "boxed-rotating-hint.cells.json" {
                assert_eq!(manifest.draft(&kind, &screen), Draft::Absent);
                let mut typed = screen.clone();
                let row = typed
                    .rows
                    .iter_mut()
                    .find(|row| {
                        row.first().is_some_and(|cell| cell.text == "│") && row[2].text == ">"
                    })
                    .unwrap();
                for cell in &mut row[4..] {
                    cell.flags &= !seyal_protocol::screen::FAINT;
                }
                assert_eq!(manifest.draft(&kind, &typed), Draft::Present);
            }
        }
    }
}

#[test]
fn review_r5_an_unrecognized_box_status_is_working() {
    let manifest = Store::default().active;
    let kind = kind_with_painted_fixture(&manifest, "animated-welcome-idle-80.cells.json", false);
    let path = dir(&kind).join("animated-welcome-idle-80.cells.json");
    let mut screen = styled_screen(&std::fs::read_to_string(path).unwrap());
    assert_eq!(manifest.detect_live(&kind, &screen).state, "idle");
    let lower = screen
        .rows
        .iter_mut()
        .rev()
        .find(|row| row.first().is_some_and(|c| c.text == "╰"))
        .unwrap();
    for (cell, ch) in lower[2..].iter_mut().zip(" Preparing changes ─".chars()) {
        cell.text = ch.to_string();
    }
    assert_eq!(manifest.detect_live(&kind, &screen).state, "working");
}

#[test]
fn review_c6_a_recorded_shell_footer_reports_background_without_a_hook() {
    let manifest = Store::default().active;
    for kind in kinds() {
        let Ok(text) = std::fs::read_to_string(dir(&kind).join("2.1.352-background-screen.txt"))
        else {
            continue;
        };
        let found = manifest.detect(&kind, &text);
        assert_eq!(
            found.rule.and_then(|rule| rule.wait),
            Some(HookWait::Background)
        );
        return;
    }
    panic!("missing recorded shell footer");
}

#[test]
fn review_c7_cancellation_is_idle() {
    let manifest = Store::default().active;
    for kind in kinds() {
        let Ok(text) =
            std::fs::read_to_string(dir(&kind).join("account-hook-agent-cancelled.json"))
        else {
            continue;
        };
        let profile = manifest.kind(&kind).unwrap().hooks.as_ref().unwrap();
        let mapped =
            map_event(profile, "agent.end", &serde_json::from_str(&text).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(mapped.state).unwrap(), "idle");
        return;
    }
    panic!("missing recorded cancellation");
}

#[test]
fn review_c2_a_file_alone_never_earns_the_tested_mark() {
    assert!(matrix().contains("recorded, not replayed"));
    assert!(!is_named_replay("fn replay() {", "replay"));
    assert!(!is_named_replay(
        "#[ignore]\n#[test]\nfn replay() {",
        "replay"
    ));
    assert!(!is_named_replay(
        "#[test]\n#[ignore]\nfn replay() {",
        "replay"
    ));
    assert!(is_named_replay("#[test]\nfn replay() {", "replay"));
}

#[test]
fn review_c4_launch_leaves_the_cli_mode_to_its_settings() {
    let manifest = Store::default().active;
    let kind = kinds()
        .into_iter()
        .find(|kind| dir(kind).join("spinner-model.cells.json").is_file())
        .unwrap();
    let profile = manifest.kind(&kind).unwrap();
    assert!(profile.default_permission.is_none());
    assert!(
        profile
            .permissions
            .iter()
            .any(|preset| preset.name == "auto" && preset.weakens)
    );
}

/// One table cell and, unless it is fully supported, the note under the table.
fn cell(status: &str) -> &'static str {
    match status {
        "tested" => "✔",
        "recorded" => "◇",
        "stand-in" => "S",
        "partial" => "◐",
        "blocked" | "none" => "✖",
        s => panic!("status {s}"),
    }
}

fn matrix() -> String {
    let mut out = String::from(
        "# Agent support matrix\n\n<!-- Generated by crates/seyal-core/tests/agent_matrix.rs. Do not edit. -->\n\n\
         ✔ tested by replay. L done live by the real CLI through Seyal. ◇ recorded, not replayed. S tested using a shell stand-in program. \
         ◐ partial. ✖ unsupported or unverified. For recordings and live runs, A marks a signed-in account, \
         M a real program with a stand-in model, and N a real program before sign-in.\n",
    );
    let all: Vec<(String, Cases)> = kinds()
        .into_iter()
        .map(|k| {
            let c = load(&k).unwrap_or_else(|| panic!("{k} has no cases.toml"));
            (k, c)
        })
        .collect();
    let live: BTreeMap<_, _> = all
        .iter()
        .map(|(kind, _)| (kind, live::Live::load(kind)))
        .collect();
    let mut notes = String::new();
    for (title, columns) in [("States", &STATES[..]), ("Orchestration", &ACTIONS[..])] {
        out += &format!("\n## {title}\n\n| Kind | {} |\n", columns.join(" | "));
        out += &format!("|---|{}\n", "---|".repeat(columns.len()));
        for (kind, c) in &all {
            let mut row = format!("| {kind} |");
            for col in columns {
                let (status, reason, origin) = if title == "States" {
                    match c.limits.get(*col) {
                        Some(l) => {
                            assert_ne!(l.status, "tested", "{kind} {col}: a limit is not support");
                            (l.status.as_str(), Some(l.reason.clone()), String::new())
                        }
                        None => {
                            assert!(
                                c.cases.iter().any(|x| x.state == *col),
                                "{kind}: `{col}` has neither a recorded case nor a limit"
                            );
                            let origins = c
                                .cases
                                .iter()
                                .filter(|case| case.state == *col)
                                .map(|case| origin_mark(&case.origin))
                                .collect::<std::collections::BTreeSet<_>>();
                            (
                                "tested",
                                None,
                                origins.into_iter().collect::<Vec<_>>().join("/"),
                            )
                        }
                    }
                } else {
                    let a = (c.actions.get(*col))
                        .unwrap_or_else(|| panic!("{kind}: no [actions.{col}]"));
                    let evidence = a.evidence.as_deref().unwrap_or("");
                    match a.status.as_str() {
                        "tested" => {
                            let replay = a
                                .replay
                                .as_deref()
                                .expect("tested action needs a replay test");
                            let (expected_test, source) = replay_suite(col);
                            if *col == "result" {
                                assert_eq!(
                                    (kind.as_str(), evidence),
                                    replay_handover::CLAIMED_RESULT
                                );
                            }
                            assert_eq!(replay, expected_test, "{kind} {col}");
                            assert!(
                                is_named_replay(source, replay),
                                "{replay} must be a named, non-ignored test"
                            );
                            assert!(
                                action_replays(replay)
                                    .iter()
                                    .any(|(k, file)| k == kind && *file == evidence),
                                "{kind} {col}: {replay} does not read {evidence}"
                            );
                            assert!(dir(kind).join(evidence).is_file());
                        }
                        "recorded" => {
                            assert!(dir(kind).join(evidence).is_file() && !evidence.is_empty());
                            assert!(
                                a.reason
                                    .as_deref()
                                    .is_some_and(|reason| !reason.trim().is_empty()),
                                "{kind} {col}: say why the recording is not replayed"
                            );
                        }
                        "stand-in" => assert_eq!(evidence, STAND_IN_TEST),
                        _ => assert!(a.reason.is_some(), "{kind} {col}: needs a reason"),
                    }
                    let reason = match a.status.as_str() {
                        "tested" => {
                            let mut note =
                                format!("`{}` replays `{evidence}`.", a.replay.as_deref().unwrap());
                            if let Some(reason) = &a.reason {
                                note.push(' ');
                                note.push_str(reason);
                            }
                            Some(note)
                        }
                        "recorded" => {
                            Some(format!("`{evidence}`. {}", a.reason.as_deref().unwrap()))
                        }
                        _ => a.reason.clone(),
                    };
                    let origin = a.origin.as_deref().map(origin_mark).unwrap_or("");
                    if a.status == "tested" {
                        assert!(
                            !origin.is_empty(),
                            "{kind} {col}: a replay needs its origin"
                        );
                    }
                    (a.status.as_str(), reason, origin.to_owned())
                };
                let mark = cell(status);
                let native = (title == "Orchestration")
                    .then(|| live[kind].mark(col))
                    .flatten();
                let mut marks = Vec::new();
                if status != "stand-in" || native.is_none() {
                    marks.push(if origin.is_empty() {
                        mark.to_owned()
                    } else {
                        format!("{mark} {origin}")
                    });
                }
                marks.extend(native);
                row += &format!(" {} |", marks.join(" · "));
                if let Some(reason) = reason {
                    notes += &format!("- **{kind}, {col}** {mark} {reason}\n");
                }
            }
            out += &row;
            out.push('\n');
        }
    }
    out += &format!("\nShell stand-in actions use `{STAND_IN_TEST}`.\n");
    out += "\n## Recorded with\n\n";
    for (kind, c) in &all {
        out += &format!("- {kind}: {}", c.recorded_with);
        if let Some(note) = &c.evidence_note {
            out += &format!(". {note}");
        }
        out.push('\n');
    }
    let details = all
        .iter()
        .map(|(kind, _)| live[kind].details.as_str())
        .collect::<String>();
    if !details.is_empty() {
        out += "\n## Live runs\n\n";
        out += &details;
    }
    out + "\n## Limits\n\n" + &notes
}

const STAND_IN_TEST: &str =
    "agent_every_kind::start_wait_mail_worktree_and_access_work_for_every_kind";

fn origin_mark(origin: &str) -> &'static str {
    match origin {
        "account" => "A",
        "stub-model" | "model" => "M",
        "no-account" => "N",
        _ => panic!("unrecognized fixture origin {origin}"),
    }
}

fn is_named_replay(source: &str, name: &str) -> bool {
    let declaration = format!("fn {name}() {{");
    let lines: Vec<_> = source.lines().map(str::trim).collect();
    let Some(index) = lines.iter().position(|line| *line == declaration) else {
        return false;
    };
    let attributes: Vec<_> = lines[..index]
        .iter()
        .rev()
        .copied()
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .take_while(|line| line.starts_with("#["))
        .collect();
    attributes.contains(&"#[test]")
        && !attributes
            .iter()
            .any(|line| line.starts_with("#[ignore") || line.starts_with("#[cfg"))
}

fn replay_suite(action: &str) -> (&'static str, &'static str) {
    match action {
        "acp" => (
            "recorded_acp_permission_turns_replay_through_seyal",
            include_str!("agent_matrix/replay_acp.rs"),
        ),
        "answer" => (
            "recorded_approval_choices_write_exact_pty_bytes",
            include_str!("agent_matrix/replay_answer.rs"),
        ),
        "resume" => (
            "recorded_native_resume_reopens_history_in_a_new_pane",
            include_str!("agent_matrix/replay_actions.rs"),
        ),
        "transcript" => (
            "recorded_provider_transcripts_are_read_through_the_bundled_profiles",
            include_str!("agent_matrix/replay_transcript.rs"),
        ),
        "handover" => (
            "recorded_idle_composers_take_the_handover_over_the_pty",
            include_str!("agent_matrix/replay_handover.rs"),
        ),
        "result" => (
            "recorded_idle_composers_take_the_handover_over_the_pty",
            include_str!("agent_matrix/replay_handover.rs"),
        ),
        "hooks" => (
            "recorded_hook_payloads_reach_agent_state_through_seyalctl",
            include_str!("agent_matrix/replay_hooks.rs"),
        ),
        "mcp" => (
            "recorded_mcp_listings_drive_registration_and_removal",
            include_str!("agent_matrix/replay_mcp.rs"),
        ),
        _ => panic!("no fixture replay for {action}"),
    }
}

// The replay tests consume their fixture paths from this registry. A filename or a function
// name alone cannot award a tick.
fn action_replays(test: &str) -> Vec<(String, &'static str)> {
    let file = match test {
        "recorded_acp_permission_turns_replay_through_seyal" => "acp-permission-turn.json",
        "recorded_native_resume_reopens_history_in_a_new_pane" => {
            return replay_actions::RESUMES
                .iter()
                .map(|(kind, screen, _, _, _)| ((*kind).to_owned(), *screen))
                .collect();
        }
        "recorded_approval_choices_write_exact_pty_bytes" => {
            return replay_answer::APPROVAL_SCREENS
                .iter()
                .map(|(kind, file, _)| ((*kind).to_owned(), *file))
                .collect();
        }
        "recorded_provider_transcripts_are_read_through_the_bundled_profiles" => {
            return replay_transcript::replay_paths();
        }
        "recorded_idle_composers_take_the_handover_over_the_pty" => {
            return replay_handover::replay_paths();
        }
        "recorded_hook_payloads_reach_agent_state_through_seyalctl" => {
            return replay_hooks::PAYLOADS
                .iter()
                .map(|&(kind, file)| (kind.to_owned(), file))
                .collect();
        }
        "recorded_mcp_listings_drive_registration_and_removal" => {
            return replay_mcp::LISTINGS
                .iter()
                .map(|&(kind, file, _)| (kind.to_owned(), file))
                .collect();
        }
        _ => panic!("unknown action replay test {test}"),
    };
    kinds()
        .into_iter()
        .filter(|kind| dir(kind).join(file).is_file())
        .map(|kind| (kind, file))
        .collect()
}

#[test]
fn the_matrix_in_the_docs_is_the_generated_one() {
    let text = matrix();
    println!("{text}");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agent-matrix.md");
    if std::env::var_os("SEYAL_WRITE_AGENT_MATRIX").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap_or_default(),
        text,
        "docs/agent-matrix.md is stale; see the head of this file"
    );
}

#[test]
fn native_turn_failures_supersede_old_reports_and_clear_on_next_work() {
    let runtime = Runtime::new();
    let socket = common::unique_socket("native-turn-failure");
    let (service, endpoint) = (runtime.clone(), socket.clone());
    std::thread::spawn(move || seyal_core::server::serve(service, &endpoint).unwrap());
    common::wait_ready(&socket);
    let call = |method, params| {
        runtime
            .call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e:?}"))
    };
    for (kind, old_report, failure_file, working) in [
        (
            "codex",
            Some("working"),
            "http-400-background-80.cells.json",
            "0.180.0-working.txt",
        ),
        (
            "gemini",
            Some("idle"),
            "http-400-background-80.cells.json",
            "working80.txt",
        ),
        (
            "gemini",
            None,
            "http-400-background-80.cells.json",
            "working80.txt",
        ),
        (
            "droid",
            None,
            "byok-error-80.cells.json",
            "byok-streaming-0-80.cells.json",
        ),
    ] {
        let files = common::unique_dir("native-turn-failure");
        let recorded = std::fs::read_to_string(dir(kind).join(failure_file)).unwrap();
        let cells: recorded_cells::RecordedCells = serde_json::from_str(&recorded).unwrap();
        let screen = styled_screen(&recorded);
        let mut failure = cells.ansi();
        if let Some(cursor) = screen.cursor {
            failure.push_str(&format!("\x1b[{};{}H\x1b[?25h", cursor.y + 1, cursor.x + 1));
        }
        std::fs::write(files.join("failure"), failure).unwrap();
        let mut work = std::fs::read_to_string(dir(kind).join(working)).unwrap();
        let mut height = screen.rows.len();
        if working.ends_with(".cells.json") {
            height = height.max(styled_screen(&work).rows.len());
            work = serde_json::from_str::<recorded_cells::RecordedCells>(&work)
                .unwrap()
                .ansi();
        }
        std::fs::write(files.join("working"), work).unwrap();
        let script = r#"
stty -echo
export SEYAL_SOCKET="$2"
printf 'fixture ready'
if [ -n "$3" ]; then "$1" agent report "$3" > report 2>&1; fi
for stage in failure working; do
    IFS= read -r turn || exit 1
    printf '\033[2J\033[H'
    cat "$stage"
done
exec sleep 20
"#;
        let started = call(
            "agent.start",
            json!({"kind":kind,"name":"native-fail","placement":"tab","cwd":files,"argv":["/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),socket,old_report.unwrap_or("")]}),
        );
        let session = &started["session"];
        call(
            "session.resize",
            json!({"session":session,"cols":cells.cols,"rows":height}),
        );
        let wait = |label: &str, check: &dyn Fn(&Value) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(6);
            loop {
                let view = call("agent.get", json!({"agent":"native-fail"}));
                if check(&view) {
                    return view;
                }
                assert!(
                    Instant::now() < deadline,
                    "{kind}/{old_report:?}/{label}: {view}"
                );
                std::thread::sleep(Duration::from_millis(25));
            }
        };
        wait("ready", &|view| {
            view["text"]
                .as_str()
                .is_some_and(|text| text.contains("fixture ready"))
        });
        if let Some(state) = old_report {
            wait("older report", &|view| {
                view["report"]["state"] == state && view["report"]["via"] == "pane"
            });
        }
        for (turn, state) in [("person's turn", "failed"), ("next turn", "working")] {
            call("session.send_text", json!({"session":session,"text":turn}));
            call("session.send_key", json!({"session":session,"key":"Enter"}));
            let view = wait(turn, &|view| view["lifecycle_state"] == state);
            assert!(view["submission"].is_null(), "{kind}: {view}");
        }
        call("agent.close", json!({"agent":"native-fail","confirm":true}));
        common::remove_own(files).unwrap();
    }
}
