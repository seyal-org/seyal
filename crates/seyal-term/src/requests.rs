use crate::app::reread::what;
use std::time::Instant;

pub(super) fn approval_key_enabled(focused: bool, shown_at: Option<Instant>, now: Instant) -> bool {
    focused
        && shown_at
            .is_some_and(|shown| now.saturating_duration_since(shown) >= super::rules::SETTLED)
}

/// What a key does to the approval on screen: `Some(true)` approves, `Some(false)` denies, `None`
/// does nothing. Approving needs the whole request to have been shown (`reviewable`); denying
/// never does.
pub(super) fn approval_answer(
    key: &str,
    reviewable: bool,
    focused: bool,
    shown_at: Option<Instant>,
    now: Instant,
) -> Option<bool> {
    if !approval_key_enabled(focused, shown_at, now) {
        return None;
    }
    match key {
        k if k.eq_ignore_ascii_case("n") => Some(false),
        k if k.eq_ignore_ascii_case("y") && reviewable => Some(true),
        _ => None,
    }
}

/// Whether a key may answer the request in front at all: not a key repeat, and the request
/// has been in front for the half second (the same wait approvals have). Pick and prompt answers
/// use it too: an Enter must not answer one that was never drawn.
pub(super) fn answer_enabled(
    repeat: bool,
    focused: bool,
    shown_at: Option<Instant>,
    now: Instant,
) -> bool {
    !repeat && approval_key_enabled(focused, shown_at, now)
}

/// When the approval on screen counts as shown, given which request is first in line before and
/// after a refresh of the pending list: a different request starts the half-second wait again, so
/// a key pressed for the old one cannot answer one never drawn.
pub(super) fn shown_at_after_refresh(
    before: Option<&str>,
    after: Option<&str>,
    shown_at: Option<Instant>,
    now: Instant,
) -> Option<Instant> {
    if before == after {
        shown_at
    } else {
        after.map(|_| now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_a_fully_shown_request_can_be_approved_and_denying_always_works() {
        let now = Instant::now();
        let shown = Some(now - Duration::from_secs(1));
        assert_eq!(approval_answer("y", true, true, shown, now), Some(true));
        assert_eq!(approval_answer("Y", false, true, shown, now), None);
        assert_eq!(approval_answer("n", false, true, shown, now), Some(false));
        assert_eq!(approval_answer("x", true, true, shown, now), None);
        // Too soon, or not focused: nothing.
        assert_eq!(approval_answer("n", true, true, Some(now), now), None);
        assert_eq!(approval_answer("y", true, false, shown, now), None);
    }

    #[test]
    fn a_quick_second_y_cannot_answer_the_next_request_in_line() {
        let now = Instant::now();
        let long_ago = Some(now - Duration::from_secs(60));
        // The first request is answered; the next one is first in line from this moment.
        assert_eq!(approval_answer("y", true, true, long_ago, now), Some(true));
        let shown = shown_at_after_refresh(Some("a"), Some("b"), long_ago, now);
        assert_eq!(approval_answer("y", true, true, shown, now), None);
        assert_eq!(approval_answer("n", true, true, shown, now), None);
        // Half a second later it can be answered.
        let later = now + Duration::from_millis(600);
        assert_eq!(approval_answer("y", true, true, shown, later), Some(true));
    }

    #[test]
    fn a_different_request_restarts_the_wait() {
        let now = Instant::now();
        let old = Some(now - Duration::from_secs(5));
        assert_eq!(shown_at_after_refresh(Some("a"), Some("a"), old, now), old);
        assert_eq!(
            shown_at_after_refresh(Some("a"), Some("b"), old, now),
            Some(now)
        );
        assert_eq!(
            shown_at_after_refresh(None, Some("b"), None, now),
            Some(now)
        );
        assert_eq!(shown_at_after_refresh(Some("a"), None, old, now), None);
    }
}

/// Requests asked for at a time (a page also stops at a byte budget but always holds one).
const PAGE: usize = 20;
/// Most requests read in one refresh (the service holds at most 256 pending ones).
const MAX_ITEMS: usize = 300;

/// The parameters for reading the requests waiting for a person, one page from `offset`.
pub(super) fn pending_query(offset: usize) -> serde_json::Value {
    serde_json::json!({"status": "pending", "limit": PAGE, "offset": offset})
}

/// What one `request.list` reply holds: the pending requests, how many are pending in all, whether
/// more follow, and where the next page starts. A bare array (a service older than paging) is the
/// whole list.
pub(super) fn pending_page(
    reply: &serde_json::Value,
) -> (Vec<serde_json::Value>, usize, bool, usize) {
    let items: Vec<serde_json::Value> = reply["items"]
        .as_array()
        .or_else(|| reply.as_array())
        .into_iter()
        .flatten()
        .filter(|r| r["status"] == "pending")
        .cloned()
        .collect();
    if reply.is_array() {
        let n = items.len();
        return (items, n, false, n);
    }
    let total = reply["total"].as_u64().map_or(items.len(), |t| t as usize);
    let more = reply["more"] == true;
    let next = reply["next"].as_u64().map_or(0, |n| n as usize);
    (items, total, more, next)
}

/// Reads pending requests page by page through `fetch(offset)`. With a dismissal set, stop once
/// a request can be shown in the approval card. Without one, read the inbox up to `MAX_ITEMS`.
/// Pages can be short for large requests. A reply that does not advance the offset ends the walk.
/// Returns the requests read and how many are pending in all.
pub(super) fn read_pending(
    mut fetch: impl FnMut(usize) -> serde_json::Value,
    dismissed: Option<&std::collections::HashSet<String>>,
) -> (Vec<serde_json::Value>, usize) {
    let (mut items, mut total, mut offset) = (vec![], 0, 0);
    loop {
        let (page, t, more, next) = pending_page(&fetch(offset));
        total = total.max(t);
        items.extend(page.into_iter().take(MAX_ITEMS - items.len()));
        let showable = dismissed.is_some_and(|dismissed| {
            items
                .iter()
                .any(|r| !dismissed.contains(r["id"].as_str().unwrap_or("")))
        });
        if showable || !more || next <= offset || next >= MAX_ITEMS || items.len() >= MAX_ITEMS {
            break;
        }
        offset = next;
    }
    (items, total)
}

impl super::App {
    /// Reads the requests waiting for a person into `pending_requests`, and how many wait in all
    /// into `pending_total` (what the badge shows). If every request read so far is one the person
    /// dismissed, later pages are read until one is not, so a dismissed page never hides the ones
    /// behind it. Outside the inbox, with nothing dismissed only the first page is read.
    pub(super) fn refresh_pending(&mut self) {
        let dismissed =
            (self.overlay != super::Overlay::Bell).then(|| self.dismissed_approvals.clone());
        self.refresh_pending_items(dismissed.as_ref());
    }

    /// A busy or failed read is not "the inbox is empty": emptying it on one would drop a pending
    /// approval from view while a slow action holds the connection (#420), so what is shown stays
    /// and is read again.
    pub(super) fn refresh_pending_items(
        &mut self,
        dismissed: Option<&std::collections::HashSet<String>>,
    ) {
        let lost = std::cell::Cell::new(false);
        let (items, total) = read_pending(
            |o| {
                if lost.get() {
                    return serde_json::Value::Null;
                }
                self.read_answer("request.list", pending_query(o))
                    .unwrap_or_else(|| {
                        lost.set(true);
                        serde_json::Value::Null
                    })
            },
            dismissed,
        );
        if lost.get() {
            self.reread_failed(what::REQUESTS);
            return;
        }
        self.reread_answered(what::REQUESTS);
        self.pending_total = total.max(items.len());
        self.pending_requests = items;
        self.pending_read_at = std::time::Instant::now();
    }
}

#[cfg(test)]
mod pending_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_and_a_bare_array_both_yield_the_pending_requests() {
        let rows = json!([{"id": "a", "status": "pending"}, {"id": "b", "status": "answered"}]);
        assert_eq!(pending_page(&rows).0.len(), 1);
        let page = json!({"items": rows, "total": 7, "more": true, "next": 2});
        assert_eq!(pending_page(&page).0.len(), 1);
        assert_eq!((pending_page(&page).1, pending_page(&page).2), (7, true));
        assert!(pending_page(&json!({"error": "x"})).0.is_empty());
        assert_eq!(pending_query(40)["offset"], 40);
        assert!(
            pending_query(0)["limit"].is_u64(),
            "the query must carry a limit"
        );
    }

    fn page(
        ids: std::ops::Range<usize>,
        total: usize,
        more: bool,
        next: usize,
    ) -> serde_json::Value {
        let items: Vec<_> = ids
            .map(|i| json!({"id": format!("q{i}"), "status": "pending"}))
            .collect();
        json!({"items": items, "total": total, "more": more, "next": next})
    }

    #[test]
    fn the_walk_continues_while_everything_read_is_dismissed_and_stops_at_the_first_showable() {
        // 30 pages of 4 each; the first 110 are dismissed, so q110 (page 28) is the first showable.
        let dismissed: std::collections::HashSet<String> =
            (0..110).map(|i| format!("q{i}")).collect();
        let mut calls = 0;
        let (items, total) = read_pending(
            |o| {
                calls += 1;
                page(o..(o + 4).min(120), 120, o + 4 < 120, (o + 4).min(120))
            },
            Some(&dismissed),
        );
        assert_eq!(total, 120);
        assert_eq!(
            calls, 28,
            "one call per page until a showable request is in hand"
        );
        assert!(items.iter().any(|r| r["id"] == "q110"));
        // Nothing dismissed: the first page alone.
        let mut calls = 0;
        read_pending(
            |o| {
                calls += 1;
                page(o..o + 4, 120, true, o + 4)
            },
            Some(&Default::default()),
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_reply_that_does_not_move_forward_ends_the_walk() {
        let all: std::collections::HashSet<String> = (0..4).map(|i| format!("q{i}")).collect();
        let mut calls = 0;
        // `more: true` with `next` back at the start would loop forever without the guard.
        let (items, _) = read_pending(
            |_| {
                calls += 1;
                page(0..4, 99, true, 0)
            },
            Some(&all),
        );
        assert_eq!(calls, 1);
        assert_eq!(items.len(), 4);
        // One that moves forward by one each time is cut at MAX_ITEMS instead.
        let mut calls = 0;
        let (items, _) = read_pending(
            |o| {
                calls += 1;
                page(o..o + 1, 9999, true, o + 1)
            },
            None,
        );
        assert_eq!(items.len(), MAX_ITEMS);
        assert_eq!(calls, MAX_ITEMS);
    }
}
