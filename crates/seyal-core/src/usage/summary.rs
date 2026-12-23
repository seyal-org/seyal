//! Reading the ledger: grouped totals, the redacted export and the budget arithmetic. Pure
//! functions over records, so each can be tested without a runtime.
//!
//! An unknown figure is never summed into a total that looks complete: each group counts its
//! unknown records and says whether it is `complete`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::ledger::{Label, Rec};

/// UTC day `YYYY-MM-DD` of a millisecond timestamp.
pub(super) fn day_of(ts_ms: u64) -> String {
    // Days since 1970-01-01 to a civil date (proleptic Gregorian).
    let z = (ts_ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// What a summary can group by.
pub(super) const GROUPS: [&str; 5] = ["day", "agent", "model", "run", "team"];

fn key_of(by: &str, r: &Rec) -> String {
    let t = |v: &Option<String>| v.clone().unwrap_or_else(|| "unspecified".into());
    match by {
        "agent" => r.agent.clone(),
        "model" => t(&r.model),
        "run" => t(&r.run),
        "team" => t(&r.team),
        _ => day_of(r.ts_ms),
    }
}

#[derive(Default)]
struct Figures {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    records: u64,
}

impl Figures {
    fn add(&mut self, r: &Rec) {
        let s = |a: &mut u64, v: Option<u64>| *a = a.saturating_add(v.unwrap_or(0));
        s(&mut self.input, r.input_tokens);
        s(&mut self.output, r.output_tokens);
        s(&mut self.cache_read, r.cache_read_tokens);
        s(&mut self.cache_write, r.cache_write_tokens);
        self.records += 1;
    }

    fn json(&self) -> Value {
        json!({"records": self.records, "input_tokens": self.input, "output_tokens": self.output,
            "cache_read_tokens": self.cache_read, "cache_write_tokens": self.cache_write})
    }
}

#[derive(Default)]
struct Agg {
    reported: Figures,
    estimated: Figures,
    /// Per currency: (reported, estimated) micros.
    cost: BTreeMap<String, (i64, i64)>,
    unknown: u64,
    /// Reported or estimated records missing the input or output figure.
    partial: u64,
}

impl Agg {
    fn add(&mut self, r: &Rec) {
        match r.label() {
            Label::Unknown => self.unknown += 1,
            l => {
                if r.input_tokens.is_none() || r.output_tokens.is_none() {
                    self.partial += 1;
                }
                let f = if l == Label::Reported {
                    &mut self.reported
                } else {
                    &mut self.estimated
                };
                f.add(r);
                if let (Some(c), Some(cur)) = (r.cost_micros, r.currency.as_ref()) {
                    let e = self.cost.entry(cur.clone()).or_default();
                    let slot = if l == Label::Reported {
                        &mut e.0
                    } else {
                        &mut e.1
                    };
                    *slot = slot.saturating_add(c);
                }
            }
        }
    }

    fn json(&self) -> Value {
        let cost: Vec<Value> = self
            .cost
            .iter()
            .map(|(c, (rep, est))| {
                json!({"currency": c, "reported": *rep as f64 / 1e6, "estimated": *est as f64 / 1e6})
            })
            .collect();
        json!({
            "reported": self.reported.json(),
            "estimated": self.estimated.json(),
            "cost": cost,
            "unknown_records": self.unknown,
            "partial_records": self.partial,
            // False whenever an unknown or partial record sits in the group: the sums are then a
            // floor, not a total.
            "complete": self.unknown == 0 && self.partial == 0,
        })
    }
}

/// Totals per group, newest day first (other groups by name), bounded by `limit` and `offset`.
pub(super) fn summarize(
    records: &[Rec],
    by: &str,
    limit: usize,
    offset: usize,
    dropped: u64,
) -> Value {
    let mut groups: BTreeMap<String, Agg> = BTreeMap::new();
    let mut all = Agg::default();
    for r in records {
        groups.entry(key_of(by, r)).or_default().add(r);
        all.add(r);
    }
    let mut keys: Vec<&String> = groups.keys().collect();
    if by == "day" {
        keys.reverse();
    }
    let total = keys.len();
    let rows: Vec<Value> = keys
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|k| {
            let mut v = groups[k].json();
            v["group"] = json!(k);
            v
        })
        .collect();
    json!({
        "by": by, "groups": rows, "group_count": total,
        "truncated": offset + rows.len() < total,
        "total": all.json(), "records": records.len(), "dropped_records": dropped,
    })
}

fn clean(s: &str) -> Value {
    if s.contains('/') || s.contains('\\') || s.starts_with('~') {
        return json!("[path]");
    }
    json!(crate::redact::redact(s))
}

/// One record for export: paths and secrets removed, unknown fields left out.
pub(super) fn export_rec(r: &Rec) -> Value {
    let opt = |v: &Option<String>| v.as_deref().map(clean);
    json!({
        "ts_ms": r.ts_ms, "agent": clean(&r.agent), "session": opt(&r.session),
        "run": opt(&r.run), "team": opt(&r.team), "provider": opt(&r.provider),
        "model": opt(&r.model), "input_tokens": r.input_tokens,
        "output_tokens": r.output_tokens, "cache_read_tokens": r.cache_read_tokens,
        "cache_write_tokens": r.cache_write_tokens,
        "cost": r.cost_micros.map(|c| c as f64 / 1e6), "currency": opt(&r.currency),
        "source_label": r.label().as_str(),
    })
}

/// Tokens counted against a limit over the records `pick` selects, and how many selected records
/// carry no usable figure (so the limit cannot see them).
pub(super) fn used(records: &[Rec], pick: impl Fn(&Rec) -> bool) -> (u64, u64) {
    let (mut sum, mut blind) = (0u64, 0u64);
    for r in records.iter().filter(|r| pick(r)) {
        match r.budget_tokens() {
            Some(t) => sum = sum.saturating_add(t),
            None => blind += 1,
        }
    }
    (sum, blind)
}

/// A level's selector: `day` (the UTC day of `now`), `run` or `team` with its id.
pub(super) fn selects(level: &str, id: &str, now_ms: u64) -> impl Fn(&Rec) -> bool {
    let (level, id) = (level.to_string(), id.to_string());
    let today = day_of(now_ms);
    move |r: &Rec| match level.as_str() {
        "day" => day_of(r.ts_ms) == today,
        "run" => r.run.as_deref() == Some(id.as_str()),
        _ => r.team.as_deref() == Some(id.as_str()),
    }
}

/// One configured budget.
#[derive(Clone, Debug)]
pub(super) struct Budget {
    pub level: &'static str,
    /// Tokens; 0 is no budget.
    pub tokens: u64,
    pub enforce: String,
}

fn rank(enforce: &str) -> u8 {
    match enforce {
        "stop" => 3,
        "ask" => 2,
        _ => 1,
    }
}

/// Checks `budgets` for the day and, when given, a run and a team. The decision is the strictest
/// enforcement among the limits that are reached: `ok`, `warn`, `ask` or `stop`. A stop only
/// means the next start is refused; it stops nothing that already runs.
pub(super) fn check(
    records: &[Rec],
    budgets: &[Budget],
    run: Option<&str>,
    team: Option<&str>,
    now_ms: u64,
) -> Value {
    let (mut worst, mut reasons, mut blind_levels) = (0u8, Vec::new(), Vec::new());
    for b in budgets.iter().filter(|b| b.tokens > 0) {
        let id = match b.level {
            "run" => run,
            "team" => team,
            _ => Some("today"),
        };
        let Some(id) = id else { continue };
        let (used, blind) = used(records, selects(b.level, id, now_ms));
        if blind > 0 {
            blind_levels.push(json!({"level": b.level, "id": id, "records_without_figures": blind,
                "note": "the limit counts only reported or estimated figures; usage the agent does not report cannot be enforced"}));
        }
        if used >= b.tokens {
            worst = worst.max(rank(&b.enforce));
            reasons.push(
                json!({"level": b.level, "id": id, "limit": b.tokens, "used": used,
                "enforce": b.enforce, "unit": "tokens"}),
            );
        }
    }
    let decision = match worst {
        3 => "stop",
        2 => "ask",
        1 => "warn",
        _ => "ok",
    };
    let message = reasons.first().map(|r| {
        format!(
            "{} budget reached: {} of {} tokens used; enforcement {}",
            r["level"].as_str().unwrap_or(""),
            r["used"],
            r["limit"],
            r["enforce"].as_str().unwrap_or("")
        )
    });
    json!({"decision": decision, "refuses_next_start": decision == "stop", "reasons": reasons,
        "not_enforceable": blind_levels, "message": message})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_utc_civil_dates() {
        assert_eq!(day_of(0), "1970-01-01");
        assert_eq!(day_of(1_782_172_800_000), "2026-06-23");
        assert_eq!(day_of(951_782_400_000), "2000-02-29");
    }
}
