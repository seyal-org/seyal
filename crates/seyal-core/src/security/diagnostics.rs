//! `diagnostics.bundle` (SEC-015): one redacted report for a bug.
//!
//! The inline reply is one control frame, and `app.diagnostics` wraps it with the client's own
//! detail, so it is held under [`DIAGNOSTICS_INLINE_BYTES`], a hard limit: settings rows only where
//! a value differs from this version's default (`settings.list` has the defaults), setting sources
//! only where they are not the default, bounded lists, nested lists and text; then rows are dropped
//! from the end of each list, what agents and clients control first and the user's own settings
//! last, and if that is not enough only a summary is returned. Every cut is
//! marked with a `<name>_truncated` count. The file form (`path` + `confirm:true`) is not
//! frame-limited: it keeps every row, source and list item. Both are scrubbed before anything is
//! cut, so a cut never leaves part of a secret behind.

use std::{path::Path, sync::Arc};

use serde_json::{Value, json};

use seyal_protocol::limits::{
    DIAGNOSTICS_INLINE_BYTES, DIAGNOSTICS_INLINE_CONNECTIONS as INLINE_CONNECTIONS,
    DIAGNOSTICS_INLINE_LIST as INLINE_LIST, DIAGNOSTICS_INLINE_NESTED as INLINE_NESTED,
    DIAGNOSTICS_INLINE_TEXT_CHARS as INLINE_TEXT_CHARS,
};

use crate::engine::api::Rgb;
use crate::platform::now_ms;
use crate::redact::scrub_json;
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

/// Room kept below the budget for the cut markers and the note added after measuring.
const MARKER_ROOM: usize = 512;
/// The lists of the inline report, in the order rows are dropped from them when it is still
/// too large: screen text an agent controls (evidence) and client rows go before the user's own
/// settings. Their text is shortened and their rows' own lists capped first.
const LISTS: &[&[&str]] = &[
    &["detections"],
    &["agents"],
    &["connections", "recent"],
    &["connections", "live"],
    &["resources", "sessions"],
    &["terminals"],
    &["hosts"],
    &["config_sources"],
    &["settings"],
];
const CUT_NOTE: &str =
    "the inline report is capped; give an absolute path and confirm:true for the full report";
/// Fields kept when even the emptied lists do not fit (all of fixed size).
const SUMMARY: &[&str] = &[
    "schema",
    "at_ms",
    "version",
    "protocol",
    "platform",
    "arch",
    "state_dir_set",
    "sessions",
    "settings_summary",
    "theme",
];

pub(super) fn bundle(rt: &Arc<Runtime>, p: &Value, resources: Option<Value>) -> CallResult {
    let path = p["path"].as_str();
    if path.is_some_and(|f| p["confirm"] != true || !Path::new(f).is_absolute()) {
        return Err(err(
            "confirm_required",
            "give an absolute path and confirm:true to write the bundle",
        ));
    }
    let doc = collect(rt, resources, path.is_some());
    let mut text = scrub_json(&doc, &rt.redactions());
    if let Some(h) = std::env::var_os("HOME")
        .and_then(|h| h.into_string().ok())
        .filter(|h| h.len() > 1)
    {
        text = text.replace(&h, "~");
    }
    match path {
        Some(path) => {
            // Inside an authorized root, a new file only: never over Seyal's own stores or any
            // existing file (HNC-05).
            use std::io::Write;
            let mut f = rt.open_write(Path::new(path), crate::roots::Create::New)?;
            f.write_all(text.as_bytes())
                .and_then(|()| f.sync_all())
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

/// The colours a new terminal would start with now, to hold each pane of `terminals` against.
/// A theme that cannot be read gives only its error code: the message can name a file.
fn theme(rt: &Runtime) -> Value {
    let mut out = json!({"system_dark": crate::system_theme::system_is_dark()});
    match rt.effective_choice(None) {
        Ok((theme, source)) => {
            out["source"] = json!(source);
            let hex = |Rgb(r, g, b): Rgb| format!("#{r:02x}{g:02x}{b:02x}");
            out["background"] = json!(theme.as_ref().map(|t| hex(t.background)));
            out["foreground"] = json!(theme.as_ref().map(|t| hex(t.foreground)));
        }
        Err(error) => out["error"] = json!(error.code),
    }
    out
}

/// Each terminal's colours, their recent changes and its selection state: never its text.
fn terminals(rt: &Runtime) -> Vec<Value> {
    let sessions: Vec<_> = rt
        .sessions
        .locked()
        .iter()
        .map(|(id, session)| (id.clone(), session.clone()))
        .collect();
    let origins: std::collections::HashMap<String, &'static str> = rt
        .st
        .meta
        .locked()
        .iter()
        .filter_map(|(id, meta)| Some((id.clone(), meta.origin?)))
        .collect();
    let mut rows: Vec<Value> = sessions
        .iter()
        .map(|(id, session)| {
            let mut row = session.diagnostic_state();
            row["session"] = json!(id);
            row["origin"] = json!(origins.get(id).copied().unwrap_or("started"));
            row
        })
        .collect();
    rows.sort_by(|a, b| a["session"].as_str().cmp(&b["session"].as_str()));
    rows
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
    // Where each setting came from (inline: only when it is not the default).
    let config: Vec<Value> = rows
        .iter()
        .filter_map(|s| s["key"].as_str())
        .filter_map(|k| {
            let o = rt.call("config.origin", json!({"key": k})).ok()?;
            (full || o["origin"]["from"] != "default")
                .then(|| json!({"key": k, "origin": o["origin"]}))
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
        "state_dir_set": rt.st.dir.is_some(), "health": health, "settings": settings, "settings_summary": summary, "hosts": hosts, "agents": agents, "theme": theme(rt), "terminals": terminals(rt), "sessions": rt.sessions.locked().len(),
        "agent_detection": "per-agent state shows its source (observed or reported); see agent.explain for the reasoning",
        "resources": resources, "redaction": "likely credentials and the configured patterns are removed; home directory paths are shortened"})
}

/// Holds the scrubbed inline report under [`DIAGNOSTICS_INLINE_BYTES`], marking every cut.
fn fit_inline(doc: &mut Value) {
    let mut cut = false;
    for (path, max, newest) in [
        (&["detections"][..], INLINE_LIST, false),
        (&["agents"], INLINE_LIST, false),
        (&["resources", "sessions"], INLINE_LIST, false),
        (&["terminals"], INLINE_LIST, false),
        (&["connections", "live"], INLINE_CONNECTIONS, true),
        (&["connections", "recent"], INLINE_CONNECTIONS, true),
    ] {
        cut |= cap(doc, path, max, newest);
    }
    let mut clipped = 0;
    for path in LISTS {
        if let Some(list) = list_mut(doc, path) {
            clipped += clip(list);
        }
    }
    if clipped > 0 {
        doc["text_values_truncated"] = json!(clipped);
        cut = true;
    }
    // Still too large (long values, many saved hosts, long evidence): drop rows from the end.
    let limit = DIAGNOSTICS_INLINE_BYTES - MARKER_ROOM;
    let mut size = doc.to_string().len();
    for path in LISTS {
        let mut dropped = 0;
        while size > limit {
            let Some(list) = list_mut(doc, path).and_then(Value::as_array_mut) else {
                break;
            };
            let Some(item) = list.pop() else {
                break;
            };
            size = size.saturating_sub(item.to_string().len() + usize::from(!list.is_empty()));
            dropped += 1;
        }
        if dropped > 0 {
            mark(doc, path, dropped);
            cut = true;
        }
    }
    if cut {
        doc["truncated_note"] = json!(CUT_NOTE);
    }
    if doc.to_string().len() > DIAGNOSTICS_INLINE_BYTES {
        let mut summary = json!({"summary_only": true, "truncated_note": CUT_NOTE});
        for key in SUMMARY {
            summary[*key] = doc[*key].take();
        }
        *doc = summary;
    }
}

/// The list at `path` (an object key path) in `doc`, if there is one.
fn list_mut<'a>(doc: &'a mut Value, path: &[&str]) -> Option<&'a mut Value> {
    path.iter().try_fold(doc, |v, k| v.get_mut(*k))
}

/// Adds `n` to the `<last key>_truncated` count beside the list at `path`.
fn mark(doc: &mut Value, path: &[&str], n: usize) {
    let Some((key, parent)) = path.split_last() else {
        return;
    };
    if let Some(Value::Object(o)) = list_mut(doc, parent) {
        let name = format!("{key}_truncated");
        let had = o.get(&name).and_then(Value::as_u64).unwrap_or(0) as usize;
        o.insert(name, json!(had + n));
    }
}

/// Keeps at most `max` items of the list at `path` (the newest, at the end, when `newest`) and
/// records how many were left out.
fn cap(doc: &mut Value, path: &[&str], max: usize, newest: bool) -> bool {
    let Some(list) = list_mut(doc, path).and_then(Value::as_array_mut) else {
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
    mark(doc, path, over);
    true
}

/// Shortens every string under `v` to [`INLINE_TEXT_CHARS`], ending it with `…`, and every list
/// inside an object to its last [`INLINE_NESTED`] items, marked beside it (evidence is in screen
/// order, so these are the newest lines, with the line a rule matched last); returns how many
/// strings were shortened.
fn clip(v: &mut Value) -> usize {
    match v {
        Value::String(s) if s.chars().count() > INLINE_TEXT_CHARS => {
            *s = s.chars().take(INLINE_TEXT_CHARS).chain(['…']).collect();
            1
        }
        Value::Array(a) => a.iter_mut().map(clip).sum(),
        Value::Object(o) => {
            let mut marks = Vec::new();
            let mut n = 0;
            for (k, x) in o.iter_mut() {
                if let Some(a) = x.as_array_mut()
                    && a.len() > INLINE_NESTED
                {
                    marks.push((format!("{k}_truncated"), a.len() - INLINE_NESTED));
                    a.drain(..a.len() - INLINE_NESTED);
                }
                n += clip(x);
            }
            for (k, c) in marks {
                o.insert(k, json!(c));
            }
            n
        }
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
        assert!(doc.to_string().len() <= DIAGNOSTICS_INLINE_BYTES);
        assert_eq!(doc["settings"][0]["key"], "k0");
        let kept = doc["settings"].as_array().unwrap().len();
        assert_eq!(doc["settings_truncated"], 2000 - kept);
    }

    #[test]
    fn long_evidence_is_capped_then_whole_rows_go_until_it_fits() {
        // Screen order, as a detection holds it: oldest first, the matched prompt last.
        let mut lines: Vec<String> = (0..39)
            .map(|i| format!("{i} {}", "\u{1}".repeat(300)))
            .collect();
        lines.push("PROMPT-LAST approve".into());
        let det = json!({"agent": "a", "detection": {"evidence": lines}});
        let mut doc =
            json!({"detections": vec![det; 32], "agents": vec![json!({"agent": "a"}); 32]});
        fit_inline(&mut doc);
        assert!(doc.to_string().len() <= DIAGNOSTICS_INLINE_BYTES);
        let first = &doc["detections"][0]["detection"];
        assert_eq!(first["evidence"].as_array().unwrap().len(), INLINE_NESTED);
        let ev = first["evidence"].as_array().unwrap();
        assert_eq!(ev[0].as_str().unwrap().split(' ').next(), Some("32"));
        assert_eq!(ev[INLINE_NESTED - 1], "PROMPT-LAST approve");
        assert_eq!(first["evidence_truncated"], 40 - INLINE_NESTED);
        let kept = doc["detections"].as_array().unwrap().len();
        assert!(kept > 0 && kept < 32, "{kept}");
        assert_eq!(doc["detections_truncated"], 32 - kept);
    }

    #[test]
    fn what_no_list_cut_can_fix_falls_back_to_a_summary() {
        let mut doc = json!({"schema": "seyal.diagnostics/1", "version": "1",
            "health": "h".repeat(2 * DIAGNOSTICS_INLINE_BYTES), "settings_summary": {"total": 1}});
        fit_inline(&mut doc);
        assert!(doc.to_string().len() <= DIAGNOSTICS_INLINE_BYTES);
        assert_eq!(doc["summary_only"], true);
        assert_eq!(doc["schema"], "seyal.diagnostics/1");
        assert_eq!(doc["settings_summary"]["total"], 1);
        assert!(doc["truncated_note"].is_string());
    }

    #[test]
    fn agent_rows_go_before_the_users_settings() {
        let row = |i| json!({"key": format!("k{i}"), "value": "v".repeat(150)});
        let det = json!({"agent": "a", "note": "n".repeat(150)});
        let mut doc = json!({"settings": (0..400).map(row).collect::<Vec<_>>(),
            "detections": vec![det; 32]});
        fit_inline(&mut doc);
        assert!(doc.to_string().len() <= DIAGNOSTICS_INLINE_BYTES);
        assert!(doc["detections"].as_array().unwrap().is_empty());
        assert_eq!(doc["detections_truncated"], 32);
        let kept = doc["settings"].as_array().unwrap().len();
        assert_eq!(doc["settings_truncated"], 400 - kept);
    }
}
