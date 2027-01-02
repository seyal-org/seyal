//! Recover Favorites and Recent by stable action ID, and the commands of the place (`also`), even
//! when the browse page omits them. Any visibility: one paged walk of the list finds them all.

use std::collections::HashSet;

use super::*;

pub(super) fn fetch(
    worker: &mut super::super::dispatch::ServiceWorker,
    visible: &Value,
    favorites: &[String],
    recent: &[String],
    also: &[&str],
    context: &Value,
) -> Value {
    let mut wanted: HashSet<&str> = favorites
        .iter()
        .chain(recent)
        .map(String::as_str)
        .map(|key| key.split_once('#').map_or(key, |(action, _)| action))
        .filter(|id| {
            id.contains('.')
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
        })
        .chain(also.iter().copied())
        .collect();
    for row in visible["results"].as_array().into_iter().flatten() {
        if let Some(id) = row["id"].as_str() {
            wanted.remove(id);
        }
    }
    let mut rows = Vec::new();
    let mut offset = 0;
    while !wanted.is_empty() {
        let Ok(reply) = worker.call(
            "actions.search",
            json!({"query":"", "catalogued":true, "context":context,
                "limit":SEARCH_LIMIT, "offset":offset, "brief":true}),
        ) else {
            break;
        };
        let Some(page) = reply["results"].as_array() else {
            break;
        };
        for row in page {
            if row["id"].as_str().is_some_and(|id| wanted.remove(id)) {
                rows.push(row.clone());
            }
        }
        offset += page.len();
        if page.is_empty() || offset as u64 >= reply["matches"].as_u64().unwrap_or_default() {
            break;
        }
    }
    json!({"results": rows})
}
