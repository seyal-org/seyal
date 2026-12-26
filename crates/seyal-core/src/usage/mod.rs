//! The usage and cost ledger (roadmap B7, first slice). Per machine, no network, no sync.
//!
//! It belongs to the Teamwork pack, which owns it (`usage.*` is owned by `teamwork` in
//! `packs/owners.rs`, so the pack gate refuses it while that pack is off). Its file is
//! `usage.json`; turning the pack off leaves the file in place.
//!
//! What it records is only what an agent adapter or hook report hands to `usage.record`. Nothing
//! here reads a transcript, estimates a number or fills a gap: a figure that was not given is
//! `unknown`, and an unknown is never summed into a total that looks complete.
//!
//! Budgets are the `budget.*` settings (tokens per run, team or day; 0 is no budget, which is
//! the default). `usage.budget.check` (and [`Runtime::usage_budget_check`] for other code)
//! answers `ok`, `warn`, `ask` or `stop` before a start. A stop refuses the next start and says
//! why; it never ends work that already runs. Crossing a limit raises the `usage.budget` event.
//! Day means the UTC day.

mod ledger;
mod summary;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use serde_json::{Value, json};

use crate::{
    platform::now_ms,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};
use ledger::{Added, Label, Ledger, MAX_FIELD, New, Rec};

/// The ledger, loaded on first use: an unused feature reads and allocates nothing.
pub(crate) struct Usage {
    dir: Option<PathBuf>,
    ledger: OnceLock<Mutex<Ledger>>,
}

impl Usage {
    pub(crate) fn new(dir: Option<PathBuf>) -> Usage {
        Usage {
            dir,
            ledger: OnceLock::new(),
        }
    }

    fn ledger(&self) -> &Mutex<Ledger> {
        self.ledger
            .get_or_init(|| Mutex::new(Ledger::load(self.dir.clone())))
    }

    /// Seals the ledger against writes after a live handoff gave the state directory to a
    /// successor (the old daemon must not write over `usage.json`). Opens the ledger if it was
    /// never used, so a `usage.record` that arrives after the handoff finds it already sealed.
    pub(crate) fn freeze(&self, reason: &str) {
        self.ledger().locked().freeze(reason);
    }

    /// Lifts a handoff freeze that did not end in a handoff and writes what memory holds.
    pub(crate) fn thaw(&self, reason: &str) {
        self.ledger().locked().thaw(reason);
    }
}

pub(crate) fn handles(action: &str) -> bool {
    action.starts_with("usage.")
}

const LEVELS: [&str; 3] = ["run", "team", "day"];
const ENFORCE: [&str; 3] = ["warn", "ask", "stop"];
/// The largest token budget a setting takes.
pub(crate) const MAX_BUDGET_TOKENS: i64 = 1_000_000_000_000;

fn bad(msg: impl Into<String>) -> ErrorBody {
    err("invalid_params", msg)
}

fn text(p: &Value, k: &str, required: bool) -> Result<Option<String>, ErrorBody> {
    match p[k].as_str() {
        None if p[k].is_null() && !required => Ok(None),
        None => Err(bad(format!("{k} must be text"))),
        Some(s)
            if s.is_empty() || s.chars().count() > MAX_FIELD || s.chars().any(char::is_control) =>
        {
            Err(bad(format!(
                "{k} is 1..{MAX_FIELD} characters without controls"
            )))
        }
        Some(s) => Ok(Some(s.to_string())),
    }
}

fn count(p: &Value, k: &str) -> Result<Option<u64>, ErrorBody> {
    if p[k].is_null() {
        return Ok(None);
    }
    p[k].as_u64()
        .filter(|n| *n <= 1u64 << 53)
        .map(Some)
        .ok_or_else(|| {
            bad(format!(
                "{k} must be a whole number of tokens, not negative"
            ))
        })
}

fn parse_record(p: &Value, now: u64) -> Result<New, ErrorBody> {
    let label = match p["source_label"].as_str() {
        Some("reported") => Label::Reported,
        Some("estimated") => Label::Estimated,
        Some("unknown") => Label::Unknown,
        _ => return Err(bad("source_label is reported, estimated or unknown")),
    };
    let mut rec = Rec {
        agent: text(p, "agent", true)?.unwrap_or_default(),
        session: text(p, "session", false)?,
        run: text(p, "run", false)?,
        team: text(p, "team", false)?,
        provider: text(p, "provider", false)?,
        model: text(p, "model", false)?,
        input_tokens: count(p, "input_tokens")?,
        output_tokens: count(p, "output_tokens")?,
        cache_read_tokens: count(p, "cache_read_tokens")?,
        cache_write_tokens: count(p, "cache_write_tokens")?,
        source_label: label.as_str().into(),
        ts_ms: now,
        ..Rec::default()
    };
    if !p["cost"].is_null() {
        let c = p["cost"]
            .as_f64()
            .filter(|c| c.is_finite() && (0.0..1e12).contains(c))
            .ok_or_else(|| bad("cost must be a non-negative number"))?;
        let cur = text(p, "currency", false)?
            .filter(|c| (3..=8).contains(&c.len()) && c.chars().all(|x| x.is_ascii_alphanumeric()))
            .ok_or_else(|| bad("a cost needs its currency (3 to 8 letters, for example USD)"))?;
        rec.cost_micros = Some((c * 1e6).round() as i64);
        rec.currency = Some(cur.to_ascii_uppercase());
    }
    let figures = rec.input_tokens.is_some()
        || rec.output_tokens.is_some()
        || rec.cache_read_tokens.is_some()
        || rec.cache_write_tokens.is_some()
        || rec.cost_micros.is_some();
    match (label, figures) {
        (Label::Unknown, true) => {
            return Err(bad(
                "an unknown record carries no figures; label them reported or estimated",
            ));
        }
        (Label::Reported | Label::Estimated, false) => {
            return Err(bad("give at least one figure, or label the record unknown"));
        }
        _ => {}
    }
    if let Some(ts) = p["ts_ms"].as_u64() {
        if ts > now.saturating_add(60_000) {
            return Err(bad("ts_ms is in the future"));
        }
        rec.ts_ms = ts;
    } else if !p["ts_ms"].is_null() {
        return Err(bad("ts_ms must be a whole number of milliseconds"));
    }
    let cumulative = p["cumulative"].as_bool().unwrap_or(false);
    if cumulative && rec.run.is_none() && rec.session.is_none() {
        return Err(bad(
            "a cumulative snapshot needs run or session to tell which source it counts",
        ));
    }
    Ok(New {
        rec,
        event_id: text(p, "event_id", false)?,
        cumulative,
    })
}

fn rec_json(r: &Rec) -> Value {
    summary::export_rec(r)
}

fn page(p: &Value, default: usize, max: usize) -> (usize, usize) {
    let limit = p["limit"]
        .as_u64()
        .map_or(default, |n| (n as usize).clamp(1, max));
    (limit, p["offset"].as_u64().unwrap_or(0) as usize)
}

impl Runtime {
    fn budgets(&self) -> Vec<summary::Budget> {
        let s = self.settings.locked();
        LEVELS
            .iter()
            .map(|l| summary::Budget {
                level: l,
                tokens: s.int(&format!("budget.{l}_tokens")).unwrap_or(0).max(0) as u64,
                enforce: s
                    .get(&format!("budget.{l}_enforce"))
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "warn".into()),
            })
            .collect()
    }

    /// Whether a task may start now: `ok`, `warn`, `ask` or `stop`, with the reasons. The helper
    /// other code calls before it starts a task. A stop is advice to refuse this start; it never
    /// touches work that already runs. With no budget set (the default) it is always `ok`.
    pub(crate) fn usage_budget_check(&self, run: Option<&str>, team: Option<&str>) -> Value {
        let budgets = self.budgets();
        let l = self.packs.teamwork().usage.ledger().locked();
        summary::check(&budgets, run, team, now_ms(), |level, id, now| {
            l.budget_used(level, id, now)
        })
    }

    pub(crate) fn usage_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "usage.record" => self.usage_record(&p),
            "usage.summary" => {
                let by = p["by"].as_str().unwrap_or("day");
                if !summary::GROUPS.contains(&by) {
                    return Err(bad(format!("by is one of {:?}", summary::GROUPS)));
                }
                let (limit, offset) = page(&p, 20, 50);
                let l = self.packs.teamwork().usage.ledger().locked();
                Ok(summary::summarize(
                    l.records(),
                    by,
                    limit,
                    offset,
                    l.dropped(),
                ))
            }
            "usage.export" => {
                let (limit, offset) = page(&p, 100, 100);
                let l = self.packs.teamwork().usage.ledger().locked();
                let all = l.records();
                let rows: Vec<Value> = all.iter().skip(offset).take(limit).map(rec_json).collect();
                Ok(
                    json!({"usage_export": 1, "exported_ms": now_ms(), "total": all.len(),
                    "truncated": offset + rows.len() < all.len(), "dropped_records": l.dropped(),
                    "redacted": ["paths", "secrets"], "records": rows}),
                )
            }
            "usage.budget.get" => {
                let levels: serde_json::Map<String, Value> = self
                    .budgets()
                    .into_iter()
                    .map(|b| {
                        (
                            b.level.to_string(),
                            json!({"tokens": b.tokens, "enforce": b.enforce, "set": b.tokens > 0}),
                        )
                    })
                    .collect();
                Ok(json!({"unit": "tokens", "levels": levels,
                    "note": "0 is no budget; no budget is set by default"}))
            }
            "usage.budget.check" => {
                let run = text(&p, "run", false)?;
                let team = text(&p, "team", false)?;
                Ok(self.usage_budget_check(run.as_deref(), team.as_deref()))
            }
            "usage.budget.set" => self.usage_budget_set(&p),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn usage_record(self: &Arc<Self>, p: &Value) -> CallResult {
        let new = parse_record(p, now_ms())?;
        let budgets = self.budgets();
        let (added, write_err, crossed) = {
            let mut l = self.packs.teamwork().usage.ledger().locked();
            let (added, write_err) = l.add(new);
            let crossed = match &added {
                Added::Recorded(r) => crossings(&l, &budgets, r),
                _ => Vec::new(),
            };
            (added, write_err, crossed)
        };
        // Events go out with the ledger lock released.
        for c in crossed {
            self.emit("usage.budget", c);
        }
        let mut out = match &added {
            Added::Recorded(r) => json!({"recorded": true, "record": rec_json(r)}),
            Added::Replay => json!({"recorded": false, "replay": true}),
            Added::Unchanged => json!({"recorded": false, "unchanged": true}),
        };
        out["persisted"] = json!(write_err.is_none());
        if let Some(e) = write_err {
            out["write_error"] = json!(e);
        }
        Ok(out)
    }

    fn usage_budget_set(self: &Arc<Self>, p: &Value) -> CallResult {
        let level = p["level"].as_str().filter(|l| LEVELS.contains(l));
        let Some(level) = level else {
            return Err(bad("level is run, team or day"));
        };
        let tokens = match p["tokens"].as_i64() {
            Some(n) if (0..=MAX_BUDGET_TOKENS).contains(&n) => Some(n),
            None if p["tokens"].is_null() => None,
            _ => {
                return Err(bad(format!(
                    "tokens is 0 (no budget) to {MAX_BUDGET_TOKENS}"
                )));
            }
        };
        let enforce = match p["enforce"].as_str() {
            Some(e) if ENFORCE.contains(&e) => Some(e),
            None if p["enforce"].is_null() => None,
            _ => return Err(bad("enforce is warn, ask or stop")),
        };
        if tokens.is_none() && enforce.is_none() {
            return Err(bad("give tokens, enforce or both"));
        }
        // Both values are checked above, so the two settings writes below cannot disagree.
        if let Some(n) = tokens {
            self.call(
                "settings.set",
                json!({"key": format!("budget.{level}_tokens"), "value": n}),
            )?;
        }
        if let Some(e) = enforce {
            self.call(
                "settings.set",
                json!({"key": format!("budget.{level}_enforce"), "value": e}),
            )?;
        }
        self.usage_call("usage.budget.get", Value::Null)
    }
}

/// The limits this record carried a run, team or day total across (below before, at or above
/// after), as `usage.budget` event bodies.
fn crossings(l: &Ledger, budgets: &[summary::Budget], r: &Rec) -> Vec<Value> {
    let Some(added) = r.budget_tokens().filter(|t| *t > 0) else {
        return Vec::new();
    };
    let now = now_ms();
    budgets
        .iter()
        .filter(|b| b.tokens > 0)
        .filter_map(|b| {
            let id = match b.level {
                "run" => r.run.as_deref()?,
                "team" => r.team.as_deref()?,
                _ => "today",
            };
            // A record stamped on another day does not count toward today.
            if b.level == "day" && summary::day_of(r.ts_ms) != summary::day_of(now) {
                return None;
            }
            // The durable total already includes this record (added just before); the budget
            // check reads the same total, so the crossing event and the decision agree.
            let (after, _) = l.budget_used(b.level, id, now);
            let before = after.saturating_sub(added);
            (before < b.tokens && after >= b.tokens).then(|| {
                json!({"level": b.level, "id": id, "limit": b.tokens, "used": after,
                    "enforce": b.enforce, "unit": "tokens",
                    "refuses_next_start": b.enforce == "stop"})
            })
        })
        .collect()
}
