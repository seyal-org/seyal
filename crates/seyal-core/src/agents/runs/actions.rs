//! Person-only queries and maintenance of retained data. A historical alias or session grants
//! no access to a live process. Export reads only this projection, never a transcript or a repo.

use super::{
    record::{Disposition, Record, encoded_size},
    task_projection::project_task_event,
    valid_id,
};
use crate::{
    access,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write};

const PAGE_BYTES: usize = 448 << 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    root_run_id: Option<String>,
    disposition: Option<Disposition>,
    offset: Option<usize>,
    limit: Option<usize>,
    cursor: Option<ListCursor>,
    as_of: Option<ListCursor>,
}

#[cfg(test)]
mod tests {
    use super::super::record::{Event, Source};
    use super::*;

    fn oversized_event_export(format: &str) {
        let rt = Runtime::new();
        let started = rt
            .call(
                "agent.start",
                json!({"name":"export-size","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
            )
            .unwrap();
        let run_id = started["run_id"].as_str().unwrap().to_owned();
        {
            let mut book = rt.runs.lock().unwrap();
            let row = book.rows.get_mut(&run_id).unwrap();
            row.tasks.insert(
                "t1".into(),
                json!({"status":"done","detail":"x".repeat(PAGE_BYTES - 7_000)}),
            );
            row.events = [
                Event {
                    run_id: run_id.clone(),
                    seq: 1,
                    at_ms: 1,
                    source: Source::Observed,
                    kind: "small".into(),
                    data: json!({"text":"first"}),
                },
                Event {
                    run_id: run_id.clone(),
                    seq: 2,
                    at_ms: 2,
                    source: Source::Observed,
                    kind: "large".into(),
                    data: json!({"text":"y".repeat(12_000)}),
                },
            ]
            .into();
            row.revision = 2;
        }
        let first = rt
            .call(
                "run.export",
                json!({"run_id":run_id,"format":format,"limit":1}),
            )
            .unwrap();
        assert_eq!(first["partial"], true, "first page must advance");
        if format == "json" {
            assert_eq!(first["runs"][0]["events"][0]["seq"], 1);
        } else {
            assert!(first["markdown"].as_str().unwrap().contains("\"seq\":1"));
        }
        assert_eq!(first["next"]["after"], 1);
        let error = rt
            .call(
                "run.export",
                json!({"run_id":run_id,"format":format,"limit":1,"cursor":first["next"]}),
            )
            .unwrap_err();
        assert_eq!(error.code, "too_large");
    }

    #[test]
    fn export_pages_never_return_an_unchanged_cursor_for_an_oversized_event() {
        oversized_event_export("json");
        oversized_event_export("markdown");
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ListCursor {
    started_ms: u64,
    run_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Timeline {
    run_id: String,
    after: Option<u64>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    run_id: String,
    tree: Option<bool>,
    format: Option<String>,
    cursor: Option<ExportCursor>,
    limit: Option<usize>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExportCursor {
    snapshot: String,
    run_id: String,
    after: u64,
    tree: bool,
    format: String,
    root_run_id: String,
}

fn run_key(row: &Record) -> (u64, &str) {
    (row.started_ms, &row.run_id)
}

pub(super) fn require_id(id: &str) -> Result<(), ErrorBody> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(err("invalid_params", "run_id must be a Core run id"))
    }
}

fn markdown(runs: &[Value]) -> String {
    let mut out = String::from("# Agent run history\n\n");
    for run in runs {
        // Arbitrary reported text stays JSON inside a fenced block. No reported value can
        // escape a line via Markdown links or headings. Only validated ids are interpolated.
        let id = run["run_id"].as_str().unwrap_or_default();
        let _ = writeln!(out, "## Run `{id}`\n");
        let _ = writeln!(
            out,
            "- Driver `{}`",
            run["driver"].as_str().unwrap_or_default()
        );
        let _ = writeln!(
            out,
            "- Status `{}`\n",
            run["disposition"].as_str().unwrap_or_default()
        );
        let mut detail = run.clone();
        let timeline = detail["events"].take();
        if let Some(o) = detail.as_object_mut() {
            o.remove("events");
        }
        let _ = writeln!(
            out,
            "### Recorded details\n\n```json\n{detail}\n```\n\n### Timeline\n\n```json"
        );
        for event in timeline.as_array().into_iter().flatten() {
            let _ = writeln!(out, "{event}");
        }
        out.push_str("```\n\n");
    }
    out
}

impl Runtime {
    pub(crate) fn require_run_owner(&self) -> Result<(), ErrorBody> {
        if !access::acts_for_person(&access::current())
            || access::ambient().is_some_and(|caller| !access::acts_for_person(&caller))
        {
            return Err(err(
                "denied",
                "only a person with full local access can inspect or maintain run history",
            ));
        }
        Ok(())
    }

    pub(super) fn run_record(&self, id: &str) -> Result<Record, ErrorBody> {
        require_id(id)?;
        self.runs
            .locked()
            .rows
            .get(id)
            .cloned()
            .ok_or_else(|| err("not_found", "no retained run with that id"))
    }

    pub(crate) fn run_call(&self, method: &str, p: &Value) -> CallResult {
        self.require_run_owner()?;
        let quiet = self.setting_u64("runs.quiet_secs", 900);
        match method {
            "run.list" => self.list_runs(params(p.clone())?, quiet),
            "run.get" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Get {
                    run_id: String,
                }
                let args: Get = params(p.clone())?;
                let row = self.run_record(&args.run_id)?;
                let mut view = row.view(quiet);
                self.project_current_run_tasks(&mut view);
                Ok(self.redact_value(&view))
            }
            "run.reply" => self.run_reply(p),
            "run.changes" => self.run_changes(p),
            "run.scan" => self.scan_action(p, quiet),
            "run.timeline" => {
                let args: Timeline = params(p.clone())?;
                let row = self.run_record(&args.run_id)?;
                let after = args.after.unwrap_or(0);
                let first_retained_seq = row
                    .events
                    .front()
                    .map(|event| event.seq)
                    .unwrap_or_else(|| row.dropped_events.saturating_add(1));
                let mut events = row.events.iter().filter(|event| event.seq > after);
                let mut items = Vec::new();
                let mut bytes = 0usize;
                for event in events
                    .by_ref()
                    .take(args.limit.unwrap_or(50).clamp(1, 128))
                    .cloned()
                    .map(project_task_event)
                {
                    let size = encoded_size(&event);
                    if !items.is_empty() && bytes.saturating_add(size) > PAGE_BYTES {
                        break;
                    }
                    items.push(event);
                    bytes = bytes.saturating_add(size);
                    if bytes >= PAGE_BYTES {
                        break;
                    }
                }
                let next = items.last().map_or(after, |e| e.seq);
                let more = row.events.iter().any(|event| event.seq > next);
                Ok(
                    self.redact_value(&json!({"run_id":args.run_id,"items":items,"more":more,
                    "next":next,"first_retained_seq":first_retained_seq,
                    "dropped_events":row.dropped_events,
                    "gap":after.saturating_add(1)<first_retained_seq})),
                )
            }
            "run.export" => self.export_runs(params(p.clone())?, quiet),
            "run.pin" => self.pin_run(p),
            "run.prune" => self.prune_runs(p),
            _ => Err(err("unknown_method", "unknown run action")),
        }
    }

    fn list_runs(&self, args: List, quiet: u64) -> CallResult {
        if let Some(root) = &args.root_run_id {
            require_id(root)?;
        }
        for cursor in [args.cursor.as_ref(), args.as_of.as_ref()]
            .into_iter()
            .flatten()
        {
            require_id(&cursor.run_id)?;
        }
        if args.cursor.is_some() && args.as_of.is_none() {
            return Err(err(
                "invalid_params",
                "cursor requires its original as_of value",
            ));
        }
        if args.offset.is_some() && (args.cursor.is_some() || args.as_of.is_some()) {
            return Err(err(
                "invalid_params",
                "offset cannot be combined with cursor paging",
            ));
        }
        let offset = args.offset.unwrap_or(0);
        let book = self.runs.locked();
        let mut rows = book
            .rows
            .values()
            .filter(|r| {
                args.root_run_id
                    .as_ref()
                    .is_none_or(|root| root == &r.root_run_id)
                    && args.disposition.is_none_or(|d| d == r.disposition)
                    && args
                        .as_of
                        .as_ref()
                        .is_none_or(|key| run_key(r) <= (key.started_ms, key.run_id.as_str()))
                    && args
                        .cursor
                        .as_ref()
                        .is_none_or(|key| run_key(r) < (key.started_ms, key.run_id.as_str()))
            })
            .collect::<Vec<_>>();
        rows.sort_unstable_by(|a, b| run_key(b).cmp(&run_key(a)));
        let total = rows.len();
        let as_of = args.as_of.clone().or_else(|| {
            rows.first().map(|r| ListCursor {
                started_ms: r.started_ms,
                run_id: r.run_id.clone(),
            })
        });
        let mut items = Vec::new();
        let mut bytes = 0usize;
        for row in rows
            .into_iter()
            .skip(offset)
            .take(args.limit.unwrap_or(50).clamp(1, 128))
        {
            let item = row.summary(quiet);
            let item_size = encoded_size(&item);
            if !items.is_empty() && bytes.saturating_add(item_size) > PAGE_BYTES {
                break;
            }
            bytes = bytes.saturating_add(item_size);
            items.push(item);
        }
        let next = offset.saturating_add(items.len());
        let next_cursor = items.last().map(|item| ListCursor {
            started_ms: item["started_ms"].as_u64().unwrap_or_default(),
            run_id: item["run_id"].as_str().unwrap_or_default().to_owned(),
        });
        let more = if args.cursor.is_some() || args.as_of.is_some() {
            next_cursor.as_ref().is_some_and(|last| {
                book.rows.values().any(|row| {
                    args.root_run_id
                        .as_ref()
                        .is_none_or(|root| root == &row.root_run_id)
                        && args.disposition.is_none_or(|d| d == row.disposition)
                        && as_of
                            .as_ref()
                            .is_none_or(|key| run_key(row) <= (key.started_ms, key.run_id.as_str()))
                        && run_key(row) < (last.started_ms, last.run_id.as_str())
                })
            })
        } else {
            next < total
        };
        let result = json!({"items":items,"more":more,"offset":offset,"next":next,"total":total,
            "cursor":next_cursor,"as_of":as_of,
            "unreadable":book.unreadable,"capacity_reached":book.capacity_reached});
        drop(book);
        Ok(self.redact_value(&result))
    }

    fn export_runs(&self, args: Export, quiet: u64) -> CallResult {
        require_id(&args.run_id)?;
        let format = args.format.clone().unwrap_or_else(|| "json".into());
        if !matches!(format.as_str(), "json" | "markdown") {
            return Err(err("invalid_params", "format must be json or markdown"));
        }
        let rows = {
            let book = self.runs.locked();
            if !book.rows.contains_key(&args.run_id) {
                return Err(err("not_found", "no retained run with that id"));
            }
            let mut ids = BTreeSet::from([args.run_id.as_str()]);
            if args.tree.unwrap_or(false) {
                loop {
                    let before = ids.len();
                    for r in book.rows.values() {
                        if r.parent_run_id
                            .as_deref()
                            .is_some_and(|id| ids.contains(id))
                        {
                            ids.insert(&r.run_id);
                        }
                    }
                    if ids.len() == before {
                        break;
                    }
                }
            }
            let mut rows = ids
                .into_iter()
                .map(|id| book.rows[id].clone())
                .collect::<Vec<_>>();
            rows.sort_unstable_by_key(|r| {
                (r.run_id != args.run_id, r.started_ms, r.run_id.clone())
            });
            rows
        };
        if args.cursor.is_some()
            || args.limit.is_some()
            || rows
                .iter()
                .map(encoded_size)
                .fold(0usize, usize::saturating_add)
                > PAGE_BYTES
        {
            return self.export_page(args, rows, quiet, &format);
        }
        let mut runs = Vec::new();
        for row in &rows {
            let mut detail = row.view(quiet);
            self.project_current_run_tasks(&mut detail);
            detail["events"] = json!(
                row.events
                    .iter()
                    .cloned()
                    .map(project_task_event)
                    .collect::<Vec<_>>()
            );
            runs.push(self.redact_value(&detail));
        }
        runs.sort_unstable_by_key(|r| (r["run_id"] != args.run_id, r["started_ms"].as_u64()));
        let result = if format == "markdown" {
            json!({"format":"markdown","run_id":args.run_id,"markdown":markdown(&runs)})
        } else {
            json!({"schema":1,"format":"json","run_id":args.run_id,"runs":runs})
        };
        if encoded_size(&result) > PAGE_BYTES {
            return self.export_page(args, rows, quiet, &format);
        }
        Ok(result)
    }

    fn export_page(&self, args: Export, rows: Vec<Record>, quiet: u64, format: &str) -> CallResult {
        let tree = args.tree.unwrap_or(false);
        let root_run_id = args.run_id.clone();
        let redactions = self.redactions();
        let projections = rows
            .iter()
            .map(|row| {
                let mut projection = row.view(quiet);
                self.project_current_run_tasks(&mut projection);
                let mut projection = self.redact_value(&projection);
                // These fields depend only on the wall clock and can change between pages
                // without any run mutation. Keep paged exports stable across that boundary.
                if let Some(fields) = projection.as_object_mut() {
                    fields.remove("turn_elapsed_ms");
                    fields.remove("stalled");
                }
                projection
            })
            .collect::<Vec<_>>();
        let snapshot_input = json!({
            "format":format,
            "tree":tree,
            "root_run_id":root_run_id,
            "redactions":redactions,
            "rows":rows.iter().zip(&projections).map(|(row, projection)| json!({
                "run_id":row.run_id,
                "revision":row.revision,
                "dropped_events":row.dropped_events,
                "projection":projection
            })).collect::<Vec<_>>()
        });
        let snapshot_bytes = serde_json::to_vec(&snapshot_input)
            .map_err(|_| err("internal", "run export snapshot could not be encoded"))?;
        let snapshot = crate::work::util::sha256_hex(&snapshot_bytes);
        let (start_run, after) = if let Some(cursor) = &args.cursor {
            require_id(&cursor.run_id)?;
            if cursor.snapshot != snapshot
                || cursor.tree != tree
                || cursor.format != format
                || cursor.root_run_id != root_run_id
            {
                return Err(err("stale", "run export changed; restart without a cursor"));
            }
            let index = rows
                .iter()
                .position(|row| row.run_id == cursor.run_id)
                .ok_or_else(|| err("stale", "run export cursor no longer names a retained run"))?;
            (index, cursor.after)
        } else {
            (0, 0)
        };
        let Some(row) = rows.get(start_run) else {
            return Err(err("stale", "run export cursor is past the snapshot"));
        };
        if after > row.revision {
            return Err(err("stale", "run export cursor is past the run revision"));
        }
        let first_retained_seq = row
            .events
            .front()
            .map(|event| event.seq)
            .unwrap_or_else(|| row.dropped_events.saturating_add(1));
        let mut detail = projections[start_run].clone();
        let limit = args.limit.unwrap_or(50).clamp(1, 128);
        let candidates = row
            .events
            .iter()
            .filter(|event| event.seq > after)
            .take(limit)
            .collect::<Vec<_>>();
        let had_candidates = !candidates.is_empty();
        let mut events = Vec::with_capacity(candidates.len());
        let mut previous = after;
        for event in candidates {
            if event.seq <= previous {
                return Err(err("internal", "run export event sequence did not advance"));
            }
            let projection = self.redact_value(&json!(project_task_event(event.clone())));
            if projection["seq"].as_u64() != Some(event.seq) {
                return Err(err(
                    "internal",
                    "run export redaction changed event sequence metadata",
                ));
            }
            events.push((event.seq, projection));
            previous = event.seq;
        }
        loop {
            detail["events"] = json!(events.iter().map(|(_, event)| event).collect::<Vec<_>>());
            let last = events.last().map_or(after, |(seq, _)| *seq);
            let has_more_events = row.events.iter().any(|event| event.seq > last);
            let next = if has_more_events {
                Some(ExportCursor {
                    snapshot: snapshot.clone(),
                    run_id: row.run_id.clone(),
                    after: last,
                    tree,
                    format: format.into(),
                    root_run_id: root_run_id.clone(),
                })
            } else {
                rows.get(start_run + 1).map(|next| ExportCursor {
                    snapshot: snapshot.clone(),
                    run_id: next.run_id.clone(),
                    after: 0,
                    tree,
                    format: format.into(),
                    root_run_id: root_run_id.clone(),
                })
            };
            let runs = vec![detail.clone()];
            let result = if format == "markdown" {
                json!({"format":"markdown","run_id":args.run_id,"markdown":markdown(&runs),"partial":next.is_some(),"snapshot":snapshot,"next":next,"first_retained_seq":first_retained_seq,"gap":after.saturating_add(1)<first_retained_seq})
            } else {
                json!({"schema":1,"format":"json","run_id":args.run_id,"runs":runs,"partial":next.is_some(),"snapshot":snapshot,"next":next,"first_retained_seq":first_retained_seq,"gap":after.saturating_add(1)<first_retained_seq})
            };
            if encoded_size(&result) <= PAGE_BYTES {
                return Ok(result);
            }
            if events.pop().is_none() {
                return Err(err(
                    "too_large",
                    "one retained run summary exceeds the export page limit",
                ));
            }
            if events.is_empty() && had_candidates {
                return Err(err(
                    "too_large",
                    "one retained event cannot fit with its run summary",
                ));
            }
        }
    }
}
