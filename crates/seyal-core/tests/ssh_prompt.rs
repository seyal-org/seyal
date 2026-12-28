//! Seyal reads no prompt of an `ssh` in a pane. While one asks for a password, a passphrase, an
//! answer about a host key or a one-time code, nothing Seyal says or keeps holds those words,
//! and the pane is treated as one that prints anything else. The screen itself and the history a
//! person turns on are theirs, and are not looked at here.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

/// Asks what `ssh` would, by the host's name, and waits for an answer that never comes.
const STUB: &str = r#"#!/bin/sh
case "$*" in
  *asks-password*) printf 'deploy@asks-password password: PROMPT-PW-7Q ' ;;
  *asks-passphrase*) printf "Enter passphrase for key '/k/PROMPT-PP-7Q': " ;;
  *asks-hostkey*) printf 'authenticity cannot be established. PROMPT-HK-7Q (yes/no/[fingerprint])? ' ;;
  *asks-code*) printf 'PROMPT-OTP-7Q Verification code: ' ;;
  *) printf 'PROMPT-NONE-7Q ready' ;;
esac
read answer
exec sleep 120
"#;

/// Each kind of question, and the words of it that must go nowhere.
const ASKS: [(&str, &str); 4] = [
    ("asks-password", "PROMPT-PW-7Q"),
    ("asks-passphrase", "PROMPT-PP-7Q"),
    ("asks-hostkey", "PROMPT-HK-7Q"),
    ("asks-code", "PROMPT-OTP-7Q"),
];

fn stub() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = common::root().join("prompting-ssh");
        std::fs::create_dir_all(&d).unwrap();
        let ssh = d.join("ssh");
        common::write_program(&ssh, STUB);
        common::use_ssh(&ssh);
        d
    })
}

fn ok(r: &Arc<Runtime>, method: &str, params: Value) -> Value {
    r.call(method, params)
        .unwrap_or_else(|e| panic!("{method}: {} {}", e.code, e.message))
}

/// Waits until the pane's screen shows `words`: the question is up.
fn shown(r: &Arc<Runtime>, session: &str, words: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let screen = ok(r, "session.read", json!({"session": session})).to_string();
        if screen.contains(words) {
            return;
        }
        assert!(Instant::now() < end, "{words} never shown: {screen}");
        thread::sleep(Duration::from_millis(30));
    }
}

fn row(r: &Arc<Runtime>, pane: &str) -> Value {
    let state = ok(r, "panel.state", json!({"processes": true}));
    let rows = state["rows"].as_array().expect("rows");
    rows.iter()
        .find(|row| row["pane"] == pane)
        .unwrap_or_else(|| panic!("{pane}: {state}"))
        .clone()
}

/// Every file under `dir`, the saved history apart.
fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_name() == "history" {
            continue;
        }
        if path.is_dir() {
            files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

#[test]
fn nothing_holds_the_words_of_a_prompt_or_reacts_to_them() {
    stub();
    let dir = common::root().join("prompts");
    std::fs::create_dir_all(&dir).unwrap();
    let r = Runtime::with_state(Some(dir.join("layout.json")));
    let anchor = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    // A pane of a typed `ssh` and one of a saved host, for each question and for none.
    let mut panes: Vec<(String, String, &str)> = Vec::new();
    for (host, words) in ASKS
        .iter()
        .copied()
        .chain([("asks-nothing", "PROMPT-NONE-7Q")])
    {
        let typed = ok(
            &r,
            "remote.open_typed",
            json!({"text": format!("ssh deploy@{host}.example"), "pane": anchor,
                "placement": "split"}),
        );
        let saved = ok(
            &r,
            "host.add",
            json!({"label": host, "host": format!("saved-{host}.example"), "user": "deploy",
                "managed_control": false}),
        )["host_id"]
            .clone();
        let opened = ok(
            &r,
            "remote.open_session",
            json!({"host_id": saved, "pane": anchor, "placement": "new_tab"}),
        );
        for made in [typed, opened] {
            let text = |key: &str| made[key].as_str().unwrap().to_owned();
            shown(&r, &text("session"), words);
            panes.push((text("pane"), text("session"), words));
        }
    }

    // Twice, with time between: what `panel.state` works out from a pane that stays.
    ok(&r, "panel.state", json!({"processes": true}));
    thread::sleep(Duration::from_secs(3));
    let neutral: Vec<Value> = panes
        .iter()
        .filter(|(.., words)| *words == "PROMPT-NONE-7Q")
        .map(|(pane, ..)| row(&r, pane))
        .collect();
    let mut said = String::new();
    for (at, (pane, _, words)) in panes.iter().enumerate() {
        let row = row(&r, pane);
        // Nothing has ended, so there is no card; and nothing took the words for a state.
        assert!(
            row.get("ended").is_none_or(Value::is_null),
            "{words}: {row}"
        );
        let like = &neutral[at % 2];
        for key in ["attention", "agent", "ended"] {
            assert_eq!(row[key], like[key], "{words} {key}");
        }
        said.push_str(&row.to_string());
    }
    for (method, params) in [
        (
            "events.poll",
            json!({"after": 0, "limit": 1000, "timeout_ms": 0}),
        ),
        ("panel.state", json!({"processes": true})),
        ("activity.remote_list", json!({})),
        ("host.typed_list", json!({})),
        ("host.list", json!({})),
        ("attention.list", json!({})),
        ("inbox.list", json!({})),
        ("layout.get", json!({})),
    ] {
        let reply = ok(&r, method, params).to_string();
        said.push_str(&reply);
    }
    for (_, words) in ASKS {
        assert!(!said.contains(words), "{words} is said: {said}");
    }
    let mut kept = Vec::new();
    files(&dir, &mut kept);
    assert!(!kept.is_empty());
    for path in kept {
        let bytes = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        for (_, words) in ASKS {
            assert!(!text.contains(words), "{words} in {}", path.display());
        }
    }
}
