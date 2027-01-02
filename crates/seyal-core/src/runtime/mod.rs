//! The runtime: owns sessions and exposes every capability as a typed action (ADR-0002).
//! CLI, protocol, MCP and UI are derived from the action registry and `Runtime::call`.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    engine::api::{Key, KeyPress, Mods, MouseEvent, Screen, Select},
    layout::{Dir, InsertScheme, LayoutError, Model, Pane, Tab},
    pane_env::PaneRef,
    proto::{ErrorBody, Event},
    session::Session,
};

mod actions;
mod adoption;
mod call;
#[cfg(test)]
mod call_path_tests;
pub mod capability;
mod closed_items;
mod closed_restore;
mod closed_store;
mod closed_tabs;
mod edit_history;
pub(super) use closed_tabs::{ClosedPane, ClosedTab};
mod cwd_save;
mod discovery;
pub(crate) mod embedder;
#[cfg(test)]
mod f19_state_tests;
pub mod families;
pub mod help;
mod hints;
#[cfg(test)]
mod idle_tests;
mod layout_call;
#[cfg(test)]
mod layout_id_tests;
mod layout_ids;
pub(crate) mod lifecycle;
pub mod more_store;
mod reopen_pane;
pub(crate) use reopen_pane::local_time;
#[cfg(test)]
mod restore_no_shell_tests;
pub mod scripting;
mod scripting_specs;
mod sessions;
pub(crate) use sessions::PanePlacement;
pub(crate) use sessions::placement::PlacementAttempt;
mod shutdown;
mod specs;
pub mod state;
pub(crate) use call::call_low;

pub use actions::{ACTIONS, ActionSpec, spec_of};
pub(crate) use hints::{screen_links, strip_location};
pub use lifecycle::{SHUTDOWN_BOUND, ShutdownReport};

#[derive(Default)]
struct Log {
    seq: u64,
    events: std::collections::VecDeque<Event>,
}

/// Reads an id mark file: a few digits, so anything over 64 bytes is not one.
fn read_mark(path: &std::path::Path) -> std::io::Result<String> {
    let b = crate::private::read_bounded(path, 64)?;
    String::from_utf8(b).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))
}

/// File (in the state directory) holding the highest session number that may have been issued:
/// ids are reserved in blocks, so it is the end of the current block, written before any id in it
/// is used. A restart resumes above it, so an id is never issued twice.
const SESSION_HWM: &str = "session-hwm";
/// Session ids reserved by one write of the mark (so a creation pays a synced write once per
/// block, and a full disk stops creation only when the block is used up).
const SESSION_ID_BLOCK: u64 = 16;

/// The session id counter and how far the mark on disk lets it go.
pub(crate) struct SessionIds {
    next: u64,
    reserved: u64,
    block: u64,
}
/// File (in the state directory) holding the highest pane, tab or workspace number that may have
/// been issued: the end of the reserved block (`layout_ids`), written before any id in it is used.
/// It survives a lost or damaged layout file, so such ids are not issued twice either.
const LAYOUT_ID_MARK: &str = "layout-id-hwm";

/// The reason recorded when a poisoned lock freezes a store (see `repair_poisoned_locks`).
pub(crate) const POISONED: &str =
    "poisoned lock: a failed operation may have half-changed this store";

/// Live sessions allowed at once.
pub(crate) const MAX_SESSIONS: usize = 256;
/// Bounded event history for resume.
/// Freeze reason of the stores of a runtime that gave the state directory to a successor.
pub(crate) const HANDED_OFF: &str = "handed off to a successor";

/// The reply to a change of a store whose files now belong to a successor: it is refused, never
/// acknowledged (an acknowledgement would be a lie: the change could not reach the disk).
pub(crate) fn refuse_if_handed_off(frozen: &Option<String>) -> Result<(), ErrorBody> {
    if frozen.as_deref() == Some(HANDED_OFF) {
        return Err(handoff_refusal());
    }
    Ok(())
}

pub(crate) fn handoff_refusal() -> ErrorBody {
    err(
        "unavailable",
        "this daemon has handed its state to a successor; retry against the new one",
    )
}
const EVENT_HISTORY: usize = 4096;

pub struct Runtime {
    /// Admission, owned threads and shutdown (`lifecycle.rs`).
    pub(crate) life: Arc<lifecycle::Lifecycle>,
    pub(crate) extension_actions: Mutex<crate::runtime::embedder::ExtensionActions>,
    pub(crate) sessions: crate::lockrank::Ranked<HashMap<String, Arc<Session>>>,
    /// Sessions removed from the public table whose child has not yet been confirmed exited.
    /// Peer classification preserves their restriction; creation counts these against the session
    /// cap while their child is alive; the supervisor sweep drops them once it has exited.
    pub(crate) closing_sessions: Mutex<HashMap<String, Vec<Arc<Session>>>>,
    /// Processes a session's exited child left in its terminal session (background jobs), kept
    /// classified as that session's pane until the last one exits. Taken after
    /// `closing_sessions`.
    pub(crate) orphans: Mutex<Orphans>,
    pub(crate) requests: Mutex<crate::requests::Requests>,
    pub(crate) pane_tree: crate::lockrank::Ranked<crate::pane_spawn::Tree>,
    pub(crate) pane_spawn_serial: Mutex<()>,
    /// Serializes a pack-launched pane's PTY publication (a saved-host pane, `kube.open_pane`, an
    /// ssh-key pane) against the live-handoff snapshot and transfer.
    pub(crate) origin_handoff: Mutex<()>,
    /// Serializes replacements of an existing session id while its next process is prepared.
    #[cfg(test)]
    pub(crate) session_start_checkpoint: Mutex<Option<SessionStartHook>>,
    #[cfg(test)]
    pub(crate) session_end_checkpoint: Mutex<Option<SessionEndHook>>,
    /// Test hook: the name of a supervisor pass that panics, and the passes that ran.
    #[cfg(test)]
    pub(crate) supervisor_panic: Mutex<Option<String>>,
    #[cfg(test)]
    pub(crate) supervisor_ran: Mutex<Vec<String>>,
    #[cfg(test)]
    pub(crate) test_session_quota: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pub(crate) test_rejected_cleanup_saturated: std::sync::atomic::AtomicBool,
    /// Programs being started that are not yet recorded (`pane_peer::Starting`).
    pub(crate) starting: crate::pane_peer::Starting,
    pub(crate) approvals: Mutex<crate::approvals::Approvals>,
    pub(crate) request_cv: std::sync::Condvar,
    pub(crate) settings: crate::lockrank::Ranked<crate::settings::Settings>,
    /// Off-lock writer of the settings file (`store_writer`; order: before the store's own lock).
    /// The work store's writer is owned by the Review pack (`packs::review`).
    pub(crate) settings_w: crate::store_writer::Writer,
    pub(crate) agents: Mutex<HashMap<String, crate::agent::Agent>>,
    /// Core run history outlives its agent. No pack owns the process lifecycle or this archive.
    pub(crate) runs: Mutex<crate::agents::runs::Book>,
    /// Core-owned ACP child processes, separate from the packed agent-domain state.
    pub(crate) acp: Mutex<crate::agents::acp::managed::Registry>,
    /// Volatile, one-use provider hook joins for managed task replies.
    pub(crate) hook_joins: Mutex<crate::agents::hook_join::HookJoin>,
    /// Volatile, one-use cooperative screen reply challenges; never persisted or projected.
    pub(crate) screen_replies: Mutex<crate::agents::screen_reply::Registry>,
    pub(crate) alerts: crate::lockrank::Ranked<crate::events::alerts::Store>,
    pub(crate) ext: crate::agents::Ext,
    pub(crate) sx: crate::runtime::scripting::State,
    /// The `[palette.scopes.<id>]` words of the active TOML.
    pub(crate) palette_words: Mutex<std::collections::BTreeMap<String, Vec<String>>>,
    pub(crate) more: Arc<crate::runtime::families::State>,
    next: Mutex<SessionIds>,
    /// Set when the persisted session-id mark is unreadable: no session is created (fail closed).
    ids_blocked: Option<String>,
    /// Keeps the state directory ours (see `statelock`); released when the runtime is dropped.
    /// None: not claimed (`with_state`, or no state directory).
    pub(crate) state_lock: Mutex<Option<crate::statelock::Claim>>,
    /// Constructor-time intent: claimed runtimes promise durable task admission even if they
    /// later lose their claim. Explicitly unclaimed embedders remain in-memory task runtimes.
    pub(crate) task_store_required: bool,
    pub(crate) teamwork_epoch: std::sync::atomic::AtomicU64,
    /// Monotonic wake-only generation for Core run projection changes. Run events are materialized
    /// by the owner event poller after the run and agent domain locks have been released.
    pub(crate) run_update_epoch: std::sync::atomic::AtomicU64,
    pub(crate) history: crate::persistence::restore::History,
    /// The layout id mark already on disk (written before any id under it is issued).
    layout_mark: std::sync::atomic::AtomicU64,
    /// Serialises writes of that mark; see `layout_ids`.
    mark_w: Mutex<layout_ids::MarkWriter>,
    /// Set when the persisted layout id mark is unreadable: no pane, tab or workspace id is
    /// issued (fail closed).
    layout_ids_blocked: Option<String>,
    pub(crate) model: crate::lockrank::Ranked<Model>,
    undo_closed: Mutex<VecDeque<ClosedPane>>,
    pub(crate) closed_store: closed_store::Store,
    edit_history: edit_history::History,
    layout_choices: layout_call::chooser::Leases,
    layout_dismissed: layout_call::show_agent::Dismissed,
    pub(crate) workflows: crate::workflows::actions::Workflows,
    layout_move_undo: Mutex<Option<layout_call::move_action::MoveUndo>>,
    pub(crate) state_file: Option<std::path::PathBuf>,
    pub(crate) st: crate::runtime::state::State,
    pub(crate) access_notices: crate::access_notice::Notices,
    log: Mutex<Log>,
    log_cv: std::sync::Condvar,
    /// Orders layout snapshots (taken under `model`) so a stale one never overwrites a newer one.
    save_ticket: std::sync::atomic::AtomicU64,
    /// Highest ticket written; held only around the file write (a leaf lock).
    pub(crate) save_written: crate::lockrank::Ranked<u64>,
    /// Test hook: while set, a layout write that has reached the disk step waits (no timing:
    /// the test releases it), and `save_entered` tells the test it got there.
    #[cfg(test)]
    save_hold: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    save_entered: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(crate) agent_start_after_place: Mutex<Option<idle_tests::AgentStartAfterPlace>>,
    #[cfg(test)]
    pub(crate) agent_detect_after_insert: Mutex<Option<idle_tests::AgentDetectAfterInsert>>,
    #[cfg(test)]
    pub(crate) pane_report_after_identity: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    pub(crate) session_wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Core-owned signal for state waiters; does not depend on the Teamwork pack.
    pub(crate) agent_wait: Arc<crate::agent_wait::AgentWaitRegistry>,
    pub(crate) screens: crate::screen_sync::ScreenSync,
    /// Packs moved onto hooks (`packs::hooks`).
    pub(crate) packs: crate::packs::hooks::PackRegistry,
    /// The administrator device policy, read once at construction (`device_policy`).
    pub(crate) device_policy: Arc<crate::device_policy::DevicePolicy>,
    last_auto_detect: Mutex<Instant>,
    /// Sessions an explicit agent start has placed but not yet published as an agent.
    pub(crate) agent_starting_sessions: Mutex<HashSet<String>>,
    /// Per session: the foreground process group, its executable as the kernel reports it, and the
    /// name `ps` gave it. Reading the name forks `ps`, so it is read again only when the first two change.
    detect_names: Mutex<HashMap<String, (i32, String, String)>>,
    pub(crate) observed_agents: Mutex<std::collections::HashMap<String, String>>,
    pub(crate) timeline: Mutex<crate::timeline::Recorder>,
    /// A tentative successor must not run background state passes before takeover commits.
    pub(crate) adoption_pending: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
pub(crate) type SessionStartHook =
    Arc<dyn Fn(&Runtime, SessionStartCheckpoint, Option<i32>) + Send + Sync>;

/// Processes that sessions' exited children left in their terminal sessions. A terminal
/// session's id is its leader's pid, and the OS does not reuse a pid while it still names a live
/// session, so a process in that session is one the child left behind. Whether a session's
/// leftovers have been read is kept on that `Session`, never by pid.
#[derive(Default)]
pub(crate) struct Orphans {
    /// Terminal-session id to what is tracked there. Bounded by `MAX_SESSIONS`: when full, an
    /// exited child's leftovers stay unread, and so still placed through its session (fail
    /// closed), until there is room.
    pub(crate) tracked: HashMap<i32, Orphaned>,
    /// When the process table was last read: at most once a second.
    pub(crate) read_at: Option<Instant>,
}

pub(crate) struct Orphaned {
    pub(crate) session: String,
    /// Processes last seen in the terminal session. Checked each sweep without starting a
    /// process; the table is read again only once none of them is left.
    pub(crate) members: Vec<i32>,
}

/// Failed process-table reads after which an exited child's leftovers are settled unread (they
/// are then no longer placed, as before this tracking existed).
pub(crate) const ORPHAN_READ_ATTEMPTS: u8 = 10;

#[cfg(test)]
pub(crate) type SessionEndHook = Arc<dyn Fn(&Runtime, &str) + Send + Sync>;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionStartCheckpoint {
    ProcessStarted,
    PaneTokenGatesAcquired,
    ConsentChecked,
    /// The session is in the table and the publication's locks are released.
    Published,
}

thread_local! {
    /// Events this thread emitted while dispatch was deferred (`Runtime::defer_dispatch`).
    static DEFERRED: std::cell::RefCell<Option<Vec<Event>>> = const { std::cell::RefCell::new(None) };
}

/// Holds back the dispatch of this thread's events until dropped.
pub(crate) struct DispatchDeferral<'a> {
    rt: &'a Runtime,
    outer: bool,
}

impl Drop for DispatchDeferral<'_> {
    fn drop(&mut self) {
        if !self.outer {
            return;
        }
        let held = DEFERRED.with(|d| d.borrow_mut().take()).unwrap_or_default();
        for ev in &held {
            self.rt.dispatch_event(ev);
        }
    }
}

pub type CallResult = Result<Value, ErrorBody>;

pub(crate) fn err(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

/// Refuses a terminal size whose grid is larger than the protocol allows a client to hold
/// (`screen_sync::MAX_CELLS`). The runtime's own entry points call it: `session.create` and
/// everything that spawns through the runtime (panes, splits, tabs, restore), `session.resize`,
/// and the live-handoff adoption of a predecessor's session. It does not cover the public
/// `Session::spawn*` and `Session::resize` that a program embedding the crate may call directly
/// (benches, examples): those take the size as given.
pub(crate) fn check_grid(cols: u16, rows: u16) -> Result<(), ErrorBody> {
    let cells = usize::from(cols) * usize::from(rows);
    if cells > seyal_protocol::screen_sync::MAX_CELLS {
        return Err(err(
            "invalid_params",
            format!(
                "terminal size {cols}x{rows} exceeds the {} cell limit",
                seyal_protocol::screen_sync::MAX_CELLS
            ),
        ));
    }
    Ok(())
}

/// The string parameter `k` of an action's params, or an `invalid_params` error naming it.
pub(crate) fn need<'a>(p: &'a Value, k: &str) -> Result<&'a str, ErrorBody> {
    p[k].as_str()
        .ok_or_else(|| err("invalid_params", format!("missing {k}")))
}

pub(crate) fn params<T: for<'de> Deserialize<'de>>(v: Value) -> Result<T, ErrorBody> {
    serde_json::from_value(v).map_err(|e| err("invalid_params", e.to_string()))
}

pub fn screen_text(s: &Screen) -> String {
    use crate::engine::api::WIDE;
    let mut out = String::new();
    for row in &s.rows {
        let mut line = String::new();
        let mut skip_spacer = false;
        for c in row {
            // The cell after a wide glyph is its spacer: it carries no text of its own.
            if std::mem::take(&mut skip_spacer) && c.text.is_empty() {
                continue;
            }
            skip_spacer = c.flags & WIDE != 0;
            line.push_str(if c.text.is_empty() { " " } else { &c.text });
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// What `core.health.state_lock` says after another process took the directory during a failed handoff.
const STATE_LOST: &str = "lost: another process took the state directory during a handoff";

impl Runtime {
    /// Highest session id issued in this process. Used to define the privacy-delete boundary.
    pub(crate) fn last_assigned_session_id(&self) -> u64 {
        self.next.lock().unwrap_or_else(|e| e.into_inner()).next
    }

    /// Installs a cheap notification called by sessions after publishing output.
    pub fn set_session_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.session_wake.locked() = Some(Arc::new(wake));
    }
    /// `state_file`: where the layout is saved after every change and restored from at start.
    /// Restoring brings back structure only; processes are never restarted silently.
    pub fn new() -> Arc<Runtime> {
        crate::policy::assert_registry_valid();
        crate::packs::assert_valid();
        Self::with_state(None)
    }

    /// Where the standard runtime keeps its layout, without creating or changing the directory.
    pub fn default_state_path() -> std::path::PathBuf {
        Self::default_state_dir().join("terminal-runtime.json")
    }

    /// The default layout path, preparing its parent for the caller to write.
    pub fn default_state_file() -> std::path::PathBuf {
        let path = Self::default_state_path();
        if let Some(dir) = path.parent() {
            let _ = crate::private::create_dir(dir);
            if std::env::var_os("SEYAL_STATE_DIR").is_none() {
                let _ = crate::private::tighten_dir(dir);
            }
        }
        path
    }

    pub(crate) fn default_state_dir() -> std::path::PathBuf {
        if let Some(dir) = std::env::var_os("SEYAL_STATE_DIR") {
            return dir.into();
        }
        Self::default_state_parent().join(seyal_client::channel::STATE_DIR)
    }

    /// Binds the root profile to this install channel before any service path is created.
    /// Existing same-channel roots also work while one of their services holds the state lock.
    pub fn claim_default_state_channel() -> Result<(), ErrorBody> {
        crate::statelock::claim_profile_channel(&Self::default_state_dir())
    }

    /// Verifies the root profile before reading available named sessions or other profile data.
    /// The check does not create directories or claim unmarked custom profiles.
    pub fn check_default_state_channel() -> Result<(), ErrorBody> {
        crate::statelock::check_profile_channel(&Self::default_state_dir())
    }

    /// The agent profiles a separate process (a hook) sees: the bundled ones, the saved loads of
    /// the default state directory and the files in `<config>/agents`, read-only. The saved
    /// loads are left out when the state directory belongs to another channel.
    pub(crate) fn default_read_only_agent_profiles() -> crate::agents::manifest::Store {
        let state = Self::check_default_state_channel()
            .ok()
            .map(|()| Self::default_state_dir());
        let config =
            crate::userconfig::path().and_then(|path| path.parent().map(|d| d.join("agents")));
        crate::agents::manifest::Store::with_read_only_overrides(
            state.as_deref(),
            config.as_deref(),
        )
    }

    pub(crate) fn home_state_parent() -> Option<std::path::PathBuf> {
        std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local/state"))
    }

    pub(crate) fn default_state_parent() -> std::path::PathBuf {
        std::env::var_os("XDG_STATE_HOME")
            .map(std::path::PathBuf::from)
            .or_else(Self::home_state_parent)
            .unwrap_or_else(std::env::temp_dir)
    }

    /// Use the runtime's standard state directory for layout and settings persistence. Takes no
    /// lock on it (see [`Runtime::with_state`]); a program that can meet another owner of the
    /// default state must use [`Runtime::try_with_default_state`]. Keeps no task file either.
    pub fn with_default_state() -> Arc<Runtime> {
        Self::with_state(Some(Self::default_state_file()))
    }

    /// Like `with_default_state`, refused with a typed `busy` error when another live Seyal
    /// process (a service, another window) already owns the state directory.
    pub fn try_with_default_state() -> Result<Arc<Runtime>, ErrorBody> {
        let path = Self::default_state_path();
        // Acquire checks the channel before it creates the directory. Skip even chmod on
        // rejected paths, including a foreign profile reached by an alias.
        let rt = Self::try_with_state(Some(path.clone()))?;
        if std::env::var_os("SEYAL_STATE_DIR").is_none()
            && let Some(dir) = path.parent()
        {
            let _ = crate::private::tighten_dir(dir);
        }
        Ok(rt)
    }

    /// A runtime on `state_file`'s directory with NO claim on it: embedders and tests that open
    /// the same files twice (to model a restart) keep working. The daemon, the term service and
    /// `--local` use [`Runtime::try_with_state`], which is what keeps two processes off one
    /// directory. Because it claims nothing it also keeps no task file: `agent.task` records are
    /// neither read back nor written (`runs/tasks.jsonl` belongs to the runtime that holds the
    /// claim).
    pub fn with_state(state_file: Option<std::path::PathBuf>) -> Arc<Runtime> {
        Self::build_with_state(
            state_file,
            None,
            crate::device_policy::PolicySources::system(),
            false,
            None,
        )
    }

    /// Like [`Runtime::with_state`] with the device policy read from `policy` instead of the
    /// system location. For an embedder that owns the process and for tests: nothing a user
    /// controls reaches this.
    pub fn with_state_and_policy(
        state_file: Option<std::path::PathBuf>,
        policy: crate::device_policy::PolicySources,
    ) -> Arc<Runtime> {
        Self::build_with_state(state_file, None, policy, false, None)
    }

    pub(crate) fn build_with_state(
        state_file: Option<std::path::PathBuf>,
        claim: Option<crate::statelock::Claim>,
        policy: crate::device_policy::PolicySources,
        defer_handoff_cleanup: bool,
        adoption_tokens: Option<crate::security::token::Tokens>,
    ) -> Arc<Runtime> {
        let task_store_required = state_file.is_some() && claim.is_some();
        let state_dir: Option<std::path::PathBuf> =
            state_file.as_ref().and_then(|f| f.parent()).map(Into::into);
        // The bundled agent profiles, then the person's own: saved loads and `<config>/agents/*.toml`.
        let agent_profiles = crate::agents::manifest::Store::with_overrides(
            state_dir.as_deref(),
            crate::userconfig::path()
                .and_then(|p| p.parent().map(|d| d.join("agents")))
                .as_deref(),
        );
        let data_dir = state_file
            .as_ref()
            .and_then(|f| f.parent())
            .map(|d| d.join("ext"));
        let settings_file = state_file
            .as_ref()
            .map(|f| f.with_file_name("settings.json"));
        // Capture durable installation evidence before persistence/settings startup can write
        // new files. Existing layouts keep the pre-F09 implicit MCP opt-out.
        let path_is_existing_or_unreadable = |f: &std::path::Path| match std::fs::metadata(f) {
            Ok(_) => true,
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        let existing_install = state_file
            .as_ref()
            .is_some_and(|f| path_is_existing_or_unreadable(f))
            || settings_file
                .as_ref()
                .is_some_and(|f| path_is_existing_or_unreadable(f))
            || state_dir.as_ref().is_some_and(|d| {
                [LAYOUT_ID_MARK, SESSION_HWM]
                    .iter()
                    .any(|mark| path_is_existing_or_unreadable(&d.join(mark)))
            });
        let loaded = crate::persistence::persist::load(state_file.as_deref());
        let (mut model, revision, status) = (loaded.model, loaded.revision, loaded.status);
        // Ids of panes, tabs and workspaces are never issued twice, even when the layout file was
        // lost, damaged or newer than this build: a token or rule limited to p5 must not reach a
        // later, different p5. A mark that exists but cannot be read stops id issue (as for sessions).
        let (layout_mark, mark_blocked) = match state_dir
            .as_ref()
            .map(|d| read_mark(&d.join(LAYOUT_ID_MARK)))
        {
            None => (0, None),
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => (0, None),
            Some(Ok(t)) => match t.trim().parse::<u64>() {
                Ok(n) => (n, None),
                Err(_) => (0, Some(format!("{LAYOUT_ID_MARK} is corrupt"))),
            },
            Some(Err(e)) => (0, Some(format!("{LAYOUT_ID_MARK} is unreadable: {e}"))),
        };
        model.raise_id_mark(layout_mark);
        // A missing mark is a state directory from before the mark existed (the layout's highest id
        // stands in); one that exists but cannot be read or parsed blocks id issue entirely.
        let (hwm, ids_blocked) = match state_dir.as_ref().map(|d| read_mark(&d.join(SESSION_HWM))) {
            None => (0, None),
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => (0, None),
            Some(Ok(t)) => match t.trim().parse::<u64>() {
                Ok(n) => (n, None),
                Err(_) => (0, Some(format!("{SESSION_HWM} is corrupt"))),
            },
            Some(Err(e)) => (0, Some(format!("{SESSION_HWM} is unreadable: {e}"))),
        };
        let layout_ids_blocked = mark_blocked.clone();
        let ids_blocked = ids_blocked.or(mark_blocked);
        let next_session_id = model
            .panes
            .iter()
            .filter_map(|pane| pane.session.strip_prefix('s')?.parse::<u64>().ok())
            .chain(
                model
                    .session_names
                    .keys()
                    .filter_map(|id| id.strip_prefix('s')?.parse::<u64>().ok()),
            )
            .max()
            .unwrap_or(0)
            // A session id is never issued twice, across restarts too: a token or stored creator
            // limited to s5 must not reach a later, different s5.
            .max(hwm);
        let device_policy = Arc::new(crate::device_policy::DevicePolicy::load(&policy));
        let mut settings =
            crate::settings::Settings::load_for_install(settings_file, existing_install);
        settings.install_locks(device_policy.values());
        let claimed = claim.is_some();
        // The six `more/` files are opened together: the split of an older build's single file is
        // atomic. Core keeps its own and the packs get theirs.
        let (more, pack_files) = crate::packs::store_files::open(state_dir.clone());
        let rt = Arc::new(Runtime {
            life: lifecycle::Lifecycle::new(),
            extension_actions: Mutex::new(Default::default()),
            model: crate::lockrank::Ranked::new(crate::lockrank::rank::MODEL, "model", model),
            undo_closed: Mutex::new(VecDeque::new()),
            closed_store: closed_store::Store::open(state_file.as_deref()),
            edit_history: edit_history::History::default(),
            layout_choices: layout_call::chooser::Leases::default(),
            layout_dismissed: Default::default(),
            workflows: Default::default(),
            layout_move_undo: Mutex::new(None),
            st: crate::runtime::state::State::new(
                state_file.as_ref().and_then(|f| f.parent()).map(Into::into),
                revision,
                status,
                adoption_tokens,
            ),
            state_file,
            sessions: crate::lockrank::Ranked::new(
                crate::lockrank::rank::SESSIONS,
                "sessions",
                HashMap::new(),
            ),
            closing_sessions: Mutex::new(HashMap::new()),
            orphans: Mutex::new(Orphans::default()),
            requests: Mutex::new(Default::default()),
            pane_tree: crate::lockrank::Ranked::with_default(
                crate::lockrank::rank::PANE_TREE,
                "pane_tree",
            ),
            pane_spawn_serial: Mutex::default(),
            origin_handoff: Mutex::default(),
            #[cfg(test)]
            session_start_checkpoint: Mutex::new(None),
            #[cfg(test)]
            session_end_checkpoint: Mutex::new(None),
            #[cfg(test)]
            supervisor_panic: Mutex::new(None),
            #[cfg(test)]
            supervisor_ran: Mutex::new(Vec::new()),
            #[cfg(test)]
            test_session_quota: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            test_rejected_cleanup_saturated: std::sync::atomic::AtomicBool::new(false),
            starting: Default::default(),
            approvals: Mutex::new(Default::default()),
            request_cv: std::sync::Condvar::new(),
            settings_w: crate::store_writer::Writer::new(settings.dirty.clone()),
            settings: crate::lockrank::Ranked::new(
                crate::lockrank::rank::SETTINGS,
                "settings",
                settings,
            )
            .on_poison(|s| {
                s.store.frozen.get_or_insert_with(|| POISONED.into());
            }),
            agents: Mutex::new(HashMap::new()),
            screen_replies: Mutex::new(Default::default()),
            runs: Mutex::default(),
            acp: Mutex::new(Default::default()),
            hook_joins: Mutex::new(Default::default()),
            alerts: crate::lockrank::Ranked::with_default(crate::lockrank::rank::ALERTS, "alerts"),
            ext: crate::agents::Ext::new(agent_profiles),
            sx: crate::runtime::scripting::State::new(data_dir.clone()),
            palette_words: Mutex::default(),
            more: Arc::new(more),
            next: Mutex::new(SessionIds {
                next: next_session_id,
                reserved: hwm,
                block: SESSION_ID_BLOCK,
            }),
            ids_blocked,
            state_lock: Mutex::new(claim),
            task_store_required,
            teamwork_epoch: std::sync::atomic::AtomicU64::new(0),
            run_update_epoch: std::sync::atomic::AtomicU64::new(0),
            history: Default::default(),
            layout_mark: std::sync::atomic::AtomicU64::new(layout_mark),
            mark_w: layout_ids::mark_writer(),
            layout_ids_blocked,
            access_notices: crate::access_notice::Notices::default(),
            log: Mutex::new(Log::default()),
            log_cv: std::sync::Condvar::new(),
            save_ticket: std::sync::atomic::AtomicU64::new(0),
            save_written: crate::lockrank::Ranked::new(
                crate::lockrank::rank::SAVE_WRITTEN,
                "save_written",
                0,
            ),
            #[cfg(test)]
            save_hold: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            save_entered: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            agent_start_after_place: Mutex::new(None),
            #[cfg(test)]
            agent_detect_after_insert: Mutex::new(None),
            #[cfg(test)]
            pane_report_after_identity: Mutex::new(None),
            session_wake: Mutex::new(None),
            agent_wait: Arc::new(crate::agent_wait::AgentWaitRegistry::default()),
            screens: Default::default(),
            packs: crate::packs::hooks::builtin(state_dir.as_deref(), data_dir.clone(), pack_files),
            device_policy,
            last_auto_detect: Mutex::new(Instant::now()),
            agent_starting_sessions: Mutex::new(HashSet::new()),
            detect_names: Mutex::new(HashMap::new()),
            observed_agents: Mutex::new(HashMap::new()),
            timeline: Mutex::default(),
            adoption_pending: std::sync::atomic::AtomicBool::new(defer_handoff_cleanup),
        });
        rt.limit_layout_ids();
        {
            let st = rt.st.persist.locked();
            if st.migrated_from.is_some() || st.recovered_from.is_some() {
                drop(st);
                rt.save_layout();
            }
        }
        // Packs start their standing work (job logs of an earlier run to restore) and read back
        // what they must know before the first action (the tasks, so that no id is used twice).
        rt.packs.boot(&rt);
        if let Some(d) = &rt.st.dir {
            // Only the directory's one writer may remove files an earlier run left.
            if claimed && !defer_handoff_cleanup {
                crate::agents::sweep_report_dir(d);
            }
            rt.sweep_expired_copies();
            // Only the owner of the directory reads the log back as its own (and later writes it).
            if claimed {
                rt.restore_approvals();
                rt.restore_runs(defer_handoff_cleanup);
            }
        }
        if !defer_handoff_cleanup {
            rt.drop_stale_pane_tokens();
        }
        rt.reap_stale_forwards();
        // The approved record of the consent settings exists from the first start, with or
        // without a config file, so no later file can be adopted as a first run.
        {
            let mut s = rt.settings.locked();
            if std::mem::take(&mut s.consent.unsaved) {
                let seq = s.save();
                drop(s);
                let _ = rt.acknowledge_settings(seq);
            }
        }
        let _ = crate::system_theme::system_is_dark(); // probes once, outside any lock
        crate::runtime::scripting::start_watchers(&rt);
        let weak = Arc::downgrade(&rt);
        rt.life.spawn("seyal-supervisor", move |life| {
            let mut tick = 0u32;
            while life.sleep(Duration::from_millis(100)) {
                let Some(runtime) = weak.upgrade() else { break };
                tick = tick.wrapping_add(1);
                runtime.supervisor_tick(tick);
            }
        });
        rt
    }

    /// One supervisor tick. Every pass runs under its own panic guard: a panic in one is
    /// recorded as a fault (`core.health`) and the others still run, now and on later ticks.
    pub(crate) fn supervisor_tick(self: &Arc<Self>, tick: u32) {
        if self
            .adoption_pending
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let runtime = self;
        if tick.is_multiple_of(5) {
            runtime.supervisor_pass("agent states", || runtime.track_agent_states());
            runtime.supervisor_pass("agent waits", || runtime.wake_changed_waits());
            runtime.supervisor_pass("run history", || runtime.flush_runs());
            runtime.supervisor_pass("approval routing", || runtime.route_child_blocks());
            runtime.supervisor_pass("alert release", || {
                crate::events::alerts::release_due(runtime)
            });
            runtime.supervisor_pass("pane timeline", || runtime.track_timeline());
        }
        // Probed here, with no lock held, so session creation never starts the process.
        if tick.is_multiple_of(100) {
            runtime.supervisor_pass("system theme", || {
                crate::system_theme::refresh_system_is_dark();
            });
        }
        runtime.supervisor_pass("expire closed", || runtime.expire_closed());
        if tick.is_multiple_of(5) {
            runtime.supervisor_pass("recently closed store", || runtime.maintain_closed_store());
        }
        runtime.supervisor_pass("sweep closing sessions", || {
            runtime.sweep_closing_sessions()
        });
        runtime.supervisor_pass("sweep requests", || runtime.sweep_requests());
        runtime.supervisor_pass("sweep auto-detect", || runtime.sweep_auto_detect());
        runtime.supervisor_pass("pack tick", || runtime.packs.tick(runtime, tick));
        // Every 5 s, core's own sweep of the work a grant started. Teamwork's automatic dispatch
        // is the Teamwork pack's tick.
        if tick.is_multiple_of(50) {
            runtime.supervisor_pass("run evidence", || runtime.scan_due_run());
            runtime.supervisor_pass("grant work", || {
                if let Ok(admission) = runtime.life.admit() {
                    let _scope = admission.enter();
                    runtime.sweep_grant_work();
                }
            });
            runtime.supervisor_pass("retry failed saves", || runtime.retry_failed_saves());
        }
        // Hourly: older copies of the store files past `state.backup_days`.
        if tick.is_multiple_of(36_000) {
            runtime.supervisor_pass("expire store copies", || {
                runtime.sweep_expired_copies();
            });
        }
    }

    fn supervisor_pass(&self, place: &str, f: impl FnOnce()) {
        #[cfg(test)]
        self.supervisor_ran.locked().push(place.to_string());
        let guarded = || {
            // The supervisor's own looks at sessions are not a client watching them.
            crate::session::internal(|| {
                #[cfg(test)]
                if self.supervisor_panic.locked().as_deref() == Some(place) {
                    panic!("injected supervisor panic");
                }
                f()
            })
        };
        crate::runtime::state::contain(self, place, guarded);
    }

    pub fn emit(&self, kind: &str, data: Value) {
        // Events are a log other clients and plugins read: secrets never enter it.
        let data = crate::runtime::state::stamp(self.redact_value(&data));
        // One event never passes its budget, so a poll batch always fits a frame.
        let data = match serde_json::to_vec(&data).map(|b| b.len()) {
            Ok(n) if n > seyal_protocol::limits::EVENT_DATA_BYTES => {
                // Keep what identifies the event's target, so a restricted caller's view of it
                // (`visible_to`) does not change because it was big.
                let mut marker = serde_json::Map::new();
                marker.insert("truncated".into(), json!(true));
                marker.insert("bytes".into(), json!(n));
                for k in ["session", "agent", "pane", "host_id", "host", "ctx"] {
                    if let Some(v) = data.get(k).filter(|v| v.is_string() || k == "ctx") {
                        marker.insert(k.into(), v.clone());
                    }
                }
                Value::Object(marker)
            }
            _ => data,
        };
        let mut l = self.log.locked();
        l.seq += 1;
        let ev = Event {
            seq: l.seq,
            kind: kind.into(),
            data,
        };
        l.events.push_back(ev.clone());
        if l.events.len() > EVENT_HISTORY {
            l.events.pop_front();
        }
        self.log_cv.notify_all();
        drop(l);
        // A thread inside a layout edit holds `st.gate`: its events are in the log already (order
        // and replay are unaffected) but reach plugins, notifications and alerts only after the
        // gate is released, so no lock is held while those outside parties are reached.
        let deferred = DEFERRED.with(|d| match d.borrow_mut().as_mut() {
            Some(list) => {
                list.push(ev.clone());
                true
            }
            None => false,
        });
        if !deferred {
            self.dispatch_event(&ev);
        }
    }

    /// Reaches plugin hooks, notification providers and alert policy with an event.
    fn dispatch_event(&self, ev: &Event) {
        crate::lockrank::assert_none_held("event dispatch");
        self.packs.on_event(self, ev);
        crate::runtime::state::contain(self, "notify dispatch", || {
            crate::events::notify::on_event(self, ev)
        });
        crate::runtime::state::contain(self, "alert policy", || {
            crate::events::alerts::on_event(self, ev)
        });
    }

    /// Until the returned guard drops, this thread's events are dispatched late (see `emit`).
    /// Declare it before taking the lock it covers, so the lock is released first.
    pub(crate) fn defer_dispatch(&self) -> DispatchDeferral<'_> {
        let outer = DEFERRED.with(|d| {
            let mut d = d.borrow_mut();
            if d.is_none() {
                *d = Some(Vec::new());
                true
            } else {
                false
            }
        });
        DispatchDeferral { rt: self, outer }
    }

    #[cfg(test)]
    pub(crate) fn checkpoint_session_start(&self, point: SessionStartCheckpoint, pid: Option<i32>) {
        let hook = self
            .session_start_checkpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook(self, point, pid);
        }
    }

    /// Runs after an ended or replaced process is published as closing, before it is signalled.
    #[cfg(test)]
    pub(crate) fn checkpoint_session_end(&self, id: &str) {
        let hook = self
            .session_end_checkpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook(self, id);
        }
    }

    /// The token table, validated first if a panic poisoned its lock (see `Tokens::revalidate`).
    /// Every use that decides access goes through here, so a poisoned table is never served as is.
    pub(crate) fn tokens(&self) -> crate::lockrank::RankGuard<'_, crate::security::token::Tokens> {
        let mut g = self.st.tokens.locked();
        if self.st.tokens.is_poisoned() {
            g.revalidate();
            self.st.tokens.clear_poison();
        }
        g
    }

    /// Layout changes (and the session ids they issue) are refused, like settings and work
    /// changes, once the state directory has been handed to a successor.
    pub(crate) fn refuse_layout_if_handed_off(&self) -> Result<(), ErrorBody> {
        // A pre-existing freeze reason survives handoff, while the layout mark always records it.
        if self.layout_mark_handed_off() {
            return Err(handoff_refusal());
        }
        refuse_if_handed_off(&self.st.persist.locked().frozen)
    }

    /// Lets go of the state directory so a successor (live handoff) can open it. Pair with
    /// `retake_state_lock` if the handoff does not happen.
    pub(crate) fn release_state_lock(&self) {
        // What a failed save left unwritten goes to disk first: the successor reads the files.
        self.flush_stores();
        self.maintain_closed_store();
        self.closed_store.set_handed_off(true);
        self.flush_runs();
        self.tokens().retry_save();
        self.more.retry_saves();
        self.packs.retry_saves(self);
        self.st.keys.locked().retry_save();
        self.retry_save_there();
        // From here the successor owns the files: a change this runtime still accepts is kept in
        // memory (and shown as dropped), never written over the successor's. `retake_state_lock`
        // lifts it if the handoff does not happen.
        // Each pack's stores freeze themselves (a store not opened yet is frozen when it opens).
        // The pack freeze also seals the usage ledger (`teamwork`).
        self.packs.freeze(self, HANDED_OFF);
        self.more.freeze(HANDED_OFF);
        self.tokens().freeze(HANDED_OFF);
        // The key-binding and privacy stores are written outside the pack/`more` machinery, so
        // seal them here too: after the handoff the old daemon must write none of the successor's
        // files. A `keys.bind` or `privacy.config` is then kept in memory and refused/dropped, like
        // a settings change, until `retake_state_lock` lifts it.
        self.st
            .keys
            .locked()
            .frozen
            .get_or_insert_with(|| HANDED_OFF.into());
        self.st
            .redact_store
            .locked()
            .frozen
            .get_or_insert_with(|| HANDED_OFF.into());
        {
            let s = self.settings_w.hold();
            self.settings
                .locked()
                .store
                .frozen
                .get_or_insert_with(|| HANDED_OFF.into());
            drop(s);
        }
        {
            // The layout file and its id marks are the successor's too (a layout change is still
            // acknowledged, in memory only, until this process exits).
            let _writes = self.save_written.locked();
            self.st
                .persist
                .locked()
                .frozen
                .get_or_insert_with(|| HANDED_OFF.into());
            self.set_layout_mark_handed_off(true);
        }
        // Finish any history commit before dropping the claim, and invalidate snapshots
        // prepared under this claim even if the handoff is later aborted.
        self.history.set_handed_off(true);
        // A task record that passed its ownership check is written before ownership ends.
        crate::runs_io::exclusive(|| *self.state_lock.locked() = None);
    }

    /// True while this runtime may write the files of its state directory that hold one owner's
    /// records (`runs/tasks.jsonl`): it holds the claim, or it started unprotected because no lock
    /// could be made at all. Never after a handoff (no claim) or after the directory was lost to
    /// another process during one: those files are the successor's. A runtime built with
    /// `with_state` or `with_default_state` claims nothing and so writes no tasks.
    pub(crate) fn owns_state_dir(&self) -> bool {
        match &*self.state_lock.locked() {
            Some(crate::statelock::Claim::Held(_)) => true,
            Some(crate::statelock::Claim::Unavailable(_)) => true,
            Some(crate::statelock::Claim::Lost) => false,
            None => false,
        }
    }

    /// Removes the older store copies past `state.backup_days` (0: never) from the state
    /// directory, if this runtime owns it. Run at start and hourly; `privacy.delete` removes the
    /// copies at once instead.
    pub(crate) fn sweep_expired_copies(&self) -> usize {
        let Some(dir) = self.st.dir.as_deref().filter(|_| self.owns_state_dir()) else {
            return 0;
        };
        let days = self.setting_u64("state.backup_days", 90);
        crate::private::sweep_expired_copies(dir, days, std::time::SystemTime::now())
    }

    /// For `core.health`: whether this runtime holds its state directory.
    pub(crate) fn state_lock_status(&self) -> String {
        match &*self.state_lock.locked() {
            Some(crate::statelock::Claim::Held(_)) => "held".into(),
            Some(crate::statelock::Claim::Unavailable(why)) => why.clone(),
            Some(crate::statelock::Claim::Lost) => STATE_LOST.into(),
            None => "not claimed".into(),
        }
    }

    /// Takes the state directory back after a handoff that did not happen. If another process
    /// has meanwhile taken it, this runtime keeps running as before without the lock, and its
    /// stores stay frozen (`handed off`): it must not write files it does not own.
    pub(crate) fn retake_state_lock(&self) {
        let Some(dir) = &self.st.dir else { return };
        match crate::statelock::acquire(dir) {
            Ok(c) => {
                let held = matches!(&c, crate::statelock::Claim::Held(_));
                *self.state_lock.locked() = Some(c);
                // Ours again: lift the freeze and write what memory holds (a change that was
                // refused or dropped while handed off may have reached memory first).
                self.packs.thaw(self, HANDED_OFF);
                self.more.thaw(HANDED_OFF);
                self.tokens().thaw(HANDED_OFF);
                {
                    let s = self.settings_w.hold();
                    let mut st = self.settings.locked();
                    if st.store.frozen.as_deref() == Some(HANDED_OFF) {
                        st.store.frozen = None;
                        self.settings_w.mark();
                    }
                    drop((st, s));
                }
                {
                    // Key bindings are ours again: lift the handoff freeze and write what memory
                    // holds (a binding made while handed off was kept in memory, dropped from disk).
                    self.st.keys.locked().thaw(HANDED_OFF);
                    // Privacy patterns: a `privacy.config` while handed off was refused before it
                    // touched memory, so memory still matches the file; just lift the freeze.
                    let mut privacy = self.st.redact_store.locked();
                    if privacy.frozen.as_deref() == Some(HANDED_OFF) {
                        privacy.frozen = None;
                    }
                }
                {
                    let _writes = self.save_written.locked();
                    let mut p = self.st.persist.locked();
                    if p.frozen.as_deref() == Some(HANDED_OFF) {
                        p.frozen = None;
                    }
                    // The mark is ours again, whatever else keeps the layout file frozen.
                    self.set_layout_mark_handed_off(false);
                }
                self.save_layout();
                self.flush_stores();
                self.retry_save_there();
                // Decisions recorded meanwhile were not written. The tasks: Teamwork's thaw.
                self.persist_all_approvals();
                // A best-effort, unprotected startup is allowed. Reopening history writes
                // after a handoff requires actually getting the state directory back.
                if held {
                    self.history.set_handed_off(false);
                    self.closed_store.set_handed_off(false);
                }
            }
            Err(e) => {
                eprintln!("seyal: {}", e.message);
                *self.state_lock.locked() = Some(crate::statelock::Claim::Lost);
            }
        }
    }

    /// Writes again what an earlier failed save left only in memory (a revocation the disk
    /// refused would otherwise come back after a restart). Called on a timer and at shutdown.
    pub(crate) fn retry_failed_saves(&self) {
        self.tokens().retry_save();
        self.packs.retry_saves(self);
        self.more.retry_saves();
        // The layout and the key bindings: a refused write (full disk) left memory ahead of the
        // disk, and nothing else would write them until the next change (FLT-01).
        if self.st.persist.locked().write_error.is_some() {
            self.save_layout();
        }
        self.st.keys.locked().retry_save();
        self.retry_save_there();
        // A failed settings or work save left newer state in memory than on disk; write it again
        // (a frozen store never writes, so it is left alone).
        self.flush_stores();
        self.report_dropped_changes();
    }

    /// Writes the settings and work files if they are behind memory (a failed earlier write), with
    /// no data lock held across the I/O (`store_writer`).
    pub(crate) fn flush_stores(&self) {
        self.packs.flush(self);
        self.flush_settings(self.settings_w.upto_now());
    }

    /// Whether a change may be acknowledged after its write was asked for: it is on disk, or the
    /// disk refused it with the store still live (`write_error` says so; memory is the truth). A
    /// change a freeze dropped (a poisoned lock, a rollback, a handoff that landed while it waited)
    /// is not on disk and is never acknowledged. A freeze lifted meanwhile (a failed handoff taken
    /// back) is written before the reply.
    pub(crate) fn acknowledge(
        &self,
        seq: u64,
        flush: impl Fn(u64),
        covered: impl Fn() -> u64,
        now: impl Fn() -> u64,
        frozen: impl Fn() -> bool,
    ) -> Result<(), ErrorBody> {
        flush(seq);
        if seq == 0 || covered() >= seq {
            return Ok(());
        }
        if !frozen() {
            flush(now());
            if covered() >= seq || !frozen() {
                return Ok(());
            }
        }
        Err(err(
            "outcome_uncertain",
            "the change was not written; it may or may not be applied if the daemon continues: check before retrying",
        ))
    }

    /// [`Runtime::acknowledge`] for the settings file.
    pub(crate) fn acknowledge_settings(&self, seq: u64) -> Result<(), ErrorBody> {
        self.acknowledge(
            seq,
            |upto| self.flush_settings(upto),
            || self.settings_w.covered(),
            || self.settings_w.upto_now(),
            || self.settings.locked().store.frozen.is_some(),
        )
    }

    pub(crate) fn flush_settings(&self, upto: u64) {
        self.settings_w.flush(
            upto,
            || self.settings.locked().snapshot(),
            |r| self.settings.locked().store.note_write(r),
        );
    }

    /// Makes every poisoned lock usable again and names them. Called after a contained panic.
    /// Grants and approvals are not simply un-poisoned: grants are validated against their file
    /// and approvals are dropped (a person approves again), so interrupted state never grants.
    pub(crate) fn repair_poisoned_locks(&self) -> Vec<&'static str> {
        let mut out = vec![];
        if self.st.tokens.is_poisoned() {
            drop(self.tokens());
            out.push("tokens");
        }
        if self.approvals.is_poisoned() {
            *self
                .approvals
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Default::default();
            self.approvals.clear_poison();
            out.push("approvals");
        }
        // The persisted stores (model/layout, settings, work, `more`, hosts, keys) are NOT
        // un-poisoned here: a lock a panic poisoned may guard a half-made change, and the poison
        // flag is what keeps that store frozen (every write path checks it, see `POISONED`), so
        // what the failed operation half-did is never written. Only a restart clears it.
        // Packs repair their own locks (Automation: the job table).
        out.extend(self.packs.locks(true));
        crate::unpoison!(out,
            "sessions" => self.sessions, "requests" => self.requests,
            "agents" => self.agents, "next" => self.next,
            "undo_closed" => self.undo_closed, "palette_words" => self.palette_words, "log" => self.log, "session_wake" => self.session_wake,
            "ext" => self.ext.inner,
            "gate" => self.st.gate, "persist" => self.st.persist, "meta" => self.st.meta,
            "faults" => self.st.faults, "redact" => self.st.redact, "redact_store" => self.st.redact_store,
            "host_seen" => self.st.host_seen, "clipboard" => self.st.clipboard,
            "more_live" => self.more.live, "more_rlive" => self.more.rlive,
            "more_observed" => self.more.observed,
        );
        out.extend(self.packs.repair());
        out.extend(self.sx.repair());
        out
    }

    /// Events with `seq > after`, waiting up to `timeout` for the first one. If `after` is older
    /// than the retained history the caller must re-snapshot (first returned seq will be higher
    /// than after+1).
    pub fn events_after(&self, after: u64, timeout: Duration) -> Vec<Event> {
        // (In-process callers get a bare list with no gap flag, so a cursor ahead of the service
        // still waits here: answering at once would let a polling loop spin.)
        let l = lifecycle::wait_timeout_while(&self.log, &self.log_cv, timeout, |l| {
            l.seq <= after && !self.life.stopping()
        });
        l.events.iter().filter(|e| e.seq > after).cloned().collect()
    }

    /// Wait without copying the retained event log. The wake generation is sampled by the owner
    /// poller before draining pending run ids, closing the drain-to-wait race.
    pub(crate) fn wait_for_event_or_run_update(
        &self,
        after: u64,
        timeout: Duration,
        observed_run_epoch: u64,
    ) {
        drop(lifecycle::wait_timeout_while(
            &self.log,
            &self.log_cv,
            timeout,
            |l| {
                l.seq == after
                    && self
                        .run_update_epoch
                        .load(std::sync::atomic::Ordering::Acquire)
                        == observed_run_epoch
                    && !self.life.stopping()
            },
        ));
    }

    /// Read a single event window, optionally omitting the event clone when its bounds already
    /// prove that the caller must receive a gap response.
    pub(crate) fn event_window_if(
        &self,
        after: u64,
        skip_events: impl FnOnce(u64, u64) -> bool,
    ) -> (Option<Vec<Event>>, u64, u64) {
        let l = self.log.locked();
        let oldest = l.events.front().map_or(l.seq + 1, |e| e.seq);
        let last = l.seq;
        let events = (!skip_events(oldest, last))
            .then(|| l.events.iter().filter(|e| e.seq > after).cloned().collect());
        (events, oldest, last)
    }

    /// Like `events_after`, plus the oldest retained seq and the newest, read together.
    pub(crate) fn event_window(&self, after: u64, timeout: Duration) -> (Vec<Event>, u64, u64) {
        // A cursor ahead of the service (`seq < after`) has nothing to wait for: the gap is
        // reported at once instead of after the whole timeout.
        let l = lifecycle::wait_timeout_while(&self.log, &self.log_cv, timeout, |l| {
            l.seq == after && !self.life.stopping()
        });
        let oldest = l.events.front().map_or(l.seq + 1, |e| e.seq);
        (
            l.events.iter().filter(|e| e.seq > after).cloned().collect(),
            oldest,
            l.seq,
        )
    }

    pub fn last_seq(&self) -> u64 {
        self.log.locked().seq
    }

    pub(crate) fn signal_run_event_waiters(&self) {
        let _log = self.log.locked();
        self.log_cv.notify_all();
    }
    /// Saves the layout. The model is copied under its lock and the lock is released before any
    /// file I/O, so a slow disk never blocks layout readers or writers here (the layout id mark is
    /// the exception: it is synced under the model lock once per 64 new ids, see `layout_ids`).
    /// A ticket taken under the model lock orders the writes: a snapshot older than the one
    /// already on disk is dropped.
    pub(crate) fn save_layout(&self) {
        if self.state_file.is_none() {
            return;
        }
        let (snap, ticket) = {
            let m = self.model.locked();
            (
                m.clone(),
                self.save_ticket.fetch_add(1, Ordering::SeqCst) + 1,
            )
        };
        self.write_layout(snap, ticket);
    }

    fn write_layout(&self, mut snap: Model, ticket: u64) {
        let Some(f) = &self.state_file else { return };
        self.add_hidden_agents(&mut snap);
        self.note_cwds(&mut snap);
        // Leaf lock: serialises the disk writes and nothing else.
        let mut written = self.save_written.locked();
        if ticket <= *written {
            return;
        }
        // A layout handed to a successor is not written, nor are its id marks: they are the
        // successor's files now.
        {
            let mut p = self.st.persist.locked();
            if p.frozen.as_deref() == Some(HANDED_OFF) {
                p.note_dropped();
                return;
            }
        }
        // The id mark is durable before the layout that uses those ids is written, and whether or not
        // the layout may be written: a frozen layout still issues ids that a restart must not reuse.
        // Ids are reserved ahead (`layout_ids`), so this writes only for a layout from before the
        // mark existed (its ids came from the layout file).
        let mark_err = match self.write_layout_mark(snap.id_mark()) {
            Ok(()) => None,
            Err(layout_ids::MarkError::HandedOff) => Some("handed off".to_string()),
            Err(layout_ids::MarkError::Io(e)) => Some(format!("{:?}", e.kind())),
        };
        if self.model.is_poisoned() {
            // A panic left the layout half-changed: it is never written (until a restart).
            self.st
                .persist
                .locked()
                .frozen
                .get_or_insert_with(|| POISONED.into());
        }
        // Fail closed like session ids: a layout is never written with ids its mark does not
        // cover (a restart that lost the layout could reissue them). The next save retries.
        if mark_err.is_some() {
            let mut p = self.st.persist.locked();
            p.write_error = mark_err;
            p.note_dropped();
            return;
        }
        // A newer-format or rolled-back file is never overwritten (checked under the write lock,
        // so a freeze that lands while this snapshot waits still wins).
        {
            let mut p = self.st.persist.locked();
            if p.frozen.is_some() {
                p.note_dropped();
                return;
            }
        }
        *written = ticket;
        #[cfg(test)]
        if self.save_hold.load(Ordering::SeqCst) {
            self.save_entered.store(true, Ordering::SeqCst);
            while self.save_hold.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
        }
        let r = crate::persistence::persist::write(f, &snap, self.layout_revision());
        self.st.persist.locked().write_error = r.err().map(|e| format!("{:?}", e.kind()));
    }
}

pub fn str_arg<'a>(p: &'a Value, k: &str) -> Result<&'a str, ErrorBody> {
    p[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| err("invalid_params", format!("{k} (string) is required")))
}
