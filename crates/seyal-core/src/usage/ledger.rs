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

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    records: Vec<Rec>,
    /// Records removed from the front to stay within `MAX_RECORDS`.
    dropped: u64,
    seen: VecDeque<String>,
    cursors: BTreeMap<String, Cursor>,
    #[serde(flatten)]
    extra: Map<String, Value>,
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
        Ledger {
            data: data.unwrap_or_default(),
            file,
            status,
        }
    }

    pub(super) fn records(&self) -> &[Rec] {
        &self.data.records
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
        self.data.records.push(rec.clone());
        let over = self.data.records.len().saturating_sub(MAX_RECORDS);
        if over > 0 {
            self.data.records.drain(..over);
            self.data.dropped = self.data.dropped.saturating_add(over as u64);
        }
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

    /// Writes the file now. A frozen store (a newer file, an unreadable one) is never written.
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
