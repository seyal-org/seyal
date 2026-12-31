//! Code review comments on the Changes diff: what `review.list` answered, how diff rows map to
//! file line numbers, what a selection stands for, and where the footer strip and the comment list
//! sit. Pure; the drawing is in `panels/right/review_draw.rs`, the calls, keys and clicks in
//! `panel_ctl/review.rs`, and the two forms in `app/review_flow.rs`.
//!
//! Diff text and comment text are untrusted: everything kept is made printable and bounded.

use super::right::{ChipTone, DIFF_HEAD, DIFF_LINE, RightLayout};
use super::*;
use crate::app::kit;

/// The footer strip's height.
pub(in crate::app) const FOOTER: f32 = 30.0;
/// The list's header (title and Back).
pub(in crate::app) const LIST_HEAD: f32 = 26.0;
/// One comment row of the list: its first line, then where it is and how it stands. The chosen
/// one has a third line for its buttons.
pub(in crate::app) const COMMENT_ROW: f32 = 50.0;
const COMMENT_BUTTONS: f32 = 26.0;
/// Left of the diff text: the comment dot and the `+`.
pub(in crate::app) const GUTTER: f32 = 10.0;
/// A card in the side panel starts this far in.
pub(in crate::app) const PANEL_INSET: f32 = 8.0;
/// Core keeps at most 256 comments; more than this is not listed.
const MAX_COMMENTS: usize = 512;
/// What the person can write in one comment.
pub(in crate::app) const MAX_COMMENT_BYTES: usize = 2000;
pub(in crate::app) const OFF_NOTE: &str = "Comments are off: agent features are disabled";
/// The label of a comment whose old-side lines belong to another base.
pub(in crate::app) const EARLIER: &str = "Made on an earlier version";

/// Where a comment's lines are now, as Core tracks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Anchor {
    Current,
    Moved,
    ChangedAround,
    Outdated,
}

impl Anchor {
    /// What happened to the code, in words; nothing while it is as it was.
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::Current => "",
            Self::Moved => "Moved",
            Self::ChangedAround => "Nearby code changed",
            Self::Outdated => "Code changed since",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Comment {
    pub id: u64,
    pub file: String,
    /// The new side of the diff; otherwise the old side (removed lines).
    pub new_side: bool,
    pub line: u64,
    pub end_line: u64,
    /// Kept with its newlines for editing; drawn by its first line.
    pub text: String,
    pub anchor: Anchor,
    /// Resolved: true when an agent did it (anyone but the person).
    pub resolved: Option<bool>,
    /// Who resolved it, when not the person.
    pub resolved_by: String,
    pub sent: Option<(String, u64)>,
    /// The run it was sent to; empty when not known.
    pub sent_run: String,
    pub edited_ms: Option<u64>,
    /// When it was last reopened.
    pub reopened_ms: Option<u64>,
    /// The base commit the comment was made on.
    pub revision: String,
    /// An old-side comment made on another base than the diff on screen: its line numbers name
    /// nothing there, so it marks no row. It stays listed, editable and sendable.
    pub elsewhere: bool,
}

impl Comment {
    /// Who fixed it: Core says only `agent` for the run it was sent to, so that run's name.
    pub(in crate::app) fn fixer(&self) -> &str {
        match &self.sent {
            Some((agent, _)) if self.resolved_by == "agent" => agent,
            _ => &self.resolved_by,
        }
    }

    /// Where it is, how it stands and what became of it, for a screen reader.
    pub(in crate::app) fn spoken(&self) -> String {
        [self.location().as_str(), self.anchor.label(), &self.meta()]
            .into_iter()
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(". ")
    }

    /// Only what needs saying beside the text, with its tone.
    pub(in crate::app) fn chips(&self) -> Vec<(String, ChipTone)> {
        let mut out = Vec::new();
        match self.resolved {
            Some(true) => out.push((format!("Fixed by {}", self.fixer()), ChipTone::Run)),
            Some(false) => out.push(("Resolved".into(), ChipTone::Run)),
            None => {
                let tone = match self.anchor {
                    Anchor::Current => None,
                    Anchor::Moved => Some(ChipTone::Work),
                    Anchor::ChangedAround => Some(ChipTone::Need),
                    Anchor::Outdated => Some(ChipTone::Need),
                };
                if let Some(tone) = tone {
                    out.push((self.anchor.label().into(), tone));
                }
                if let Some((agent, _)) = &self.sent
                    && !self.unsent()
                {
                    out.push((format!("Sent to {agent}"), ChipTone::Work));
                }
            }
        }
        if self.elsewhere {
            out.push((EARLIER.into(), ChipTone::Need));
        }
        out
    }

    /// Not yet sent, or edited or reopened since it was.
    pub(in crate::app) fn unsent(&self) -> bool {
        match &self.sent {
            None => true,
            Some((_, at)) => [self.edited_ms, self.reopened_ms]
                .iter()
                .any(|changed| changed.is_some_and(|ms| ms > *at)),
        }
    }

    /// Whether Send takes it: open, still anchored and unsent.
    pub(in crate::app) fn sendable(&self) -> bool {
        self.resolved.is_none() && self.anchor != Anchor::Outdated && self.unsent()
    }

    pub(in crate::app) fn location(&self) -> String {
        let range = if self.end_line > self.line {
            format!("{}-{}", self.line, self.end_line)
        } else {
            self.line.to_string()
        };
        let side = if self.new_side { "" } else { " (removed)" };
        format!("{}:{range}{side}", self.file)
    }

    pub(in crate::app) fn first_line(&self) -> String {
        plain(self.text.lines().next().unwrap_or(""), 200)
    }

    /// The row's third line: who resolved it, else where it went.
    pub(in crate::app) fn meta(&self) -> String {
        let meta = match (self.resolved, &self.sent) {
            (Some(true), _) => return format!("Fixed by {}", self.fixer()),
            (Some(false), _) => return "Resolved".into(),
            (None, Some((agent, at))) if self.reopened_ms.is_some_and(|ms| ms > *at) => {
                format!("Sent to {agent}, reopened since")
            }
            (None, Some((agent, _))) if self.unsent() => format!("Sent to {agent}, edited since"),
            (None, Some((agent, _))) => format!("Sent to {agent}"),
            (None, None) => "Not sent".into(),
        };
        match (self.elsewhere, self.sent.is_some()) {
            (false, _) => meta,
            (true, false) => EARLIER.into(),
            (true, true) => format!("{meta} \u{b7} {EARLIER}"),
        }
    }
}

/// The comments of a `review.list` answer. A row whose file name or id cannot be used as written
/// is left out.
pub(in crate::app) fn parse_comments(value: &Value) -> Vec<Comment> {
    value["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_COMMENTS)
        .filter_map(|c| {
            let file = path(c["file"].as_str()?);
            let line = c["line"].as_u64()?;
            let anchor = match c["state"].as_str() {
                Some("moved") => Anchor::Moved,
                Some("changed_around") => Anchor::ChangedAround,
                Some("outdated") => Anchor::Outdated,
                _ if c["outdated"] == true => Anchor::Outdated,
                _ => Anchor::Current,
            };
            let text: String = crate::app::form::clean_multiline(c["text"].as_str()?)
                .chars()
                .take(MAX_COMMENT_BYTES)
                .collect();
            (!file.is_empty()).then(|| Comment {
                id: c["id"].as_u64().unwrap_or(0),
                file,
                new_side: c["side"] != "old",
                line,
                end_line: c["end_line"].as_u64().unwrap_or(line).max(line),
                text,
                anchor,
                resolved: c["resolved"]
                    .is_object()
                    .then(|| c["resolved"]["by"] != "person"),
                resolved_by: plain(c["resolved"]["by"].as_str().unwrap_or("an agent"), 48),
                sent: c["sent"].is_object().then(|| {
                    (
                        plain(c["sent"]["agent"].as_str().unwrap_or("an agent"), 48),
                        c["sent"]["at_ms"].as_u64().unwrap_or(0),
                    )
                }),
                sent_run: plain(c["sent"]["run_id"].as_str().unwrap_or(""), 128),
                edited_ms: c["edited_ms"].as_u64(),
                reopened_ms: c["reopened_ms"].as_u64(),
                revision: plain(c["revision"].as_str().unwrap_or(""), 64),
                elsewhere: false,
            })
        })
        .filter(|c| c.id != 0)
        .collect()
}

// ------------------------------------------------------------ line numbers

/// The file line numbers of one diff row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct LineNo {
    /// Which hunk the row belongs to, from 0.
    pub hunk: usize,
    pub old: Option<u64>,
    pub new: Option<u64>,
}

/// `@@ -a,b +c,d @@` as the first old and new line numbers.
fn hunk_start(header: &str) -> (u64, u64) {
    let mut old = 0;
    let mut new = 0;
    for word in header.split_whitespace().skip(1).take(2) {
        let number = word[1..]
            .split(',')
            .next()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0);
        match word.chars().next() {
            Some('-') => old = number,
            Some('+') => new = number,
            _ => {}
        }
    }
    (old, new)
}

/// The numbers of the rows [`diff_lines`] returned. `\ No newline at end of file` has none.
pub(in crate::app) fn line_numbers(lines: &[(DiffKind, String)]) -> Vec<LineNo> {
    let (mut old, mut new, mut hunk) = (0u64, 0u64, 0usize);
    let mut started = false;
    lines
        .iter()
        .map(|(kind, text)| {
            let mut no = LineNo {
                hunk,
                ..LineNo::default()
            };
            match kind {
                DiffKind::Hunk => {
                    hunk += usize::from(started);
                    started = true;
                    (old, new) = hunk_start(text);
                    no.hunk = hunk;
                }
                DiffKind::Add => {
                    no.new = Some(new);
                    new = new.saturating_add(1);
                }
                DiffKind::Del => {
                    no.old = Some(old);
                    old = old.saturating_add(1);
                }
                DiffKind::Context if text.starts_with('\\') => {}
                DiffKind::Context => {
                    no.old = Some(old);
                    no.new = Some(new);
                    old = old.saturating_add(1);
                    new = new.saturating_add(1);
                }
            }
            no
        })
        .collect()
}

/// Whether a comment can sit on this row (or, for `@@`, on its hunk).
pub(in crate::app) fn commentable(no: LineNo) -> bool {
    no.old.is_some() || no.new.is_some()
}

/// The rows of hunk `hunk`, without its `@@` header.
pub(in crate::app) fn hunk_rows(
    lines: &[(DiffKind, String)],
    nos: &[LineNo],
    hunk: usize,
) -> Option<(usize, usize)> {
    let inside = |i: &usize| nos[*i].hunk == hunk && lines[*i].0 != DiffKind::Hunk;
    let first = (0..nos.len()).find(inside)?;
    let last = (0..nos.len()).rev().find(inside)?;
    Some((first, last))
}

/// `to` kept inside the hunk `from` is in, moving back towards `from`.
pub(in crate::app) fn within_hunk(nos: &[LineNo], from: usize, to: usize) -> usize {
    let (Some(start), last) = (nos.get(from), nos.len().saturating_sub(1)) else {
        return from;
    };
    let mut to = to.min(last);
    while to != from && nos[to].hunk != start.hunk {
        if to > from {
            to -= 1;
        } else {
            to += 1;
        }
    }
    to
}

/// What a comment on the rows `anchor..=at` is made of.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Target {
    pub new_side: bool,
    pub line: u64,
    pub end_line: u64,
    /// The `@@` header, when the selection is the whole hunk.
    pub hunk: Option<String>,
    /// The first selected row, for the form's description.
    pub quote: String,
}

/// The side and line range of a selection. Any context or added row makes it the new side; all
/// removed rows the old side. A selection never crosses hunks.
pub(in crate::app) fn target(
    lines: &[(DiffKind, String)],
    nos: &[LineNo],
    anchor: usize,
    at: usize,
) -> Option<Target> {
    target_side(lines, nos, anchor, at, None)
}

/// [`target`] for a drag side by side: only the lines of the half it was made on (`right` is
/// the new file's) count.
pub(in crate::app) fn target_side(
    lines: &[(DiffKind, String)],
    nos: &[LineNo],
    anchor: usize,
    at: usize,
    right: Option<bool>,
) -> Option<Target> {
    if anchor >= lines.len() {
        return None;
    }
    let at = within_hunk(nos, anchor, at);
    // A selection that starts on the header is the whole hunk.
    let (lo, hi) = if lines[anchor].0 == DiffKind::Hunk || lines[at].0 == DiffKind::Hunk {
        hunk_rows(lines, nos, nos[anchor].hunk)?
    } else {
        (anchor.min(at), anchor.max(at))
    };
    let other = right.map(|right| if right { DiffKind::Del } else { DiffKind::Add });
    let kept = || (lo..=hi).filter(|&i| Some(lines[i].0) != other);
    let new_side = kept().any(|i| nos[i].new.is_some());
    let number = |i: usize| if new_side { nos[i].new } else { nos[i].old };
    let line = kept().filter_map(number).min()?;
    let end_line = kept().filter_map(number).max()?;
    let whole = hunk_rows(lines, nos, nos[lo].hunk) == Some((lo, hi))
        && hi > lo
        && kept().count() == hi - lo + 1;
    let first = kept().next()?;
    let hunk = whole
        .then(|| {
            (0..lo)
                .rev()
                .find(|i| lines[*i].0 == DiffKind::Hunk)
                .map(|i| plain(&lines[i].1, 200))
        })
        .flatten();
    Some(Target {
        new_side,
        line,
        end_line,
        hunk,
        quote: plain(&lines[first].1, 120),
    })
}

/// Whether `comment` marks the row with these numbers in `file`. An outdated one marks nothing.
pub(in crate::app) fn marks(comment: &Comment, file: &str, kind: DiffKind, no: LineNo) -> bool {
    let number = match (comment.new_side, kind) {
        (true, _) => no.new,
        (false, DiffKind::Del) => no.old,
        _ => None,
    };
    comment.anchor != Anchor::Outdated
        && !comment.elsewhere
        && comment.file == file
        && number.is_some_and(|n| n >= comment.line && n <= comment.end_line)
}

/// The row a comment's line is on, for jumping to it.
pub(in crate::app) fn row_of(comment: &Comment, nos: &[LineNo]) -> Option<usize> {
    if comment.elsewhere {
        return None;
    }
    nos.iter()
        .position(|no| (if comment.new_side { no.new } else { no.old }) == Some(comment.line))
}

/// A diff row in words, for the screen reader and announcements.
pub(in crate::app) fn row_words(
    lines: &[(DiffKind, String)],
    nos: &[LineNo],
    at: usize,
    comments: &[Comment],
    file: &str,
) -> String {
    let (Some((kind, text)), Some(no)) = (lines.get(at), nos.get(at)) else {
        return String::new();
    };
    let what = match (kind, no.new, no.old) {
        (DiffKind::Hunk, ..) => return hunk_label(text),
        (DiffKind::Add, Some(n), _) => format!("Added line {n}"),
        (DiffKind::Del, _, Some(n)) => format!("Removed line {n}"),
        (_, Some(n), _) => format!("Line {n}"),
        _ => "Note".into(),
    };
    let body = plain(text.get(1..).unwrap_or(""), 160);
    let commented = comments
        .iter()
        .find(|c| marks(c, file, *kind, *no))
        .map_or_else(String::new, |c| {
            format!(", has comment: {}", c.first_line())
        });
    format!("{what}: {body}{commented}")
}

// ------------------------------------------------------------------ state

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) enum Mode {
    /// No key mode: the panel behaves as without comments.
    #[default]
    Normal,
    /// The line cursor (`M`): `at` is a diff row; `anchor` starts a range.
    Cursor { at: usize, anchor: Option<usize> },
    /// The comment list replaces the diff tray.
    List {
        sel: usize,
        first: usize,
        /// Delete was pressed once on this comment.
        armed: Option<u64>,
    },
}

/// The review side of the Changes view. Belongs to one checkout (`repo`).
#[derive(Debug, Default)]
pub(in crate::app) struct ReviewState {
    pub repo: String,
    /// The snapshot and base commit of the diff on screen; empty when Core gave none.
    pub tree: String,
    pub base: String,
    pub comments: Vec<Comment>,
    /// Agent features are off (`review.*` answers `disabled`).
    pub off: bool,
    /// The person tried to comment while off: the footer says why.
    pub off_shown: bool,
    /// The outcome of the last send or change, shown in the footer until the next key or click.
    pub status: Option<String>,
    pub mode: Mode,
    /// A mouse selection: (anchor row, other end) in the selected file's diff.
    pub select: Option<(usize, usize)>,
    /// A press on a diff line that is held down.
    pub drag: Option<Drag>,
    /// The box a comment is written in; closed with text, the draft kept.
    pub composer: Option<composer::Composer>,
    /// The Send sheet, while it is up.
    pub sheet: Option<sheet::SendSheet>,
    /// The sends Core has not answered yet, one per checkout. Kept apart from the sheet, which
    /// may be closed.
    pub sending: Vec<Sending>,
    /// Checkouts whose last send failed, with the last request made before it was known:
    /// what was sent is unknown until a listing asked for later succeeds.
    pub unconfirmed: Vec<(String, u64)>,
    /// An input method's unfinished text, shown in the box while it has the keys.
    pub preedit: String,
    /// Identifies the list request, agent reading and form call whose answer is wanted.
    pub ticket: u64,
    pub list_ticket: u64,
    pub agents_ticket: u64,
    /// A list request is on its way; another reading asked meanwhile.
    pub listing: bool,
    pub list_again: bool,
    /// The last listing of this checkout that worked.
    pub listed_ticket: u64,
    /// Where the last send of this checkout started from, as `review.list` says.
    pub since: Option<Since>,
    /// The Changes view shows only what changed after that send.
    pub show_since: bool,
    /// The params that put the last undone hunk back.
    pub undo: Option<Value>,
    /// An undo or put-back is on its way.
    pub reverting: bool,
    /// The wide review view.
    pub view: ViewState,
}

/// A `review.send` on its way.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Sending {
    pub ticket: u64,
    pub repo: String,
}

pub(in crate::app) const SENDING: &str = "Sending\u{2026}";

/// The starting point the last send recorded.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Since {
    pub begin: String,
    pub at_ms: u64,
}

/// The `since` of a `review.list` answer.
pub(in crate::app) fn parse_since(value: &Value) -> Option<Since> {
    let begin = value["since"]["begin"].as_str()?;
    let at_ms = value["since"]["at_ms"].as_u64()?;
    (!begin.is_empty() && begin.len() <= 128 && !begin.chars().any(char::is_control)).then(|| {
        Since {
            begin: begin.to_owned(),
            at_ms,
        }
    })
}

impl ReviewState {
    /// Starts over for another checkout; tickets keep counting so no old answer matches.
    pub(in crate::app) fn reset(&mut self, repo: &str) {
        let ticket = self.ticket;
        // What the person is writing or waiting for outlives a change of checkout: the box
        // (put aside just before by the window when it had no keys), the sheet and the send.
        let composer = self.composer.take();
        let sheet = self.sheet.take();
        let sending = std::mem::take(&mut self.sending);
        let unconfirmed = std::mem::take(&mut self.unconfirmed);
        *self = Self {
            repo: repo.to_owned(),
            ticket,
            composer,
            sheet,
            sending,
            unconfirmed,
            ..Self::default()
        };
    }

    /// Another file's diff shows: rows chosen in the last one mean nothing here.
    pub(in crate::app) fn file_changed(&mut self) {
        self.select = None;
        self.drag = None;
        self.view.file_changed();
        if matches!(self.mode, Mode::Cursor { .. }) {
            self.mode = Mode::Normal;
        }
    }

    pub(in crate::app) fn next_ticket(&mut self) -> u64 {
        self.ticket = self.ticket.wrapping_add(1);
        self.ticket
    }

    /// Marks the old-side comments that name lines of another base than the one on screen.
    pub(in crate::app) fn place(&mut self) {
        let base = &self.base;
        for c in &mut self.comments {
            c.elsewhere =
                !c.new_side && !c.revision.is_empty() && !base.is_empty() && c.revision != *base;
        }
    }

    pub(in crate::app) fn listed(&self) -> bool {
        matches!(self.mode, Mode::List { .. })
    }

    /// The footer's words.
    pub(in crate::app) fn summary(&self) -> String {
        if self.sending_here() {
            return SENDING.into();
        }
        if let Some(status) = &self.status {
            return status.clone();
        }
        if self.off {
            return OFF_NOTE.into();
        }
        let fixed = self
            .comments
            .iter()
            .filter(|c| c.resolved == Some(true))
            .count();
        let open = self
            .comments
            .iter()
            .filter(|c| c.resolved.is_none())
            .count();
        let words = match (fixed, open, self.comments.len()) {
            (_, _, 0) => "No comments yet".into(),
            (0, _, 1) => "1 comment".into(),
            (0, _, n) => format!("{n} comments"),
            (fixed, 0, _) => format!("{fixed} fixed"),
            (fixed, open, _) => format!("{fixed} fixed \u{b7} {open} still open"),
        };
        if self.undo.is_some() {
            format!("Change undone \u{b7} {words}")
        } else {
            words
        }
    }

    /// The footer's words, shortened until they fit `width`.
    pub(in crate::app) fn summary_fit(&self, width: f32) -> String {
        let whole = self.summary();
        let fits = |words: &str| kit::text_width(words, 11.5) <= width;
        if fits(&whole) || self.status.is_some() || self.off || self.sending_here() {
            return whole;
        }
        let open = self
            .comments
            .iter()
            .filter(|c| c.resolved.is_none())
            .count();
        let fixed = self
            .comments
            .iter()
            .filter(|c| c.resolved == Some(true))
            .count();
        let mut short = Vec::new();
        if fixed > 0 && open > 0 {
            short.push(format!("{fixed} fixed \u{b7} {open} open"));
            short.push(format!("{open} open"));
        }
        short.push(self.comments.len().to_string());
        short.into_iter().find(|w| fits(w)).unwrap_or(whole)
    }

    /// A send of this checkout has not been answered.
    pub(in crate::app) fn sending_here(&self) -> bool {
        self.sending.iter().any(|s| s.repo == self.repo)
    }

    /// Whether what `repo` last sent is still unknown.
    pub(in crate::app) fn unconfirmed(&self, repo: &str) -> bool {
        self.unconfirmed.iter().any(|(held, _)| held == repo)
    }

    /// What the Send buttons offer: nothing while the sheet is up or a send is on its way.
    pub(in crate::app) fn send_offered(&self) -> usize {
        if self.sheet.is_some() || self.sending_here() {
            0
        } else {
            self.sendable()
        }
    }

    /// How many comments Send takes.
    pub(in crate::app) fn sendable(&self) -> usize {
        self.comments.iter().filter(|c| c.sendable()).count()
    }
}

impl PanelsState {
    /// Comments belong to the Changes view of the checkout they were read for.
    pub(in crate::app) fn review_here(&self) -> bool {
        self.content_mode() == RightMode::Changes && self.review_bound()
    }

    /// The same checkout's changes and comments, whatever the panel shows (the wide view).
    pub(in crate::app) fn review_bound(&self) -> bool {
        self.agent_changes.is_none()
            && !self.changes.repo.is_empty()
            && self.changes.error.is_none()
            && self.review.repo == self.changes.repo
    }

    pub(in crate::app) fn review_footer(&self) -> bool {
        self.review_here()
            && (!self.review.comments.is_empty()
                || self.review.off_shown
                || self.review.undo.is_some())
    }

    /// All | Since sent shows: something was sent from this checkout.
    pub(in crate::app) fn since_shown(&self) -> bool {
        self.agent_changes.is_none()
            && self.run_evidence.is_none()
            && self.content_mode() == RightMode::Changes
            && self.since_known()
    }

    pub(in crate::app) fn since_known(&self) -> bool {
        self.review.since.is_some()
            && !self.changes.repo.is_empty()
            && self.review.repo == self.changes.repo
    }

    /// The line cursor or the comment list has the keys.
    pub(in crate::app) fn review_moded(&self) -> bool {
        self.review_here() && self.review.mode != Mode::Normal
    }

    /// The comment list replaces the diff.
    pub(in crate::app) fn review_listing(&self) -> bool {
        self.review_here() && self.review.listed()
    }

    /// The diff rows of the selected file, with their numbers.
    pub(in crate::app) fn review_rows(&self) -> (Vec<(DiffKind, String)>, Vec<LineNo>) {
        self.selected_file()
            .map_or_else(Default::default, |f| self.review_rows_of(&f.path))
    }

    /// The same for the file `path`.
    pub(in crate::app) fn review_rows_of(
        &self,
        path: &str,
    ) -> (Vec<(DiffKind, String)>, Vec<LineNo>) {
        (*self.file_rows(path)).clone()
    }
}

impl PanelsState {
    /// Where the side panel's diff rows go, the rows themselves and where each sits.
    pub(in crate::app) fn panel_rows(&self, layout: &RightLayout) -> (Rect, Vec<rows::Row>, Strip) {
        let body = layout.body;
        let area = [
            body[0],
            body[1] + layout.head,
            body[2],
            (body[3] - layout.head - 8.0).max(0.0),
        ];
        let rows = self.selected_file().map_or_else(Vec::new, |f| {
            rows::rows(self, &f.path, false, area[2], PANEL_INSET)
        });
        let strip = rows::strip(self, &rows, area[2], PANEL_INSET);
        (area, rows, strip)
    }
}

// ----------------------------------------------------------------- layout

/// Takes the footer strip from the bottom of the list and the diff.
pub(in crate::app) fn reserve(layout: &mut RightLayout, card: Rect, state: &PanelsState) {
    if !state.review_footer() {
        return;
    }
    let bottom = card[1] + card[3] - 4.0;
    let top = (bottom - FOOTER).max(layout.rule[1]);
    layout.footer = [layout.list[0], top, layout.list[2], bottom - top];
    for area in [&mut layout.list, &mut layout.body] {
        area[3] = area[3].min((top - 4.0 - area[1]).max(0.0));
    }
}

/// Where the comment list goes: the diff's place, or the file list's when nothing changed.
pub(in crate::app) fn list_area(layout: &RightLayout, state: &PanelsState) -> Rect {
    if state.changes.files.is_empty() || layout.body[3] <= 0.0 {
        layout.list
    } else {
        layout.body
    }
}

pub(in crate::app) fn list_rows(area: Rect) -> usize {
    ((area[3] - LIST_HEAD - COMMENT_BUTTONS) / COMMENT_ROW)
        .floor()
        .max(0.0) as usize
}

/// The `n`th shown row, `chosen` being the shown row with the buttons.
pub(in crate::app) fn comment_row(area: Rect, n: usize, chosen: Option<usize>) -> Rect {
    let below = chosen.is_some_and(|c| n > c);
    let own = chosen == Some(n);
    [
        area[0],
        area[1] + LIST_HEAD + n as f32 * COMMENT_ROW + if below { COMMENT_BUTTONS } else { 0.0 },
        area[2],
        COMMENT_ROW + if own { COMMENT_BUTTONS } else { 0.0 },
    ]
}

pub(in crate::app) const ALL_FILES: &str = "\u{2039} All files";

pub(in crate::app) fn back_button(area: Rect) -> Rect {
    let w = kit::text_width(ALL_FILES, 12.0) + 14.0;
    [area[0], area[1], w, 22.0]
}

/// The row buttons of the selected comment: Edit, Resolve or Reopen, Delete.
pub(in crate::app) fn row_buttons(
    row: Rect,
    resolved: bool,
    armed: bool,
) -> [(Rect, &'static str); 3] {
    let labels = [
        "Edit",
        if resolved { "Reopen" } else { "Resolve" },
        if armed { "Delete?" } else { "Delete" },
    ];
    let mut right = row[0] + row[2] - 4.0;
    let mut out = [([0.0; 4], ""); 3];
    for i in (0..3).rev() {
        let w = kit::button_width(labels[i], None, true) - 8.0;
        right -= w;
        out[i] = ([right, row[1] + 48.0, w, 22.0], labels[i]);
        right -= 4.0;
    }
    out
}

/// The side panel's Send button; empty when nothing waits to be sent.
pub(in crate::app) fn send_button(footer: Rect, sendable: usize) -> Rect {
    if sendable == 0 {
        return [footer[0] + footer[2], footer[1] + 3.0, 0.0, 24.0];
    }
    let w = kit::button_width(&send_label(sendable), None, true) - 4.0;
    [footer[0] + footer[2] - w, footer[1] + 3.0, w, 24.0]
}

/// The words of the Send button, the same in the side panel and the wide view.
pub(in crate::app) fn send_label(sendable: usize) -> String {
    match sendable {
        0 => "Send".into(),
        1 => "Send 1 comment".into(),
        n => format!("Send {n} comments"),
    }
}

pub(in crate::app) const SINCE_LABELS: [&str; 2] = ["All changes", "New since I sent"];
/// Left and right of each segment's label, the same for both.
const SINCE_PAD: f32 = 10.0;

/// The widths of the All and Since sent items.
pub(in crate::app) fn since_widths() -> [f32; 2] {
    SINCE_LABELS.map(|label| kit::text_width(label, 12.0).ceil() + 2.0 * SINCE_PAD)
}

/// The whole control: the items and the tray's padding.
pub(in crate::app) fn since_width() -> f32 {
    since_widths().iter().sum::<f32>() + 4.0
}

/// Whether `point`, inside the control `rect`, is on Since sent.
pub(in crate::app) fn since_picks_sent(rect: Rect, point: Point) -> bool {
    point[0] >= rect[0] + 2.0 + since_widths()[0]
}

/// The All and Since sent segments, at the right of the list's header.
pub(in crate::app) fn since_rect(title: Rect) -> Rect {
    let w = since_width().min((title[2] - 4.0).max(0.0));
    [title[0] + title[2] - w, title[1] + 3.0, w, 22.0]
}

/// The keycap of the diff head.
pub(in crate::app) const OPEN_CAP: &str = "\u{23ce} open in pane";
const EXPAND_WIDTH: f32 = 62.0;

/// The button that opens the wide view, left of the diff head's keycap.
pub(in crate::app) fn expand_button(body: Rect) -> Rect {
    let right = body[0] + body[2] - 8.0 - kit::keycap_width(OPEN_CAP) - 6.0;
    // The keycap's centre line.
    let centre = body[1] + DIFF_HEAD * 0.5 + 2.0;
    [right - EXPAND_WIDTH, centre - 10.0, EXPAND_WIDTH, 20.0]
}

/// The Undo of a hunk, at the right of its `@@` row.
pub(in crate::app) const UNDO_WIDTH: f32 = 86.0;
pub(in crate::app) const UNDO_LABEL: &str = "Undo change";

pub(in crate::app) fn hunk_undo_button(row: Rect) -> Rect {
    [
        row[0] + row[2] - UNDO_WIDTH - 4.0,
        row[1] + 1.0,
        UNDO_WIDTH,
        row[3] - 2.0,
    ]
}

/// The footer's Undo, left of Comments and Send….
pub(in crate::app) fn footer_undo_button(footer: Rect, sendable: usize) -> Rect {
    let w = kit::button_width("Undo", None, true) - 6.0;
    let right = send_button(footer, sendable)[0] - if sendable > 0 { 6.0 } else { 0.0 };
    [right - w, footer[1] + 3.0, w, 24.0]
}

/// Whether the hunk whose `@@` header is row `at` can be undone exactly: a modified file read
/// with a tree, and not a last hunk that may have been cut short.
pub(in crate::app) fn hunk_undoable(
    state: &PanelsState,
    lines: &[(DiffKind, String)],
    at: usize,
) -> bool {
    if lines
        .get(at)
        .is_none_or(|(kind, _)| *kind != DiffKind::Hunk)
        || state.review.tree.is_empty()
        || state.review.base.is_empty()
        || state
            .selected_file()
            .is_none_or(|f| f.status != 'M' || !state.changes.usable(&f.path))
    {
        return false;
    }
    let last = !lines[at + 1..].iter().any(|(k, _)| *k == DiffKind::Hunk);
    !(last && (state.changes.truncated || lines.len() >= super::MAX_DIFF_LINES))
}

/// Start and count of the `-` or `+` part of a `@@` header.
fn hunk_side(header: &str, mark: char) -> (u64, u64) {
    let word = header
        .split_whitespace()
        .skip(1)
        .take(2)
        .find_map(|w| w.strip_prefix(mark))
        .unwrap_or("");
    let mut parts = word.split(',').map(|n| n.parse::<u64>().unwrap_or(0));
    let start = parts.next().unwrap_or(0);
    (start, parts.next().unwrap_or(1))
}

/// The new-side line range of a `@@` header, in words.
pub(in crate::app) fn hunk_range(header: &str) -> String {
    let (start, count) = hunk_side(header, '+');
    match count {
        0 => format!("after line {start}"),
        1 => format!("line {start}"),
        n => format!("lines {start}-{}", start.saturating_add(n - 1)),
    }
}

/// The name in a `@@` header's context: what the hunk is in, up to its arguments or body.
fn hunk_context(header: &str) -> String {
    let context = header.splitn(3, "@@").nth(2).unwrap_or("");
    let name = context.split(['(', '{', ':', '=']).next().unwrap_or("");
    plain(name.trim(), 40)
}

/// The `@@` row in plain words: "Lines 8\u{2013}12 \u{b7} fn mean". The header itself never
/// shows.
pub(in crate::app) fn hunk_label(header: &str) -> String {
    let (new_start, new_count) = hunk_side(header, '+');
    let range = match (hunk_side(header, '-'), (new_start, new_count)) {
        (_, (0, 0)) => return "Deleted file".into(),
        ((0, 0), (1, n)) => {
            let lines = if n == 1 { "line" } else { "lines" };
            return format!("New file \u{b7} {n} {lines}");
        }
        (_, (start, 0)) => format!("Removed after line {start}"),
        (_, (start, 1)) => format!("Line {start}"),
        (_, (start, n)) => format!("Lines {start}\u{2013}{}", start.saturating_add(n - 1)),
    };
    match hunk_context(header).as_str() {
        "" => range,
        context => format!("{range} \u{b7} {context}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ReviewHit {
    /// A comment's card or the box a comment is written in.
    Card(card::CardHit),
    /// A control of the Send sheet, for a screen reader.
    Sheet(sheet::SheetHit),
    /// The comment mark of a diff row (the dot or the `+`).
    Gutter(usize),
    /// The line number of a diff row.
    Number(usize),
    /// A diff row.
    Line(usize),
    Comments,
    Send,
    Back,
    /// The All / Since sent segments.
    All,
    Since,
    /// The diff head's button: the wide view.
    Expand,
    /// The footer's Undo of the last undone hunk.
    Undo,
    /// The Undo of the hunk whose `@@` row this is.
    UndoHunk(usize),
    /// A comment of the list, and its buttons.
    Row(usize),
    Edit(usize),
    Resolve(usize),
    Delete(usize),
}

pub(in crate::app) fn review_hit(
    layout: &RightLayout,
    state: &PanelsState,
    point: Point,
) -> Option<ReviewHit> {
    // The segments stay reachable when the since reading failed.
    if state.since_shown() {
        let rect = layout.since;
        if contains(rect, point) {
            return Some(if since_picks_sent(rect, point) {
                ReviewHit::Since
            } else {
                ReviewHit::All
            });
        }
    }
    if !state.review_here() {
        return None;
    }
    if state.review_footer() && contains(layout.footer, point) {
        let sendable = state.review.send_offered();
        if state.review.undo.is_some()
            && contains(footer_undo_button(layout.footer, sendable), point)
        {
            return Some(ReviewHit::Undo);
        }
        if state.review.comments.is_empty() {
            return None;
        }
        return Some(if contains(send_button(layout.footer, sendable), point) {
            ReviewHit::Send
        } else {
            ReviewHit::Comments
        });
    }
    if let Mode::List { sel, first, armed } = state.review.mode {
        let area = list_area(layout, state);
        if !contains(area, point) {
            return None;
        }
        if contains(back_button(area), point) {
            return Some(ReviewHit::Back);
        }
        let chosen = sel.checked_sub(first);
        let n = (0..list_rows(area)).find(|&n| contains(comment_row(area, n, chosen), point))?;
        let index = first + n;
        let comment = state.review.comments.get(index)?;
        if index == sel {
            let row = comment_row(area, n, chosen);
            let buttons = row_buttons(row, comment.resolved.is_some(), armed == Some(comment.id));
            for (i, (rect, _)) in buttons.iter().enumerate() {
                if contains(*rect, point) {
                    return Some(match i {
                        0 => ReviewHit::Edit(index),
                        1 => ReviewHit::Resolve(index),
                        _ => ReviewHit::Delete(index),
                    });
                }
            }
        }
        return Some(ReviewHit::Row(index));
    }
    let body = layout.body;
    if !contains(body, point) || body[3] < layout.head + DIFF_LINE {
        return None;
    }
    if !state.split_changes()
        && state.selected_file().is_some()
        && contains(expand_button(body), point)
    {
        return Some(ReviewHit::Expand);
    }
    let (area, all, strip) = state.panel_rows(layout);
    let first = strip.first(state.diff_first, area[3]);
    let n = strip.at(first, area[3], point[1] - area[1])?;
    let row = [
        area[0],
        area[1] + strip.offset(first, n),
        area[2],
        strip.height(n),
    ];
    let index = match &all[n] {
        rows::Row::Line { left, right } => left.or(*right)?,
        rows::Row::Hunk(i) => *i,
        other => {
            return card::hit(state, other, row, PANEL_INSET, point).map(ReviewHit::Card);
        }
    };
    let file = state.file_rows(&state.selected_file()?.path);
    let (lines, nos) = &*file;
    if index >= lines.len() {
        return None;
    }
    if contains(hunk_undo_button(row), point) && hunk_undoable(state, lines, index) {
        return Some(ReviewHit::UndoHunk(index));
    }
    let mark = body[0] + GUTTER + 2.0;
    Some(if point[0] < mark {
        ReviewHit::Gutter(index)
    } else if lines[index].0 != DiffKind::Hunk && point[0] < mark + number_width(nos) {
        ReviewHit::Number(index)
    } else {
        ReviewHit::Line(index)
    })
}

// ---------------------------------------------------------- accessibility

pub(in crate::app) const A11Y_REVIEW: u64 = 0x7A00_0000;
const A11Y_LINES: u64 = A11Y_REVIEW + 0x10;
const A11Y_COMMENTS: u64 = A11Y_REVIEW + 0x0010_0000;
const A11Y_ACTIONS: u64 = A11Y_REVIEW + 0x0020_0000;
const A11Y_HEAD: u64 = A11Y_REVIEW + 3;
/// The comment box: its text, Cancel and Add.
const A11Y_BOX: u64 = A11Y_REVIEW + 8;

/// The box a screen reader meets: what it is for and holds, then its two buttons.
pub(in crate::app) fn accessible_box(state: &PanelsState) -> Vec<(u64, String, bool)> {
    let Some(c) = state.review.composer.as_ref().filter(|c| c.open) else {
        return Vec::new();
    };
    let held = match c.editor.text() {
        "" => composer::PLACEHOLDER.to_owned(),
        text => text.to_owned(),
    };
    let error = c
        .error
        .as_ref()
        .map_or_else(String::new, |e| format!(". Error. {e}"));
    let on = |control| c.focused && c.control == control;
    vec![
        (
            A11Y_BOX,
            format!("{}: {held}{error}", c.title()),
            on(composer::Control::Text),
        ),
        (
            A11Y_BOX + 1,
            "Cancel".to_owned(),
            on(composer::Control::Cancel),
        ),
        (
            A11Y_BOX + 2,
            c.submit_label().to_owned(),
            on(composer::Control::Add),
        ),
    ]
}

/// The Send sheet's controls: To, the message, Cancel, Send, then the listed agents.
const A11Y_SHEET: u64 = A11Y_REVIEW + 0x0030_0000;

pub(in crate::app) fn accessible_sheet(state: &PanelsState) -> Vec<(u64, String, bool)> {
    use sheet::Focus;
    let Some(s) = state.review.sheet.as_ref() else {
        return Vec::new();
    };
    let error = s
        .error
        .as_ref()
        .map_or_else(String::new, |e| format!(". Error. {e}"));
    let message = match s.message.text() {
        "" => "empty".to_owned(),
        text => text.to_owned(),
    };
    let mut rows = vec![
        (
            A11Y_SHEET,
            format!("{}. To: {}{error}", s.title(), s.to()),
            s.focus == Focus::To,
        ),
        (
            A11Y_SHEET + 1,
            format!("Message (optional): {message}"),
            s.focus == Focus::Message,
        ),
        (
            A11Y_SHEET + 2,
            "Cancel".to_owned(),
            s.focus == Focus::Cancel,
        ),
        (A11Y_SHEET + 3, "Send".to_owned(), s.focus == Focus::Send),
    ];
    if s.listing.is_some() {
        rows.extend(s.choices.iter().enumerate().take(100).map(|(i, c)| {
            let detail = c.detail.as_deref().unwrap_or("");
            (
                A11Y_SHEET + 4 + i as u64,
                format!("Agent {}. {detail}", c.label),
                s.listing == Some(i),
            )
        }));
    }
    rows
}

pub(in crate::app) fn sheet_node(node: u64) -> Option<sheet::SheetHit> {
    use sheet::SheetHit;
    Some(match node.checked_sub(A11Y_SHEET)? {
        0 => SheetHit::To,
        1 => SheetHit::Message,
        2 => SheetHit::Cancel,
        3 => SheetHit::Send,
        n @ 4..104 => SheetHit::Agent((n - 4) as usize),
        _ => return None,
    })
}

pub(in crate::app) fn box_node(node: u64) -> Option<card::CardHit> {
    match node.checked_sub(A11Y_BOX)? {
        0 => Some(card::CardHit::Text),
        1 => Some(card::CardHit::Cancel),
        2 => Some(card::CardHit::Add),
        _ => None,
    }
}

/// What pressing a review node does.
pub(in crate::app) fn accessible_hit(node: u64) -> Option<ReviewHit> {
    let at = |base: u64| usize::try_from(node - base).ok();
    match node {
        n if sheet_node(n).is_some() => sheet_node(n).map(ReviewHit::Sheet),
        n if box_node(n).is_some() => box_node(n).map(ReviewHit::Card),
        n if n == A11Y_REVIEW + 1 => Some(ReviewHit::Comments),
        n if n == A11Y_REVIEW + 2 => Some(ReviewHit::Send),
        n if n == A11Y_HEAD => Some(ReviewHit::All),
        n if n == A11Y_HEAD + 1 => Some(ReviewHit::Since),
        n if n == A11Y_HEAD + 2 => Some(ReviewHit::Expand),
        n if n == A11Y_HEAD + 3 => Some(ReviewHit::Undo),
        n if (A11Y_LINES..A11Y_COMMENTS).contains(&n) => at(A11Y_LINES).map(ReviewHit::Line),
        n if (A11Y_COMMENTS..A11Y_ACTIONS).contains(&n) => at(A11Y_COMMENTS).map(ReviewHit::Row),
        n if (A11Y_ACTIONS..A11Y_ACTIONS + 0x0010_0000).contains(&n) => {
            let k = at(A11Y_ACTIONS)?;
            Some(match k % 4 {
                0 => ReviewHit::Edit(k / 4),
                1 => ReviewHit::Resolve(k / 4),
                _ => ReviewHit::Delete(k / 4),
            })
        }
        _ => None,
    }
}

/// The review rows a screen reader sees: the footer's buttons, then the lines (line cursor) or
/// the comments with their actions (list).
pub(in crate::app) fn accessible_review(state: &PanelsState) -> Vec<AccessiblePanel> {
    let review = &state.review;
    let cursor = match review.mode {
        Mode::Cursor { at, .. } => Some(at),
        _ => None,
    };
    let since = state.since_shown();
    let writing = review.composer.as_ref().is_some_and(|c| c.open) || review.sheet.is_some();
    let here = state.review_here() && (state.review_footer() || cursor.is_some() || writing);
    if !here && !since {
        return Vec::new();
    }
    let mut rows = accessible_sheet(state);
    rows.extend(accessible_box(state));
    if !review.comments.is_empty() && review.sheet.is_none() {
        let back = if review.listed() {
            "Back to the diff"
        } else {
            "Show comments"
        };
        rows.push((A11Y_REVIEW + 1, back.to_owned(), false));
        rows.push((
            A11Y_REVIEW + 2,
            "Send comments to an agent".to_owned(),
            false,
        ));
    }
    if let Some(at) = cursor {
        let (lines, nos) = state.review_rows();
        let file = state.selected_file().map_or("", |f| f.path.as_str());
        let hunk = nos.get(at).map_or(0, |no| no.hunk);
        rows.extend((0..lines.len()).filter(|i| nos[*i].hunk == hunk).map(|i| {
            (
                A11Y_LINES + i as u64,
                row_words(&lines, &nos, i, &review.comments, file),
                i == at,
            )
        }));
    }
    if let Mode::List { sel, armed, .. } = review.mode {
        for (i, c) in review.comments.iter().enumerate() {
            rows.push((
                A11Y_COMMENTS + i as u64,
                format!("{}. Comment: {}", c.spoken(), c.first_line()),
                i == sel,
            ));
            let resolve = if c.resolved.is_some() {
                "Reopen"
            } else {
                "Resolve"
            };
            let delete = if armed == Some(c.id) {
                "Confirm delete"
            } else {
                "Delete"
            };
            for (k, word) in ["Edit", resolve, delete].iter().enumerate() {
                rows.push((
                    A11Y_ACTIONS + (i * 4 + k) as u64,
                    format!("{word} comment on {}", c.location()),
                    false,
                ));
            }
        }
    }
    if since {
        let on = review.show_since;
        rows.push((A11Y_HEAD, "Show all changes".to_owned(), !on));
        rows.push((A11Y_HEAD + 1, "Show changes since you sent".to_owned(), on));
    }
    // An open file's head has its own Expand.
    if state.review_here() && state.selected_file().is_some() && !state.split_changes() {
        rows.push((A11Y_HEAD + 2, "Open the wide review view".to_owned(), false));
    }
    if here && review.undo.is_some() {
        rows.push((A11Y_HEAD + 3, "Undo the last undo".to_owned(), false));
    }
    vec![AccessiblePanel {
        id: A11Y_REVIEW,
        label: format!("Review comments. {}", review.summary()),
        rows,
    }]
}

#[path = "review_card.rs"]
pub(in crate::app) mod card;
#[path = "review_composer.rs"]
pub(in crate::app) mod composer;
#[path = "review_rows.rs"]
pub(in crate::app) mod rows;
#[path = "review_sheet.rs"]
pub(in crate::app) mod sheet;

#[path = "review_drag.rs"]
mod drag;
pub(in crate::app) use drag::{
    Before as DragBefore, Context as DragContext, Drag, Origin as DragOrigin, SCROLL_EVERY,
    number_width,
};

#[path = "review_view.rs"]
pub(in crate::app) mod view;
pub(in crate::app) use view::ViewState;

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
