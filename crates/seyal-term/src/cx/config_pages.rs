//! A dry run of the SSH config, read in the pages Core sends and put back together for the import
//! page, the view's count and the panel. Only the import page and a panel asked to read settings
//! have Core run `ssh`; the rest read names alone. Quick Connect has its own reading
//! (`quick_pages.rs`).

use serde_json::{Value, json};

use super::{App, requests, view};

const ACTION: &str = "host.import_ssh_config";
/// The most aliases a page is asked for, Core's own limit.
const PAGE: u64 = 256;
/// The most aliases kept of one file.
const MOST: usize = 8192;
/// How often a read starts again over a config that changed under it.
const RESTARTS: u8 = 3;

/// The reads under way, one for each who asks.
#[derive(Default)]
pub(super) struct Reads(Vec<Read>);

struct Read {
    owner: &'static str,
    /// The request every page of this read is tagged with.
    n: u64,
    path: Option<String>,
    /// Only this alias is wanted: the read ends with the page that holds it.
    want: Option<String>,
    /// Aliases and what their blocks say, for which Core starts no process.
    names: bool,
    /// The `next` to ask after: null for the first page.
    after: Value,
    stamp: Option<String>,
    /// Pages taken, and reads started again over a file that changed.
    taken: usize,
    restarts: u8,
    rows: Vec<Value>,
    /// The file the first page named.
    file: Option<String>,
}

impl Read {
    fn params(&self) -> Value {
        let kind = if self.names { "names_only" } else { "compact" };
        let mut params = json!({kind: true, "limit": PAGE});
        if let Some(path) = &self.path {
            params["path"] = json!(path);
        }
        if let Some(alias) = self.want.as_ref().filter(|_| !self.names) {
            params["select"] = json!([alias]);
        }
        if !self.after.is_null() {
            params["after"] = self.after.clone();
            if let Some(stamp) = &self.stamp {
                params["stamp"] = json!(stamp);
            }
        }
        params
    }
}

fn ask(app: &mut App, owner: &str, n: u64, params: Value) {
    view::panel_launch_asked(app, ACTION, params, requests::tag(owner, n));
}

/// Starts `owner`'s read, request `n`, of the file `path` (else the one Settings names). What
/// `owner` was still reading is dropped.
pub(super) fn start(
    app: &mut App,
    owner: &'static str,
    n: u64,
    path: Option<&str>,
    want: Option<&str>,
    names: bool,
) {
    let read = Read {
        names,
        owner,
        n,
        path: path.map(str::to_owned),
        want: want.map(str::to_owned),
        after: Value::Null,
        stamp: None,
        taken: 0,
        restarts: 0,
        rows: Vec::new(),
        file: None,
    };
    let params = read.params();
    app.cx.config_reads.0.retain(|r| r.owner != owner);
    app.cx.config_reads.0.push(read);
    ask(app, owner, n, params);
}

/// Whether `owner` is reading request `n` in pages.
pub(super) fn reading(app: &App, owner: &str, n: u64) -> bool {
    app.cx
        .config_reads
        .0
        .iter()
        .any(|r| r.owner == owner && r.n == n)
}

/// Takes `owner`'s answer `value` to request `n`. `None` while there is more to read, which has
/// then been asked for; else the whole dry run as one reply, or the reply that says why not. A
/// reply that belongs to no read is given back as it is.
pub(super) fn whole(app: &mut App, owner: &str, n: u64, value: &Value) -> Option<Value> {
    let reads = &mut app.cx.config_reads.0;
    let Some(at) = reads.iter().position(|r| r.owner == owner && r.n == n) else {
        return Some(value.clone());
    };
    let mut read = reads.swap_remove(at);
    if let Some(code) = value["error"]["code"].as_str() {
        // A service from before the pages refuses their parameters: it answers whole.
        // Names are not read any other way: that would run `ssh`.
        if code == "invalid_params" && read.file.is_none() && !read.names {
            let params = read
                .path
                .as_ref()
                .map_or_else(|| json!({}), |path| json!({"path": path}));
            ask(app, owner, n, params);
            return None;
        }
        return Some(value.clone());
    }
    let path = value["path"].as_str().unwrap_or("").to_owned();
    let next = Some(&value["next"]).filter(|n| n.is_string() || n.is_u64());
    let changed = value["changed"] == true;
    if changed && read.restarts < RESTARTS {
        read.restarts += 1;
        (read.after, read.stamp, read.file) = (Value::Null, None, None);
        read.rows.clear();
        let params = read.params();
        app.cx.config_reads.0.push(read);
        ask(app, owner, n, params);
        return None;
    }
    let other = read.file.as_ref().is_some_and(|file| *file != path);
    if changed || other || next == Some(&read.after) {
        return Some(json!({"error": {"code": "unavailable",
            "message": "The SSH config changed while it was read"}}));
    }
    read.file = Some(path.clone());
    let wanted = |row: &&Value| {
        read.want
            .as_ref()
            .is_none_or(|alias| row["alias"] == alias.as_str())
    };
    let page = value["candidates"].as_array().into_iter().flatten();
    let page: Vec<Value> = page.filter(wanted).cloned().collect();
    read.rows.extend(page);
    let found = read.want.is_some() && !read.rows.is_empty();
    read.taken += 1;
    if let Some(next) = next.filter(|_| !found && read.rows.len() < MOST && read.taken < MOST) {
        read.after = next.clone();
        read.stamp = value["stamp"].as_str().map(str::to_owned);
        let params = read.params();
        app.cx.config_reads.0.push(read);
        ask(app, owner, n, params);
        return None;
    }
    // A file that changed between pages can put an alias on two of them.
    let mut seen = std::collections::HashSet::new();
    read.rows
        .retain(|row| seen.insert(row["alias"].as_str().unwrap_or("").to_owned()));
    read.rows.truncate(MOST);
    let mut reply = json!({"path": path, "dry_run": true, "candidates": read.rows});
    for key in ["skipped", "skipped_patterns"] {
        if !value[key].is_null() {
            reply[key] = value[key].clone();
        }
    }
    Some(reply)
}
