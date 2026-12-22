//! `diagnostics.bundle`: one redacted document with the connection history, why each agent was
//! classified, where each setting came from and the host's state.
//!
//! Several sections grow with the registry or the history (settings, their origins, agents,
//! connections), so the inline reply is bounded explicitly instead of hoping it fits a frame:
//! - each section has a byte budget; rows are kept in list order (settings in registry order,
//!   agents alphabetical, connections oldest first), not by relevance; a row that does not fit is
//!   left out and counted, and later smaller rows still get their turn;
//! - the reply is read under the metadata frame class, and the text that is actually sent (after
//!   redaction, which can lengthen it) is checked against that limit: trailing rows are dropped
//!   until it fits;
//! - `truncation` says, per section, how many rows were kept of how many, and whether any were cut.
//!
//! A bundle written to a file (`path` + `confirm`) has no frame to fit and keeps every section.

use std::sync::Arc;

use serde_json::{Value, json};

use super::secure::dispatch;
use crate::redact::scrub;
use crate::runtime::{CallResult, Runtime, err};
use crate::work::now_ms;

/// Byte budgets of the sections of the inline reply. Their sum is checked against the metadata
/// frame (see the unit test), and the final text is checked again after redaction.
#[derive(Clone, Copy)]
pub(super) struct Budgets {
    pub settings: usize,
    pub origins: usize,
    pub detections: usize,
    pub conns: usize,
    pub small: usize,
    /// The most the final text may be: what a frame can carry, minus the reply envelope.
    pub total: usize,
}

impl Budgets {
    const INLINE: Budgets = Budgets {
        settings: 96 * 1024,
        origins: 48 * 1024,
        detections: 64 * 1024,
        conns: 24 * 1024,
        small: 24 * 1024,
        total: seyal_protocol::limits::METADATA_FRAME_BYTES - 16 * 1024,
    };
    /// Written to a file: nothing is cut.
    const FILE: Budgets = Budgets {
        settings: usize::MAX,
        origins: usize::MAX,
        detections: usize::MAX,
        conns: usize::MAX,
        small: usize::MAX,
        total: usize::MAX,
    };
    /// The sum of every section budget.
    #[cfg(test)]
    fn sections(&self) -> usize {
        self.settings + self.origins + self.detections + 2 * self.conns + 4 * self.small
    }
}

/// A limit for the report: null when none applied.
fn limit_json(n: usize) -> Value {
    if n == usize::MAX {
        Value::Null
    } else {
        json!(n)
    }
}

/// What each bounded section kept: `kept` of `total` rows, `truncated` when any were left out.
#[derive(Default)]
struct Sections(serde_json::Map<String, Value>);

impl Sections {
    /// The rows of `rows` that fit in `budget` bytes of JSON, in order; one that does not fit is
    /// skipped and counted as cut.
    fn rows(&mut self, name: &str, rows: Option<Vec<Value>>, budget: usize) -> Vec<Value> {
        let rows = rows.unwrap_or_default();
        let total = rows.len();
        let mut used = 0usize;
        let kept: Vec<Value> = rows
            .into_iter()
            .filter(|r| {
                let n = r.to_string().len() + 1;
                let fits = used.saturating_add(n) <= budget;
                if fits {
                    used += n;
                }
                fits
            })
            .collect();
        self.0.insert(
            name.into(),
            json!({"kept": kept.len(), "total": total, "truncated": kept.len() < total,
                "budget_bytes": limit_json(budget)}),
        );
        kept
    }

    fn report(&self, limit: usize) -> Value {
        json!({"truncated": self.0.values().any(|v| v["truncated"] == true), "sections": self.0,
            "limit_bytes": limit_json(limit)})
    }
}

/// The inline sections that can be shortened, as paths into the document and their report names.
const CUTTABLE: &[(&[&str], &str)] = &[
    (&["settings"], "settings"),
    (&["config_sources"], "config_sources"),
    (&["detections"], "detections"),
    (&["agents"], "agents"),
    (&["hosts"], "hosts"),
    (&["connections", "live"], "connections.live"),
    (&["connections", "recent"], "connections.recent"),
    (&["resources", "sessions"], "resources.sessions"),
];

/// Drops the second half of every cuttable section, and says so in the report.
fn halve(doc: &mut Value) {
    for (path, name) in CUTTABLE {
        let mut node = Some(&mut *doc);
        for k in *path {
            node = node.and_then(|n| n.get_mut(*k));
        }
        let Some(rows) = node.and_then(Value::as_array_mut) else {
            continue;
        };
        let keep = rows.len() / 2;
        if keep == rows.len() {
            continue;
        }
        rows.truncate(keep);
        let entry = &mut doc["truncation"]["sections"][*name];
        entry["kept"] = json!(keep);
        entry["truncated"] = json!(true);
        doc["truncation"]["truncated"] = json!(true);
    }
}

fn is_empty(doc: &Value) -> bool {
    CUTTABLE.iter().all(|(path, _)| {
        let mut node = Some(doc);
        for k in *path {
            node = node.and_then(|n| n.get(*k));
        }
        node.and_then(Value::as_array).is_none_or(|a| a.is_empty())
    })
}

/// The budgets of a request: the inline ones for a reply, none for a file.
fn budgets_for(to_file: bool, inline: Budgets) -> Budgets {
    if to_file { Budgets::FILE } else { inline }
}

pub(super) fn bundle(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let to_file = p["path"].is_string();
    if to_file
        && (p["confirm"] != true
            || !std::path::Path::new(p["path"].as_str().unwrap_or("")).is_absolute())
    {
        return Err(err(
            "confirm_required",
            "give an absolute path and confirm:true to write the bundle",
        ));
    }
    let (text, doc) = build(rt, &budgets_for(to_file, Budgets::INLINE))?;
    match p["path"].as_str() {
        Some(path) => {
            crate::private::write_durable(std::path::Path::new(path), text.as_bytes())
                .map_err(|e| err("io", e.to_string()))?;
            Ok(json!({"written": path, "bytes": text.len()}))
        }
        None => Ok(doc),
    }
}

/// The redacted bundle text and its parsed document, within `budgets`.
pub(super) fn build(
    rt: &Arc<Runtime>,
    budgets: &Budgets,
) -> Result<(String, Value), crate::runtime::ErrorBody> {
    let literals = rt.redactions();
    let health = rt.call("core.health", json!({})).unwrap_or(Value::Null);
    let mut settings = rt.call("settings.list", json!({})).unwrap_or(Value::Null);
    // The schema text (`allowed`, `example`) is in settings.list, not in the bundle.
    if let Some(rows) = settings.as_array_mut() {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            row.remove("allowed");
            row.remove("example");
        }
    }
    let mut cut = Sections::default();
    let settings = cut.rows("settings", settings.as_array().cloned(), budgets.settings);
    let hosts = rt.call("host.list", json!({})).ok().map(|v| {
        cut.rows(
            "hosts",
            v.as_array()
                .map(|a| a.iter().map(|h| h["name"].clone()).collect()),
            budgets.small,
        )
    });
    let agents: Vec<Value> = rt
        .call("agent.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|a| json!({"agent": a["agent"], "kind": a["kind"], "state": a["state"], "source": a["source"]}))
        .collect();
    // Why each agent was classified as it was (rule, evidence already redacted, the manifest it
    // came from) and where each setting came from: gathered only for what the bundle keeps.
    let agents = cut.rows("agents", Some(agents), budgets.small);
    let detections: Vec<Value> = agents
        .iter()
        .filter_map(|a| a["agent"].as_str())
        .filter_map(|n| rt.call("agent.explain", json!({"agent": n})).ok())
        .collect();
    let detections = cut.rows("detections", Some(detections), budgets.detections);
    let config: Vec<Value> = settings
        .iter()
        .filter_map(|s| s["key"].as_str())
        .filter_map(|k| {
            rt.call("config.origin", json!({"key": k}))
                .ok()
                .map(|o| json!({"key": k, "origin": o}))
        })
        .collect();
    let config = cut.rows("config_sources", Some(config), budgets.origins);
    let mut conns = rt.st.conns.view();
    for k in ["live", "recent"] {
        if let Some(rows) = conns[k].as_array().cloned() {
            conns[k] = json!(cut.rows(&format!("connections.{k}"), Some(rows), budgets.conns));
        }
    }
    let resources = dispatch(rt, "resource.sessions", json!({}))
        .ok()
        .map(|mut v| {
            if let Some(rows) = v["sessions"].as_array().cloned() {
                v["sessions"] = json!(cut.rows("resources.sessions", Some(rows), budgets.small));
            }
            v
        });
    let mut doc = json!({"schema": "seyal.diagnostics/1", "connections": conns, "detections": detections, "config_sources": config, "at_ms": now_ms(), "version": env!("CARGO_PKG_VERSION"), "protocol": crate::proto::VERSION, "platform": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "state_dir_set": rt.st.dir.is_some(), "health": health, "settings": settings, "hosts": hosts, "agents": agents, "sessions": rt.sessions.locked().len(),
        "agent_detection": "per-agent state shows its source (observed or reported); see agent.explain for the reasoning",
        "resources": resources, "truncation": cut.report(budgets.total), "redaction": "likely credentials and the configured patterns are removed; home directory paths are shortened"});
    // Redaction can lengthen the text (a short pattern becomes `[redacted]`), so the limit is
    // checked on what is actually sent, and rows are dropped until it fits.
    loop {
        let mut text = scrub(&doc.to_string(), &literals);
        if let Some(h) = std::env::var_os("HOME")
            .and_then(|h| h.into_string().ok())
            .filter(|h| h.len() > 1)
        {
            text = text.replace(&h, "~");
        }
        if text.len() <= budgets.total {
            let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            return Ok((text, parsed));
        }
        if is_empty(&doc) {
            return Err(err(
                "too_large",
                format!(
                    "the bundle is {} bytes with every list section empty, over its {} byte limit: the fixed fields (health, version, platform) are too large",
                    text.len(),
                    budgets.total
                ),
            ));
        }
        halve(&mut doc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_section_keeps_what_fits_in_order_skips_an_oversize_row_and_says_it_was_cut() {
        let mut cut = Sections::default();
        let mut rows: Vec<Value> = (0..20_000)
            .map(|i| json!({"key": format!("setting.{i}"), "description": "x".repeat(200)}))
            .collect();
        rows.insert(1, json!({"huge": "y".repeat(200_000)}));
        let kept = cut.rows("settings", Some(rows.clone()), Budgets::INLINE.settings);
        assert!(kept.len() < rows.len() && kept.len() > 100);
        assert_eq!(kept[0], rows[0], "list order, first rows first");
        assert_eq!(
            kept[1], rows[2],
            "the oversize row is skipped, the next one is kept"
        );
        let bytes: usize = kept.iter().map(|r| r.to_string().len() + 1).sum();
        assert!(bytes <= Budgets::INLINE.settings, "{bytes}");
        cut.rows(
            "hosts",
            Some(vec![json!("a"), json!("b")]),
            Budgets::INLINE.small,
        );
        let report = cut.report(Budgets::INLINE.total);
        assert_eq!(report["truncated"], true);
        assert_eq!(report["sections"]["settings"]["total"], 20_001);
        assert_eq!(report["sections"]["settings"]["truncated"], true);
        assert_eq!(report["sections"]["hosts"]["truncated"], false);
        assert_eq!(report["sections"]["hosts"]["kept"], 2);
    }

    #[test]
    fn the_section_budgets_leave_the_whole_bundle_inside_the_metadata_frame() {
        let b = Budgets::INLINE;
        assert!(
            b.sections() + 64 * 1024 <= b.total,
            "{} + fixed fields must fit {}",
            b.sections(),
            b.total
        );
        assert!(b.total < seyal_protocol::limits::METADATA_FRAME_BYTES);
    }

    #[test]
    fn the_agents_section_is_cut_and_counted_when_there_are_more_agents_than_its_budget() {
        let rt = Runtime::new();
        for i in 0..6 {
            rt.call(
                "agent.start",
                json!({"name": format!("fake{i}"), "kind": "standin", "argv": ["/bin/sh","-c","sleep 30"], "placement": "tab"}),
            )
            .unwrap();
        }
        let small = Budgets {
            small: 300,
            ..Budgets::INLINE
        };
        let (_, doc) = build(&rt, &small).unwrap();
        let agents = &doc["truncation"]["sections"]["agents"];
        assert_eq!(agents["total"], 6, "{agents}");
        assert!(agents["kept"].as_u64().unwrap() < 6, "{agents}");
        assert_eq!(agents["truncated"], true);
        assert_eq!(doc["truncation"]["truncated"], true);
        assert_eq!(
            doc["agents"].as_array().unwrap().len() as u64,
            agents["kept"].as_u64().unwrap()
        );
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn redaction_that_lengthens_the_text_still_leaves_it_inside_the_limit() {
        let rt = Runtime::new();
        // Every setting key and most descriptions contain this; each hit becomes `[redacted]`.
        rt.call("privacy.config", json!({"redact": ["term"]}))
            .unwrap();
        let roomy = build(&rt, &Budgets::INLINE).unwrap().0.len();
        let tight = Budgets {
            total: roomy / 2,
            ..Budgets::INLINE
        };
        let (text, doc) = build(&rt, &tight).unwrap();
        assert!(
            text.len() <= tight.total,
            "{} > {}",
            text.len(),
            tight.total
        );
        assert_eq!(
            doc["truncation"]["truncated"], true,
            "rows were dropped, and it says so"
        );
        let kept = doc["truncation"]["sections"]["settings"]["kept"]
            .as_u64()
            .unwrap();
        assert_eq!(doc["settings"].as_array().unwrap().len() as u64, kept);
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_file_keeps_every_row_even_when_the_inline_budgets_are_tiny() {
        let tiny = Budgets {
            settings: 100,
            origins: 100,
            detections: 100,
            conns: 100,
            small: 100,
            total: usize::MAX,
        };
        let rt = Runtime::new();
        let inline = build(&rt, &budgets_for(false, tiny)).unwrap().1;
        assert_eq!(
            inline["truncation"]["sections"]["settings"]["truncated"],
            true
        );
        let file = build(&rt, &budgets_for(true, tiny)).unwrap().1;
        let s = &file["truncation"]["sections"]["settings"];
        assert_eq!(s["kept"], s["total"], "{s}");
        assert_eq!(file["truncation"]["truncated"], false);
        assert!(s["budget_bytes"].is_null() && file["truncation"]["limit_bytes"].is_null());
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn halving_skips_a_missing_section_and_a_bundle_that_cannot_fit_is_an_error() {
        let mut doc = json!({"resources": null, "settings": [1, 2, 3, 4],
            "truncation": {"sections": {"settings": {}}}});
        halve(&mut doc);
        assert_eq!(doc["resources"], Value::Null, "no phantom sections");
        assert_eq!(doc["settings"], json!([1, 2]));
        let rt = Runtime::new();
        let none = Budgets {
            total: 10,
            ..Budgets::INLINE
        };
        let e = build(&rt, &none).unwrap_err();
        assert!(e.message.contains("fixed fields"), "{}", e.message);
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }
}
