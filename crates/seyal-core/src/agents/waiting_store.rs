//! What a person wrote must not be lost: the messages that wait for an agent, and the text a
//! failed task needs for Try Again, kept in one private file (`waiting.json` in the state
//! directory) so that a restart of the service does not end them.
//!
//! * The file is written whole, atomically and durably, owner-only, as a versioned store
//!   (`store_schema`). An older Seyal never reads it. A newer, damaged or unreadable file never
//!   stops the service: it is set aside or left as it is and the store starts empty.
//! * Only text that still has work to do is kept: a message that waits, is being sent, or was not
//!   sent; the text of a task that has not finished or can be tried again. Delivered, removed and
//!   finished text leaves the file at the next write.
//! * A message is marked `sending` on disk before it is typed. A crash between typing and
//!   recording therefore comes back as "may have been sent", and is never sent again by itself.
//! * After a cold restart an old message is never typed by itself, to the same agent or another:
//!   it is listed as `unsent` with Send Now, Copy and Remove for the person to choose from.
//! * Task text (for Try Again) is prompt text: it is kept only with `runs.save_text` on, and only
//!   when redaction would not change it.
//! * Retention: `runs.max_age_days` (30 by default); at most [`MAX_ROWS`] messages. `runs.enabled`
//!   off keeps nothing on disk. `privacy.delete` of `agent_tasks` or `layout` erases the file, its
//!   set-aside and backup copies, the list of unsent messages and the messages still waiting.
//! * The text is the person's own words, so it is stored as written, not scrubbed: what is
//!   typed later must be what they wrote. Logs and exports still redact it.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{now_ms, task_start_now::RETRYABLE, team::Queued};
use crate::{runtime::Runtime, sync::LockExt};

pub(crate) const FILE: &str = "waiting.json";
const SCHEMA: u32 = 1;
/// Messages kept in all: waiting, unsent and being sent.
pub(crate) const MAX_ROWS: usize = 256;
/// Task texts kept for Try Again.
const MAX_RETRY: usize = 128;
const LONGEST: usize = 4096;
const ASK_MAX: usize = 16 * 1024;
const KEEP_MAX: usize = 16 * 1024;
/// Ids of unsent messages start here, so they never meet the numbers a new agent hands out.
pub(crate) const UNSENT_BASE: u64 = 1 << 40;

/// A message that was not sent and is not waiting for an agent any more.
#[derive(Clone, Debug)]
pub(crate) struct Unsent {
    pub id: u64,
    pub agent: String,
    /// The session the agent had when it was written (empty if not known).
    pub session: String,
    pub text: String,
    pub queued_ms: u64,
    /// It was being typed when the service stopped: it may have reached the agent.
    pub maybe_sent: bool,
    /// An agent (not the person) queued it: only the person reads it now.
    pub by_grant: bool,
    /// Being sent now by the person's choice.
    pub sending: bool,
    /// It was written while its agent lived (not yet unsent): a live handoff brings its own.
    pub from_live: bool,
}

/// What the agent's record held when it went away.
pub(crate) struct Retired {
    pub agent: String,
    pub session: String,
    pub rows: VecDeque<Queued>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredMsg {
    agent: String,
    #[serde(default)]
    session: String,
    text: String,
    #[serde(default)]
    queued_ms: u64,
    /// `queued`, `sending`, `dropped` or `unsent`.
    status: String,
    #[serde(default)]
    by_grant: bool,
    #[serde(default)]
    maybe_sent: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredRetry {
    task: String,
    #[serde(default)]
    run: String,
    ask: String,
    #[serde(default)]
    keep: Option<Value>,
    #[serde(default)]
    created_ms: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Doc {
    #[serde(default)]
    messages: Vec<StoredMsg>,
    #[serde(default)]
    retry: Vec<StoredRetry>,
}

/// What the runtime holds between writes (inside the team table's lock).
#[derive(Default)]
pub(crate) struct Mem {
    pub unsent: Vec<Unsent>,
    next_unsent: u64,
    /// The file was read (once per start).
    loaded: bool,
    /// Sessions whose waiting messages came with a live handoff: the file's rows for them are old.
    pub adopted: HashSet<String>,
    /// Task texts read from the file, put on the tasks that came back from the journal.
    retry: HashMap<String, StoredRetry>,
}

/// The write side, owned by the pack: one writer at a time, and nothing after a handoff.
#[derive(Default)]
pub(crate) struct Io {
    /// The file is from a newer build (or unreadable): never written over.
    pub frozen: bool,
    /// A handoff is under way or done: the successor owns the file.
    pub handed_off: bool,
    /// The bytes last written, so an unchanged file is not written again.
    pub(crate) last: Option<Vec<u8>>,
}

impl Mem {
    pub(crate) fn add_unsent(&mut self, agent: &str, session: &str, q: &Queued) {
        if self.unsent.len() >= MAX_ROWS {
            return;
        }
        self.next_unsent += 1;
        self.unsent.push(Unsent {
            id: UNSENT_BASE + self.next_unsent,
            agent: agent.to_owned(),
            session: session.to_owned(),
            text: q.text.clone(),
            queued_ms: q.queued_ms,
            maybe_sent: q.status == "sending",
            by_grant: q.grant.is_some(),
            sending: false,
            from_live: false,
        });
    }
}

/// The file and its set-aside or backup copies.
fn remove_all(file: &std::path::Path) -> std::io::Result<usize> {
    match std::fs::remove_file(file) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    crate::private::remove_copies(file)
}

/// Whether `q` is text this store keeps.
fn kept(q: &Queued) -> bool {
    matches!(q.status, "queued" | "sending" | "dropped")
}

impl Runtime {
    fn waiting_file(&self) -> Option<std::path::PathBuf> {
        self.st.dir.as_ref().map(|d| d.join(FILE))
    }

    /// Whether text may be written to disk at all: the person turned run history off, or the
    /// directory is not ours.
    fn waiting_disk_ok(&self) -> bool {
        self.waiting_file().is_some() && self.run_enabled() && self.owns_state_dir()
    }

    /// Whether messages are kept on disk at all (history on, directory ours).
    pub(crate) fn waiting_on_disk(&self) -> bool {
        self.waiting_disk_ok()
    }

    fn run_enabled(&self) -> bool {
        self.run_setting("runs.enabled")
    }

    fn waiting_max_age_ms(&self) -> u64 {
        self.setting_u64("runs.max_age_days", 30).max(1) * 86_400_000
    }

    /// How many messages the runtime holds, for the limit.
    pub(crate) fn waiting_rows(&self) -> usize {
        let live: usize = self.x_inner(|i| {
            i.per
                .values()
                .filter_map(|p| p.slots.get::<super::team::TeamSlot>())
                .map(|t| t.queue.iter().filter(|q| kept(q)).count())
                .sum()
        });
        live + self.x_team(|t| t.waiting.unsent.len())
    }

    /// Moves what an agent's record held when it went away to the list of unsent messages.
    pub(crate) fn retire_queue(&self, agent: &str, session: &str, rows: VecDeque<Queued>) {
        if rows.iter().any(kept) {
            self.packs.teamwork().retired.locked().push(Retired {
                agent: agent.to_owned(),
                session: session.to_owned(),
                rows,
            });
        }
    }

    /// Writes what is waiting. Called after every change; a change that cannot be written is
    /// kept in memory and the next write tries again. Returns whether the file is current.
    pub(crate) fn persist_waiting(&self) -> bool {
        let Some(file) = self.waiting_file() else {
            return false;
        };
        let pack = self.packs.teamwork();
        let mut io = pack.waiting_io.locked();
        // What agents' records gave up since the last write becomes unsent.
        let retired = std::mem::take(&mut *pack.retired.locked());
        let live: Vec<StoredMsg> = self.x_inner(|i| {
            i.per
                .iter()
                .filter_map(|(name, p)| {
                    let team = p.slots.get::<super::team::TeamSlot>()?;
                    Some(team.queue.iter().filter(|q| kept(q)).map(|q| StoredMsg {
                        agent: name.clone(),
                        session: p.session.clone(),
                        text: q.text.clone(),
                        queued_ms: q.queued_ms,
                        status: q.status.to_owned(),
                        by_grant: q.grant.is_some(),
                        maybe_sent: false,
                    }))
                })
                .flatten()
                .collect()
        });
        let max_age = self.waiting_max_age_ms();
        let now = now_ms();
        // Task text is prompt text: like the run history it is kept only with `runs.save_text`.
        let save_text = self.run_setting("runs.save_text");
        let (unsent, retry) = self.x_team(|t| {
            for r in retired {
                for q in r.rows.iter().filter(|q| kept(q)) {
                    t.waiting.add_unsent(&r.agent, &r.session, q);
                }
            }
            t.waiting
                .unsent
                .retain(|u| now.saturating_sub(u.queued_ms) <= max_age);
            let unsent: Vec<StoredMsg> = t
                .waiting
                .unsent
                .iter()
                .map(|u| StoredMsg {
                    agent: u.agent.clone(),
                    session: u.session.clone(),
                    text: u.text.clone(),
                    queued_ms: u.queued_ms,
                    status: "unsent".into(),
                    by_grant: u.by_grant,
                    // A row being sent is written as "may have been sent": if the service stops
                    // now, it comes back that way and is never sent again by itself.
                    maybe_sent: u.maybe_sent || u.sending,
                })
                .collect();
            let mut retry: Vec<StoredRetry> = t
                .tasks
                .iter()
                .filter_map(|(id, task)| {
                    let e = task.ext.as_ref()?;
                    let open = !super::task::is_terminal(&task.status)
                        || RETRYABLE.contains(&task.status.as_str())
                        || task.status == "dependency_failed";
                    let age_ok = now.saturating_sub(task.created_ms) <= max_age;
                    let keep = e.keep.clone().filter(|k| k.to_string().len() <= KEEP_MAX);
                    // Text the redaction would change (or cut) is not kept: Try Again must send
                    // exactly what was given.
                    let plain = |text: &str| super::task::bounded(text) == text;
                    (task.kind == "task"
                        && save_text
                        && plain(&e.ask)
                        && keep.as_ref().is_none_or(|k| plain(&k.to_string()))
                        && open
                        && age_ok
                        && !e.ask.is_empty()
                        && e.ask.len() <= ASK_MAX
                        && e.retried_as.as_deref().is_none_or(str::is_empty)
                        && e.keep.is_none() == keep.is_none())
                    .then(|| StoredRetry {
                        task: id.clone(),
                        run: e.run_id.clone().unwrap_or_default(),
                        ask: e.ask.clone(),
                        keep,
                        created_ms: task.created_ms,
                    })
                })
                .collect();
            retry.sort_by(|a, b| a.created_ms.cmp(&b.created_ms).then(a.task.cmp(&b.task)));
            let skip = retry.len().saturating_sub(MAX_RETRY);
            retry.drain(..skip);
            // The file read at start has not been put on the tasks yet (they are restored first).
            (unsent, retry)
        });
        if !self.waiting_disk_ok() || io.frozen || io.handed_off {
            // History is off, or the directory is not ours: nothing is kept on disk, and a file
            // left from before is removed when history is turned off.
            if !self.run_enabled() && self.owns_state_dir() && !io.frozen && !io.handed_off {
                let _ = remove_all(&file);
                io.last = None;
            }
            return false;
        }
        let mut messages: Vec<StoredMsg> = live.into_iter().chain(unsent).collect();
        messages.sort_by(|a, b| {
            a.queued_ms
                .cmp(&b.queued_ms)
                .then(a.agent.cmp(&b.agent))
                .then(a.text.cmp(&b.text))
        });
        messages.truncate(MAX_ROWS);
        if messages.is_empty() && retry.is_empty() {
            let had = io.last.take().is_some() || file.exists();
            if had && remove_all(&file).is_err() {
                return false;
            }
            return true;
        }
        let doc = Doc { messages, retry };
        let Ok(bytes) = crate::store_schema::encode(SCHEMA, &doc) else {
            return false;
        };
        if io.last.as_deref() == Some(&bytes) {
            return true;
        }
        match crate::private::write_durable(&file, &bytes) {
            Ok(()) => {
                io.last = Some(bytes);
                true
            }
            Err(_) => false,
        }
    }

    /// Reads the file once per start. What it holds becomes unsent messages (an agent that was
    /// handed over live brought its own, so its old rows are skipped) and task texts for the
    /// tasks the journal brings back.
    pub(crate) fn load_waiting(self: &Arc<Self>) {
        let Some(file) = self.waiting_file() else {
            return;
        };
        if !self.owns_state_dir() || self.x_team(|t| t.waiting.loaded) {
            return;
        }
        if !self.run_enabled() {
            // History is off: nothing is read, and nothing a person wrote is left on disk.
            self.x_team(|t| t.waiting.loaded = true);
            let _ = remove_all(&file);
            return;
        }
        let (doc, status) = crate::store_schema::open_as::<Doc>(&file, SCHEMA, &|_, p| Some(p));
        let pack = self.packs.teamwork();
        if status.frozen.is_some() {
            // A newer or unreadable file is never written over.
            pack.waiting_io.locked().frozen = true;
        }
        let doc = doc.unwrap_or_default();
        let max_age = self.waiting_max_age_ms();
        let now = now_ms();
        self.x_team(|t| {
            t.waiting.loaded = true;
            for m in doc.messages.into_iter().take(MAX_ROWS) {
                // A row written while its agent lived is brought by a live handoff, not read here.
                if m.status != "unsent"
                    && !m.session.is_empty()
                    && t.waiting.adopted.contains(&m.session)
                {
                    continue;
                }
                if now.saturating_sub(m.queued_ms) > max_age || m.text.is_empty() {
                    continue;
                }
                let text: String = m.text.chars().take(LONGEST).collect();
                if t.waiting.unsent.len() >= MAX_ROWS {
                    break;
                }
                t.waiting.next_unsent += 1;
                let id = UNSENT_BASE + t.waiting.next_unsent;
                t.waiting.unsent.push(Unsent {
                    id,
                    agent: m.agent,
                    session: m.session,
                    text,
                    queued_ms: m.queued_ms,
                    maybe_sent: m.maybe_sent || m.status == "sending",
                    by_grant: m.by_grant,
                    sending: false,
                    from_live: m.status != "unsent",
                });
            }
            for r in doc.retry.into_iter().take(MAX_RETRY) {
                t.waiting.retry.insert(r.task.clone(), r);
            }
        });
        self.apply_retry_text();
        self.persist_waiting();
    }

    /// Puts the saved text on the restored tasks it belongs to.
    pub(crate) fn apply_retry_text(&self) {
        self.x_team(|t| {
            let rows: Vec<StoredRetry> = t.waiting.retry.drain().map(|(_, r)| r).collect();
            for r in rows {
                if let Some(e) = t.tasks.get_mut(&r.task).and_then(|t| t.ext.as_mut())
                    && e.ask.is_empty()
                    && e.run_id.as_deref().unwrap_or("") == r.run
                {
                    e.ask = r.ask;
                    e.keep = r.keep;
                }
            }
        });
    }

    /// Erases what this store holds: the file and its copies, the unsent messages, the messages
    /// still waiting and the saved task text. Returns what could not be removed.
    pub(crate) fn erase_waiting(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let pack = self.packs.teamwork();
        let mut io = pack.waiting_io.locked();
        let waiting = self.x_inner(|i| {
            pack.retired.locked().clear();
            let mut names = Vec::new();
            for (name, p) in i.per.iter_mut() {
                // Every row goes, removed ones too: what is erased cannot be taken back.
                let team = p.team();
                if !team.queue.is_empty() {
                    team.queue.clear();
                    names.push(name.clone());
                }
            }
            names
        });
        self.x_team(|t| {
            t.waiting.unsent.clear();
            t.waiting.retry.clear();
            for task in t.tasks.values_mut() {
                if let Some(e) = task.ext.as_mut() {
                    e.ask.clear();
                    e.keep = None;
                }
            }
        });
        io.last = None;
        io.frozen = false;
        if let Some(file) = self.waiting_file()
            && let Err(e) = remove_all(&file)
        {
            problems.push(format!(
                "waiting messages: the file could not be removed ({:?})",
                e.kind()
            ));
        }
        drop(io);
        for name in waiting {
            self.emit("agent.queue_changed", json!({"agent": name}));
        }
        problems
    }

    /// Puts a message that was claimed for sending back to waiting, by the session and number it
    /// had, whatever its agent is called now (a rename moves the record). A row that is gone, or
    /// no longer `sending`, is left alone.
    pub(crate) fn restore_waiting_claim(&self, session: &str, id: u64) {
        self.x_inner(|i| {
            for p in i.per.values_mut().filter(|p| p.session == session) {
                if let Some(q) = p
                    .team()
                    .queue
                    .iter_mut()
                    .find(|q| q.id == id && q.status == "sending")
                {
                    q.status = "queued";
                }
            }
        });
    }

    /// Sets the end state of a message that was claimed, by session and number.
    pub(crate) fn finish_waiting_claim(&self, session: &str, id: u64, at: Option<u64>) {
        self.x_inner(|i| {
            for p in i.per.values_mut().filter(|p| p.session == session) {
                if let Some(q) = p
                    .team()
                    .queue
                    .iter_mut()
                    .find(|q| q.id == id && q.status == "sending")
                {
                    q.status = "delivered";
                    q.delivered_ms = at;
                }
            }
        });
    }

    /// The unsent messages of one agent name, oldest first.
    pub(crate) fn unsent_of(&self, agent: &str) -> Vec<Unsent> {
        self.x_team(|t| {
            t.waiting
                .unsent
                .iter()
                .filter(|u| u.agent == agent)
                .cloned()
                .collect()
        })
    }

    /// The waiting messages of the agents a live handoff is about to carry.
    pub(crate) fn note_adopted(&self, sessions: &[String]) {
        self.x_team(|t| {
            t.waiting.adopted.extend(sessions.iter().cloned());
            let adopted = &t.waiting.adopted;
            t.waiting
                .unsent
                .retain(|u| !(u.from_live && adopted.contains(&u.session)));
        });
    }
}

use std::sync::Arc;

/// A message claimed for sending: unless it is finished, it goes back to waiting (also when the
/// sender panics), found by its session and number and not by the agent's name.
pub(crate) struct SendClaim<'a> {
    rt: &'a Runtime,
    session: String,
    id: u64,
    armed: bool,
}

impl<'a> SendClaim<'a> {
    pub(crate) fn new(rt: &'a Runtime, session: &str, id: u64) -> Self {
        Self {
            rt,
            session: session.to_owned(),
            id,
            armed: true,
        }
    }

    /// The outcome was recorded by the caller.
    pub(crate) fn finish(mut self) {
        self.armed = false;
    }
}

impl Drop for SendClaim<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.rt.restore_waiting_claim(&self.session, self.id);
            self.rt.persist_waiting();
        }
    }
}

#[cfg(test)]
#[path = "waiting_store_tests.rs"]
mod regression;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::team::Task;
    use crate::runtime::Runtime;

    fn put(rt: &Runtime, id: &str, status: &str, ask: &str) {
        rt.x_team(|i| {
            let ext = crate::agents::task::TaskExt {
                run_id: Some("run-1".into()),
                ask: ask.into(),
                keep: Some(json!({"title": "a title"})),
                ..Default::default()
            };
            i.tasks.insert(
                id.into(),
                Task {
                    parent: "client".into(),
                    child: "w".into(),
                    parent_session: String::new(),
                    child_session: "old-session".into(),
                    depth: 1,
                    status: status.into(),
                    result: None,
                    created_ms: crate::agents::now_ms(),
                    summary: String::new(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::new(ext)),
                },
            );
        });
    }

    #[test]
    fn unsent_ids_live_above_the_numbers_an_agent_hands_out() {
        assert!(UNSENT_BASE > u32::MAX as u64);
    }

    #[test]
    fn the_text_of_a_failed_task_survives_a_restart_and_leaves_when_it_is_no_longer_needed() {
        let dir = crate::test_support::unique_dir("waiting-retry");
        let path = dir.join("state.json");
        let file = dir.join(FILE);
        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        rt.call(
            "settings.set",
            json!({"key": "runs.save_text", "value": true, "confirm": true}),
        )
        .unwrap();
        put(&rt, "t1", "failed", "do this again");
        put(&rt, "t2", "done", "finished words");
        rt.persist_task_checked("t1").unwrap();
        rt.persist_task_checked("t2").unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("do this again"));
        assert!(!saved.contains("finished words"), "finished text is not kept");
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions())
                & 0o777,
            0o600
        );
        drop(rt);

        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        let ask = rt.x_team(|i| i.tasks.get("t1").map(|t| t.ext.as_ref().unwrap().ask.clone()));
        assert_eq!(ask.as_deref(), Some("do this again"), "restored with the task");
        let mut row = json!({});
        rt.add_task_choices("t1", "failed", &mut row);
        // The agent that had it is not running: the card says so and offers Give to Another Agent.
        assert_eq!(row["retry"]["possible"], false, "{row}");
        assert!(row["retry"]["why"].as_str().unwrap().contains("not running"));
        assert_eq!(row["retry"]["text"], "do this again");
        // Once it was tried again the text leaves the file.
        rt.x_team(|i| {
            i.tasks.get_mut("t1").unwrap().ext.as_mut().unwrap().retried_as = Some("t9".into());
        });
        rt.persist_task_checked("t1").unwrap();
        assert!(!file.exists(), "nothing left to keep");
        put(&rt, "t3", "failed", "erase me");
        rt.persist_task_checked("t3").unwrap();
        assert!(file.exists());
        assert!(rt.erase_waiting().is_empty());
        assert!(!file.exists());
        assert_eq!(rt.x_team(|i| i.tasks["t3"].ext.as_ref().unwrap().ask.clone()), "");
        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn turning_run_history_off_keeps_nothing_on_disk() {
        let dir = crate::test_support::unique_dir("waiting-off");
        let path = dir.join("state.json");
        let rt = Runtime::try_with_state(Some(path)).unwrap();
        rt.call(
            "settings.set",
            json!({"key": "runs.save_text", "value": true, "confirm": true}),
        )
        .unwrap();
        put(&rt, "t1", "failed", "private words");
        rt.persist_task_checked("t1").unwrap();
        assert!(dir.join(FILE).exists());
        rt.call("settings.set", json!({"key": "runs.enabled", "value": false}))
            .unwrap();
        rt.persist_task_checked("t1").unwrap();
        assert!(!dir.join(FILE).exists(), "history off removes the file");
        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }
}
