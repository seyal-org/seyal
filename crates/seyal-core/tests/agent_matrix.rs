//! The agent support matrix, generated from evidence. Each built-in kind has
//! `tests/fixtures/agents/<kind>/cases.toml` (format: the README beside it). A state is supported
//! only when a file recorded from the real program replays to it through the code that reads live
//! agents; anything else needs a stated limit. Rewrite the docs table with
//! `SEYAL_WRITE_AGENT_MATRIX=1 scripts/test.sh --release --locked -p seyal-core --test agent_matrix`.
mod common;
#[allow(
    dead_code,
    reason = "the live approval replay uses the same cells with ANSI styles"
)]
#[path = "common/recorded_cells.rs"]
mod recorded_cells;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};
use seyal_core::{
    agents::{
        manifest::{GENERIC, HookWait, Loaded, Store},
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
    /// 1-based row and column: draw the screen in a pane with the cursor there and read it live.
    cursor: Option<[u16; 2]>,
    #[serde(rename = "answer")]
    _answer: Option<toml::Value>,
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
    /// `tested`, `partial`, `blocked` or `none`.
    status: String,
    /// For `tested`: a fixture in this folder, or `<test binary>::<test name>`.
    evidence: Option<String>,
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

fn read_pane(r: &Arc<Runtime>, name: &str, kind: &str, path: &Path, c: &Case) -> String {
    let [row, col] = c.cursor.unwrap();
    let call = |m: &str, p: Value| {
        r.call(m, p)
            .unwrap_or_else(|e| panic!("{m}: {}", e.message))
    };
    let script = format!(
        "if [ \"$2\" = failed ]; then stty -echo; printf 'fixture ready\n'; IFS= read -r prompt || exit 1; fi; printf '\\033[2J\\033[H'; cat \"$1\"; printf '\\033[{row};{col}H'; sleep 60"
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
        cursor: Some([3, 3]),
        _answer: None,
    };
    assert_eq!(read_pane(&r, "failure", "codex", &path, &case), "failed");
    common::remove_own(&scratch).unwrap();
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
            let got = match (&c.event, c.cursor) {
                (Some(event), _) => read_hook(&manifest, &kind, event, &text),
                (None, Some(_)) => read_pane(&r, &format!("{kind}-{i}"), &kind, &path, c),
                (None, None) => {
                    if c.file.ends_with(".cells.json") {
                        let cells: recorded_cells::RecordedCells = serde_json::from_str(&text)
                            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                        read_text(&manifest, &kind, &cells.text())
                    } else {
                        read_text(&manifest, &kind, &text)
                    }
                }
            };
            if got != c.state {
                wrong.push(format!("{kind} {}: wanted {}, read {got}", c.file, c.state));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// One table cell and, unless it is fully supported, the note under the table.
fn cell(status: &str) -> &'static str {
    match status {
        "tested" => "✔",
        "partial" => "◐",
        "blocked" | "none" => "✖",
        s => panic!("status {s}"),
    }
}

fn matrix() -> String {
    let mut out = String::from(
        "# Agent support matrix\n\n<!-- Generated by crates/seyal-core/tests/agent_matrix.rs. Do not edit. -->\n\n\
         ✔ tested with a recording of the real program or a named test. ◐ partial. ✖ not supported or not \
         verified. Every ◐ and ✖ has its reason below.\n",
    );
    let all: Vec<(String, Cases)> = kinds()
        .into_iter()
        .map(|k| {
            let c = load(&k).unwrap_or_else(|| panic!("{k} has no cases.toml"));
            (k, c)
        })
        .collect();
    let mut notes = String::new();
    for (title, columns) in [("States", &STATES[..]), ("Orchestration", &ACTIONS[..])] {
        out += &format!("\n## {title}\n\n| Kind | {} |\n", columns.join(" | "));
        out += &format!("|---|{}\n", "---|".repeat(columns.len()));
        for (kind, c) in &all {
            let mut row = format!("| {kind} |");
            for col in columns {
                let (status, reason) = if title == "States" {
                    match c.limits.get(*col) {
                        Some(l) => {
                            assert_ne!(l.status, "tested", "{kind} {col}: a limit is not support");
                            (l.status.as_str(), Some(l.reason.clone()))
                        }
                        None => {
                            assert!(
                                c.cases.iter().any(|x| x.state == *col),
                                "{kind}: `{col}` has neither a recorded case nor a limit"
                            );
                            ("tested", None)
                        }
                    }
                } else {
                    let a = (c.actions.get(*col))
                        .unwrap_or_else(|| panic!("{kind}: no [actions.{col}]"));
                    if a.status == "tested" {
                        let e = a.evidence.as_deref().unwrap_or("");
                        assert!(evidence_exists(kind, e), "{kind} {col}: no evidence `{e}`");
                    } else {
                        assert!(a.reason.is_some(), "{kind} {col}: needs a reason");
                    }
                    (a.status.as_str(), a.reason.clone())
                };
                row += &format!(" {} |", cell(status));
                if let Some(reason) = reason {
                    notes += &format!("- **{kind}, {col}** {}: {reason}\n", cell(status));
                }
            }
            out += &row;
            out.push('\n');
        }
    }
    out += "\n## Recorded with\n\n";
    for (kind, c) in &all {
        out += &format!("- {kind}: {}\n", c.recorded_with);
    }
    out + "\n## Limits\n\n" + &notes
}

fn evidence_exists(kind: &str, evidence: &str) -> bool {
    match evidence.split_once("::") {
        Some((binary, test)) => {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(format!("{binary}.rs"));
            std::fs::read_to_string(path).is_ok_and(|t| t.contains(&format!("fn {test}(")))
        }
        None => !evidence.is_empty() && dir(kind).join(evidence).is_file(),
    }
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
