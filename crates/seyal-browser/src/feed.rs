//! What the browser has to tell the agent: console output, page errors, failed or erroring
//! requests, dialogs, navigations, messages a page sent and elements a person picked. A bounded
//! ring with sequence numbers, so an agent asks "what is new since n" and can block until
//! something arrives.

use crate::util::LockExt;
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

pub(crate) const CAPACITY: usize = 500;
/// Longest text kept from one item (console lines can be enormous).
pub(crate) const MAX_TEXT: usize = 2000;

/// Kinds that mean something went wrong; summarised after every action.
pub(crate) const PROBLEMS: &[&str] = &[
    "console_error",
    "page_error",
    "request_failed",
    "http_error",
];

#[derive(Default)]
struct Ring {
    items: VecDeque<Value>,
    seq: u64,
    dropped: u64,
}

#[derive(Default)]
pub(crate) struct Feed {
    ring: Mutex<Ring>,
    cv: Condvar,
}

pub(crate) fn clip(s: &str) -> String {
    if s.len() <= MAX_TEXT {
        return s.to_string();
    }
    let mut end = MAX_TEXT;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", &s[..end], s.len())
}

impl Feed {
    /// Records an item and returns it with its `seq` and `kind`.
    pub(crate) fn push(&self, kind: &str, mut data: Value) -> Value {
        let mut r = self.ring.locked();
        r.seq += 1;
        data["seq"] = json!(r.seq);
        data["kind"] = json!(kind);
        r.items.push_back(data.clone());
        if r.items.len() > CAPACITY {
            r.items.pop_front();
            r.dropped += 1;
        }
        self.cv.notify_all();
        data
    }

    pub(crate) fn seq(&self) -> u64 {
        self.ring.locked().seq
    }

    /// Items after `after`, waiting up to `wait` for at least one (optionally of `kinds`).
    /// `missed` counts items that fell out of the ring before they were read. `alive` tells the
    /// wait the browser is still there: once it says no, the wait ends at once rather than holding
    /// the caller for the full `wait` after the browser has gone (BRW-02). The wait is also broken
    /// into short chunks so a browser that dies without waking the feed is noticed promptly.
    pub(crate) fn since(
        &self,
        after: u64,
        wait: Duration,
        kinds: &[String],
        alive: impl Fn() -> bool,
    ) -> (Vec<Value>, u64, u64) {
        const POLL: Duration = Duration::from_millis(200);
        let deadline = Instant::now() + wait;
        let wanted = |v: &Value| kinds.is_empty() || kinds.iter().any(|k| v["kind"] == k.as_str());
        let mut r = self.ring.locked();
        loop {
            let items: Vec<Value> = r
                .items
                .iter()
                .filter(|v| v["seq"].as_u64().unwrap_or(0) > after && wanted(v))
                .cloned()
                .collect();
            let now = Instant::now();
            if !items.is_empty() || now >= deadline || !alive() {
                let oldest = r
                    .items
                    .front()
                    .and_then(|v| v["seq"].as_u64())
                    .unwrap_or(r.seq + 1);
                let missed = oldest.saturating_sub(after + 1).min(r.dropped);
                return (items, r.seq, missed);
            }
            r = self
                .cv
                .wait_timeout(r, (deadline - now).min(POLL))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    /// Waits until nothing new has arrived for `quiet`, at most `limit`.
    pub(crate) fn settle(&self, quiet: Duration, limit: Duration) {
        let end = Instant::now() + limit;
        let mut r = self.ring.locked();
        loop {
            let seen = r.seq;
            let now = Instant::now();
            if now >= end {
                return;
            }
            let (g, t) = self
                .cv
                .wait_timeout(r, quiet.min(end - now))
                .unwrap_or_else(|e| e.into_inner());
            r = g;
            if t.timed_out() && r.seq == seen {
                return;
            }
        }
    }

    /// Wakes waiters without an item (the browser went away).
    pub(crate) fn wake(&self) {
        self.cv.notify_all();
    }

    /// Counts of problem items and dialogs after `after`, with the first few problems quoted.
    pub(crate) fn summary(&self, after: u64) -> Value {
        let r = self.ring.locked();
        let new: Vec<&Value> = r
            .items
            .iter()
            .filter(|v| v["seq"].as_u64().unwrap_or(0) > after)
            .collect();
        let count = |k: &str| new.iter().filter(|v| v["kind"] == k).count();
        let problems: Vec<Value> = new
            .iter()
            .filter(|v| PROBLEMS.iter().any(|k| v["kind"] == *k))
            .take(5)
            .map(|v| (*v).clone())
            .collect();
        json!({
            "console_errors": count("console_error"),
            "page_errors": count("page_error"),
            "failed_requests": count("request_failed") + count("http_error"),
            "dialogs": count("dialog"),
            "messages": count("message"),
            "problems": problems,
            "seq": r.seq,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_filters_and_counts_missed() {
        let f = Feed::default();
        for i in 0..(CAPACITY + 3) {
            f.push(if i % 2 == 0 { "console" } else { "page_error" }, json!({}));
        }
        let (items, seq, missed) = f.since(0, Duration::ZERO, &[], || true);
        assert_eq!(items.len(), CAPACITY);
        assert_eq!(seq, (CAPACITY + 3) as u64);
        assert_eq!(missed, 3);
        let (errs, _, _) = f.since(seq - 4, Duration::ZERO, &["page_error".into()], || true);
        assert_eq!(errs.len(), 2);
        assert_eq!(f.summary(seq - 4)["page_errors"], 2);
    }

    #[test]
    fn since_returns_promptly_when_the_browser_is_gone() {
        // BRW-02: a long wait for events must not outlive the browser. With `alive` already false
        // and nothing new, `since` returns at once instead of holding for the full timeout.
        let f = Feed::default();
        let start = Instant::now();
        let (items, _, _) = f.since(0, Duration::from_secs(30), &[], || false);
        assert!(items.is_empty());
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "waited {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn clip_keeps_char_boundaries() {
        let s = "é".repeat(MAX_TEXT);
        assert!(clip(&s).contains("bytes"));
    }
}
