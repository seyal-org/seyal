//! Paging for listing actions whose result can outgrow a reply (a store holds thousands of
//! records). Without `offset` or `limit` an action answers exactly as it always did; with either,
//! it answers one page: `{items, total, offset, more, next}`. A page is also cut at a byte budget,
//! so it fits the listing class whatever the records hold.

use serde::Deserialize;
use serde_json::{Value, json};
use seyal_protocol::ErrorBody;

/// Items in a page when `limit` is not given.
pub const DEFAULT_LIMIT: usize = 100;
/// The most items one page holds.
pub const MAX_LIMIT: usize = 500;
/// A page stops adding items past this many serialized bytes (a listing reply is 512 KiB).
pub const PAGE_BYTES: usize = 256 * 1024;

#[derive(Deserialize, Default, Clone, Copy)]
pub struct Page {
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

impl Page {
    /// Whether the caller asked for a page (otherwise the whole listing is returned as before).
    pub fn wanted(&self) -> bool {
        self.offset.is_some() || self.limit.is_some()
    }
}

/// The slice of `all` that `p` asks for, with where it ends: (items, total, offset, more).
/// A `limit` of 0 is refused (it could never make progress).
pub fn slice(all: Vec<Value>, p: Page) -> Result<(Vec<Value>, usize, usize, bool), ErrorBody> {
    if p.limit == Some(0) {
        return Err(ErrorBody {
            code: "invalid_params".into(),
            message: "limit must be at least 1".into(),
        });
    }
    let total = all.len();
    let offset = p.offset.unwrap_or(0).min(total);
    let limit = p.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let (mut items, mut bytes) = (vec![], 0usize);
    for v in all.into_iter().skip(offset).take(limit) {
        bytes += v.to_string().len();
        if !items.is_empty() && bytes > PAGE_BYTES {
            break;
        }
        items.push(v);
    }
    let more = offset + items.len() < total;
    Ok((items, total, offset, more))
}

/// A listing as the action returns it: the bare array when no page was asked for, else a page.
pub fn listing(all: Vec<Value>, p: Page) -> Result<Value, ErrorBody> {
    if !p.wanted() {
        return Ok(Value::Array(all));
    }
    let (items, total, offset, more) = slice(all, p)?;
    Ok(
        json!({"items": items, "total": total, "offset": offset, "more": more, "next": offset + items.len()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(k: usize) -> Vec<Value> {
        (0..k).map(|i| json!({"i": i})).collect()
    }

    fn page(o: Option<usize>, l: Option<usize>) -> Page {
        Page {
            offset: o,
            limit: l,
        }
    }

    #[test]
    fn no_paging_params_means_the_bare_array() {
        assert_eq!(listing(n(3), Page::default()).unwrap(), json!(n(3)));
    }

    /// Walks `total` items in pages of `limit` and checks every item is seen once, in order.
    fn walk(total: usize, limit: usize) -> usize {
        let (mut seen, mut offset, mut pages) = (0usize, 0usize, 0);
        loop {
            let v = listing(n(total), page(Some(offset), Some(limit))).unwrap();
            pages += 1;
            let items = v["items"].as_array().unwrap();
            for (k, it) in items.iter().enumerate() {
                assert_eq!(it["i"], offset + k);
            }
            seen += items.len();
            assert_eq!(v["total"], total);
            assert_eq!(v["next"], offset + items.len());
            if v["more"] == false {
                break;
            }
            offset = v["next"].as_u64().unwrap() as usize;
            assert!(pages <= total + 1, "no progress");
        }
        assert_eq!(seen, total);
        pages
    }

    #[test]
    fn pages_walk_the_whole_listing_once_at_every_boundary() {
        // Exactly full pages, one over (the last page holds one item), one under, empty, tiny.
        assert_eq!(walk(900, 300), 3);
        assert_eq!(walk(901, 300), 4);
        assert_eq!(walk(899, 300), 3);
        assert_eq!(walk(0, 300), 1);
        assert_eq!(walk(1, 1), 1);
        assert_eq!(walk(5, 1), 5);
    }

    #[test]
    fn limits_are_clamped_and_a_page_is_cut_at_the_byte_budget() {
        let v = listing(n(2000), page(None, Some(100_000))).unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), MAX_LIMIT);
        let big: Vec<Value> = (0..10).map(|_| json!("x".repeat(100 * 1024))).collect();
        let v = listing(big, page(Some(0), Some(10))).unwrap();
        assert!(v["items"].as_array().unwrap().len() <= 3);
        assert_eq!(v["more"], true);
    }

    #[test]
    fn a_page_past_the_end_is_empty_and_reports_where_the_listing_ends() {
        let v = listing(n(5), page(Some(99), None)).unwrap();
        assert_eq!(v["items"], json!([]));
        assert_eq!(
            (v["more"].clone(), v["total"].clone()),
            (json!(false), json!(5))
        );
        // The offset and the next position are clamped to the total, not echoed.
        assert_eq!(
            (v["offset"].clone(), v["next"].clone()),
            (json!(5), json!(5))
        );
    }

    #[test]
    fn a_limit_of_zero_is_refused() {
        let e = listing(n(5), page(None, Some(0))).unwrap_err();
        assert_eq!(e.code, "invalid_params");
    }
}
