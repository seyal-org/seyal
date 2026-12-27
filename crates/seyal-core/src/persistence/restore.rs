//! History restoration and resume (STATE-003/005/006/007/024).
//!
//! History is a bounded, redacted snapshot of the scrollback and screen text, saved atomically and shown
//! after a visible boundary, before the new shell's own output. Restored text is fed to the
//! emulator only; it is never written to the PTY, so nothing in it is ever run. Resume is
//! fail-closed: an executable must be allowlisted by a client with `approve`, flags are checked
//! against that allowlist, records expire, and nothing is taken from terminal output.

use crate::platform::on_path;
use crate::sync::LockExt;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::private::write_durable;
use crate::redact::scrub;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "history.policy",
        description: "Show or set history persistence: {enabled, max_lines}. Off by default; saved text is redacted and bounded",
        scope: "admin",
        params: "{enabled?, max_lines?}",
    },
    ActionSpec {
        name: "history.save",
        description: "Save the scrollback and screen text of a session (or all) as bounded redacted history (newest max_lines lines)",
        scope: "control",
        params: "{session?, all?}",
    },
    ActionSpec {
        name: "history.get",
        description: "Saved history of a session with its restored-boundary metadata, in pages of lines (offset, limit; the answer names total and more)",
        scope: "read",
        params: "{session, offset?, limit?}",
    },
    ActionSpec {
        name: "history.restore",
        description: "Show saved history in a session between visible boundary lines. Output only: nothing is typed into the shell or run",
        scope: "control",
        params: "{session, from?}",
    },
    ActionSpec {
        name: "history.clear",
        description: "Delete saved history of a session or all; needs confirm:\"clear\"",
        scope: "control",
        params: "{session?, all?, confirm:'clear'}",
    },
    ActionSpec {
        name: "resume.agent",
        description: "Resume a provider conversation by its id for kinds with a known resume form; needs trust:true and the user's existing credentials. Failure is reported, never guessed around",
        scope: "control",
        params: "{name, kind, id, trust?}",
    },
    ActionSpec {
        name: "resume.allow",
        description: "Show or set the executables a program may ask to be resumed as: [{exe (absolute), flags:[string]}]",
        scope: "approve",
        params: "{set?:[{exe, flags}]}",
    },
    ActionSpec {
        name: "resume.report",
        description: "A program reports how to resume it (claimed). Validated against the allowlist; expires",
        scope: "task",
        params: "{session, exe, cwd, args?:[string], id?, expires_ms?}",
    },
    ActionSpec {
        name: "resume.rules",
        description: "Opt-in detection-based resume rules for commands that report nothing: {enabled, rules:[{command, keep_flags, value_flags, drop_flags, replace_exe?}]}",
        scope: "approve",
        params: "{enabled?, rules?}",
    },
    ActionSpec {
        name: "resume.plan",
        description: "Apply a rule to an observed argv; refuses any flag the rule does not name. Returns a record, runs nothing",
        scope: "task",
        params: "{argv:[string], cwd}",
    },
    ActionSpec {
        name: "resume.list",
        description: "Resume records (claimed or detected) with expiry",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "resume.recovery",
        description: "Set or review automatic recovery for a local pane. Choose explicit argv, a native kind and conversation id, or a validated resume record. Confirm to save or turn off",
        scope: "approve",
        params: "{pane, argv?:[string], cwd?, kind?, id?, record?:string, off?:bool, confirm?:true}",
    },
    ActionSpec {
        name: "resume.run",
        description: "Run a resume record in a restored pane via session.resume; needs confirm:true",
        scope: "control",
        params: "{record, session, confirm:true}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const MAX_RECORDS: usize = 128;
const MAX_TTL_MS: u64 = 7 * 24 * 3600 * 1000;
const MAX_LINE: usize = 400;

#[derive(Serialize, Deserialize, Clone)]
pub struct Policy {
    pub enabled: bool,
    pub max_lines: usize,
}
impl Default for Policy {
    fn default() -> Self {
        Policy {
            enabled: false,
            max_lines: 1000,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct AllowExe {
    pub exe: String,
    #[serde(default)]
    pub flags: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Rule {
    pub command: String,
    #[serde(default)]
    pub keep_flags: Vec<String>,
    #[serde(default)]
    pub value_flags: Vec<String>,
    #[serde(default)]
    pub drop_flags: Vec<String>,
    pub replace_exe: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Record {
    pub id: String,
    /// `reported` (a program's claim, validated) or `detected` (rule applied to observed argv).
    pub source: String,
    pub session: Option<String>,
    pub argv: Vec<String>,
    pub cwd: String,
    pub provider_id: Option<String>,
    pub expires_ms: u64,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    pub policy: Policy,
    pub allow: Vec<AllowExe>,
    pub rules_enabled: bool,
    pub rules: Vec<Rule>,
    pub records: Vec<Record>,
    pub next_record: u64,
}

fn valid_session(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn hist_file(rt: &Runtime, session: &str) -> Result<std::path::PathBuf, crate::proto::ErrorBody> {
    if !valid_session(session) {
        return Err(err("invalid_params", "bad session id"));
    }
    rt.st
        .dir
        .as_ref()
        .map(|d| {
            d.join("more")
                .join("history")
                .join(format!("{session}.json"))
        })
        .ok_or_else(|| {
            err(
                "unsupported",
                "no state directory: history needs a daemon with saved state",
            )
        })
}

fn history_deleted_through(rt: &Runtime) -> Option<PathBuf> {
    rt.more
        .dir
        .as_ref()
        .map(|d| d.join("history-deleted-through"))
}

fn session_number(session: &str) -> Option<u64> {
    session.strip_prefix('s')?.parse().ok()
}

fn deleted_through(rt: &Runtime) -> std::io::Result<u64> {
    let Some(path) = history_deleted_through(rt) else {
        return Ok(0);
    };
    match std::fs::read_to_string(path) {
        Ok(s) => s
            .trim()
            .parse()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

/// Serializes saved-history mutations with handoff and invalidates in-flight snapshots.
#[derive(Default)]
pub(crate) struct History {
    gate: Mutex<HistoryWrites>,
}

#[derive(Default)]
struct HistoryWrites {
    handed_off: bool,
    epoch: u64,
    /// Everything up to this session number was deleted by `privacy.delete` (also kept on disk
    /// where there is a state directory).
    deleted_through: u64,
    /// Sessions whose history was cleared, and all up to this number. They are not saved on
    /// their own again, and their lines go nowhere else. In memory: a pane that can be
    /// reconnected never outlives this process.
    cleared: std::collections::BTreeSet<u64>,
    cleared_through: u64,
    /// For a session on the screen: what of it may not be saved, or shown again elsewhere.
    taken: std::collections::HashMap<String, Taken>,
}

/// The most cleared sessions remembered one by one; past it, all up to the oldest count as
/// cleared.
const MAX_CLEARED: usize = 4096;

#[derive(Default)]
struct Taken {
    /// Lines of other sessions put on this one's screen.
    others: Vec<Other>,
    /// Its lines that were on the screen when its history was cleared or deleted.
    gone: std::collections::HashSet<String>,
    /// Those lines could not be read: nothing of it is saved or shown again.
    closed: bool,
}

struct Other {
    from: Vec<String>,
    lines: std::collections::HashSet<String>,
    /// For the lines above a reconnect: the line under them, and how often it is among them.
    above: Option<(String, usize)>,
}

impl HistoryWrites {
    /// Whether the history of `session` was cleared or deleted.
    fn is_gone(&self, session: &str, deleted_through: u64) -> bool {
        session_number(session).is_none_or(|n| {
            n <= deleted_through
                .max(self.deleted_through)
                .max(self.cleared_through)
                || self.cleared.contains(&n)
        })
    }

    /// The lines of `session`'s screen text that are its own to keep. For a save every line of
    /// another session is left out; for a reconnect only those whose history is gone.
    fn keep(
        &self,
        session: &str,
        mut lines: Vec<String>,
        literals: &[String],
        deleted_through: u64,
        saving: bool,
    ) -> Vec<String> {
        let Some(taken) = self.taken.get(session) else {
            return lines;
        };
        if taken.closed {
            return Vec::new();
        }
        let drop_listed = |lines: &mut Vec<String>, listed: &std::collections::HashSet<String>| {
            let listed: std::collections::HashSet<String> =
                listed.iter().map(|l| masked(l, literals)).collect();
            lines.retain(|l| l.is_empty() || !listed.contains(l));
        };
        for other in &taken.others {
            let gone = || {
                other
                    .from
                    .iter()
                    .any(|from| self.is_gone(from, deleted_through))
            };
            if !saving && !gone() {
                continue;
            }
            match &other.above {
                // Below the last such line is this session's own. A screen that lost that line
                // is gone through line by line.
                Some((separator, among))
                    if lines.iter().filter(|l| *l == separator).count() > *among =>
                {
                    let last = lines.iter().rposition(|l| l == separator);
                    lines.drain(..=last.unwrap_or_default());
                }
                _ => drop_listed(&mut lines, &other.lines),
            }
        }
        drop_listed(&mut lines, &taken.gone);
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines
    }

    fn remember_cleared(&mut self, session: u64) {
        self.cleared.insert(session);
        while self.cleared.len() > MAX_CLEARED {
            if let Some(oldest) = self.cleared.pop_first() {
                self.cleared_through = self.cleared_through.max(oldest);
            }
        }
    }

    /// Notes what was on the screens named, at a clear or a deletion.
    fn take(&mut self, screens: Vec<(String, Option<Vec<String>>)>) {
        for (session, lines) in screens {
            let taken = self.taken.entry(session).or_default();
            match lines {
                Some(lines) => taken
                    .gone
                    .extend(lines.into_iter().filter(|l| !l.is_empty())),
                None => taken.closed = true,
            }
        }
    }

    /// Drops what was noted for sessions no longer there.
    fn prune(&mut self, live: &[String]) {
        self.taken.retain(|id, _| live.contains(id));
    }
}

impl History {
    fn write(&self) -> Result<MutexGuard<'_, HistoryWrites>, crate::proto::ErrorBody> {
        let guard = self.gate.locked();
        if guard.handed_off {
            return Err(crate::runtime::handoff_refusal());
        }
        Ok(guard)
    }

    pub(crate) fn set_handed_off(&self, handed_off: bool) {
        let mut guard = self.gate.locked();
        guard.handed_off = handed_off;
        if handed_off {
            guard.epoch = guard.epoch.wrapping_add(1);
        }
    }
}

impl Runtime {
    /// Deletes saved text and durably suppresses automatic saves for every session ID issued so far.
    /// IDs are monotonic and never reused, including after restart (session-hwm).
    pub(crate) fn delete_saved_history(&self) -> std::io::Result<()> {
        // Read before the gate is taken: it waits on each terminal.
        let screens = on_screen(self, None);
        let mut history = self
            .history
            .write()
            .map_err(|e| std::io::Error::other(e.message))?;
        let max_assigned = self.last_assigned_session_id();
        history.epoch = history.epoch.wrapping_add(1);
        history.deleted_through = history.deleted_through.max(max_assigned);
        history.take(screens);
        let Some(marker) = history_deleted_through(self) else {
            return Ok(());
        };
        let prior = deleted_through(self)?;
        let through = prior.max(max_assigned);
        write_durable(&marker, through.to_string().as_bytes())?;
        if let Some(dir) = &self.more.dir {
            let history = dir.join("history");
            if let Err(e) = std::fs::remove_dir_all(&history)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e);
            }
            if history.exists() {
                return Err(std::io::Error::other(
                    "saved history directory remains after deletion",
                ));
            }
            if let Some(parent) = history.parent() {
                std::fs::File::open(parent).and_then(|f| f.sync_all())?;
            }
        }
        Ok(())
    }
}

/// Control characters (including ESC) never reach the emulator from stored text.
fn sanitize(line: &str) -> String {
    line.chars().filter(|c| !c.is_control()).collect()
}

/// A line as saved history keeps it: at most `MAX_LINE` characters.
fn bounded(line: &str) -> String {
    clip(line, MAX_LINE)
}

/// A line as a reconnect shows it: all of it, over as many lines of `MAX_LINE` as it takes.
fn folded(line: String) -> Vec<String> {
    if line.chars().count() <= MAX_LINE {
        return vec![line];
    }
    let chars: Vec<char> = line.chars().collect();
    chars.chunks(MAX_LINE).map(|c| c.iter().collect()).collect()
}

/// The one masking of a line that is kept or shown again: the built-in secret shapes and the
/// person's patterns over the whole line, then no control characters.
fn masked(line: &str, literals: &[String]) -> String {
    sanitize(&scrub(line.trim_end(), literals))
}

/// What a successor process needs to hold the same lines back: what was cleared, and of each
/// screen handed over the rows that are not to be saved or carried.
pub(crate) fn history_to_wire(rt: &Runtime) -> Value {
    let sessions: Vec<(String, Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .map(|(id, s)| (id.clone(), s.clone()))
        .collect();
    let literals = rt.redactions();
    let through = deleted_through(rt).unwrap_or(u64::MAX);
    let screens: Vec<_> = sessions
        .iter()
        .map(|(id, s)| {
            let all = masked_lines(s, &literals, usize::MAX).ok().flatten();
            let rows: Vec<String> = crate::runtime::screen_text(&s.snapshot().screen)
                .lines()
                .map(|row| masked(row, &literals))
                .filter(|row| !row.is_empty())
                .collect();
            (id, all, rows)
        })
        .collect();
    let history = rt.history.gate.locked();
    let mut held = serde_json::Map::new();
    for (id, all, rows) in screens {
        if !history.taken.contains_key(id) {
            continue;
        }
        let Some(all) = all else {
            held.insert(id.clone(), json!({"closed": true}));
            continue;
        };
        let mut kept = std::collections::HashMap::<String, usize>::new();
        for line in history.keep(id, all.clone(), &literals, through, true) {
            *kept.entry(line).or_default() += 1;
        }
        // Newest first: what `keep` leaves of equal lines is the newest of them.
        let dropped: Vec<String> = all
            .into_iter()
            .rev()
            .filter(|line| match kept.get_mut(line) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => !line.is_empty(),
            })
            .collect();
        // A line wrapped over several rows may arrive as that many lines.
        let mut gone: Vec<&String> = rows
            .iter()
            .filter(|row| dropped.iter().any(|line| line.contains(row.as_str())))
            .collect();
        gone.extend(dropped.iter().filter(|line| line.len() <= MAX_LINE));
        held.insert(id.clone(), json!({"gone": gone}));
    }
    json!({"cleared": history.cleared, "cleared_through": history.cleared_through, "held": held})
}

/// The successor's side of [`history_to_wire`].
pub(crate) fn history_from_wire(rt: &Runtime, wire: &Value) {
    let mut history = rt.history.gate.locked();
    for id in wire["cleared"].as_array().into_iter().flatten() {
        if let Some(id) = id.as_u64() {
            history.remember_cleared(id);
        }
    }
    let through = wire["cleared_through"].as_u64().unwrap_or(0);
    history.cleared_through = history.cleared_through.max(through);
    let screens = wire["held"].as_object().into_iter().flatten();
    let screens = screens
        .map(|(id, held)| {
            let lines = held["gone"].as_array().map(|gone| {
                gone.iter()
                    .filter_map(|l| l.as_str().map(str::to_owned))
                    .collect()
            });
            (id.clone(), lines)
        })
        .collect();
    history.take(screens);
}

/// What is on the screen of the session named, or of every session: what a clear or a deletion
/// takes. `None` for one whose terminal does not answer.
fn on_screen(rt: &Runtime, only: Option<&str>) -> Vec<(String, Option<Vec<String>>)> {
    let sessions: Vec<(String, Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .filter(|(id, _)| only.is_none_or(|only| only == id.as_str()))
        .map(|(id, s)| (id.clone(), s.clone()))
        .collect();
    let literals = rt.redactions();
    sessions
        .into_iter()
        .map(|(id, s)| {
            let lines = masked_lines(&s, &literals, usize::MAX).ok().flatten();
            (id, lines)
        })
        .collect()
}

/// The newest `max` of `lines`.
fn newest(mut lines: Vec<String>, max: usize) -> Vec<String> {
    lines.drain(..lines.len().saturating_sub(max));
    lines
}

/// The newest `max` lines of the scrollback and screen text of `session`, oldest first, each
/// masked whole (a line wrapped over several rows is read as one). `None` when the terminal does
/// not answer.
fn masked_lines(
    session: &crate::session::Session,
    literals: &[String],
    max: usize,
) -> Result<Option<Vec<String>>, crate::session::EngineTimeout> {
    let Some((text, _)) = session.history_text(0, usize::MAX, false, true)? else {
        return Ok(None);
    };
    let mut lines: Vec<String> = text.lines().map(|l| masked(l, literals)).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    Ok(Some(newest(lines, max)))
}

/// The lines of an ended session that a reconnect may show again, as they were read, with what
/// they were read under.
pub(crate) struct OldLines {
    /// The session they were read from, after those it carried lines of.
    from: Vec<String>,
    epoch: u64,
    literals: Vec<String>,
    lines: Vec<String>,
}

/// Reads them, under the same rules as saved history (`history.policy` `max_lines`, masking,
/// deletions). Kept nowhere. That saved history is off deletes nothing.
pub(crate) fn old_lines(rt: &Runtime, id: &str, session: &crate::session::Session) -> OldLines {
    let max = rt
        .more
        .core
        .d
        .locked()
        .restore
        .policy
        .max_lines
        .clamp(1, 20_000);
    let literals = rt.redactions();
    let all = masked_lines(session, &literals, usize::MAX)
        .ok()
        .flatten()
        .unwrap_or_default();
    let (epoch, from, lines) = {
        let history = rt.history.gate.locked();
        let mut from: Vec<String> = history
            .taken
            .get(id)
            .into_iter()
            .flat_map(|t| t.others.iter().flat_map(|o| o.from.clone()))
            .collect();
        from.push(id.to_owned());
        // A deletion by `privacy.delete` covers the whole session.
        let lines = match deleted_through(rt) {
            Ok(through)
                if session_number(id).is_some_and(|n| n > through.max(history.deleted_through)) =>
            {
                let own = history.keep(id, all, &literals, through, false);
                newest(own.into_iter().flat_map(folded).collect(), max)
            }
            _ => Vec::new(),
        };
        (history.epoch, from, lines)
    };
    OldLines {
        from,
        epoch,
        literals,
        lines,
    }
}

/// Puts `old` above everything the new session `id`, held at its start, will print, then
/// `line`, and lets it go. The lines are left out if history or a pattern changed since they
/// were read. Returns how many are shown.
pub(crate) fn show_old_lines(
    rt: &Runtime,
    id: &str,
    session: &crate::session::Session,
    old: OldLines,
    line: &str,
) -> usize {
    let live: Vec<String> = rt.sessions.locked().keys().cloned().collect();
    // Under the gate: no deletion comes between the look and the lines entering the terminal.
    let mut history = rt.history.gate.locked();
    let unchanged = history.epoch == old.epoch && rt.redactions() == old.literals;
    let lines = if unchanged { old.lines } else { Vec::new() };
    if !lines.is_empty() {
        let among = lines.iter().filter(|l| *l == line).count();
        history.prune(&live);
        history
            .taken
            .entry(id.to_owned())
            .or_default()
            .others
            .push(Other {
                from: old.from,
                lines: lines.iter().cloned().collect(),
                above: Some((line.to_owned(), among)),
            });
    }
    let mut out = String::new();
    for l in &lines {
        out.push_str("\x1b[2m");
        out.push_str(l);
        out.push_str("\x1b[0m\r\n");
    }
    out.push_str(&format!("\x1b[7m{line}\x1b[0m\r\n"));
    session.release(out.into_bytes());
    lines.len()
}

const SUPPRESSED: &str =
    "automatic history saving is suppressed after history of this session was cleared or deleted";

fn save_one(rt: &Arc<Runtime>, session: &str, explicit: bool) -> CallResult {
    let (enabled, max) = {
        let d = rt.more.core.d.locked();
        (
            d.restore.policy.enabled,
            d.restore.policy.max_lines.clamp(1, 20_000),
        )
    };
    if !enabled {
        return Err(err(
            "disabled",
            "history is off; enable with history.policy {enabled:true}",
        ));
    }
    let through = deleted_through(rt).map_err(|e| err("io", e.to_string()))?;
    let epoch = {
        let history = rt.history.write()?;
        if !explicit && history.is_gone(session, through) {
            return Err(err("disabled", SUPPRESSED));
        }
        history.epoch
    };
    let file = hist_file(rt, session)?;
    // Scrollback and screen, oldest first; the newest `max` lines are kept.
    let session_now = rt.get(session)?;
    let literals = rt.redactions();
    let lines = masked_lines(&session_now, &literals, usize::MAX)?
        .ok_or_else(|| err("unavailable", "terminal engine is not running"))?;
    // Read under the gate after the screen: what was put on it is noted before it shows.
    let lines = rt
        .history
        .gate
        .locked()
        .keep(session, lines, &literals, through, true);
    let lines: Vec<String> = newest(lines, max).iter().map(|l| bounded(l)).collect();
    let doc = json!({"schema": 1, "session": session, "saved_at_ms": now_ms(), "lines": lines, "visible_screen_only": false, "scrollback": true});
    commit_history(
        rt,
        session,
        explicit,
        epoch,
        &file,
        doc.to_string().as_bytes(),
    )?;
    Ok(
        json!({"session": session, "lines": lines.len(), "saved_at_ms": doc["saved_at_ms"], "source": "observed"}),
    )
}

/// A snapshot can wait here while authority changes. Hold the gate through the durable write.
fn commit_history(
    rt: &Runtime,
    session: &str,
    explicit: bool,
    epoch: u64,
    file: &Path,
    bytes: &[u8],
) -> Result<(), crate::proto::ErrorBody> {
    let history = rt.history.write()?;
    if history.epoch != epoch {
        return Err(err("conflict", "history changed during save"));
    }
    let through = deleted_through(rt).map_err(|e| err("io", e.to_string()))?;
    if !explicit && history.is_gone(session, through) {
        return Err(err("disabled", SUPPRESSED));
    }
    write_durable(file, bytes).map_err(|e| err("io", e.to_string()))
}

fn load(file: &Path) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    (v["schema"] == 1).then_some(v)
}

/// Shows saved history in `session` between boundary lines. Output only.
pub fn show(rt: &Arc<Runtime>, session: &str, from: &str) -> CallResult {
    let file = hist_file(rt, from)?;
    let v =
        load(&file).ok_or_else(|| err("not_found", format!("no saved history for {session}")))?;
    // Masked again: a pattern added since they were saved applies to them too.
    let literals = rt.redactions();
    let lines: Vec<String> = v["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().map(|l| bounded(&masked(l, &literals))))
        .collect();
    let mut out = format!(
        "\r\n\x1b[7m── restored history: {} lines saved at {} ms (read-only; nothing here is run) ──\x1b[0m\r\n",
        lines.len(),
        v["saved_at_ms"]
    );
    for l in &lines {
        out.push_str("\x1b[2m");
        out.push_str(l);
        out.push_str("\x1b[0m\r\n");
    }
    out.push_str("\x1b[7m── end of restored history; new shell output below ──\x1b[0m\r\n");
    let target = rt.get(session)?;
    if from != session {
        let live: Vec<String> = rt.sessions.locked().keys().cloned().collect();
        let mut history = rt.history.write()?;
        history.prune(&live);
        history
            .taken
            .entry(session.to_owned())
            .or_default()
            .others
            .push(Other {
                from: vec![from.to_owned()],
                lines: lines.iter().filter(|l| !l.is_empty()).cloned().collect(),
                above: None,
            });
    }
    target.inject_output(out.into_bytes());
    rt.emit(
        "history.restored",
        json!({"session": session, "lines": lines.len()}),
    );
    Ok(
        json!({"session": session, "restored_lines": lines.len(), "boundary": true, "typed_into_shell": false}),
    )
}

/// Called after a cold restart re-created a pane: show its history if the policy allows.
pub fn on_restored(rt: &Arc<Runtime>, session: &str) {
    // The records this pane came back with: the programs that ended with the restart.
    let ids: Vec<String> = rt
        .more
        .core
        .d
        .locked()
        .restore
        .records
        .iter()
        .filter(|r| r.session.as_deref() == Some(session))
        .map(|r| r.id.clone())
        .collect();
    if !ids.is_empty() {
        rt.st
            .restored_untouched
            .locked()
            .insert(session.to_string(), ids);
    }
    if rt.more.core.d.locked().restore.policy.enabled {
        let _ = show(rt, session, session);
    }
}

/// Called after human input (typing, keys, paste, dropped paths). The first one in a restored
/// pane means the person carried on in the new shell: the resume records it came back with are
/// dropped for every window and saved, so no later window offers them. A record reported after
/// the restore (a program running there now) is kept. Only a person counts: the app or the CLI
/// (an unlimited caller, see [`crate::access::acts_for_person`]). `session.send_text`, agent
/// prompts, and MCP, plugin, grant or pane-token callers of the same actions leave the offer. After
/// the first input every keystroke costs one map lookup.
pub fn on_first_input(rt: &Runtime, session: &str) {
    let ids = {
        let mut untouched = rt.st.restored_untouched.locked();
        if !untouched.contains_key(session)
            || !crate::access::acts_for_person(&crate::access::current())
        {
            return;
        }
        untouched.remove(session).unwrap_or_default()
    };
    let records = {
        let mut g = rt.more.core.d.locked();
        let before = g.restore.records.len();
        g.restore.records.retain(|r| !ids.contains(&r.id));
        before - g.restore.records.len()
    };
    if records == 0 {
        return;
    }
    rt.more.core.save();
    rt.emit(
        "resume.dropped",
        json!({"session": session, "records": records, "reason": "input"}),
    );
}

/// Called when the daemon stops: keep history of live sessions when enabled.
pub fn save_all(rt: &Arc<Runtime>) {
    if !rt.more.core.d.locked().restore.policy.enabled {
        return;
    }
    let ids: Vec<String> = rt.sessions.locked().keys().cloned().collect();
    for s in ids {
        let _ = save_one(rt, &s, false);
    }
}

fn exe_ok(exe: &str) -> bool {
    let p = Path::new(exe);
    p.is_absolute() && !exe.contains('\0') && p.is_file()
}

fn arg_ok(a: &str) -> bool {
    !a.is_empty()
        && a.len() <= 256
        && !a.contains(['\0', '\n'])
        && !a.chars().any(|c| c.is_control())
}

fn flag_name(a: &str) -> &str {
    a.split('=').next().unwrap_or(a)
}

/// Allowed flags for `exe`, if it is allowlisted.
fn allowed(d: &Data, exe: &str) -> Option<Vec<String>> {
    d.allow
        .iter()
        .find(|a| a.exe == exe)
        .map(|a| a.flags.clone())
}

pub(super) fn validate_reported_record(
    d: &Data,
    record: &Record,
) -> Result<(), crate::proto::ErrorBody> {
    if record.expires_ms <= now_ms() {
        return Err(err("expired", "the resume record has expired"));
    }
    let exe = record
        .argv
        .first()
        .ok_or_else(|| err("denied", "the resume executable is missing"))?;
    let flags = allowed(d, exe).filter(|_| exe_ok(exe)).ok_or_else(|| {
        err(
            "denied",
            "executable is no longer allowlisted or no longer exists",
        )
    })?;
    let args = &record.argv[1..];
    if args.len() > 16
        || args
            .iter()
            .any(|a| !arg_ok(a) || (a.starts_with('-') && !flags.iter().any(|f| f == flag_name(a))))
    {
        return Err(err("denied", "resume arguments are no longer allowed"));
    }
    canon_dir(&record.cwd)?;
    Ok(())
}

pub(super) fn canon_dir(cwd: &str) -> Result<String, crate::proto::ErrorBody> {
    if !Path::new(cwd).is_absolute() {
        return Err(err("invalid_params", "cwd must be absolute"));
    }
    std::fs::canonicalize(cwd)
        .ok()
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned())
        .ok_or_else(|| err("invalid_params", "cwd is not an existing directory"))
}

fn push_record(d: &mut Data, mut r: Record) -> Record {
    let now = now_ms();
    d.records.retain(|x| x.expires_ms > now);
    if d.records.len() >= MAX_RECORDS {
        d.records.remove(0);
    }
    d.next_record += 1;
    r.id = format!("rr{}", d.next_record);
    d.records.push(r.clone());
    r
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    if !handles(m) {
        return None;
    }
    Some(dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "resume.recovery" => super::auto_restore::configure(rt, p),
        "history.policy" => {
            let mut g = rt.more.core.edit()?;
            if let Some(e) = p["enabled"].as_bool() {
                g.restore.policy.enabled = e;
            }
            if let Some(n) = p["max_lines"].as_u64() {
                g.restore.policy.max_lines = (n as usize).clamp(1, 20_000);
            }
            let v = json!({"enabled": g.restore.policy.enabled, "max_lines": g.restore.policy.max_lines, "redacted": true, "visible_screen_only": false, "scrollback": true});
            drop(g);
            rt.more.core.commit()?;
            Ok(v)
        }
        "history.save" => {
            if p["all"].as_bool() == Some(true) {
                let ids: Vec<String> = rt.sessions.locked().keys().cloned().collect();
                let saved: Vec<Value> = ids
                    .iter()
                    .filter_map(|s| save_one(rt, s, true).ok())
                    .collect();
                return Ok(json!({"saved": saved}));
            }
            save_one(rt, str_arg(&p, "session")?, true)
        }
        "history.get" => {
            let s = str_arg(&p, "session")?;
            let v = load(&hist_file(rt, s)?).ok_or_else(|| err("not_found", "no saved history"))?;
            // Paged: up to 20,000 saved lines cannot fit one reply. `offset`/`limit` pick lines
            // (default 2000, at most 5000) and the page also stops at 2 MiB; `more` says to ask
            // again with `offset` advanced by the lines returned.
            let all = v["lines"].as_array().cloned().unwrap_or_default();
            let offset = (p["offset"].as_u64().unwrap_or(0) as usize).min(all.len());
            let limit = (p["limit"].as_u64().unwrap_or(2000) as usize).clamp(1, 5000);
            let literals = rt.redactions();
            let mut lines = vec![];
            let mut bytes = 0usize;
            for l in all.iter().skip(offset).take(limit) {
                bytes += l.to_string().len() + 1;
                if bytes > 2 * 1024 * 1024 && !lines.is_empty() {
                    break;
                }
                let l = l
                    .as_str()
                    .map_or_else(|| l.clone(), |l| json!(bounded(&masked(l, &literals))));
                lines.push(l);
            }
            let more = offset + lines.len() < all.len();
            Ok(
                json!({"session": s, "restored": true, "source": "restored_history", "saved_at_ms": v["saved_at_ms"], "lines": lines, "offset": offset, "total": all.len(), "more": more, "visible_screen_only": false, "scrollback": true}),
            )
        }
        "history.restore" => {
            let s = str_arg(&p, "session")?;
            let from = p["from"].as_str().unwrap_or(s);
            // `from` names a second session whose saved history is shown: a restricted caller
            // needs it among its own sessions, as it would for any target (AUZ-02).
            let caller = crate::access::current();
            if from != s
                && caller.restricted()
                && !caller
                    .sessions
                    .as_ref()
                    .is_some_and(|l| l.iter().any(|x| x == from))
            {
                return Err(err(
                    "denied",
                    "history.restore: from names a session this connection is not limited to",
                ));
            }
            if !rt.more.core.d.locked().restore.policy.enabled {
                return Err(err("disabled", "history is off"));
            }
            show(rt, s, from)
        }
        "history.clear" => {
            if p["confirm"] != "clear" {
                return Err(err("confirm_required", "repeat with confirm:\"clear\""));
            }
            let all = p["all"].as_bool() == Some(true);
            let named = if all {
                None
            } else {
                Some(str_arg(&p, "session")?.to_owned())
            };
            // Read before the gate is taken: it waits on each terminal.
            let screens = on_screen(rt, named.as_deref());
            let last = rt.last_assigned_session_id();
            let mut history = rt.history.write()?;
            history.epoch = history.epoch.wrapping_add(1);
            history.take(screens);
            let mut n = 0;
            if all {
                history.cleared_through = history.cleared_through.max(last);
                if let Some(d) = rt.st.dir.as_ref().map(|d| d.join("more").join("history"))
                    && let Ok(rd) = std::fs::read_dir(d)
                {
                    for e in rd.flatten() {
                        n += std::fs::remove_file(e.path()).is_ok() as u32;
                    }
                }
            } else {
                let session = named.unwrap_or_default();
                let file = hist_file(rt, &session)?;
                // Only an id that was given out is remembered.
                if let Some(id) = session_number(&session).filter(|&id| id >= 1 && id <= last) {
                    history.remember_cleared(id);
                }
                n = std::fs::remove_file(file).is_ok() as u32;
            }
            Ok(json!({"deleted": n}))
        }
        "resume.agent" => {
            if p["trust"] != true {
                return Err(err(
                    "confirm_required",
                    "resuming starts a program with your existing credentials; repeat with trust:true",
                ));
            }
            let (name, kind, id) = (
                str_arg(&p, "name")?,
                str_arg(&p, "kind")?,
                str_arg(&p, "id")?,
            );
            let Some(argv) = rt.resume_argv_for(kind, id) else {
                return Err(err(
                    "unsupported",
                    format!(
                        "{kind} has no verified resume form or the id is not acceptable; start fresh instead"
                    ),
                ));
            };
            if !on_path(&argv[0]) {
                return Err(err(
                    "not_found",
                    format!("{} is not installed on this host's PATH", argv[0]),
                ));
            }
            match rt.call(
                "agent.start",
                json!({"name": name, "kind": kind, "resume": id}),
            ) {
                Ok(v) => Ok(
                    json!({"resumed": true, "agent": v, "launch": argv[..argv.len() - 1], "note": "the provider restores its own conversation; continuity is not verified here"}),
                ),
                Err(e) => {
                    Ok(json!({"resumed": false, "error": {"code": e.code, "message": e.message}}))
                }
            }
        }
        "resume.allow" => {
            let mut g = rt.more.core.edit()?;
            if let Some(set) = p["set"].as_array() {
                let mut v: Vec<AllowExe> = vec![];
                for x in set {
                    let a: AllowExe = serde_json::from_value(x.clone())
                        .map_err(|e| err("invalid_params", e.to_string()))?;
                    if !exe_ok(&a.exe) || a.flags.iter().any(|f| !f.starts_with('-') || !arg_ok(f))
                    {
                        return Err(err(
                            "invalid_params",
                            format!(
                                "{}: exe must be an absolute existing file; flags must start with '-'",
                                a.exe
                            ),
                        ));
                    }
                    v.push(a);
                }
                g.restore.allow = v;
            }
            let v = json!({"allow": g.restore.allow});
            drop(g);
            rt.more.core.commit()?;
            Ok(v)
        }
        "resume.report" => {
            let (exe, session) = (str_arg(&p, "exe")?, str_arg(&p, "session")?);
            let args: Vec<String> = serde_json::from_value(p["args"].clone()).unwrap_or_default();
            let expires = p["expires_ms"]
                .as_u64()
                .unwrap_or(now_ms() + 24 * 3600 * 1000);
            let now = now_ms();
            if expires <= now || expires > now + MAX_TTL_MS {
                return Err(err(
                    "invalid_params",
                    "expires_ms must be in the future and within 7 days",
                ));
            }
            if args.len() > 16 || args.iter().any(|a| !arg_ok(a)) {
                return Err(err(
                    "invalid_params",
                    "up to 16 plain arguments of 256 bytes",
                ));
            }
            let cwd = canon_dir(str_arg(&p, "cwd")?)?;
            rt.get(session)?;
            let mut g = rt.more.core.edit()?;
            let flags = allowed(&g.restore, exe).ok_or_else(|| {
                err(
                    "denied",
                    format!("{exe} is not an allowlisted resume executable (resume.allow)"),
                )
            })?;
            if !exe_ok(exe) {
                return Err(err("denied", "executable no longer exists"));
            }
            for a in &args {
                if a.starts_with('-') && !flags.iter().any(|f| f == flag_name(a)) {
                    return Err(err(
                        "denied",
                        format!("flag {} is not allowed for {exe}", flag_name(a)),
                    ));
                }
            }
            let id = p["id"].as_str().map(|s| clip(s, 128));
            let mut argv = vec![exe.to_string()];
            argv.extend(args);
            let r = push_record(
                &mut g.restore,
                Record {
                    id: String::new(),
                    source: "reported".into(),
                    session: Some(session.into()),
                    argv,
                    cwd,
                    provider_id: id,
                    expires_ms: expires,
                },
            );
            drop(g);
            rt.more.core.commit()?;
            Ok(
                json!({"record": r.id, "source": "claimed", "expires_ms": r.expires_ms, "validated": true}),
            )
        }
        "resume.rules" => {
            let mut g = rt.more.core.edit()?;
            if let Some(e) = p["enabled"].as_bool() {
                g.restore.rules_enabled = e;
            }
            if let Some(rs) = p["rules"].as_array() {
                let mut v: Vec<Rule> = vec![];
                for x in rs {
                    let r: Rule = serde_json::from_value(x.clone())
                        .map_err(|e| err("invalid_params", e.to_string()))?;
                    let flags = r
                        .keep_flags
                        .iter()
                        .chain(&r.value_flags)
                        .chain(&r.drop_flags);
                    if r.command.is_empty()
                        || r.command.contains('/')
                        || flags
                            .into_iter()
                            .any(|f| !f.starts_with('-') || f.contains('='))
                    {
                        return Err(err(
                            "invalid_params",
                            "command is a bare name; flags start with '-' and carry no '='",
                        ));
                    }
                    if r.replace_exe.as_deref().is_some_and(|e| !exe_ok(e)) {
                        return Err(err(
                            "invalid_params",
                            "replace_exe must be an absolute existing file",
                        ));
                    }
                    v.push(r);
                }
                g.restore.rules = v;
            }
            let v = json!({"enabled": g.restore.rules_enabled, "rules": g.restore.rules, "default": "off; commands without a rule are never resumed"});
            drop(g);
            rt.more.core.commit()?;
            Ok(v)
        }
        "resume.plan" => {
            let argv: Vec<String> = serde_json::from_value(p["argv"].clone())
                .map_err(|_| err("invalid_params", "argv:[string] is required"))?;
            let cwd = canon_dir(str_arg(&p, "cwd")?)?;
            let mut g = rt.more.core.edit()?;
            if !g.restore.rules_enabled {
                return Err(err(
                    "disabled",
                    "detection-based resume is off (resume.rules {enabled:true})",
                ));
            }
            let first = argv
                .first()
                .filter(|a| arg_ok(a))
                .ok_or_else(|| err("invalid_params", "argv is empty"))?;
            let base = Path::new(first)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            let rule = g
                .restore
                .rules
                .iter()
                .find(|r| r.command == base)
                .cloned()
                .ok_or_else(|| err("denied", format!("no rule for {base}; not resumable")))?;
            let exe = rule.replace_exe.clone().unwrap_or_else(|| first.clone());
            if !exe_ok(&exe) {
                return Err(err(
                    "denied",
                    "the executable must be an absolute existing path (observed argv[0] was not, and no replacement is set)",
                ));
            }
            let (mut out, mut dropped, mut i) = (vec![exe], vec![], 1);
            while i < argv.len() {
                let a = &argv[i];
                if !arg_ok(a) {
                    return Err(err("denied", "an argument is not acceptable"));
                }
                let name = flag_name(a);
                if a.starts_with('-') && rule.keep_flags.iter().any(|f| f == name) {
                    out.push(a.clone());
                } else if a.starts_with('-') && rule.value_flags.iter().any(|f| f == name) {
                    out.push(a.clone());
                    if !a.contains('=') {
                        i += 1;
                        let v = argv
                            .get(i)
                            .filter(|v| arg_ok(v) && !v.starts_with('-'))
                            .ok_or_else(|| err("denied", format!("{name} needs a plain value")))?;
                        out.push(v.clone());
                    }
                } else if a.starts_with('-') && rule.drop_flags.iter().any(|f| f == name) {
                    dropped.push(a.clone());
                } else {
                    return Err(err(
                        "denied",
                        format!("{a} is not named by the rule for {base}; refusing to guess"),
                    ));
                }
                i += 1;
            }
            let r = push_record(
                &mut g.restore,
                Record {
                    id: String::new(),
                    source: "detected".into(),
                    session: None,
                    argv: out,
                    cwd,
                    provider_id: None,
                    expires_ms: now_ms() + 3600 * 1000,
                },
            );
            drop(g);
            rt.more.core.commit()?;
            Ok(
                json!({"record": r.id, "argv": r.argv, "dropped": dropped, "source": "detected", "runs_nothing": true, "expires_ms": r.expires_ms}),
            )
        }
        "resume.list" => {
            let now = now_ms();
            let g = rt.more.core.d.locked();
            Ok(json!(g.restore.records.iter().map(|r| json!({"record": r.id, "source": r.source, "session": r.session, "argv": r.argv, "cwd": r.cwd, "expires_ms": r.expires_ms, "expired": r.expires_ms <= now})).collect::<Vec<_>>()))
        }
        "resume.run" => {
            if p["confirm"] != true {
                return Err(err("confirm_required", "repeat with confirm:true"));
            }
            let (rec, session) = (str_arg(&p, "record")?, str_arg(&p, "session")?);
            let r = {
                let g = rt.more.core.d.locked();
                g.restore
                    .records
                    .iter()
                    .find(|r| r.id == rec)
                    .cloned()
                    .ok_or_else(|| err("not_found", "no such record"))?
            };
            if r.expires_ms <= now_ms() {
                return Err(err("expired", "the resume record has expired"));
            }
            if r.session.as_deref().is_some_and(|s| s != session) {
                return Err(err("denied", "the record was reported for another session"));
            }
            {
                let g = rt.more.core.d.locked();
                if r.source == "reported" {
                    validate_reported_record(&g.restore, &r)?;
                } else if r.source != "detected" || !r.argv.first().is_some_and(|exe| exe_ok(exe)) {
                    return Err(err(
                        "denied",
                        "the resume executable is no longer available",
                    ));
                }
            }
            let mut argv: Vec<String> = [
                "/bin/sh",
                "-c",
                "cd -- \"$1\" && shift && exec \"$@\"",
                "sh",
            ]
            .map(String::from)
            .to_vec();
            argv.push(r.cwd.clone());
            argv.extend(r.argv.clone());
            rt.call("session.resume", json!({"session": session, "argv": argv}))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
impl History {
    pub(crate) fn cleared_len(&self) -> usize {
        self.gate.locked().cleared.len()
    }

    /// As a successor process starts: nothing remembered.
    pub(crate) fn forget(&self) {
        *self.gate.locked() = Default::default();
    }
}
