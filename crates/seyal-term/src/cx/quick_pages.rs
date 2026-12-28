//! The SSH config's aliases as Core pages them (`names_only`). Nothing of a file is listed or
//! decided on until its last page is in: an exact alias may be on it.

use serde_json::Value;

use super::rows::{self, ConfigHost};

/// What the pages so far hold.
pub(super) struct Pages {
    /// The file the first page named: every row belongs to it.
    path: String,
    /// The `next` that was asked for.
    after: u64,
    rows: Vec<ConfigHost>,
    barred: Vec<String>,
    /// Core said part of the file could not be listed.
    cut: bool,
}

/// What a finished read found.
pub(super) struct Read {
    pub path: String,
    pub rows: Vec<ConfigHost>,
    pub barred: Vec<String>,
    /// Aliases of the file may be missing from `rows`.
    pub cut: bool,
    /// The code and words of why it failed; then `rows` is empty.
    pub failed: Option<(String, String)>,
}

/// What an answer asks for next.
pub(super) enum Step {
    /// Ask for the page after this many.
    More(u64),
    Done(Read),
}

/// Takes one answer into `kept`. A service from before the names-only read refuses it, and then
/// no alias of the config is listed: reading them any other way would run `ssh`.
pub(super) fn took(kept: &mut Option<Pages>, reply: &Value) -> Step {
    let before = kept.take();
    let code = reply["error"]["code"].as_str();
    if before.is_none() && code == Some("invalid_params") {
        return Step::Done(Read {
            path: String::new(),
            rows: Vec::new(),
            barred: Vec::new(),
            // What the file names is not known: nothing weaker passes for an alias of it.
            cut: true,
            failed: None,
        });
    }
    let path = reply["path"].as_str().unwrap_or("").to_owned();
    let next = reply["next"].as_u64();
    let failed = |code: &str, message: &str| Some((code.to_owned(), message.to_owned()));
    let mut wrong = reply.get("error").and_then(|error| {
        failed(
            error["code"].as_str().unwrap_or(""),
            error["message"].as_str().unwrap_or(""),
        )
    });
    // A page of another file, or one that leads nowhere, is no page of this read.
    if wrong.is_none()
        && (before.as_ref().is_some_and(|b| b.path != path)
            || next.is_some_and(|n| n <= before.as_ref().map_or(0, |b| b.after)))
    {
        wrong = failed("unavailable", "The SSH config changed while it was read");
    }
    if wrong.is_some() {
        // Nothing half read is kept. After a page that said there was more, or a reply too
        // large to send, the file is known to hold more than is listed.
        let cut = before.is_some() || code == Some("too_large");
        return Step::Done(Read {
            path,
            rows: Vec::new(),
            barred: Vec::new(),
            cut,
            failed: wrong,
        });
    }
    let mut pages = before.unwrap_or_else(|| Pages {
        path,
        after: 0,
        rows: Vec::new(),
        barred: Vec::new(),
        cut: false,
    });
    let page = rows::config_from(reply);
    let listed: Vec<&str> = page.iter().map(|c| c.alias.as_str()).collect();
    pages
        .barred
        .extend(rows::left_out(reply, "candidates", "alias", &listed));
    pages.rows.extend(page);
    pages.cut |= reply["problems"].as_u64().is_some_and(|n| n > 0);
    match next {
        Some(next) if next < rows::CONFIG_MOST as u64 => {
            pages.after = next;
            *kept = Some(pages);
            Step::More(next)
        }
        _ => {
            pages.rows.truncate(rows::CONFIG_MOST);
            Step::Done(Read {
                path: pages.path,
                rows: pages.rows,
                barred: pages.barred,
                cut: pages.cut || next.is_some(),
                failed: None,
            })
        }
    }
}
