//! The SSH config's aliases as Core pages them (`names_only`). Nothing of a file is listed or
//! decided on until its last page is in: an exact alias may be on it.

use serde_json::Value;

use super::rows::{self, ConfigHost};

/// What the pages so far hold.
pub(super) struct Pages {
    /// The file the first page named: every row belongs to it.
    path: String,
    /// The `next` that was asked for: the last alias's name, a count from an older service.
    after: Value,
    /// Pages taken, so that a service that never ends is left.
    taken: usize,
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

impl Read {
    /// A file that changed faster than it could be read.
    pub(super) fn changing() -> Self {
        Self {
            path: String::new(),
            rows: Vec::new(),
            barred: Vec::new(),
            cut: true,
            failed: Some((
                "unavailable".to_owned(),
                "The SSH config changed while it was read".to_owned(),
            )),
        }
    }
}

/// What an answer asks for next.
pub(super) enum Step {
    /// Ask for the page after `after`, with the files' stamp.
    More(Value, Option<String>),
    /// The files changed between two pages: start again.
    Again,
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
    if reply["changed"] == true {
        return Step::Again;
    }
    let path = reply["path"].as_str().unwrap_or("").to_owned();
    let next = Some(&reply["next"]).filter(|n| n.is_string() || n.is_u64());
    let failed = |code: &str, message: &str| Some((code.to_owned(), message.to_owned()));
    let mut wrong = reply.get("error").and_then(|error| {
        failed(
            error["code"].as_str().unwrap_or(""),
            error["message"].as_str().unwrap_or(""),
        )
    });
    // A page of another file, or one that leads nowhere, is no page of this read.
    if wrong.is_none()
        && before
            .as_ref()
            .is_some_and(|b| b.path != path || next == Some(&b.after))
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
        after: Value::Null,
        taken: 0,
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
    pages.taken += 1;
    match next {
        Some(next) if pages.rows.len() < rows::CONFIG_MOST && pages.taken < rows::CONFIG_MOST => {
            pages.after = next.clone();
            *kept = Some(pages);
            let stamp = reply["stamp"].as_str().map(str::to_owned);
            Step::More(next.clone(), stamp)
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
