//! `diagnostics.bundle` (SEC-015): one redacted report for a bug.
//!
//! The inline reply is one control frame, and `app.diagnostics` wraps it with the client's own
//! detail, so it stays compact and capped: settings rows only where a value differs from this
//! version's default (`settings.list` has the defaults), setting sources only where they are not
//! the default, bounded lists and text, each cut marked with a `<name>_truncated` count. The file
//! form (`path` + `confirm:true`) is not frame-limited: it keeps every row and list item. Both are
//! scrubbed before anything is cut, so a cut never leaves part of a secret behind.

use std::{path::Path, sync::Arc};

use serde_json::{Value, json};

use crate::redact::scrub;
use crate::runtime::{CallResult, Runtime, err};
use crate::work::now_ms;

/// The inline report's size: the rest of the control frame is left for `app.diagnostics`'s GPU
/// windows and crash records and the reply envelope.
pub(crate) const INLINE_BUDGET: usize = 48 * 1024;
/// Room kept below the budget for the cut markers and the note added after measuring.
const MARKER_ROOM: usize = 512;
/// Agents, detections and resource sessions in the inline report.
const INLINE_LIST: usize = 32;
/// Live connections, and the newest finished ones, in the inline report.
const INLINE_CONNECTIONS: usize = 16;
/// A setting value or source text in the inline report, in characters.
const INLINE_TEXT_CHARS: usize = 160;
const CUT_NOTE: &str =
    "the inline report is capped; give an absolute path and confirm:true for the full report";

pub(super) fn bundle(rt: &Arc<Runtime>, p: &Value, resources: Option<Value>) -> CallResult {
    let path = p["path"].as_str();
    if path.is_some_and(|f| p["confirm"] != true || !Path::new(f).is_absolute()) {
        return Err(err(
            "confirm_required",
            "give an absolute path and confirm:true to write the bundle",
        ));
    }
    let doc = collect(rt, resources, path.is_some());
    let mut text = scrub(&doc.to_string(), &rt.redactions());
    if let Some(h) = std::env::var_os("HOME")
        .and_then(|h| h.into_string().ok())
        .filter(|h| h.len() > 1)
    {
        text = text.replace(&h, "~");
    }
    match path {
        Some(path) => {
            crate::private::write_durable(Path::new(path), text.as_bytes())
                .map_err(|e| err("io", e.to_string()))?;
            Ok(json!({"written": path, "bytes": text.len()}))
        }
        None => {
            let mut doc: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            fit_inline(&mut doc);
            Ok(doc)
        }
    }
}

fn collect(rt: &Arc<Runtime>, resources: Option<Value>, full: bool) -> Value {
    let health = rt.call("core.health", json!({})).unwrap_or(Value::Null);
    let rows = rt
        .call("settings.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let changed = rows.iter().filter(|r| r["changed"] == true).count();
    // Everything else in a row (description, type, default, link) is fixed for this version.
    let settings: Vec<Value> = rows
        .iter()
        .filter(|r| full || r["changed"] == true)
        .map(|r| json!({"key": r["key"], "value": r["value"], "source": r["source"]}))
        .collect();
    let mut summary = json!({"total": rows.len(), "changed": changed});
    if !full {
        summary["omitted"] = json!("rows at this version's default; settings.list shows them");
    }
    // Where each setting came from, when it is not the default.
    let config: Vec<Value> = rows
        .iter()
        .filter_map(|s| s["key"].as_str())
        .filter_map(|k| {
            let o = rt.call("config.origin", json!({"key": k})).ok()?;
            (o["origin"]["from"] != "default").then(|| json!({"key": k, "origin": o["origin"]}))
        })
        .collect();
    let hosts = rt.call("host.list", json!({})).ok().map(|v| {
        json!(
            v.as_array()
                .map(|a| a.iter().map(|h| h["name"].clone()).collect::<Vec<_>>())
        )
    });
    let agents: Vec<Value> = rt.call("agent.list", json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().map(|a| json!({"agent": a["agent"], "kind": a["kind"], "state": a["state"], "source": a["source"]})).collect();
    // Why each agent was classified as it was: rule, evidence (already redacted) and the
    // manifest it came from.
    let detections: Vec<Value> = agents
        .iter()
        .filter_map(|a| a["agent"].as_str())
        .filter_map(|n| rt.call("agent.explain", json!({"agent": n})).ok())
        .collect();
    json!({"schema": "seyal.diagnostics/1", "connections": rt.st.conns.view(), "detections": detections, "config_sources": config, "at_ms": now_ms(), "version": env!("CARGO_PKG_VERSION"), "protocol": crate::proto::VERSION, "platform": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "state_dir_set": rt.st.dir.is_some(), "health": health, "settings": settings, "settings_summary": summary, "hosts": hosts, "agents": agents, "sessions": rt.sessions.locked().len(),
        "agent_detection": "per-agent state shows its source (observed or reported); see agent.explain for the reasoning",
        "resources": resources, "redaction": "likely credentials and the configured patterns are removed; home directory paths are shortened"})
}

/// Caps the scrubbed inline report to [`INLINE_BUDGET`], marking every cut.
fn fit_inline(doc: &mut Value) {
    let mut cut = cap(doc, "detections", INLINE_LIST, false);
    cut |= cap(doc, "agents", INLINE_LIST, false);
    cut |= cap(&mut doc["resources"], "sessions", INLINE_LIST, false);
    cut |= cap(&mut doc["connections"], "live", INLINE_CONNECTIONS, true);
    cut |= cap(&mut doc["connections"], "recent", INLINE_CONNECTIONS, true);
    let clipped = clip(&mut doc["settings"]) + clip(&mut doc["config_sources"]);
    if clipped > 0 {
        doc["text_values_truncated"] = json!(clipped);
        cut = true;
    }
    // Still too large (many long values or saved hosts): drop rows from the end.
    let mut size = doc.to_string().len();
    for key in ["settings", "config_sources", "hosts"] {
        let mut dropped = 0;
        while size > INLINE_BUDGET - MARKER_ROOM {
            let Some(item) = doc[key].as_array_mut().and_then(Vec::pop) else {
                break;
            };
            size = size.saturating_sub(item.to_string().len() + 1);
            dropped += 1;
        }
        if dropped > 0 {
            doc[format!("{key}_truncated").as_str()] = json!(dropped);
            cut = true;
        }
    }
    if cut {
        doc["truncated_note"] = json!(CUT_NOTE);
    }
}

/// Keeps at most `max` items of `parent[key]` (the newest, at the end, when `newest`) and
/// records how many were left out.
fn cap(parent: &mut Value, key: &str, max: usize, newest: bool) -> bool {
    let Some(list) = parent.get_mut(key).and_then(Value::as_array_mut) else {
        return false;
    };
    let over = list.len().saturating_sub(max);
    if over == 0 {
        return false;
    }
    if newest {
        list.drain(..over);
    } else {
        list.truncate(max);
    }
    parent[format!("{key}_truncated").as_str()] = json!(over);
    true
}

/// Shortens every string under `v` to [`INLINE_TEXT_CHARS`], ending it with `…`; returns how
/// many were shortened.
fn clip(v: &mut Value) -> usize {
    match v {
        Value::String(s) if s.chars().count() > INLINE_TEXT_CHARS => {
            *s = s.chars().take(INLINE_TEXT_CHARS).chain(['…']).collect();
            1
        }
        Value::Array(a) => a.iter_mut().map(clip).sum(),
        Value::Object(o) => o.values_mut().map(clip).sum(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_mark_what_they_leave_out_and_keep_the_newest_connections() {
        let mut doc = json!({
            "agents": (0..40).collect::<Vec<_>>(),
            "detections": [1, 2],
            "connections": {"recent": (0..20).collect::<Vec<_>>()},
            "settings": [{"key": "a", "value": "x".repeat(200)}],
        });
        fit_inline(&mut doc);
        assert_eq!(doc["agents"].as_array().unwrap().len(), INLINE_LIST);
        assert_eq!(doc["agents_truncated"], 8);
        assert!(doc.get("detections_truncated").is_none());
        assert_eq!(doc["connections"]["recent"][0], 4);
        assert_eq!(doc["connections"]["recent_truncated"], 4);
        let v = doc["settings"][0]["value"].as_str().unwrap();
        assert_eq!(v.chars().count(), INLINE_TEXT_CHARS + 1);
        assert!(v.ends_with('…'));
        assert_eq!(doc["text_values_truncated"], 1);
        assert_eq!(doc["truncated_note"], CUT_NOTE);
    }

    #[test]
    fn rows_are_dropped_from_the_end_until_the_report_fits() {
        let rows: Vec<Value> = (0..2000)
            .map(|i| json!({"key": format!("k{i}"), "value": "v".repeat(100)}))
            .collect();
        let mut doc = json!({"settings": rows});
        fit_inline(&mut doc);
        assert!(doc.to_string().len() <= INLINE_BUDGET);
        assert_eq!(doc["settings"][0]["key"], "k0");
        let kept = doc["settings"].as_array().unwrap().len();
        assert_eq!(doc["settings_truncated"], 2000 - kept);
    }
}
