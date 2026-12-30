//! The usage ledger's own file (`usage.json` in the state directory): an enveloped, schema
//! versioned store (`store_schema`), written atomically and synced, bounded, and tolerant of
//! fields this build does not know (they are kept and written back). Nothing else reads it.
//!
//! A figure is stored as given, or not at all: a missing number stays `None`, and a record whose
//! label is `unknown` carries no numbers. Nothing here estimates.

use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::store_schema::{self, StoreStatus};

/// On-disk schema of `usage.json`.
pub(super) const STORE_SCHEMA: u32 = 1;
pub(super) const FILE: &str = "usage.json";
/// Most records kept; the oldest go first and `dropped` counts them.
pub(super) const MAX_RECORDS: usize = 5000;
/// Most event ids remembered for replay detection.
const MAX_SEEN: usize = 5000;
/// Most cumulative baselines remembered.
const MAX_CURSORS: usize = 1000;
/// Most UTC days kept in the durable budget totals (budgets only ever read the current day, so a
/// generous cap is plenty; the oldest day is dropped first).
const MAX_BUDGET_DAYS: usize = 400;
/// Keep at least as many keys as the record window could contain, so a budget with records still
/// in the window cannot be evicted. The least recently updated key is dropped first.
const MAX_BUDGET_KEYS: usize = MAX_RECORDS;
/// Longest text field.
pub(super) const MAX_FIELD: usize = 128;

/// How a figure is known. Labels are added, never renamed (frozen-formats.md). A label this build
/// does not know reads as `Unknown`, so it is never summed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Label {
    Reported,
    Estimated,
    Unknown,
}

impl Label {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Label::Reported => "reported",
            Label::Estimated => "estimated",
            Label::Unknown => "unknown",
        }
    }

    pub(super) fn parse(s: &str) -> Label {
        match s {
            "reported" => Label::Reported,
            "estimated" => Label::Estimated,
            _ => Label::Unknown,
        }
    }
}

/// One usage record. Every figure is optional: absent means not given, never zero.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub(super) struct Rec {
    pub ts_ms: u64,
    /// The agent kind (profile id).
    pub agent: String,
    pub session: Option<String>,
    pub run: Option<String>,
    pub team: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    /// Millionths of one unit of `currency`.
    pub cost_micros: Option<i64>,
    pub currency: Option<String>,
    /// `reported`, `estimated` or `unknown` (kept as text so a newer label survives a round trip).
    pub source_label: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Rec {
    pub(super) fn label(&self) -> Label {
        Label::parse(&self.source_label)
    }

    /// Input plus output tokens when this record's figures count (reported or estimated and at
    /// least one of the two given); `None` otherwise.
    pub(super) fn budget_tokens(&self) -> Option<u64> {
        if self.label() == Label::Unknown
            || (self.input_tokens.is_none() && self.output_tokens.is_none())
        {
            return None;
        }
        Some(
            self.input_tokens
                .unwrap_or(0)
                .saturating_add(self.output_tokens.unwrap_or(0)),
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Cursor {
    ts_ms: u64,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cost_micros: i64,
}

/// A durable running token total for one budget key (a UTC day, a run id or a team id). It counts
/// every record ever added under that key, so dropping the oldest records from the bounded window
/// never lowers it and a reached budget cannot un-reach itself.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Tally {
    /// Budget tokens (reported or estimated input+output) summed under this key.
    used: u64,
    /// Records under this key that carried no usable figure (the budget cannot see them).
    blind: u64,
    /// Newest record timestamp seen for this key.
    last_ms: u64,
    /// Ordinal of the latest record counted under this key; the least recently updated key is
    /// evicted first, whatever time its records carry.
    seq: u64,
}

/// Durable per-key token totals for budget accounting, kept apart from the bounded record window so
/// a budget decision does not move when old records are dropped (`usage.summary` still reports from
/// the window and says how many records it has dropped).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct BudgetTotals {
    day: BTreeMap<String, Tally>,
    run: BTreeMap<String, Tally>,
    team: BTreeMap<String, Tally>,
}

impl BudgetTotals {
    fn bump(
        map: &mut BTreeMap<String, Tally>,
        key: String,
        tokens: Option<u64>,
        ts_ms: u64,
        seq: u64,
    ) {
        let t = map.entry(key).or_default();
        match tokens {
            Some(n) => t.used = t.used.saturating_add(n),
            None => t.blind = t.blind.saturating_add(1),
        }
        t.last_ms = t.last_ms.max(ts_ms);
        t.seq = seq;
    }

    /// Adds `rec`'s contribution under its day, run and team. Called for every recorded record,
    /// including ones later dropped from the window, so the totals are the durable truth. `seq`
    /// is the record's place among all ever recorded.
    fn add(&mut self, rec: &Rec, seq: u64) {
        let tokens = rec.budget_tokens();
        let ts = rec.ts_ms;
        Self::bump(&mut self.day, super::summary::day_of(ts), tokens, ts, seq);
        while self.day.len() > MAX_BUDGET_DAYS {
            // The oldest UTC day sorts first; budgets only read the current day.
            let Some(k) = self.day.keys().next().cloned() else {
                break;
            };
            self.day.remove(&k);
        }
        if let Some(run) = rec.run.clone() {
            Self::bump(&mut self.run, run, tokens, ts, seq);
            Self::evict_least_recent(&mut self.run);
        }
        if let Some(team) = rec.team.clone() {
            Self::bump(&mut self.team, team, tokens, ts, seq);
            Self::evict_least_recent(&mut self.team);
        }
    }

    fn evict_least_recent(map: &mut BTreeMap<String, Tally>) {
        while map.len() > MAX_BUDGET_KEYS {
            let Some(k) = map
                .iter()
                .min_by_key(|(_, t)| (t.seq, t.last_ms))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            map.remove(&k);
        }
    }

    fn used(&self, level: &str, id: &str, now_ms: u64) -> (u64, u64) {
        let (map, key) = match level {
            "run" => (&self.run, id.to_string()),
            "team" => (&self.team, id.to_string()),
            _ => (&self.day, super::summary::day_of(now_ms)),
        };
        map.get(&key).map_or((0, 0), |t| (t.used, t.blind))
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    records: Vec<Rec>,
    /// Records removed from the front to stay within `MAX_RECORDS`.
    dropped: u64,
    seen: VecDeque<String>,
    cursors: BTreeMap<String, Cursor>,
    /// Durable budget totals (see [`BudgetTotals`]).
    budget_totals: BudgetTotals,
    /// Set once the durable totals have been seeded from the record window of a store written
    /// before the totals existed; keeps a later start from re-seeding over accumulated history.
    totals_seeded: bool,
    /// How many records had ever been added (kept and dropped) when the totals were last
    /// brought up to date. An older build keeps this field and the totals as they were while it
    /// appends records, so any beyond it are not counted yet.
    totals_counted: Option<u64>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Data {
    /// Records ever added: those kept and those dropped from the window.
    fn ever(&self) -> u64 {
        self.dropped.saturating_add(self.records.len() as u64)
    }

    /// Brings the durable totals up to the records on file, counting each record once.
    ///
    /// A store written before the totals existed has none: they are seeded from the window that
    /// remains (records already dropped cannot be recovered). One written since, and then added
    /// to by an older build, has its newest records uncounted; records that build also dropped
    /// from the window before this start are beyond recovery.
    fn count_uncounted(&mut self) {
        let ever = self.ever();
        let new = match (self.totals_seeded, self.totals_counted) {
            (false, _) => self.records.len() as u64,
            (true, Some(counted)) => ever.saturating_sub(counted).min(self.records.len() as u64),
            (true, None) => 0,
        };
        let first = self.records.len() - new as usize;
        for (i, r) in self.records.iter().enumerate().skip(first) {
            let seq = self.dropped.saturating_add(i as u64 + 1);
            self.budget_totals.add(r, seq);
        }
        self.totals_seeded = true;
        self.totals_counted = Some(ever);

        // Older durable tallies could evict a run or team before its records left the window.
        // Restore that floor without adding records already counted by a surviving tally.
        let mut retained = BudgetTotals::default();
        for (i, r) in self.records.iter().enumerate() {
            retained.add(r, self.dropped.saturating_add(i as u64 + 1));
        }
        for (durable, window) in [
            (&mut self.budget_totals.run, retained.run),
            (&mut self.budget_totals.team, retained.team),
        ] {
            for (key, floor) in window {
                let tally = durable.entry(key).or_default();
                tally.used = tally.used.max(floor.used);
                tally.blind = tally.blind.max(floor.blind);
                tally.seq = tally.seq.max(floor.seq);
                tally.last_ms = tally.last_ms.max(floor.last_ms);
            }
            BudgetTotals::evict_least_recent(durable);
        }
    }
}

/// A validated record to add.
pub(super) struct New {
    pub rec: Rec,
    pub event_id: Option<String>,
    /// The figures are running totals for this source, not an increment.
    pub cumulative: bool,
}

pub(super) enum Added {
    Recorded(Box<Rec>),
    /// The event id was already recorded.
    Replay,
    /// A cumulative snapshot that added nothing.
    Unchanged,
}

pub(super) struct Ledger {
    data: Data,
    file: Option<PathBuf>,
    pub status: StoreStatus,
}

impl Ledger {
    pub(super) fn load(dir: Option<PathBuf>) -> Ledger {
        let file = dir.map(|d| d.join(FILE));
        let (data, status) = match &file {
            Some(f) => store_schema::open_as::<Data>(f, STORE_SCHEMA, &|_, p| Some(p)),
            None => (None, StoreStatus::default()),
        };
        let mut data = data.unwrap_or_default();
        data.count_uncounted();
        Ledger { data, file, status }
    }

    pub(super) fn records(&self) -> &[Rec] {
        &self.data.records
    }

    /// Tokens counted against a budget and how many records carried no usable figure, from the
    /// durable totals (not the bounded window), so a dropped record never lowers the count. For
    /// the `day` level `id` is ignored and the UTC day of `now_ms` is used.
    pub(super) fn budget_used(&self, level: &str, id: &str, now_ms: u64) -> (u64, u64) {
        self.data.budget_totals.used(level, id, now_ms)
    }

    pub(super) fn dropped(&self) -> u64 {
        self.data.dropped
    }

    /// Adds a record. The result's second part is the write error kind when the file could not
    /// be written (memory keeps the record; the next record writes again).
    pub(super) fn add(&mut self, new: New) -> (Added, Option<String>) {
        let New {
            mut rec,
            event_id,
            cumulative,
        } = new;
        if let Some(id) = &event_id
            && self.data.seen.contains(id)
        {
            return (Added::Replay, None);
        }
        if cumulative && rec.label() != Label::Unknown && !self.rebase(&mut rec) {
            return (Added::Unchanged, None);
        }
        if let Some(id) = event_id {
            self.data.seen.push_back(id);
            while self.data.seen.len() > MAX_SEEN {
                self.data.seen.pop_front();
            }
        }
        // Durable budget total first: it must count this record whether or not the window below
        // later drops it.
        let seq = self.data.ever().saturating_add(1);
        self.data.budget_totals.add(&rec, seq);
        self.data.records.push(rec.clone());
        let over = self.data.records.len().saturating_sub(MAX_RECORDS);
        if over > 0 {
            self.data.records.drain(..over);
            self.data.dropped = self.data.dropped.saturating_add(over as u64);
        }
        self.data.totals_counted = Some(self.data.ever());
        let err = self.persist();
        (Added::Recorded(Box::new(rec)), err)
    }

    /// Turns a cumulative snapshot into the increment since the last one for the same source
    /// (agent, run or session, model). A figure below the last one means the source restarted:
    /// it counts whole. False when nothing was added.
    fn rebase(&mut self, rec: &mut Rec) -> bool {
        let key = format!(
            "{}\u{1f}{}\u{1f}{}",
            rec.agent,
            rec.run.as_deref().or(rec.session.as_deref()).unwrap_or(""),
            rec.model.as_deref().unwrap_or("")
        );
        let cur = self.data.cursors.entry(key).or_default();
        fn step(now: &mut Option<u64>, last: &mut u64) {
            if let Some(v) = *now {
                let delta = if v >= *last { v - *last } else { v };
                *last = v;
                *now = Some(delta);
            }
        }
        step(&mut rec.input_tokens, &mut cur.input);
        step(&mut rec.output_tokens, &mut cur.output);
        step(&mut rec.cache_read_tokens, &mut cur.cache_read);
        step(&mut rec.cache_write_tokens, &mut cur.cache_write);
        if let Some(v) = rec.cost_micros {
            let delta = if v >= cur.cost_micros {
                v - cur.cost_micros
            } else {
                v
            };
            cur.cost_micros = v;
            rec.cost_micros = Some(delta);
        }
        cur.ts_ms = rec.ts_ms;
        while self.data.cursors.len() > MAX_CURSORS {
            let oldest = self
                .data
                .cursors
                .iter()
                .min_by_key(|(_, c)| c.ts_ms)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.data.cursors.remove(&k),
                None => break,
            };
        }
        [
            rec.input_tokens,
            rec.output_tokens,
            rec.cache_read_tokens,
            rec.cache_write_tokens,
        ]
        .iter()
        .any(|v| v.is_some_and(|n| n > 0))
            || rec.cost_micros.is_some_and(|c| c > 0)
    }

    /// Seals the ledger so it writes nothing more (a live handoff gave the state directory to a
    /// successor; the old daemon must not write over the successor's `usage.json`). A record added
    /// while sealed stays in memory and is shown as dropped. Idempotent; a freeze already in place
    /// for another reason is kept.
    pub(super) fn freeze(&mut self, reason: &str) {
        self.status.frozen.get_or_insert_with(|| reason.to_string());
    }

    /// Lifts a freeze this exact `reason` set (a handoff that did not happen); leaves a freeze
    /// set for any other reason alone. A record held back meanwhile (or by a failed write) is
    /// written now; with none the file is not touched. Returns the write error, if any.
    pub(super) fn thaw(&mut self, reason: &str) -> Option<String> {
        if self.status.frozen.as_deref() == Some(reason) {
            self.status.frozen = None;
            if self.status.change_dropped || self.status.write_error.is_some() {
                self.status.change_dropped = false;
                self.status.drop_reported = false;
                return self.persist();
            }
        }
        None
    }

    /// Writes the file now. A frozen store (a newer file, an unreadable one, or a handoff) is
    /// never written.
    fn persist(&mut self) -> Option<String> {
        let file = self.file.as_ref()?;
        if self.status.frozen.is_some() {
            self.status.note_dropped();
            return Some("frozen".into());
        }
        let r = store_schema::write_value(file, STORE_SCHEMA, &self.data);
        self.status.note_write(&r);
        r.err().map(|e| format!("{:?}", e.kind()))
    }
}

#[cfg(all(test, feature = "runtime"))]
mod budget_total_tests {
    use super::*;

    fn rec(tokens: u64, ts_ms: u64) -> New {
        New {
            rec: Rec {
                ts_ms,
                agent: "a".into(),
                run: Some("r1".into()),
                input_tokens: Some(tokens),
                source_label: "reported".into(),
                ..Default::default()
            },
            event_id: None,
            cumulative: false,
        }
    }

    /// A reached budget must not un-reach itself when the bounded record window drops its oldest
    /// records: the durable total counts every record ever added.
    #[test]
    fn a_reached_budget_survives_the_window_dropping_records() {
        let mut l = Ledger::load(None);
        let day = 1_700_000_000_000u64;
        let n = MAX_RECORDS as u64 + 100;
        for _ in 0..n {
            l.add(rec(10, day));
        }
        // The window is capped and reports what it dropped...
        assert_eq!(l.records().len(), MAX_RECORDS);
        assert!(l.dropped() >= 100, "dropped {}", l.dropped());
        // ...but the durable budget total still counts all of them.
        assert_eq!(l.budget_used("run", "r1", day), (n * 10, 0));
        assert_eq!(l.budget_used("day", "ignored", day), (n * 10, 0));
    }

    /// The durable total is written and seeded back across a reload, so a restart keeps the
    /// accounting rather than recomputing from the window.
    #[test]
    fn durable_totals_persist_across_reload() {
        let d = crate::test_support::unique_dir("usage-budget-total");
        let day = 1_700_000_000_000u64;
        {
            let mut l = Ledger::load(Some(d.clone()));
            for _ in 0..3 {
                l.add(rec(10, day));
            }
            assert_eq!(l.budget_used("run", "r1", day), (30, 0));
        }
        let l = Ledger::load(Some(d.clone()));
        assert_eq!(l.budget_used("run", "r1", day), (30, 0));
        assert_eq!(l.budget_used("day", "x", day), (30, 0));
    }

    /// Rewrites `usage.json` as a build without the totals does: records are appended and the
    /// window trimmed, every field it does not know is written back as it was.
    fn older_build_adds(dir: &std::path::Path, recs: &[Rec], trimmed: usize) {
        let file = dir.join(FILE);
        let mut v = store_schema::open_as::<Value>(&file, STORE_SCHEMA, &|_, p| Some(p))
            .0
            .unwrap();
        let list = v["records"].as_array_mut().unwrap();
        list.extend(recs.iter().map(|r| serde_json::to_value(r).unwrap()));
        list.drain(..trimmed);
        v["dropped"] = (v["dropped"].as_u64().unwrap_or(0) + trimmed as u64).into();
        store_schema::write_value(&file, STORE_SCHEMA, &v).unwrap();
    }

    /// Records an older build added are counted on the next start, once, also when that build
    /// dropped old records from the window meanwhile.
    #[test]
    fn records_added_by_an_older_build_are_counted_once() {
        let d = crate::test_support::unique_dir("usage-budget-older");
        let day = 1_700_000_000_000u64;
        {
            let mut l = Ledger::load(Some(d.clone()));
            for _ in 0..3 {
                l.add(rec(10, day));
            }
        }
        older_build_adds(&d, &[rec(100, day).rec, rec(100, day).rec], 0);
        assert_eq!(
            Ledger::load(Some(d.clone())).budget_used("run", "r1", day),
            (230, 0)
        );
        // Nothing was written yet: a second start counts the same, not twice.
        let mut l = Ledger::load(Some(d.clone()));
        assert_eq!(l.budget_used("run", "r1", day), (230, 0));
        l.add(rec(1, day));
        drop(l);
        assert_eq!(
            Ledger::load(Some(d.clone())).budget_used("day", "x", day),
            (231, 0)
        );
        older_build_adds(&d, &[rec(1000, day).rec], 4);
        assert_eq!(
            Ledger::load(Some(d.clone())).budget_used("run", "r1", day),
            (1231, 0)
        );
    }

    #[test]
    fn reload_restores_budget_floors_from_retained_records() {
        let dir = crate::test_support::unique_dir("usage-budget-floor");
        let day = 1_700_000_000_000;
        {
            let mut ledger = Ledger::load(Some(dir.clone()));
            for _ in 0..2 {
                let mut record = rec(10, day);
                record.rec.team = Some("team".into());
                ledger.add(record);
            }
        }

        // An older snapshot dropped one key and later recreated the other from new records.
        let file = dir.join(FILE);
        let mut persisted = store_schema::open_as::<Value>(&file, STORE_SCHEMA, &|_, p| Some(p))
            .0
            .unwrap();
        persisted["budget_totals"]["run"]
            .as_object_mut()
            .unwrap()
            .clear();
        persisted["budget_totals"]["team"]["team"]["used"] = 10.into();
        store_schema::write_value(&file, STORE_SCHEMA, &persisted).unwrap();

        let ledger = Ledger::load(Some(dir));
        assert_eq!(ledger.budget_used("run", "r1", day), (20, 0));
        assert_eq!(ledger.budget_used("team", "team", day), (20, 0));
    }

    /// A new run whose first record carries an old time still counts when the table is full.
    #[test]
    fn a_late_record_for_a_new_run_is_not_evicted_at_once() {
        let mut l = Ledger::load(None);
        let day = 1_700_000_000_000u64;
        let run = |name: String, ts: u64| {
            let mut n = rec(10, ts);
            n.rec.run = Some(name.clone());
            n.rec.team = Some(name);
            n
        };
        for i in 0..MAX_RECORDS {
            l.add(run(format!("k{i}"), day));
        }
        // A key that still has a record in the window must still count towards both budgets.
        assert_eq!(l.budget_used("run", "k0", day), (10, 0));
        assert_eq!(l.budget_used("team", "k0", day), (10, 0));
        l.add(run("late".into(), day - 86_400_000));
        l.add(run("late2".into(), day - 86_400_000));
        for level in ["run", "team"] {
            assert_eq!(l.budget_used(level, "late", day), (10, 0), "{level}");
            assert_eq!(l.budget_used(level, "late2", day), (10, 0), "{level}");
            // The least recently updated ones made room.
            assert_eq!(l.budget_used(level, "k0", day), (0, 0), "{level}");
            assert_eq!(l.budget_used(level, "k2", day), (10, 0), "{level}");
        }
    }

    /// A handoff that did not happen writes only what was held back.
    #[test]
    fn thaw_writes_only_what_was_held_back() {
        let d = crate::test_support::unique_dir("usage-thaw");
        let day = 1_700_000_000_000u64;
        let file = d.join(FILE);
        let mut l = Ledger::load(Some(d.clone()));
        l.freeze("away");
        assert_eq!(l.thaw("away"), None);
        assert!(!file.exists(), "nothing changed: no file appears");
        l.add(rec(1, day));
        let edited = std::fs::read_to_string(&file).unwrap() + "\n";
        std::fs::write(&file, &edited).unwrap();
        l.freeze("away");
        assert_eq!(l.thaw("away"), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        l.freeze("away");
        l.add(rec(2, day));
        assert_eq!(l.thaw("other"), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        assert_eq!(l.thaw("away"), None);
        drop(l);
        assert_eq!(
            Ledger::load(Some(d.clone())).budget_used("run", "r1", day),
            (3, 0)
        );
    }

    /// A record with no usable figure is counted as blind, not as zero tokens.
    #[test]
    fn records_without_figures_count_as_blind() {
        let mut l = Ledger::load(None);
        let day = 1_700_000_000_000u64;
        let unknown = New {
            rec: Rec {
                ts_ms: day,
                agent: "a".into(),
                run: Some("r1".into()),
                source_label: "unknown".into(),
                ..Default::default()
            },
            event_id: None,
            cumulative: false,
        };
        l.add(unknown);
        l.add(rec(5, day));
        assert_eq!(l.budget_used("run", "r1", day), (5, 1));
    }
}
