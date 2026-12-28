//! Person-only queries and maintenance of retained data. A historical alias or session grants
//! no access to a live process. Export reads only this projection, never a transcript or a repo.

use super::{
    record::{Disposition, Record, encoded_size},
    valid_id,
};
use crate::{
    access,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
};
use serde::Deserialize;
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
                Ok(self.redact_value(&row.view(quiet)))
            }
            "run.changes" => self.run_changes(p),
            "run.scan" => self.scan_action(p, quiet),
            "run.timeline" => {
                let args: Timeline = params(p.clone())?;
                let row = self.run_record(&args.run_id)?;
                let after = args.after.unwrap_or(0);
                let mut events = row.events.iter().filter(|e| e.seq > after);
                let items = events
                    .by_ref()
                    .take(args.limit.unwrap_or(50).clamp(1, 128))
                    .collect::<Vec<_>>();
                let next = items.last().map_or(after, |e| e.seq);
                Ok(self.redact_value(&json!({"run_id":args.run_id,"items":items,"more":events.next().is_some(),
                    "next":next,"dropped_events":row.dropped_events,"gap":after<row.dropped_events})))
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
            })
            .collect::<Vec<_>>();
        rows.sort_unstable_by_key(|r| (std::cmp::Reverse(r.started_ms), &r.run_id));
        let total = rows.len();
        let mut items = Vec::new();
        let mut bytes = 0;
        for row in rows
            .into_iter()
            .skip(offset)
            .take(args.limit.unwrap_or(50).clamp(1, 128))
        {
            let item = row.summary(quiet);
            bytes += encoded_size(&item);
            if bytes > PAGE_BYTES {
                break;
            }
            items.push(item);
        }
        let next = offset.saturating_add(items.len());
        let result = json!({"items":items,"more":next<total,"offset":offset,"next":next,"total":total,
            "unreadable":book.unreadable,"capacity_reached":book.capacity_reached});
        drop(book);
        Ok(self.redact_value(&result))
    }

    fn export_runs(&self, args: Export, quiet: u64) -> CallResult {
        require_id(&args.run_id)?;
        let format = args.format.as_deref().unwrap_or("json");
        if !matches!(format, "json" | "markdown") {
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
            let mut rows = Vec::new();
            let mut size = 0;
            for id in ids {
                let r = &book.rows[id];
                size += encoded_size(r);
                if size > PAGE_BYTES {
                    return Err(err(
                        "too_large",
                        "run tree exceeds one response. Export individual runs or read their paged timelines",
                    ));
                }
                rows.push(r.clone());
            }
            rows
        };
        let mut runs = Vec::new();
        for row in rows {
            let mut detail = row.view(quiet);
            detail["events"] = json!(row.events);
            runs.push(self.redact_value(&detail));
        }
        runs.sort_unstable_by_key(|r| (r["run_id"] != args.run_id, r["started_ms"].as_u64()));
        let result = if format == "markdown" {
            json!({"format":"markdown","markdown":markdown(&runs)})
        } else {
            json!({"schema":1,"format":"json","run_id":args.run_id,"runs":runs})
        };
        if encoded_size(&result) > PAGE_BYTES {
            return Err(err(
                "too_large",
                "export individual runs or read their paged timelines",
            ));
        }
        Ok(result)
    }
}
