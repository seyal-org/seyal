//! P0 state, lifecycle and safety actions (M02/M11): versioned persistence, cold restart,
//! resume safety, stop/restart, event resync, layout revisions, crash containment, keybindings,
//! privacy controls, resize authority and session search. Each family lives in its own file;
//! this one holds the shared state, the registry and the dispatch.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64},
    },
};

use serde_json::{Value, json};

use crate::persistence::{conn, persist};
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub use crate::persistence::lifecycle::contain;

use crate::security::privacy;
use crate::workspace::keys;
pub(crate) use privacy::validate_link;

const fn spec(
    name: &'static str,
    description: &'static str,
    scope: &'static str,
    params: &'static str,
) -> ActionSpec {
    ActionSpec {
        name,
        description,
        scope,
        params,
    }
}

pub const SPECS: &[ActionSpec] = &[
    spec(
        "core.stop",
        "Stop the daemon. if_idle refuses while jobs run or screens change; discard deletes saved layout and needs confirm:\"discard\"; restore:false skips the restore at the next start; restart:true starts it again",
        "approve",
        "{if_idle?, discard?, confirm?:'discard', restore?, restart?}",
    ),
    spec(
        "core.health",
        "ok or degraded, with contained faults (panicked connection/hook/thread) and poisoned locks",
        "read",
        "{}",
    ),
    spec(
        "state.info",
        "State file schema, migration, backup and layout revision",
        "read",
        "{}",
    ),
    spec(
        "restore.summary",
        "Counts of what came back after a restart: tabs, live, fresh and restarted shells, resumable agents, failed_panes (no shell could be started), and layout.outcome (ok, recovered_previous, started_empty or left_untouched). Per-pane continuity is on session.list. Read only and changes nothing",
        "read",
        "{}",
    ),
    spec(
        "state.rollback",
        "Put a supported pre-migration state file back for an older build; token-store rollback is fenced because it can erase ownership data. Freezes saving until restart. store: layout (default), settings, work, more, keys or privacy",
        "admin",
        "{store?}",
    ),
    spec(
        "session.resume",
        "Start an explicitly requested command in a restored pane. Never derived from terminal output",
        "control",
        "{session, argv:[string]}",
    ),
    spec(
        "session.search",
        "Find sessions, tabs, panes and agents by name/title/id; local pane search can omit terminal snapshots",
        "read",
        "{query, limit?, metadata_only?}",
    ),
    spec(
        "session.resize_owner",
        "Who may resize a session. When expected_owner is supplied, transfer only from that owner",
        "control",
        "{session, client?, takeover?, expected_owner?}",
    ),
    spec(
        "keys.list",
        "Keybindings (defaults plus overrides), optionally for one context",
        "read",
        "{context?, unavailable?, include_disabled?:boolean}",
    ),
    spec(
        "keys.bind",
        "Bind a chord to an action; a clash in the same context is a conflict unless replace:true",
        "control",
        "{chord, action?, command?:[argv], params?, context?, replace?, repeat?, move?:object}",
    ),
    spec(
        "keys.unbind",
        "Remove a binding (a default stays removed until keys.reset)",
        "control",
        "{chord?, context?, disable_default?:string}",
    ),
    spec(
        "keys.reset",
        "Restore default bindings for one chord, or all",
        "control",
        "{chord?, context?}",
    ),
    spec(
        "keys.preset",
        "Install a key preset (prefix, modal) or remove presets (standard; none is the older word for it); conflicts with your own bindings are kept and reported, unsupported chords are listed",
        "control",
        "{name:standard|prefix|modal, dry_run?}",
    ),
    spec(
        "keys.import",
        "Read a file of keys (a tmux file, or a TOML file with a [keys] table) and answer with what each key did, what it does in Seyal and whether it is in use or left out, changing nothing; send the plan's digest back as plan to apply exactly that plan. Nothing in the file is carried out or followed. Only a person reads a path or applies",
        "control",
        "{path?|text?, format?:tmux|toml, plan?, take?:[line], prefix?}",
    ),
    spec(
        "keys.undo",
        "Bring back the keys (and the prefix) from before the last import or reset of all keys",
        "control",
        "{}",
    ),
    spec(
        "keys.doctor",
        "Diagnose the keymap: conflicts, unreachable sequences, unavailable actions, chords a terminal cannot deliver, ignored stored entries",
        "read",
        "{}",
    ),
    spec(
        "keys.explain",
        "What a chord does in a context, what follows it if it is a prefix, and why a terminal may not deliver it",
        "read",
        "{chord, context?}",
    ),
    spec(
        "keys.export",
        "The effective keymap with sources, as json or tab-separated text",
        "read",
        "{format?:json|text}",
    ),
    spec(
        "keys.mode",
        "The bindings of a key mode (focus, tab, pane) a client enters; none leaves the mode",
        "read",
        "{mode}",
    ),
    spec(
        "keys.conflicts",
        "Chords bound in overlapping contexts (a context binding shadows the global one)",
        "read",
        "{}",
    ),
    spec(
        "theme.import",
        "Read a colour file (json, plist, toml sections or lists, key=value or key value conf) into a Seyal theme, with a warning for anything not in the file; save:true stores it under a name",
        "control",
        "{text, format?, name?, save?, create_if_absent?:bool}",
    ),
    spec(
        "theme.list",
        "Built-in and saved themes, and the theme being previewed",
        "read",
        "{}",
    ),
    spec(
        "theme.preview",
        "Show a theme (saved name or colours) to clients without saving it",
        "control",
        "{name?, theme?:object}",
    ),
    spec(
        "theme.revert",
        "End a preview and go back to the theme in force",
        "control",
        "{}",
    ),
    spec(
        "theme.apply",
        "Choose the terminal colours: app (follow the app theme, the default), terminal_config, shell, a built-in (porcelain, sand, graphite, aurora) or a saved theme. Anything but app overrides the app theme. Save a built-in, terminal_config, shell or app choice in TOML with config:true. The older names auto, dark and light ask for terminal_config, graphite and porcelain.",
        "control",
        "{name, config?:bool}",
    ),
    spec(
        "theme.resolve",
        "The terminal colours in force for an appearance (dark or light) a client reports: {theme, source, override, mode}. override is true when they are not the app theme (term.theme, term.theme_file or term.theme_mode chose otherwise)",
        "read",
        "{appearance?:dark|light}",
    ),
    spec(
        "privacy.config",
        "Show or set log/receipt/export redaction patterns (literal, case-insensitive)",
        "admin",
        "{redact?:[string]}",
    ),
    spec(
        "privacy.export",
        "Export this daemon's data (settings, layout, jobs, tokens metadata) redacted; no secrets",
        "admin",
        "{}",
    ),
    spec(
        "connection.list",
        "Live and recent client connections: id, peer uid, current scopes and target counts, token subject, calls, denials, errors, times. Counts only, never request contents",
        "admin",
        "{}",
    ),
    spec(
        "privacy.delete",
        "Delete stored data: any of settings, layout, jobs (their logs too, including ones set aside as corrupt), history, timeline (the in-memory pane timeline), tokens, keybindings, work_records, receipts, Review tasks, artifacts, attachments (files too), review_comments (the Review pack's line comments). Teamwork task bodies can be erased separately with what:[] and agent_tasks:true; opaque replay receipts remain. Needs confirm:\"delete\". Run history can be removed separately with what:[] and the digest from an all:true run.prune preview. Answers {deleted, failed:[{what, problems}], complete}: an item that could not be fully removed is in failed, never in deleted",
        "admin",
        "{what:[settings|layout|jobs|history|timeline|tokens|keybindings|work_records|receipts|tasks|artifacts|attachments], confirm:'delete', run_digest?:string, agent_tasks?:boolean}",
    ),
    spec(
        "clipboard.write",
        "Record a clipboard write request; writes from remote origins are denied unless clipboard.remote_write is on",
        "input",
        "{text, origin?:'local'|'remote'}",
    ),
    spec(
        "clipboard.latest",
        "The latest text that Seyal accepted for the clipboard, for the app to hand to the system clipboard. Only the person's own client can read it; any caller with limited authority is refused",
        "admin",
        "{}",
    ),
    spec(
        "link.validate",
        "Check a link before opening: only http, https and file are allowed",
        "read",
        "{url}",
    ),
    spec(
        "token.revoke_subject",
        "Revoke every token of a device/agent subject",
        "approve",
        "{subject}",
    ),
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// A contained failure: something panicked at a boundary and the daemon carried on.
#[derive(Clone, Debug)]
pub struct Fault {
    pub at: u64,
    pub place: String,
    pub message: String,
    /// Locks the panic left poisoned that were made usable again.
    pub repaired: Vec<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct SessMeta {
    /// The line a reconnect wrote above this session's own output.
    pub reconnect_line: Option<String>,
    /// `restored` (cold restart) or `resumed` (explicit request); absent means created.
    pub origin: Option<&'static str>,
    pub note: Option<String>,
    /// Why a selected program could not start. Its pane still has a new shell.
    pub recovery_error: Option<&'static str>,
    pub resize_owner: Option<String>,
    /// The host a session runs on when it was opened with `remote.session` (absent: this machine).
    pub host: Option<String>,
    /// Which pack launched this session, kept while a session, pane or undo entry can present it.
    /// Core never reads inside it: the pack interprets it (see [`PaneOrigin`]).
    pub pane_origin: Option<PaneOrigin>,
    /// A pane opened with `kube.open_pane`: the context and namespace it was started on and the
    /// pane's private kubeconfig front file, removed when the session ends.
    pub kube: Option<crate::kube::PaneKube>,
    /// A pane opened with `kube.exec_pane`, `kube.logs_pane` or `kube.port_forward`: what it
    /// runs. A forward lives exactly as long as this pane (CONN-009).
    pub kube_job: Option<crate::kube::PaneJob>,
    /// Where the session runs is not known (a live handoff that could not say): treated as
    /// another machine, never as this one (#431).
    pub endpoint_unknown: bool,
    /// The environment label the session was opened with (CONN-004), by name.
    pub environment: Option<String>,
    /// Opened with `remote.open_typed`: its program is the `ssh` a person asked for, which is
    /// remembered like one typed at a prompt.
    pub typed_open: bool,
    /// The words that pane's `ssh` was started with, for finding it again (`reuse`).
    pub ssh_words: Option<Vec<String>>,
}

/// The opaque origin of a pane's program: the pack that launched it plus that pack's own identity
/// for it. Core stores and shows `label`, persists `id` and `label`, and refuses a live handoff
/// while one is live (its execution identity cannot cross a handoff); everything else about it,
/// including how broadcast groups it, is the owning pack's to interpret.
#[derive(Clone, Debug)]
pub struct PaneOrigin {
    /// The id of the pack that launched the session.
    pub pack: &'static str,
    /// The pack's identity for what the pane runs against (a saved host profile id).
    pub id: String,
    /// What a person calls it.
    pub label: String,
    /// The pack's grouping identity for broadcast confirmation (profile plus launch route).
    pub route: String,
}

impl SessMeta {
    /// The session may run on another machine: its host is known, or where it runs is not. Its
    /// folder, processes and repository are then not looked up on this machine.
    pub fn off_this_machine(&self) -> bool {
        self.host.is_some() || self.endpoint_unknown
    }

    /// Where the session runs, in the words `panel.state` and the handoff message use.
    pub fn endpoint(&self) -> &'static str {
        if self.endpoint_unknown {
            "unknown"
        } else if self.host.is_some() {
            "remote"
        } else {
            "local"
        }
    }
}

pub struct State {
    pub revision: AtomicU64,
    /// Last client-reported whole-tab grids. Runtime-only, including after a client disconnects.
    pub(crate) placement_grids: Mutex<HashMap<String, super::layout_call::PlacementGrid>>,
    pub gate: crate::lockrank::Ranked<()>,
    pub persist: crate::lockrank::Ranked<persist::Status>,
    pub meta: Mutex<HashMap<String, SessMeta>>,
    pub faults: Mutex<VecDeque<Fault>>,
    /// Restored sessions the person has not typed in yet, with the ids of the resume records they
    /// had when they were restored. The person's first input removes the entry and drops exactly
    /// those records (#147); records reported later are kept. Only shrinks after a restore.
    pub restored_untouched: Mutex<HashMap<String, Vec<String>>>,
    /// One `remote.open_typed {reuse}` at a time.
    pub reuse_gate: Mutex<()>,
    /// What became of the saved layout when it was loaded: see `lifecycle::layout_outcome`.
    pub layout_outcome: Value,
    /// Sessions of saved panes whose shell could not be started (#147). Readers keep only those
    /// still in the layout and without a session.
    pub restore_failed: Mutex<std::collections::HashSet<String>>,
    /// Successful automatic program starts during this service's cold recovery.
    pub recovered_programs: AtomicU64,
    /// Small side files whose last write failed, by name (error kind only): see `core.health`.
    pub side_writes: Mutex<std::collections::BTreeMap<&'static str, String>>,
    pub restart: AtomicBool,
    /// One notice for the current service run after replacing a crashed predecessor's socket.
    pub service_interruption: AtomicBool,
    /// Running inside a short-lived process with no daemon (STATE-020).
    pub standalone: AtomicBool,
    pub keys: Mutex<keys::Registry>,
    pub redact: Mutex<Vec<String>>,
    /// How `privacy.json` loaded and saved (frozen, set aside, last write error).
    pub redact_store: Mutex<crate::store_schema::StoreStatus>,
    /// The user's patterns failed to load and have not been replaced since (`privacy.config`
    /// clears it): `core.health.privacy_note` says so.
    pub redact_unloaded: AtomicBool,
    pub host_seen: Mutex<HashMap<String, u64>>,
    pub clipboard: Mutex<Option<String>>,
    /// The theme a client is previewing (not saved).
    pub preview: Mutex<Option<Value>>,
    pub conns: conn::ConnLog,
    /// The scoped access tokens (`ext/tokens.json`): a core permission store, ranked `TOKENS`.
    pub tokens: crate::lockrank::Ranked<crate::security::token::Tokens>,
    pub(crate) pane_route: std::sync::OnceLock<PathBuf>,
    pub boot: String,
    pub dir: Option<PathBuf>,
}

impl State {
    /// Records the outcome of a write to a side file (cleared by the next good write).
    pub(crate) fn note_side_write(&self, name: &'static str, r: &std::io::Result<()>) {
        let mut m = self.side_writes.locked();
        match r {
            Ok(()) => {
                m.remove(name);
            }
            Err(e) => {
                m.insert(name, format!("{:?}", e.kind()));
            }
        }
    }

    pub fn new(
        dir: Option<PathBuf>,
        revision: u64,
        status: persist::Status,
        adoption_tokens: Option<crate::security::token::Tokens>,
    ) -> State {
        let (redact_loaded, redact_status) = privacy::load(dir.as_deref());
        crate::redact::set_panic_configuration(redact_loaded.clone());
        State {
            pane_route: std::sync::OnceLock::new(),
            layout_outcome: crate::persistence::lifecycle::layout_outcome(&status),
            revision: AtomicU64::new(revision),
            placement_grids: Mutex::new(HashMap::new()),
            gate: crate::lockrank::Ranked::new(crate::lockrank::rank::GATE, "st.gate", ()),
            persist: crate::lockrank::Ranked::new(
                crate::lockrank::rank::PERSIST,
                "st.persist",
                status,
            ),
            meta: Mutex::new(HashMap::new()),
            faults: Mutex::new(VecDeque::new()),
            restored_untouched: Mutex::new(Default::default()),
            reuse_gate: Mutex::new(()),
            restore_failed: Mutex::new(Default::default()),
            recovered_programs: AtomicU64::new(0),
            side_writes: Mutex::new(Default::default()),
            restart: AtomicBool::new(false),
            service_interruption: AtomicBool::new(false),
            standalone: AtomicBool::new(false),
            keys: Mutex::new(keys::Registry::load(dir.as_deref())),
            redact: Mutex::new(redact_loaded.clone().unwrap_or_default()),
            redact_store: Mutex::new(redact_status),
            redact_unloaded: AtomicBool::new(redact_loaded.is_none()),
            host_seen: Mutex::new(HashMap::new()),
            clipboard: Mutex::new(None),
            preview: Mutex::new(None),
            conns: conn::ConnLog::default(),
            tokens: crate::lockrank::Ranked::new(
                crate::lockrank::rank::TOKENS,
                "tokens",
                adoption_tokens.unwrap_or_else(|| {
                    crate::security::token::Tokens::load(
                        dir.as_ref().map(|d| d.join("ext").join("tokens.json")),
                    )
                }),
            ),
            boot: crate::security::token::random_hex(6).unwrap_or_else(|_| "boot".into()),
            dir,
        }
    }
}

thread_local! {
    static CTX: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
    static SOCKET_PEER: std::cell::Cell<Option<SocketPeer>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SocketPeer {
    pub(crate) pid: u32,
    pub(crate) start: (u64, u64),
}

pub(crate) fn with_socket_peer<T>(peer: Option<SocketPeer>, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<SocketPeer>);
    impl Drop for Reset {
        fn drop(&mut self) {
            SOCKET_PEER.with(|slot| slot.set(self.0));
        }
    }
    let _reset = Reset(SOCKET_PEER.with(|slot| slot.replace(peer)));
    f()
}

pub(crate) fn socket_peer() -> Option<SocketPeer> {
    SOCKET_PEER.with(std::cell::Cell::get)
}

/// Runs `f` with an action context ({client, origin}) that `emit` stamps on events (ACT-011).
pub fn with_ctx<T>(ctx: Value, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Value>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CTX.with(|c| *c.borrow_mut() = self.0.take());
        }
    }
    let _reset = Reset(CTX.with(|c| c.borrow_mut().replace(ctx)));
    f()
}

/// The action context of the request on this thread, to carry onto a worker.
pub(crate) fn current_ctx() -> Option<Value> {
    CTX.with(|c| c.borrow().clone())
}

/// Who is acting, for audit records: the connection's client and origin, never its token.
pub(crate) fn actor_ctx() -> Option<Value> {
    current_ctx().map(|c| json!({"client": c["client"], "origin": c["origin"]}))
}

pub(crate) fn stamp(data: Value) -> Value {
    let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
        return data;
    };
    match data {
        Value::Object(mut m) => {
            m.entry("ctx").or_insert(ctx);
            Value::Object(m)
        }
        Value::Null => json!({"ctx": ctx}),
        other => other,
    }
}

/// Layout edits that can start a shell (everything else starts none, so asks no shell question).
const SESSION_CREATING: &[&str] = &[
    "workspace.create",
    "tab.create",
    "pane.split",
    "pane.split_auto",
    "pane.reopen",
    "pane.restore",
    "layout.template.load",
];

const LAYOUT_MUTATIONS: &[&str] = &[
    "workspace.create",
    "workspace.activate",
    "workspace.close",
    "tab.activate",
    "tab.create",
    "tab.close",
    "tab.close_others",
    "pane.restore",
    "pane.split",
    "pane.close",
    "pane.terminate",
    "pane.reopen",
    "pane.detach",
    "pane.attach",
    "pane.focus",
    "pane.zoom",
    "pane.cycle",
    "pane.focus_directional",
    "pane.resize",
    "pane.resize_cells",
    "pane.resize_percent",
    "pane.reorder",
    "pane.balance",
    "pane.swap",
    "pane.retile",
    "tab.rename",
    "tab.navigate",
    "tab.reorder",
    "tab.set_gap",
    "workspace.collapse",
    "workspace.slot",
    "workspace.activate_slot",
    "pane.title",
    "pane.objective.set",
    "pane.objective.clear",
    "pane.multifocus",
    "pane.split_preselect",
    "layout.template.save",
    "layout.template.load",
    "layout.template.delete",
    "pane.move",
    "tab.move",
    "pane.close_others",
    "pane.split_auto",
    "layout.scheme.set",
    "pane.rotate_split",
    "layout.master_stack",
    "layout.columns",
    "layout.columns.scroll",
];

/// The `profiles` block of `core.info`: built from the static profile and action tables only
/// (every action's policy, per profile), so it is computed once. Uncached it was most of the cost
/// of the call (about 1100 allocations).
static PROFILES_VIEW: std::sync::LazyLock<Value> = std::sync::LazyLock::new(profiles_view);

fn profiles_view() -> Value {
    json!(
        crate::profiles::PROFILES
            .iter()
            .map(|p| p.view(false))
            .collect::<Vec<_>>()
    )
}

impl Runtime {
    pub fn layout_revision(&self) -> u64 {
        self.st.revision.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Entry from `Runtime::call`: actions of this module, and guards/extensions of a few
    /// existing ones. `None` means "not mine".
    pub(crate) fn state_intercept(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        if handles(m) {
            return Some(self.state_call(m, p.clone()));
        }
        if LAYOUT_MUTATIONS.contains(&m)
            || ((super::layout_call::is_geometry_edit(m) || m == "workspace.activate_slot")
                && self.tool_placement())
            || m == "layout.move"
            || (m == super::layout_call::chooser::ACTION && super::layout_call::chooser::mutates(p))
        {
            return Some(self.serialized_layout(m, p.clone()));
        }
        if super::layout_call::is_geometry_edit(m) || m == "tab.autobalance" {
            // These actions keep their reply shapes and share the layout gate used to
            // reserve and publish a saved-host placement.
            let _late_dispatch = self.defer_dispatch();
            let _one = self.st.gate.lock().unwrap_or_else(|e| e.into_inner());
            return Some(self.call_core(m, p.clone()));
        }
        match m {
            "layout.get" => Some(self.call_core(m, p.clone()).map(|mut v| {
                v["revision"] = json!(self.layout_revision());
                v
            })),
            "session.resize" => Some(self.resize_with_authority(p.clone())),
            "session.list" => Some({
                let with_record = self.sessions_with_resume_record();
                let sessions = self.sessions.locked();
                let model = self.model.locked();
                let meta = self.st.meta.locked();
                let want = p["match"].as_str().map(str::to_lowercase);
                let mut rows = sessions.iter()
                    .filter(|(id, _)| want.as_ref().is_none_or(|w| id.to_lowercase() == *w || model.session_names.get(*id).is_some_and(|n| n.to_lowercase().contains(w.as_str()))))
                    .map(|(id, session)| {
                        let md = meta.get(id).cloned().unwrap_or_default();
                        // A restored pane that used to be a remote connection: the new shell is
                        // local, and the old connection is not resumed. Said by name, not guessed.
                        let previous_host = (md.origin == Some("restored"))
                            .then(|| model.panes.iter().find(|p| p.session == *id)
                                .and_then(|p| p.saved_host.as_ref().map(|h| h.label.clone())))
                            .flatten();
                        json!({"session":id,"previous_host":previous_host,"name":model.session_names.get(id),"generation":session.generation(),
                            "origin":md.origin.unwrap_or("created"),
                            "continuity":crate::persistence::lifecycle::continuity_of(md.origin, with_record.contains(id)),"note":md.note,"recovery_error":md.recovery_error,"host":md.host,
                            "saved_host_id":md.pane_origin.as_ref().map(|o| &o.id),"saved_host_label":md.pane_origin.as_ref().map(|o| &o.label),
                            "saved_host_route":md.pane_origin.as_ref().map(|o| &o.route),"endpoint":if meta.contains_key(id) { md.endpoint() } else { "unknown" },"resize_owner":md.resize_owner,"guarded_resize_owner":true})
                    }).collect::<Vec<_>>();
                rows.sort_by_key(|x| x["session"].as_str().map(|s| s[1..].parse::<u64>().unwrap_or(0)));
                Ok(json!(rows))
            }),
            "core.info" => Some(self.call_core(m, p.clone()).map(|mut v| {
                v["state_schema"] = json!(persist::SCHEMA);
                v["telemetry"] = json!(false);
                v["tool_policy"] = json!({"raw_pty": "not_enforced", "note":
                    "Programs in a raw PTY can run anything their user can. Seyal cannot restrict or audit tools there; use job.start/agent actions for policy."});
                v["host"] = json!({"boot": self.st.boot});
                v["platform"] = crate::platform::report();
                v["caller"] = self.caller_view(&crate::access::current());
                v["isolation"]["sandbox"] = crate::security::secure::sandbox_status();
                v["profiles"] = PROFILES_VIEW.clone();
                v["server_mode"] = json!({"mode": "per-user",
                    "owner_uid": crate::platform::sys::uid(),
                    "rejected_peers": crate::peer::rejected_peers(),
                    "note": "one daemon per OS user; other users' connections are refused"});
                v
            })),
            _ => None,
        }
    }

    /// Topology edits run one at a time; `expected_revision` makes a stale edit fail cleanly.
    fn serialized_layout(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        // After a handoff nothing is acknowledged and no id is issued here: the successor issues
        // the ids, and this daemon would hand out the same ones.
        self.refuse_layout_if_handed_off()?;
        // Declared first, so it drops last: events emitted under the gate are dispatched to
        // plugins, notifications and alerts only after the gate is released.
        if SESSION_CREATING.contains(&m)
            || (m == super::layout_call::chooser::ACTION && self.preflight_new_layout_tab(&p)?)
        {
            self.prewarm_session_probes(&p);
        }
        let _late_dispatch = self.defer_dispatch();
        let _one = self.st.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.apply_serialized_layout(m, p, |p| self.call_core(m, p))
    }

    /// Resolve the agent's session to its current pane while detach, attach and replacement
    /// are excluded. The implied termination keeps the caller's ownership and target checks.
    pub(crate) fn terminate_agent_session(
        self: &Arc<Self>,
        session: &str,
    ) -> Result<(), crate::proto::ErrorBody> {
        let _late_dispatch = self.defer_dispatch();
        let _one = self.st.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.refuse_layout_if_handed_off()?;
        let pane = self
            .model
            .locked()
            .panes
            .iter()
            .find(|pane| pane.session == session)
            .map(|pane| pane.id.clone());
        let Some(pane) = pane else {
            self.forget_undo_for_session(session);
            self.end_session(session);
            return Ok(());
        };
        let method = "pane.terminate";
        let p = json!({"pane":pane,"confirm":true});
        // For pane tokens, agent.close admits a descendant session. The direct pane action
        // instead admits the originally spawned pane ID, which may have changed on reattach.
        if crate::access::spawn_source(&crate::access::current()).is_some() {
            return self
                .apply_serialized_layout(method, p, |p| {
                    self.layout_call_for_agent_terminate(p, session)
                })
                .map(|_| ());
        }
        crate::access::with_implied_step(method, || {
            let caller = crate::access::current();
            self.gate(&caller, method, &p)?;
            self.protected_gate(&caller, method, &p)?;
            self.apply_serialized_layout(method, p, |p| self.call_core(method, p))
                .map(|_| ())
        })
    }

    fn apply_serialized_layout(
        self: &Arc<Self>,
        m: &str,
        mut p: Value,
        edit: impl FnOnce(Value) -> CallResult,
    ) -> CallResult {
        let expected = p
            .as_object_mut()
            .and_then(|o| o.remove("expected_revision"))
            .and_then(|v| v.as_u64());
        let now = self.layout_revision();
        if let Some(e) = expected
            && e != now
        {
            return Err(err(
                "conflict",
                format!("layout is at revision {now}, not {e}; re-read layout.get and retry"),
            ));
        }
        let before = self.layout_before(m);
        let close = self.capture_close(m, &p);
        let mut out = edit(p)?;
        if crate::agents::lifecycle::placement_refused(&out) {
            return Ok(out);
        }
        if m == "pane.reopen" {
            self.forget_reopened_close(&out);
        }
        for record in close {
            if let Ok(id) = self.closed_store.add(record)
                && matches!(m, "pane.close" | "tab.close")
                && let Some(reply) = out.as_object_mut()
            {
                reply.insert("closed_id".into(), id.into());
            }
        }
        // The same edit sent again is none: a client's `expected_revision` stays good.
        let rev = if self.layout_changed(&before) {
            self.st
                .revision
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1
        } else {
            now
        };
        self.save_layout();
        // A handoff that landed between the edit and its write: the edit is in memory only and
        // must not be acknowledged (its ids may be issued again by the successor).
        if self.st.persist.locked().frozen.as_deref() == Some(crate::runtime::HANDED_OFF) {
            return Err(err(
                "outcome_uncertain",
                "the change was not written; it may or may not be applied if the daemon continues: check before retrying",
            ));
        }
        if let Some(o) = out.as_object_mut() {
            o.insert("revision".into(), json!(rev));
        }
        if m == "layout.move"
            && let (Some(edit), Some(o)) = (self.record_layout_move(&out), out.as_object_mut())
        {
            o.insert("edit_revision".into(), json!(edit));
        }
        Ok(out)
    }

    fn state_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "core.stop" | "core.health" | "state.info" | "restore.summary" | "state.rollback"
            | "session.resume" => self.lifecycle_call(m, p),
            "connection.list" => Ok(self.st.conns.view()),
            "session.search" | "session.resize_owner" => self.mux_call(m, p),
            m if m.starts_with("keys.") => self.keys_call(m, p),
            m if m.starts_with("theme.") => self.theme_call(m, p),
            m if m.starts_with("privacy.")
                || m == "clipboard.write"
                || m == "clipboard.latest"
                || m == "link.validate"
                || m == "token.revoke_subject" =>
            {
                self.privacy_call(m, p)
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

/// The session's directory as its process has it, resolved (SEC-F19-01). What the shell reports
/// (OSC 7) is output a program controls and is never used: a shell's own directory follows its
/// `cd`, so nothing legitimate needs it. `None` when the process's directory cannot be read.
/// This is the only directory to decide where to run, read or save anything.
pub fn verified_cwd(s: &crate::session::Session) -> Option<String> {
    let actual = std::fs::canonicalize(crate::platform::process::cwd(s.pids().0?)?).ok()?;
    Some(actual.to_string_lossy().into_owned())
}

/// The client that made the current call ("local" for in-process callers).
pub(crate) fn current_client() -> String {
    CTX.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|v| v["client"].as_str().map(String::from))
    })
    .unwrap_or_else(|| "local".into())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod cwd_tests {
    #[test]
    fn a_process_directory_is_read_from_the_system() {
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        let got = crate::platform::process::cwd(std::process::id()).expect("own cwd");
        assert_eq!(std::path::PathBuf::from(got).canonicalize().unwrap(), here);
    }
}

#[cfg(test)]
mod legacy_move_tests;

#[cfg(test)]
mod prewarm_tests {
    use super::*;

    /// Edits that start no shell never ask the shell question; the ones that can, do.
    #[test]
    fn only_session_creating_edits_ask_the_shell_question() {
        for m in [
            "pane.focus",
            "pane.zoom",
            "pane.resize",
            "tab.rename",
            "layout.columns",
        ] {
            assert!(!SESSION_CREATING.contains(&m), "{m}");
        }
        for m in ["workspace.create", "tab.create", "pane.split"] {
            assert!(SESSION_CREATING.contains(&m), "{m}");
            assert!(LAYOUT_MUTATIONS.contains(&m), "{m} is a layout edit");
        }
        assert!(LAYOUT_MUTATIONS.contains(&"pane.detach"));
    }
}

#[cfg(test)]
mod core_info_tests {
    use super::*;

    /// The cache is the uncached computation, and `core.info` serves it.
    #[test]
    fn the_cached_profiles_block_equals_the_computed_one() {
        assert_eq!(*PROFILES_VIEW, profiles_view());
        let rt = Runtime::new();
        let info = rt.call("core.info", json!({})).unwrap();
        assert_eq!(info["profiles"], profiles_view());
        assert!(info["profiles"].as_array().is_some_and(|p| !p.is_empty()));
    }
}
