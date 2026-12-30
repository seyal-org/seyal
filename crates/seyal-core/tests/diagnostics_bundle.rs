//! SEC-015 (#539): the inline diagnostics report fits one reply in the worst case, with every cut
//! marked; the file form keeps the full detail. Both are scrubbed before anything is cut.
mod common;

use std::{sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};
use seyal_protocol::limits::{
    DIAGNOSTICS_INLINE_BYTES as INLINE_BUDGET, DIAGNOSTICS_INLINE_LIST as INLINE_LIST,
    DIAGNOSTICS_INLINE_NESTED as INLINE_NESTED, DIAGNOSTICS_INLINE_TEXT_CHARS as INLINE_TEXT_CHARS,
};
const SECRET: &str = "SECRET-diag-lit";
const AGENTS: usize = 40;

/// Gives every setting that accepts one a value other than its default: text at the full size
/// in characters that each take six bytes in JSON, with a secret where an inline cut falls.
/// Returns how many settings changed.
fn change_every_setting(rt: &Arc<Runtime>) -> usize {
    let mut heavy = "\u{1}".repeat(150) + SECRET;
    heavy += &"\u{1}".repeat(1024 - heavy.len());
    let rows = rt.call("settings.list", json!({})).unwrap();
    // A value a device policy sets counts as changed and refuses this change.
    let held = |r: &&Value| r["changed"] == true;
    let mut changed = rows.as_array().unwrap().iter().filter(held).count();
    for r in rows.as_array().unwrap() {
        let (t, d) = (&r["type"], &r["default"]);
        let candidates: Vec<Value> = if t == "bool" {
            vec![json!(!d.as_bool().unwrap())]
        } else if let Some([a, b]) = t["int"].as_array().map(Vec::as_slice) {
            vec![if d == b { a.clone() } else { b.clone() }]
        } else if let Some(c) = t["choice"].as_array() {
            c.iter().filter(|v| *v != d).take(1).cloned().collect()
        } else {
            vec![
                json!(heavy),
                json!("#123456"),
                json!("#111111,#222222,#333333,#444444"),
                json!("x"),
            ]
        };
        // A consent setting refuses a change without a person: it stays at its default.
        if candidates.into_iter().any(|v| {
            rt.call("settings.set", json!({"key": r["key"], "value": v}))
                .is_ok()
        }) {
            changed += 1;
        }
    }
    changed
}

fn serve(rt: &Arc<Runtime>) -> Client {
    let sock = common::unique_socket("diag");
    let (s, srv) = (sock.clone(), rt.clone());
    thread::spawn(move || server::serve_with(srv, &s, &[]).unwrap());
    common::wait_ready(&sock);
    Client::connect(&sock).unwrap()
}

/// The inline report over the socket, once `ready` holds; the deadline is only the failure bound.
fn poll(c: &mut Client, ready: impl Fn(&Value) -> bool) -> Value {
    let end = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let b = c.call("diagnostics.bundle", json!({})).unwrap();
        if ready(&b) || std::time::Instant::now() > end {
            break b;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_worst_case_inline_report_fits_one_reply_and_the_file_keeps_everything() {
    let rt = Runtime::new();
    rt.call("privacy.config", json!({"redact": [SECRET]}))
        .unwrap();
    let changed = change_every_setting(&rt);
    for i in 0..AGENTS {
        rt.call(
            "agent.start",
            json!({"name": format!("diag{i}"), "kind": "fake", "argv": ["sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    }
    // Wait until every agent has a detection; the deadline is only the failure bound.
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while (0..AGENTS).any(|i| {
        rt.call("agent.explain", json!({"agent": format!("diag{i}")}))
            .is_err()
    }) {
        assert!(
            std::time::Instant::now() < end,
            "the agents were never detected"
        );
        thread::sleep(Duration::from_millis(50));
    }
    let mut admin = serve(&rt);
    let b = admin.call("diagnostics.bundle", json!({})).unwrap();
    let text = b.to_string();
    assert!(text.len() <= INLINE_BUDGET, "{} bytes", text.len());
    let count = |k: &str| {
        b[k].as_array().unwrap().len() + b[format!("{k}_truncated")].as_u64().unwrap() as usize
    };
    assert_eq!(count("detections"), AGENTS);
    assert_eq!(count("agents"), AGENTS);
    assert!(
        b["truncated_note"]
            .as_str()
            .unwrap()
            .contains("confirm:true")
    );
    assert!(b["text_values_truncated"].as_u64().unwrap() > 0, "{text}");
    assert_eq!(b["settings_summary"]["changed"], changed);
    // Long values push it past the budget: rows are dropped from the end, and counted, agent
    // rows before the user's own settings, which go only once every agent row has gone.
    assert!(count("detections") - b["detections"].as_array().unwrap().len() > AGENTS - INLINE_LIST);
    let kept = b["settings"].as_array().unwrap().len();
    let dropped = b["settings_truncated"].as_u64().unwrap_or(0) as usize;
    assert_eq!(kept + dropped, changed);
    if dropped > 0 {
        assert!(b["detections"].as_array().unwrap().is_empty());
    }
    for row in b["settings"].as_array().unwrap() {
        assert!(row.get("description").is_none(), "{row}");
        if let Some(v) = row["value"].as_str() {
            assert!(v.chars().count() <= INLINE_TEXT_CHARS + 1, "{row}");
        }
    }
    assert!(
        !text.contains("SECRET-d"),
        "no part of a secret survives a cut"
    );
    // The file form is not a frame: every row, source and detection, still scrubbed.
    let dir = common::unique_dir("diag-file");
    let path = dir.join("report.json");
    // HNC-05: the file must be new and inside the authorized roots.
    let outside = admin
        .call(
            "diagnostics.bundle",
            json!({"path": path.to_str().unwrap(), "confirm": true}),
        )
        .unwrap_err();
    assert!(format!("{outside:?}").contains("denied"), "{outside:?}");
    admin
        .call("files.roots", json!({"set": [dir.to_str().unwrap()]}))
        .unwrap();
    let w = admin
        .call(
            "diagnostics.bundle",
            json!({"path": path.to_str().unwrap(), "confirm": true}),
        )
        .unwrap();
    let full_text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(w["bytes"], full_text.len());
    let again = admin
        .call(
            "diagnostics.bundle",
            json!({"path": path.to_str().unwrap(), "confirm": true}),
        )
        .unwrap_err();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        full_text,
        "an existing file is never replaced ({again:?})"
    );
    let full: Value = serde_json::from_str(&full_text).unwrap();
    assert_eq!(
        full["settings"].as_array().unwrap().len(),
        full["settings_summary"]["total"].as_u64().unwrap() as usize
    );
    // Every setting's source, the default ones too.
    assert_eq!(
        full["config_sources"].as_array().unwrap().len(),
        full["settings"].as_array().unwrap().len()
    );
    let from = |k: &str| {
        full["config_sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["origin"]["from"] == k)
            .count()
    };
    assert_eq!(from("settings"), changed);
    assert_eq!(
        from("default"),
        full["settings"].as_array().unwrap().len() - changed
    );
    assert_eq!(full["detections"].as_array().unwrap().len(), AGENTS);
    assert!(full.get("truncated_note").is_none());
    assert!(full_text.len() > INLINE_BUDGET, "{} bytes", full_text.len());
    assert!(!full_text.contains(SECRET));
    rt.shutdown(Duration::from_secs(5));
}

/// Agents whose screens repeat a word a detection rule matches carry long evidence: the inline
/// report still stays within its budget (on 8225d00de it was refused as too large).
#[test]
fn evidence_heavy_detections_stay_within_the_budget() {
    let rt = Runtime::new();
    // The generic rule matches `approve?`, not the bare word (#374).
    let line = format!("approve? {}", "€x".repeat(70));
    let script = format!("for i in $(seq 40); do echo \"$i {line}\"; done; sleep 30");
    for i in 0..AGENTS {
        rt.call(
            "agent.start",
            json!({"name": format!("ev{i}"), "kind": "fake", "argv": ["sh", "-c", script]}),
        )
        .unwrap();
    }
    let mut admin = serve(&rt);
    let heavy = |b: &Value| {
        b["detections"].as_array().is_some_and(|d| {
            d.iter()
                .filter(|x| x["detection"]["evidence_truncated"].as_u64().is_some())
                .count()
                > 1
        }) && b["detections_truncated"].as_u64().is_some()
    };
    let b = poll(&mut admin, heavy);
    let text = b.to_string();
    assert!(heavy(&b), "the agents' evidence never filled up: {text}");
    assert!(text.len() <= INLINE_BUDGET, "{} bytes", text.len());
    for d in b["detections"].as_array().unwrap() {
        let ev = d["detection"]["evidence"].as_array().unwrap();
        assert!(ev.len() <= INLINE_NESTED, "{d}");
        // Evidence is in screen order: the newest lines are kept, the last one printed last.
        assert!(
            ev.last().unwrap().as_str().unwrap().starts_with("40 "),
            "{d}"
        );
    }
    assert!(b["truncated_note"].is_string());
    rt.shutdown(Duration::from_secs(5));
}

/// #667: a pane in the wrong colours can be compared with a healthy one from the report alone,
/// and the report holds nothing the panes show or run.
#[test]
fn the_report_compares_each_terminals_colours_without_its_text() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "term.theme", "value": "porcelain"}),
    )
    .unwrap();
    let start = |script: &str| {
        rt.call(
            "session.create",
            json!({"argv": ["sh", "-c", script, "ARG-MARKER"]}),
        )
        .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let healthy = start("echo TEXT-MARKER; exec sleep 30");
    let own = start("printf '\\033]11;#010203\\007TEXT-MARKER'; exec sleep 30");
    let lost = start("echo TEXT-MARKER; exec sleep 30");
    for s in [&healthy, &own, &lost] {
        let shown = rt
            .call(
                "session.wait",
                json!({"session": s, "contains": "TEXT-MARKER", "timeout_ms": 30000}),
            )
            .unwrap();
        assert_eq!(shown["matched"], true);
    }
    rt.call("session.theme", json!({"session": lost, "theme": null}))
        .unwrap();
    let mut admin = serve(&rt);
    let row = |b: &Value, s: &str| {
        b["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["session"] == s)
            .unwrap()
            .clone()
    };
    let b = poll(&mut admin, |b| {
        row(b, &lost)["drawn_background"] == "#000000"
    });
    let theme = &b["theme"]["background"];
    assert_eq!(b["theme"]["source"], "setting");
    assert_eq!(&row(&b, &healthy)["drawn_background"], theme);
    assert_eq!(row(&b, &healthy)["program_set_background"], false);
    assert_eq!(row(&b, &own)["drawn_background"], "#010203");
    assert_eq!(&row(&b, &own)["theme_background"], theme);
    assert_eq!(row(&b, &own)["program_set_background"], true);
    assert_eq!(row(&b, &own)["color_changes"][1]["cause"], "program");
    // The pane that lost its theme says so, and when.
    assert_eq!(row(&b, &lost)["drawn_background"], "#000000");
    assert_eq!(row(&b, &lost)["theme_background"], Value::Null);
    assert_eq!(row(&b, &lost)["program_set_background"], false);
    let changes = row(&b, &lost)["color_changes"].clone();
    assert_eq!(changes[0]["cause"], "start");
    assert_eq!(changes[1]["cause"], "client");
    assert!(changes[1]["at_ms"].as_u64() >= changes[0]["at_ms"].as_u64());
    let terminals = b["terminals"].to_string();
    assert!(!terminals.contains("MARKER"), "{terminals}");
}
