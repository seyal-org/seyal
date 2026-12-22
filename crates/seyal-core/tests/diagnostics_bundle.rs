//! SEC-015 (#539): the inline diagnostics report fits one reply in the worst case, with every cut
//! marked; the file form keeps the full detail. Both are scrubbed before anything is cut.
mod common;

use std::{sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

/// The inline report's budget (`security::diagnostics::INLINE_BUDGET`).
const INLINE_BUDGET: usize = 48 * 1024;
const SECRET: &str = "SECRET-diag-lit";
const AGENTS: usize = 40;

/// Gives every setting that accepts one a value other than its default: text at the full size
/// in characters that each take six bytes in JSON, with a secret where an inline cut falls.
/// Returns how many settings changed.
fn change_every_setting(rt: &Arc<Runtime>) -> usize {
    let mut heavy = "\u{1}".repeat(150) + SECRET;
    heavy += &"\u{1}".repeat(1024 - heavy.len());
    let rows = rt.call("settings.list", json!({})).unwrap();
    let mut changed = 0;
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
    let sock = common::unique_socket("diag");
    let s = sock.clone();
    let srv = rt.clone();
    thread::spawn(move || server::serve_with(srv, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let mut admin = Client::connect(&sock).unwrap();
    // Wait until every agent has a detection; the deadline is only the failure bound.
    let end = std::time::Instant::now() + Duration::from_secs(30);
    let b = loop {
        let b = admin.call("diagnostics.bundle", json!({})).unwrap();
        if b["detections_truncated"] == AGENTS - 32 || std::time::Instant::now() > end {
            break b;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let text = b.to_string();
    assert!(text.len() <= INLINE_BUDGET, "{} bytes", text.len());
    assert_eq!(b["detections"].as_array().unwrap().len(), 32);
    assert_eq!(b["detections_truncated"], AGENTS - 32);
    assert_eq!(b["agents_truncated"], AGENTS - 32);
    assert!(
        b["truncated_note"]
            .as_str()
            .unwrap()
            .contains("confirm:true")
    );
    assert!(b["text_values_truncated"].as_u64().unwrap() > 0, "{text}");
    assert_eq!(b["settings_summary"]["changed"], changed);
    // Long values push it past the budget: rows are dropped from the end, and counted.
    let kept = b["settings"].as_array().unwrap().len();
    let dropped = b["settings_truncated"].as_u64().unwrap() as usize;
    assert!(
        dropped > 0 && kept + dropped == changed,
        "{kept} + {dropped}"
    );
    for row in b["settings"].as_array().unwrap() {
        assert!(row.get("description").is_none(), "{row}");
        if let Some(v) = row["value"].as_str() {
            assert!(v.chars().count() <= 161, "{row}");
        }
    }
    assert!(
        !text.contains("SECRET-d"),
        "no part of a secret survives a cut"
    );
    // The file form is not a frame: every row, source and detection, still scrubbed.
    let path = common::unique_dir("diag-file").join("report.json");
    let w = admin
        .call(
            "diagnostics.bundle",
            json!({"path": path.to_str().unwrap(), "confirm": true}),
        )
        .unwrap();
    let full_text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(w["bytes"], full_text.len());
    let full: Value = serde_json::from_str(&full_text).unwrap();
    assert_eq!(
        full["settings"].as_array().unwrap().len(),
        full["settings_summary"]["total"].as_u64().unwrap() as usize
    );
    assert_eq!(full["config_sources"].as_array().unwrap().len(), changed);
    assert_eq!(full["detections"].as_array().unwrap().len(), AGENTS);
    assert!(full.get("truncated_note").is_none());
    assert!(full_text.len() > INLINE_BUDGET, "{} bytes", full_text.len());
    assert!(!full_text.contains(SECRET));
    rt.shutdown(Duration::from_secs(5));
}
