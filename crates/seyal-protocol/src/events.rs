//! Events and their sequence rules.
//!
//! Sequence numbers are per service boot and strictly increasing. A consumer keeps a [`Cursor`]
//! (the last sequence it has processed, plus the boot id) and resumes with
//! `events.poll {after: cursor.last, boot: cursor.boot}`. The service answers with the events after
//! that point, or with an explicit **gap** (`restarted`, `ahead`, `evicted`) and a resync hint
//! when it cannot: it never replays a partial window as if it were complete. The cursor drops
//! duplicates, flags holes, and refuses to move backwards except through an explicit gap.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A notification with a global sequence number so clients can resume after a reconnect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    pub kind: String,
    #[serde(default)]
    pub data: Value,
}

/// Why the service could not replay from the consumer's position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    /// The service restarted (different boot id): old sequence numbers mean nothing.
    Restarted,
    /// The consumer is ahead of the service's last sequence.
    Ahead,
    /// The events after the consumer's position were dropped from the bounded window.
    Evicted,
    /// A reason a newer service reports that this build does not know; still a gap.
    #[serde(other)]
    Unknown,
}

impl GapReason {
    /// The reason replay from `after` is impossible, or `None` when it is possible. `oldest` and
    /// `last` describe the service's retained window (`oldest` is its first retained sequence).
    pub fn detect(
        client_boot: Option<&str>,
        service_boot: &str,
        after: u64,
        oldest: u64,
        last: u64,
    ) -> Option<GapReason> {
        if client_boot.is_some_and(|b| b != service_boot) {
            Some(GapReason::Restarted)
        } else if after > last {
            Some(GapReason::Ahead)
        } else if after > 0 && oldest > after + 1 {
            Some(GapReason::Evicted)
        } else {
            None
        }
    }
}

/// What a consumer should reload after a gap, then resume from `then_poll_after`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resync {
    pub actions: Vec<String>,
    pub then_poll_after: u64,
}

/// The `events.poll` result on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventPoll {
    #[serde(default)]
    pub events: Vec<Event>,
    pub last_seq: u64,
    #[serde(default)]
    pub boot: Option<String>,
    #[serde(default)]
    pub gap: bool,
    /// The consumer's grant hides some events, so holes in `seq` are not gaps.
    #[serde(default)]
    pub filtered: bool,
    /// Filtered answers only: every event the consumer may see up to this sequence is in
    /// `events` or was delivered before, so it may resume from here. It is below `last_seq` when
    /// the batch limit deferred visible events. Absent from older services.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_after: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_reason: Option<GapReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resync: Option<Resync>,
}

impl EventPoll {
    /// An answer with events and no gap.
    pub fn events(events: Vec<Event>, last_seq: u64, boot: &str, filtered: bool) -> EventPoll {
        EventPoll {
            events,
            last_seq,
            boot: Some(boot.to_string()),
            gap: false,
            filtered,
            resume_after: None,
            gap_reason: None,
            resync: None,
        }
    }

    /// An explicit gap: no events, a reason and what to reload.
    pub fn gap(reason: GapReason, last_seq: u64, boot: &str, filtered: bool) -> EventPoll {
        EventPoll {
            events: vec![],
            last_seq,
            boot: Some(boot.to_string()),
            gap: true,
            filtered,
            resume_after: None,
            gap_reason: Some(reason),
            resync: Some(Resync {
                actions: vec!["layout.get".into(), "session.list".into()],
                then_poll_after: last_seq,
            }),
        }
    }

    pub fn to_value(&self) -> Value {
        // Serializing plain data cannot fail; a null here would be rejected by every consumer.
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// Reads either wire form: the object a service sends, or the bare list an in-process
    /// runtime returns (no boot, no gap detection). `after` is the consumer's position, used as
    /// the floor of `last_seq` for the bare list.
    pub fn from_wire(v: &Value, after: u64) -> Result<EventPoll, CursorError> {
        if v.is_array() {
            let events: Vec<Event> = serde_json::from_value(v.clone())
                .map_err(|e| CursorError::Malformed(e.to_string()))?;
            let last_seq = events.iter().map(|e| e.seq).fold(after, u64::max);
            return Ok(EventPoll {
                events,
                last_seq,
                boot: None,
                gap: false,
                filtered: false,
                resume_after: None,
                gap_reason: None,
                resync: None,
            });
        }
        serde_json::from_value(v.clone()).map_err(|e| CursorError::Malformed(e.to_string()))
    }
}

/// A poll result the cursor refuses to apply; the cursor is left exactly as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorError {
    /// Not an `events.poll` result.
    Malformed(String),
    /// `last_seq` is behind the cursor without a gap: the stream moved backwards silently.
    Rewind { have: u64, got: u64 },
    /// An event is newer than the result's own `last_seq`.
    BeyondLast { seq: u64, last_seq: u64 },
    /// The events are not in strictly increasing sequence order (a reordered or repeated seq
    /// inside one result would be dropped as a duplicate without any gap being reported).
    OutOfOrder { prev: u64, seq: u64 },
}

impl std::fmt::Display for CursorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CursorError::Malformed(m) => write!(f, "malformed events.poll result: {m}"),
            CursorError::Rewind { have, got } => {
                write!(
                    f,
                    "event sequence moved back from {have} to {got} without a gap"
                )
            }
            CursorError::BeyondLast { seq, last_seq } => {
                write!(f, "event {seq} is newer than last_seq {last_seq}")
            }
            CursorError::OutOfOrder { prev, seq } => {
                write!(
                    f,
                    "event {seq} follows {prev}: sequence is not strictly increasing"
                )
            }
        }
    }
}

impl std::error::Error for CursorError {}

/// Consumer-side event position: idempotent against duplicates, flags gaps, never rewinds silently.
/// It serializes, so a subscription can be saved and recovered after the connection drops.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cursor {
    /// The last event sequence processed (the acknowledged position).
    pub last: u64,
    /// The boot id of the service that numbered it.
    pub boot: Option<String>,
}

#[derive(Debug, Default)]
pub struct Applied {
    pub fresh: Vec<Event>,
    /// The caller must resnapshot (state it holds may be stale) before trusting `fresh`.
    pub gap: bool,
    /// The result was refused; the cursor did not move and `fresh` is empty.
    pub error: Option<CursorError>,
}

impl Cursor {
    /// `events.poll` parameters that resume from the acknowledged position.
    pub fn resume_params(&self, timeout_ms: u64, limit: Option<usize>) -> Value {
        let mut p = json!({"after": self.last, "timeout_ms": timeout_ms});
        if let Some(b) = &self.boot {
            p["boot"] = json!(b);
        }
        if let Some(l) = limit {
            p["limit"] = json!(l);
        }
        p
    }

    /// Applies a typed poll result. Refused results leave the cursor untouched.
    pub fn apply_poll(&mut self, poll: &EventPoll) -> Result<Applied, CursorError> {
        let mut out = Applied::default();
        let restarted = self.boot.is_some() && poll.boot.is_some() && self.boot != poll.boot;
        if restarted || poll.gap {
            // The only way the position may change other than forwards, and it says so.
            out.gap = true;
            self.last = poll.last_seq;
            self.boot = poll.boot.clone();
            return Ok(out);
        }
        if poll.last_seq < self.last {
            return Err(CursorError::Rewind {
                have: self.last,
                got: poll.last_seq,
            });
        }
        if let Some(e) = poll.events.iter().find(|e| e.seq > poll.last_seq) {
            return Err(CursorError::BeyondLast {
                seq: e.seq,
                last_seq: poll.last_seq,
            });
        }
        if let Some(seq) = poll.resume_after.filter(|r| *r > poll.last_seq) {
            return Err(CursorError::BeyondLast {
                seq,
                last_seq: poll.last_seq,
            });
        }
        if let Some(w) = poll.events.windows(2).find(|w| w[1].seq <= w[0].seq) {
            return Err(CursorError::OutOfOrder {
                prev: w[0].seq,
                seq: w[1].seq,
            });
        }
        self.boot = poll.boot.clone().or(self.boot.take());
        for e in &poll.events {
            if e.seq <= self.last {
                continue; // duplicate delivery
            }
            if !poll.filtered && self.last > 0 && e.seq != self.last + 1 {
                out.gap = true;
            }
            self.last = e.seq;
            out.fresh.push(e.clone());
        }
        // A restricted consumer is shown only some events, so the position may pass the hidden
        // ones: up to `resume_after`, which stops short of visible events the batch deferred.
        // An older service sends none; then only an empty answer (nothing visible is left, as a
        // batch always holds at least one visible event) moves to `last_seq`. An unfiltered
        // hole stays a gap and is never skipped.
        if poll.filtered {
            let to = poll
                .resume_after
                .or(poll.events.is_empty().then_some(poll.last_seq));
            self.last = self.last.max(to.unwrap_or(0));
        }
        Ok(out)
    }

    /// Applies one `events.poll` result in either wire form; a refused one is reported in
    /// `Applied::error`.
    pub fn apply(&mut self, result: &Value) -> Applied {
        match EventPoll::from_wire(result, self.last).and_then(|p| self.apply_poll(&p)) {
            Ok(a) => a,
            Err(e) => Applied {
                error: Some(e),
                ..Applied::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(seq: u64) -> Event {
        Event {
            seq,
            kind: "k".into(),
            data: Value::Null,
        }
    }

    fn poll(events: &[u64], last: u64) -> EventPoll {
        EventPoll::events(events.iter().map(|s| ev(*s)).collect(), last, "b1", false)
    }

    #[test]
    fn gap_detection_matches_the_window() {
        use GapReason::*;
        assert_eq!(
            GapReason::detect(Some("old"), "new", 3, 1, 9),
            Some(Restarted)
        );
        assert_eq!(GapReason::detect(None, "new", 12, 1, 9), Some(Ahead));
        assert_eq!(GapReason::detect(None, "b", 3, 8, 90), Some(Evicted));
        assert_eq!(GapReason::detect(None, "b", 0, 8, 90), None);
        assert_eq!(GapReason::detect(Some("b"), "b", 7, 8, 90), None);
    }

    #[test]
    fn delivers_in_order_and_drops_duplicates() {
        let mut c = Cursor::default();
        let a = c.apply_poll(&poll(&[1, 2, 3], 3)).unwrap();
        assert_eq!((a.fresh.len(), a.gap, c.last), (3, false, 3));
        let again = c.apply_poll(&poll(&[2, 3, 4], 4)).unwrap();
        assert_eq!(
            again.fresh.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![4]
        );
        assert!(!again.gap);
    }

    #[test]
    fn a_hole_in_an_unfiltered_stream_is_a_gap_but_a_filtered_one_is_not() {
        let mut c = Cursor::default();
        c.apply_poll(&poll(&[1], 1)).unwrap();
        assert!(c.apply_poll(&poll(&[3], 3)).unwrap().gap);
        let mut f = Cursor::default();
        let mut p = poll(&[1], 1);
        p.filtered = true;
        f.apply_poll(&p).unwrap();
        let mut p = poll(&[4], 4);
        p.filtered = true;
        assert!(!f.apply_poll(&p).unwrap().gap);
    }

    #[test]
    fn explicit_gaps_are_the_only_way_back() {
        let mut c = Cursor::default();
        c.apply_poll(&poll(&[1, 2, 3, 4, 5], 5)).unwrap();
        let before = c.clone();
        // Backwards without a gap is refused and changes nothing.
        let e = c.apply_poll(&poll(&[], 2)).unwrap_err();
        assert_eq!(e, CursorError::Rewind { have: 5, got: 2 });
        assert_eq!(c, before);
        // A restarted service is an explicit gap and may move the position back.
        let mut fresh = EventPoll::gap(GapReason::Restarted, 2, "b2", false);
        fresh.boot = Some("b2".into());
        let a = c.apply_poll(&fresh).unwrap();
        assert!(a.gap && a.fresh.is_empty());
        assert_eq!((c.last, c.boot.as_deref()), (2, Some("b2")));
        // A new boot id alone is also a gap, even if the result does not say so.
        let mut c = Cursor {
            last: 9,
            boot: Some("b1".into()),
        };
        let mut p = poll(&[1], 1);
        p.boot = Some("b2".into());
        assert!(c.apply_poll(&p).unwrap().gap);
        assert_eq!(c.last, 1);
    }

    #[test]
    fn malformed_results_never_move_the_cursor() {
        let mut c = Cursor {
            last: 7,
            boot: Some("b1".into()),
        };
        let before = c.clone();
        for bad in [
            json!({"events": [{"seq": "x", "kind": "k"}], "last_seq": 9}),
            json!({"events": [], "last_seq": -1}),
            json!({"events": [], "gap": true}), // a gap without last_seq would rewind to 0
            json!({"events": "nope", "last_seq": 9}),
            json!(null),
            json!(7),
            json!({"events": [{"seq": 20, "kind": "k"}], "last_seq": 8}),
            json!({"events": [], "last_seq": 3}),
        ] {
            let a = c.apply(&bad);
            assert!(a.error.is_some() && a.fresh.is_empty() && !a.gap, "{bad}");
            assert_eq!(c, before, "{bad}");
        }
    }

    #[test]
    fn reordered_or_repeated_sequences_are_refused_not_dropped_as_duplicates() {
        let mut c = Cursor::default();
        let mut p = poll(&[3, 5, 4], 5);
        p.filtered = true;
        let e = c.apply_poll(&p).unwrap_err();
        assert_eq!(e, CursorError::OutOfOrder { prev: 5, seq: 4 });
        assert_eq!(c, Cursor::default(), "cursor untouched");
        assert!(c.apply_poll(&poll(&[2, 2], 2)).is_err());
        assert!(c.apply(&json!({"events": [{"seq": 2, "kind": "k"}, {"seq": 1, "kind": "k"}], "last_seq": 2})).error.is_some());
    }

    #[test]
    fn a_filtered_consumer_advances_past_hidden_events_and_does_not_spin() {
        // A restricted grant hides events; the cursor must still move to the service's last_seq so
        // the next poll does not re-ask for the same hidden window (which answers at once).
        let mut c = Cursor::default();
        let mut visible = poll(&[2], 2);
        visible.filtered = true;
        c.apply_poll(&visible).unwrap();
        assert_eq!(c.last, 2);
        // A window where every event (3..=10) is hidden: no events, last_seq 10, filtered.
        let hidden = EventPoll::events(vec![], 10, "b1", true);
        let a = c.apply_poll(&hidden).unwrap();
        assert!(a.fresh.is_empty() && !a.gap);
        assert_eq!(c.last, 10, "cursor must pass the hidden events");
        // An unfiltered empty result does NOT jump the cursor forward (that would be silent loss).
        let mut u = Cursor {
            last: 3,
            boot: Some("b1".into()),
        };
        u.apply_poll(&poll(&[], 3)).unwrap();
        assert_eq!(u.last, 3);
    }

    #[test]
    fn a_truncated_filtered_page_stops_at_its_resume_position() {
        let mut c = Cursor::default();
        let mut p = poll(&[1], 9);
        p.filtered = true;
        p.resume_after = Some(1);
        c.apply_poll(&p).unwrap();
        assert_eq!(c.last, 1);
        // An older service sends no resume position: a page with events never passes them...
        let mut c = Cursor::default();
        p.resume_after = None;
        c.apply_poll(&p).unwrap();
        assert_eq!(c.last, 1);
        // ...and an empty one moves to the end.
        let mut p = EventPoll::events(vec![], 9, "b1", true);
        c.apply_poll(&p).unwrap();
        assert_eq!(c.last, 9);
        // A resume position past the service's end is refused.
        p.resume_after = Some(10);
        let before = c.clone();
        assert!(c.apply_poll(&p).is_err());
        assert_eq!(c, before);
        let wire = json!({"events": [], "last_seq": 9, "filtered": true, "resume_after": "9"});
        assert!(EventPoll::from_wire(&wire, 0).is_err());
    }

    #[test]
    fn the_bare_list_form_and_the_object_form_both_apply() {
        let mut c = Cursor::default();
        let a = c.apply(&json!([{"seq": 1, "kind": "k"}, {"seq": 2, "kind": "k"}]));
        assert_eq!((a.fresh.len(), c.last, a.error.is_none()), (2, 2, true));
        let a = c.apply(&json!([])); // an empty bare list keeps the position
        assert_eq!((a.fresh.len(), c.last, a.error.is_none()), (0, 2, true));
    }

    #[test]
    fn resume_asks_from_the_acknowledged_position_and_survives_serialization() {
        let c = Cursor {
            last: 41,
            boot: Some("b1".into()),
        };
        let saved = serde_json::to_string(&c).unwrap();
        let back: Cursor = serde_json::from_str(&saved).unwrap();
        assert_eq!(back, c);
        assert_eq!(
            back.resume_params(500, Some(128)),
            json!({"after": 41, "boot": "b1", "timeout_ms": 500, "limit": 128})
        );
        assert_eq!(
            Cursor::default().resume_params(0, None),
            json!({"after": 0, "timeout_ms": 0})
        );
    }

    #[test]
    fn unknown_additive_fields_and_gap_reasons_are_tolerated() {
        let v = json!({"events": [{"seq": 1, "kind": "k", "future": 1}], "last_seq": 1, "boot": "b", "later": {}});
        assert_eq!(EventPoll::from_wire(&v, 0).unwrap().events.len(), 1);
        let g = json!({"events": [], "last_seq": 4, "gap": true, "gap_reason": "from_the_future"});
        let p = EventPoll::from_wire(&g, 0).unwrap();
        assert_eq!(p.gap_reason, Some(GapReason::Unknown));
        let mut c = Cursor::default();
        assert!(c.apply_poll(&p).unwrap().gap);
    }

    #[test]
    fn the_gap_answer_has_the_shape_clients_rely_on() {
        let v = EventPoll::gap(GapReason::Evicted, 12, "b", true).to_value();
        assert_eq!(v["events"], json!([]));
        assert_eq!(v["gap_reason"], "evicted");
        assert_eq!(v["resync"]["then_poll_after"], 12);
        assert!(
            v["resync"]["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a == "session.list")
        );
        let ok = EventPoll::events(vec![], 3, "b", false).to_value();
        assert!(ok.get("gap_reason").is_none() && ok.get("resync").is_none());
    }
}
