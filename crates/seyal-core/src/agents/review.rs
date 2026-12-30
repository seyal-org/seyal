//! Review line comments (AGT-047): kept in the Review pack's `more/review.json`, anchored to the
//! text a person was looking at, and tracked against the working file whenever they are listed.
//!
//! A comment is made against a checkpoint, or against the `tree` and `base` that `changes.get`
//! reported for the diff on screen, so a later edit can never attach it to other text. It is kept
//! under the checkout root. No ref and no checkpoint is created for it: the record keeps hashes and
//! a short quote. Every git and file read here runs with no lock held.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    git_out, now_ms, req_str,
    review_anchor::{self as anchor, State, Tracked},
    sanitize,
};
use crate::{
    proto::ErrorBody,
    redact::is_invisible,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

/// Comments kept, over every repository. Over it a new one is refused: nothing is evicted.
pub(super) const MAX_COMMENTS: usize = 256;
const MAX_TEXT: usize = 2000;
const MAX_RANGE: usize = 400;
const QUOTE_LINES: usize = 3;
const QUOTE_CHARS: usize = 160;
/// The largest file read for anchoring.
const MAX_FILE: usize = 8 << 20;
/// What one `review.list` reply holds at most, well inside the listing frame class.
const PAGE_BYTES: usize = 400 * 1024;

#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct Resolved {
    #[serde(default)]
    pub at_ms: u64,
    /// `person` or `grant`, from who called (`review.resolve`), or `agent` for the agent in its
    /// pane (`review.fixed`); never a claimed name.
    #[serde(default)]
    pub by: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct Sent {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub at_ms: u64,
}

/// One comment as stored. Every field defaults and unknown keys are kept, so a file written by a
/// later build still opens.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub(crate) struct Record {
    pub id: u64,
    /// The checkout root.
    pub path: String,
    /// The directory the caller named, when it was not the root.
    pub via: Option<String>,
    pub checkpoint: Option<String>,
    pub revision: String,
    pub file: String,
    /// `new` or `old` (a removed line, numbered as in the base file).
    pub side: String,
    pub line: usize,
    pub count: usize,
    pub head_hash: String,
    pub block_hash: String,
    pub ctx_hash: String,
    pub ctx_n: usize,
    pub before_hash: String,
    pub before_n: usize,
    pub after_hash: String,
    pub after_n: usize,
    pub seam: usize,
    pub gap: usize,
    pub had: usize,
    /// The comment is on a file the diff deleted.
    pub gone: bool,
    pub quote: Vec<String>,
    pub hunk: Option<String>,
    pub text: String,
    pub author: String,
    pub agent: Option<String>,
    pub at_ms: u64,
    pub edited_ms: Option<u64>,
    pub resolved: Option<Resolved>,
    pub sent: Option<Sent>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A stored entry. One this build cannot read is kept as it is and left alone, so it never sets
/// the whole file aside (which also holds gates and trusted repositories).
#[derive(Serialize, Deserialize, Clone)]
#[serde(untagged)]
pub(crate) enum Stored {
    Known(Box<Record>),
    Other(Value),
}

impl Stored {
    pub(super) fn known(&self) -> Option<&Record> {
        match self {
            Stored::Known(r) => Some(r),
            Stored::Other(_) => None,
        }
    }

    pub(super) fn known_mut(&mut self) -> Option<&mut Record> {
        match self {
            Stored::Known(r) => Some(r),
            Stored::Other(_) => None,
        }
    }
}

/// Which comments a call may see.
pub(super) struct Scope {
    /// The checkout root, or the path as given when the checkout is gone.
    pub(super) root: PathBuf,
    key: String,
    /// The canonical form of the directory the caller named.
    named: String,
    root_ok: bool,
    unlimited: bool,
    /// There is a repository at `root`.
    pub(super) repo: bool,
}

impl Scope {
    pub(super) fn sees(&self, r: &Record) -> bool {
        let via = r.via.as_deref() == Some(self.named.as_str());
        (r.path == self.key && (self.root_ok || via))
            || (self.unlimited && (r.path == self.named || via))
    }
}

fn cp_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub(crate) fn file_ok(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 512
        && !f.starts_with('/')
        && !f.starts_with('-')
        && !f.split('/').any(|c| c == ".." || c.is_empty())
        && !f.chars().any(|c| c.is_control())
}

/// Bounded text without control, zero-width or bidirectional formatting characters; newlines and
/// tabs stay only when `multiline`.
pub(super) fn clean(s: &str, max: usize, multiline: bool) -> String {
    // The joiners stay: emoji and several scripts are written with them.
    let visible: String = s
        .chars()
        .filter(|c| !is_invisible(*c) || matches!(c, '\u{200C}' | '\u{200D}'))
        .collect();
    sanitize(&visible, max, multiline)
}

/// Text a person wrote, cleaned. Over [`MAX_TEXT`] bytes it is refused, never cut.
pub(super) fn bounded(raw: &str, what: &str) -> Result<String, ErrorBody> {
    let text = clean(raw, usize::MAX, true);
    if text.len() > MAX_TEXT {
        return Err(err(
            "limit",
            format!(
                "{what} is at most {MAX_TEXT} bytes; this one is {}",
                text.len()
            ),
        ));
    }
    Ok(text)
}

fn quote(lines: &[&str]) -> Vec<String> {
    lines
        .iter()
        .take(QUOTE_LINES)
        .map(|l| {
            clean(l, usize::MAX, true)
                .chars()
                .take(QUOTE_CHARS)
                .collect()
        })
        .collect()
}

/// The canonical form of `path`, also when its last parts no longer exist.
fn canonical(path: &Path) -> PathBuf {
    let mut rest = vec![];
    let mut at = path;
    loop {
        if let Ok(c) = std::fs::canonicalize(at) {
            return rest.iter().rev().fold(c, |p, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn full_hex(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The exact bytes of a blob (never trimmed: anchors are compared with the raw file). `None` when
/// there is no such blob.
fn blob(root: &Path, spec: &str) -> Result<Option<String>, ErrorBody> {
    let mut c = crate::gitsafe::command(root, crate::gitsafe::Profile::Read);
    c.args(crate::gitsafe::read_args(&["cat-file", "blob", spec]));
    let o = crate::childenv::run_output(c, crate::childenv::LOCAL_TIMEOUT, MAX_FILE)
        .map_err(|e| err("git_failed", format!("git: {e}")))?;
    if o.timed_out {
        return Err(err("git_failed", "git did not finish and was stopped"));
    }
    if !o.success() {
        return Ok(None);
    }
    if !o.complete {
        return Err(err("limit", "the file is too large to comment on"));
    }
    Ok(Some(String::from_utf8_lossy(&o.stdout).into_owned()))
}

/// The working file, unless it is gone, not a regular file, or reached through a link that leaves
/// the checkout.
fn working(root: &Path, file: &str) -> Option<String> {
    if !file_ok(file) {
        return None;
    }
    let path = root.join(file);
    let dir = std::fs::canonicalize(path.parent()?).ok()?;
    if !dir.starts_with(std::fs::canonicalize(root).ok()?) {
        return None;
    }
    let bytes = crate::private::read_regular(&path, MAX_FILE as u64)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn seam_of(r: &Record) -> anchor::Seam {
    anchor::Seam {
        before: r.before_hash.clone(),
        before_n: r.before_n,
        after: r.after_hash.clone(),
        after_n: r.after_n,
        at: r.seam,
        gap: r.gap,
        had: r.had,
    }
}

fn track_one(r: &Record, body: Option<&str>, heads: &OnceCell<Vec<String>>) -> Tracked {
    let lines: Option<Vec<&str>> = body.map(|b| b.lines().collect());
    let lines = lines.as_deref();
    let count = r.count.clamp(1, MAX_RANGE);
    if r.side != "old" {
        let want = anchor::Block {
            head: r.head_hash.clone(),
            block: r.block_hash.clone(),
            ctx: r.ctx_hash.clone(),
            ctx_n: r.ctx_n,
        };
        return anchor::track_block(lines, r.line, count, &want, heads);
    }
    if r.gone {
        // The whole file was removed: the comment stands while it stays removed.
        let (state, anchor) = match lines {
            None => (State::Current, "current"),
            Some(_) => (State::Outdated, "the removed file is back"),
        };
        return Tracked {
            state,
            line: r.line,
            anchor,
        };
    }
    anchor::track_seam(lines, r.line, count, &r.block_hash, &seam_of(r))
}

/// Tracks records against the working tree, reading each file once.
pub(super) fn track(root: &Path, records: Vec<Record>) -> Vec<(Record, Tracked)> {
    let mut files: HashMap<String, (Option<String>, OnceCell<Vec<String>>)> = HashMap::new();
    let there = root.is_dir();
    records
        .into_iter()
        .map(|r| {
            let (body, heads) = files
                .entry(r.file.clone())
                .or_insert_with(|| (working(root, &r.file), OnceCell::new()));
            let mut t = track_one(&r, body.as_deref(), heads);
            if !there {
                (t.state, t.anchor) = (State::Outdated, "the checkout is gone");
            }
            (r, t)
        })
        .collect()
}

/// The lines a comment covers now, 1-based and inclusive. Removed lines keep their base numbers.
pub(super) fn span(r: &Record, t: &Tracked) -> (usize, usize) {
    (t.line, t.line.saturating_add(r.count.max(1) - 1))
}

fn view(r: &Record, t: &Tracked) -> Value {
    let (line, end_line) = span(r, t);
    let outdated = t.state == State::Outdated;
    json!({"id": r.id, "revision": r.revision, "file": r.file,
        "side": if r.side == "old" { "old" } else { "new" },
        "line": line, "end_line": end_line, "original_line": r.line,
        "original_end_line": r.line.saturating_add(r.count.max(1) - 1),
        "hunk": r.hunk, "text": r.text, "quote": r.quote, "author": r.author, "agent": r.agent,
        "at_ms": r.at_ms, "edited_ms": r.edited_ms, "state": t.state.as_str(), "outdated": outdated,
        "hunk_changed": outdated || t.state == State::ChangedAround, "anchor": t.anchor,
        "resolved": r.resolved, "sent": r.sent, "checkpoint": r.checkpoint})
}

fn line_of(p: &Value, key: &str) -> Result<usize, ErrorBody> {
    p[key]
        .as_u64()
        .filter(|l| *l >= 1)
        .and_then(|l| usize::try_from(l).ok())
        .ok_or_else(|| err("invalid_params", format!("{key} must be >= 1")))
}

fn optional<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>, ErrorBody> {
    match &p[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(err("invalid_params", format!("{key} must be a string"))),
    }
}

fn id_of(p: &Value) -> Result<u64, ErrorBody> {
    p["id"]
        .as_u64()
        .ok_or_else(|| err("invalid_params", "id is required"))
}

/// The refusal at the cap. Comments outlive a removed worktree, which no window shows any more, so
/// a person is told which checkouts hold them; a grant only learns that the store is full.
fn full(comments: &[Stored]) -> ErrorBody {
    let mut held: BTreeMap<&str, usize> = BTreeMap::new();
    for r in comments.iter().filter_map(Stored::known) {
        *held.entry(r.path.as_str()).or_default() += 1;
    }
    let mut held: Vec<_> = held.into_iter().collect();
    held.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let places = if crate::access::current().unlimited() {
        held.iter()
            .take(5)
            .map(|(path, n)| format!(" {path} ({n})"))
            .collect::<Vec<_>>()
            .join(",")
    } else {
        String::new()
    };
    let most = if places.is_empty() {
        String::new()
    } else {
        format!("; most are in:{places}")
    };
    err(
        "limit",
        format!(
            "there are already {MAX_COMMENTS} review comments; list them by path with review.list and remove some with review.delete{most}"
        ),
    )
}

fn no_comment(id: u64) -> ErrorBody {
    err("not_found", format!("no comment {id} for this repository"))
}

/// Refuses what only a person may do (`review.edit`, `review.delete`).
fn person_only(action: &str) -> Result<(), ErrorBody> {
    if crate::access::current().is_grant() {
        return Err(err(
            "denied",
            format!(
                "{action} is for a person: an agent or a token may not change what was written"
            ),
        ));
    }
    Ok(())
}

impl Runtime {
    pub(super) fn x_cp_rev(path: &Path, cp: &str) -> Result<String, ErrorBody> {
        if !cp_ok(cp) {
            return Err(err("invalid_params", "bad checkpoint id"));
        }
        git_out(
            path,
            &[
                "rev-parse",
                "--verify",
                &crate::vcs::private_ref(format_args!("cp/{cp}^{{commit}}")),
            ],
        )
        .map_err(|_| err("not_found", format!("no checkpoint {cp}")))
    }

    /// What `p["path"]` lets this caller see. `need_root` (diff-tree comments, whole-repository
    /// calls and the changing actions) also requires the checkout root to be authorized, so a
    /// grant for one directory gains no sibling files. Without a repository there (the checkout
    /// is gone) only an unlimited caller gets a scope, matched by the stored path.
    pub(super) fn x_review_scope(&self, p: &Value, need_root: bool) -> Result<Scope, ErrorBody> {
        let allowed = self.authorize_repo(&PathBuf::from(req_str(p, "path")?))?;
        let unlimited = crate::access::current().unlimited();
        let named = canonical(&allowed);
        let found = named.is_dir().then(|| crate::vcs::root_of(&named).ok());
        let (root, repo, root_ok) = match found.flatten() {
            Some(root) => {
                let authorized = if root == named {
                    Ok(root.clone())
                } else {
                    self.authorize_repo(&root)
                };
                match authorized {
                    Ok(_) => (root, true, true),
                    Err(e) if need_root => return Err(e),
                    Err(_) => (root, true, false),
                }
            }
            None if unlimited => (named.clone(), false, true),
            None => return Err(err("not_found", "not a git repository")),
        };
        Ok(Scope {
            key: root.to_string_lossy().into_owned(),
            named: named.to_string_lossy().into_owned(),
            root,
            root_ok,
            unlimited,
            repo,
        })
    }

    /// A copy of the stored comments, so nothing is read or run under the data lock.
    pub(super) fn x_review_records(&self) -> Vec<Record> {
        self.review_file()
            .d
            .locked()
            .review_comments
            .iter()
            .filter_map(|c| c.known().cloned())
            .collect()
    }

    pub(super) fn x_review_comment(self: &Arc<Self>, p: &Value) -> CallResult {
        let checkpoint = optional(p, "checkpoint")?;
        let tree = optional(p, "tree")?;
        if checkpoint.is_some() == tree.is_some() {
            return Err(err("invalid_params", "give checkpoint or tree, not both"));
        }
        let side = optional(p, "side")?.unwrap_or("new");
        if !matches!(side, "new" | "old") || (side == "old" && tree.is_none()) {
            return Err(err(
                "invalid_params",
                "side is new or old, and old needs tree and base",
            ));
        }
        let file = req_str(p, "file")?;
        let line = line_of(p, "line")?;
        let end = match p["end_line"] {
            Value::Null => line,
            _ => line_of(p, "end_line")?,
        };
        // The checkpoint form cut over-long text before there was a diff form, and still does.
        let raw = req_str(p, "text")?;
        let text = match tree {
            Some(_) => bounded(raw, "a comment")?,
            None => clean(raw, MAX_TEXT, true),
        };
        if !file_ok(file) || text.is_empty() {
            return Err(err("invalid_params", "bad file or empty text"));
        }
        if end < line {
            return Err(err("invalid_params", "end_line is before line"));
        }
        if end - line >= MAX_RANGE {
            return Err(err(
                "limit",
                format!("a comment covers at most {MAX_RANGE} lines"),
            ));
        }
        let scope = self.x_review_scope(p, tree.is_some())?;
        if !scope.repo {
            return Err(err("not_found", "not a git repository"));
        }
        let mut record = Record {
            path: scope.key.clone(),
            via: (scope.named != scope.key).then(|| scope.named.clone()),
            checkpoint: checkpoint.map(String::from),
            file: file.into(),
            side: side.into(),
            line,
            count: end - line + 1,
            hunk: p["hunk"].as_str().map(|h| clean(h, 200, false)),
            text,
            author: clean(p["author"].as_str().unwrap_or("client"), 48, false),
            agent: p["agent"].as_str().map(|a| clean(a, 64, false)),
            at_ms: now_ms(),
            ..Record::default()
        };
        match (checkpoint, tree) {
            (Some(cp), _) => anchor_checkpoint(&scope.root, cp, &mut record)?,
            (None, Some(tree)) => anchor_diff(&scope.root, tree, p, &mut record)?,
            (None, None) => return Err(err("invalid_params", "give checkpoint or tree")),
        }
        let id = self.x_review_add(record.clone())?;
        let t = track_one(
            &record,
            working(&scope.root, &record.file).as_deref(),
            &OnceCell::new(),
        );
        Ok(
            json!({"id": id, "checkpoint": checkpoint, "revision": record.revision, "file": file,
            "line": line, "end_line": end, "side": side, "state": t.state.as_str()}),
        )
    }

    fn x_review_add(&self, mut record: Record) -> Result<u64, ErrorBody> {
        let file = self.review_file();
        let id = {
            let mut d = file.edit()?;
            if d.review_comments.len() >= MAX_COMMENTS {
                return Err(full(&d.review_comments));
            }
            let highest = d
                .review_comments
                .iter()
                .filter_map(|c| c.known().map(|r| r.id))
                .max()
                .unwrap_or(0);
            let id = d.review_next_id.unwrap_or(0).max(highest).saturating_add(1);
            d.review_next_id = Some(id);
            record.id = id;
            d.review_comments.push(Stored::Known(Box::new(record)));
            id
        };
        file.commit()?;
        Ok(id)
    }

    pub(super) fn x_review_list(self: &Arc<Self>, p: &Value) -> CallResult {
        let checkpoint = optional(p, "checkpoint")?;
        let scope = self.x_review_scope(p, checkpoint.is_none())?;
        if let Some(cp) = checkpoint {
            Self::x_cp_rev(&scope.root, cp)?;
        }
        let mut all = self.x_review_records();
        all.retain(|r| {
            scope.sees(r) && checkpoint.is_none_or(|cp| r.checkpoint.as_deref() == Some(cp))
        });
        all.sort_by_key(|r| r.id);
        let total = all.len();
        let number = |key: &str| p[key].as_u64().and_then(|n| usize::try_from(n).ok());
        let offset = number("offset").unwrap_or(0).min(total);
        let limit = number("limit").unwrap_or(MAX_COMMENTS).max(1);
        let page: Vec<Record> = all.into_iter().skip(offset).take(limit).collect();
        let (mut comments, mut size) = (vec![], 0);
        for (r, t) in track(&scope.root, page) {
            let v = view(&r, &t);
            size += v.to_string().len() + 1;
            if size > PAGE_BYTES && !comments.is_empty() {
                break;
            }
            comments.push(v);
        }
        let end = offset + comments.len();
        let more = end < total;
        // Only the repository-wide form, for a caller that sees the whole checkout.
        let since = (checkpoint.is_none() && scope.repo && scope.root_ok)
            .then(|| crate::vcs::worktree::sent_since(&scope.root))
            .flatten();
        Ok(
            json!({"checkpoint": checkpoint, "comments": comments, "total": total, "offset": offset,
            "more": more, "next": more.then_some(end), "since": since}),
        )
    }

    /// Changes comment `id` of `p["path"]` in place with `f`, which says whether anything
    /// changed; a change is on disk before the reply.
    fn x_review_change(
        &self,
        p: &Value,
        f: impl FnOnce(&mut Record) -> bool,
    ) -> Result<u64, ErrorBody> {
        let id = id_of(p)?;
        let scope = self.x_review_scope(p, true)?;
        let file = self.review_file();
        let changed = {
            let mut d = file.edit()?;
            let record = d
                .review_comments
                .iter_mut()
                .filter_map(Stored::known_mut)
                .find(|r| r.id == id && scope.sees(r))
                .ok_or_else(|| no_comment(id))?;
            f(record)
        };
        if changed {
            file.commit()?;
        }
        Ok(id)
    }

    pub(super) fn x_review_edit(self: &Arc<Self>, p: &Value) -> CallResult {
        person_only("review.edit")?;
        let text = bounded(req_str(p, "text")?, "a comment")?;
        if text.is_empty() {
            return Err(err("invalid_params", "empty text"));
        }
        let id = self.x_review_change(p, |r| {
            // Later than any send of the old text, so it reads as unsent.
            let sent = r.sent.as_ref().map_or(0, |s| s.at_ms.saturating_add(1));
            r.edited_ms = Some(now_ms().max(sent));
            r.text = text;
            true
        })?;
        Ok(json!({"id": id, "updated": true}))
    }

    pub(super) fn x_review_resolve(self: &Arc<Self>, p: &Value) -> CallResult {
        let resolved = match &p["resolved"] {
            Value::Null => true,
            Value::Bool(b) => *b,
            _ => return Err(err("invalid_params", "resolved must be true or false")),
        };
        let by = if crate::access::current().is_grant() {
            "grant"
        } else {
            "person"
        };
        let id = self.x_review_change(p, |r| {
            if r.resolved.is_some() == resolved {
                return false;
            }
            r.resolved = resolved.then(|| Resolved {
                at_ms: now_ms(),
                by: by.into(),
            });
            true
        })?;
        Ok(json!({"id": id, "resolved": resolved}))
    }

    /// `review.fixed`: the agent in a pane marks comments that were sent to its own run. Only the
    /// pane's own credential (or its process ancestry) speaks for that session: a person, an
    /// issued token, an approved call and another machine's grant are refused.
    pub(super) fn x_review_fixed(self: &Arc<Self>, p: &Value) -> CallResult {
        let session = req_str(p, "session")?;
        if self.caller_pane_token_session().as_deref() != Some(session) {
            return Err(err(
                "denied",
                "review.fixed is for the agent in its own pane; a person uses review.resolve",
            ));
        }
        let mut ids: Vec<u64> = p["ids"]
            .as_array()
            .filter(|a| (1..=MAX_COMMENTS).contains(&a.len()))
            .and_then(|a| a.iter().map(Value::as_u64).collect())
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    format!("ids must be 1 to {MAX_COMMENTS} comment ids"),
                )
            })?;
        ids.sort_unstable();
        ids.dedup();
        let run = self
            .agents
            .locked()
            .values()
            .find(|a| a.session == session)
            .map(|a| a.run.id.clone());
        // Read before the records: a send records its mark before it stops being under way.
        let under_way = run
            .as_deref()
            .map(|run| self.x_being_sent(run))
            .unwrap_or_default();
        let file = self.review_file();
        let (mut resolved, mut mine, mut changed) = (vec![], false, false);
        {
            let mut d = file.edit()?;
            for r in d
                .review_comments
                .iter_mut()
                .filter_map(Stored::known_mut)
                .filter(|r| ids.contains(&r.id))
            {
                let recorded = r
                    .sent
                    .as_ref()
                    .filter(|s| Some(&s.run_id) == run.as_ref())
                    .map(|s| s.at_ms);
                let being_sent = under_way.iter().filter(|(id, _)| *id == r.id);
                let Some(sent_at) = being_sent.map(|(_, at)| *at).chain(recorded).max() else {
                    continue;
                };
                mine = true;
                // A person's mark stays theirs.
                if r.resolved.is_some() {
                    resolved.push(r.id);
                } else if r.edited_ms.is_none_or(|edited| edited <= sent_at) {
                    r.resolved = Some(Resolved {
                        at_ms: now_ms(),
                        by: "agent".into(),
                    });
                    resolved.push(r.id);
                    changed = true;
                }
            }
        }
        if !mine {
            // Unknown ids and other runs' ids look the same.
            return Err(err(
                "not_found",
                "none of these comments was sent to this agent",
            ));
        }
        if changed {
            file.commit()?;
        }
        resolved.sort_unstable();
        let refused: Vec<u64> = ids
            .into_iter()
            .filter(|id| !resolved.contains(id))
            .collect();
        Ok(json!({"resolved": resolved, "refused": refused}))
    }

    pub(super) fn x_review_delete(self: &Arc<Self>, p: &Value) -> CallResult {
        person_only("review.delete")?;
        let id = id_of(p)?;
        let scope = self.x_review_scope(p, true)?;
        let file = self.review_file();
        let emptied = {
            let mut d = file.edit()?;
            let found = d
                .review_comments
                .iter()
                .position(|c| c.known().is_some_and(|r| r.id == id && scope.sees(r)))
                .ok_or_else(|| no_comment(id))?;
            let path = d
                .review_comments
                .remove(found)
                .known()
                .map(|r| r.path.clone());
            path.filter(|path| {
                !d.review_comments
                    .iter()
                    .filter_map(Stored::known)
                    .any(|r| &r.path == path)
            })
        };
        file.commit()?;
        // The last comment of a checkout takes the snapshot of the last send with it.
        if let Some(root) = emptied.map(PathBuf::from) {
            let _ = crate::vcs::worktree::drop_sent(&root, &root);
        }
        Ok(json!({"id": id, "deleted": true}))
    }
}

fn too_short(file: &str, lines: usize, what: &str) -> ErrorBody {
    err(
        "invalid_params",
        format!("{file} has {lines} lines in {what}"),
    )
}

/// Anchors a new-side block of `body` onto `record`.
fn anchor_new(body: &str, what: &str, record: &mut Record) -> Result<(), ErrorBody> {
    let lines: Vec<&str> = body.lines().collect();
    let start = record.line - 1;
    let end = start.saturating_add(record.count);
    if end > lines.len() {
        return Err(too_short(&record.file, lines.len(), what));
    }
    let b = anchor::block(&lines, start, record.count);
    record.head_hash = b.head;
    record.block_hash = b.block;
    record.ctx_hash = b.ctx;
    record.ctx_n = b.ctx_n;
    record.quote = quote(&lines[start..end]);
    Ok(())
}

fn anchor_checkpoint(root: &Path, cp: &str, record: &mut Record) -> Result<(), ErrorBody> {
    record.revision = Runtime::x_cp_rev(root, cp)?;
    let body = blob(root, &format!("{}:{}", record.revision, record.file))?.ok_or_else(|| {
        err(
            "not_found",
            format!("{} is not in checkpoint {cp}", record.file),
        )
    })?;
    anchor_new(&body, "this checkpoint", record)
}

/// `id` as given by `changes.get`, still present and of the right kind.
fn object(root: &Path, id: &str, kind: &str) -> Result<(), ErrorBody> {
    if !full_hex(id) {
        return Err(err(
            "invalid_params",
            format!("{kind} must be a full object id"),
        ));
    }
    match git_out(root, &["cat-file", "-t", id]) {
        Ok(found) if found == kind => Ok(()),
        _ => Err(err(
            "stale",
            "the diff these lines came from is gone; reload the changes and comment again",
        )),
    }
}

/// The name `file` had in `base` when the diff renamed it.
fn renamed_from(root: &Path, base: &str, tree: &str, file: &str) -> Result<String, ErrorBody> {
    let names = git_out(
        root,
        &["diff", "--name-status", "-M", "-z", base, tree, "--"],
    )
    .map_err(|e| err("git_failed", e))?;
    let mut words = names.split('\0');
    while let Some(status) = words.next() {
        let Some(first) = words.next() else { break };
        if status.starts_with('R') || status.starts_with('C') {
            let second = words.next().unwrap_or_default();
            if status.starts_with('R') && second == file {
                return Ok(first.into());
            }
        }
    }
    Ok(file.into())
}

fn anchor_diff(root: &Path, tree: &str, p: &Value, record: &mut Record) -> Result<(), ErrorBody> {
    object(root, tree, "tree")?;
    let file = record.file.clone();
    let in_tree = blob(root, &format!("{tree}:{file}"))?;
    let missing = |what: &str| err("not_found", format!("{file} is not in {what}"));
    if record.side != "old" {
        record.revision = tree.into();
        let body = in_tree.ok_or_else(|| missing("that diff"))?;
        return anchor_new(&body, "that diff", record);
    }
    let base = req_str(p, "base")?;
    object(root, base, "commit")?;
    record.revision = base.into();
    let old_name = renamed_from(root, base, tree, &file)?;
    let body = blob(root, &format!("{base}:{old_name}"))?.ok_or_else(|| missing("the base"))?;
    let lines: Vec<&str> = body.lines().collect();
    let start = record.line - 1;
    let end = start.saturating_add(record.count);
    if end > lines.len() {
        return Err(too_short(&file, lines.len(), "the base"));
    }
    let removed = &lines[start..end];
    record.quote = quote(removed);
    record.block_hash = super::sha_hex(&[&removed.join("\n")]);
    let Some(new) = in_tree else {
        record.gone = true;
        return Ok(());
    };
    let diff = git_out(
        root,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--text",
            "-U0",
            &format!("{base}:{old_name}"),
            &format!("{tree}:{file}"),
        ],
    )
    .map_err(|e| err("git_failed", e))?;
    let new: Vec<&str> = new.lines().collect();
    let seam = anchor::seam(
        &anchor::hunks(&diff),
        record.line,
        record.line + record.count - 1,
        removed,
        &new,
    )
    .ok_or_else(|| err("invalid_params", "the diff did not remove those lines"))?;
    record.before_hash = seam.before;
    record.before_n = seam.before_n;
    record.after_hash = seam.after;
    record.after_n = seam.after_n;
    record.seam = seam.at;
    record.gap = seam.gap;
    record.had = seam.had;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_this_build_cannot_read_is_kept_and_unknown_keys_survive() {
        let stored: Vec<Stored> = serde_json::from_value(json!([
            {"id": 1, "path": "/r", "later": true, "resolved": {"by": "someone-new", "at_ms": 2}},
            {"id": "not a number"},
            {"id": 3, "line": -4},
            7,
        ]))
        .unwrap();
        assert_eq!(stored.iter().filter_map(Stored::known).count(), 1);
        let back = serde_json::to_value(&stored).unwrap();
        assert_eq!(back[0]["later"], true);
        assert_eq!(back[0]["resolved"]["by"], "someone-new");
        assert_eq!(back[1], json!({"id": "not a number"}));
        assert_eq!(back[3], 7);
    }

    #[test]
    fn hidden_characters_are_stripped_and_tabs_stay_in_multiline_text() {
        assert_eq!(clean("a\u{202E}b\tc\u{1b}\nd", 100, true), "ab\tc\nd");
        assert_eq!(clean("a\tb\nc", 100, false), "abc");
        assert_eq!(quote(&["\tx\u{2066}y"]), ["\txy"]);
    }
}
