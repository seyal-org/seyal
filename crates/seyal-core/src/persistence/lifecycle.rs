//! Cold restart, resume safety, stop/restart, state info and crash containment.

use crate::sync::LockExt;
use std::{
    collections::HashSet,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::state::{Fault, SessMeta};
use crate::runtime::{CallResult, Runtime, err, params};

const MAX_FAULTS: usize = 32;
/// A screen that changed this recently counts as active for `core.stop {if_idle}`.
const QUIET: Duration = Duration::from_secs(2);
pub(crate) const RESTORED_NOTE: &str = "restored; original process ended";

/// What a pane's process is, relative to the one the person last saw (#147). Derived only from
/// what Core recorded: no PID continuity and no program is ever claimed to be running again.
/// - `live`: a process this daemon started and still owns.
/// - `restored_layout`: the layout came back after a restart; the shell is new, the old process ended.
/// - `restarted_shell`: a new process started where the original ended: a fresh shell from
///   `pane.restore` (also the window's own start-up path), or a program started by `session.resume`.
/// - `agent_unavailable`: restored pane that had a program able to be resumed; it is NOT running,
///   and a resume record only offers to start it again on request.
pub(crate) fn continuity_of(origin: Option<&str>, has_resume_record: bool) -> &'static str {
    match origin {
        Some("restored") if has_resume_record => "agent_unavailable",
        Some("restored") => "restored_layout",
        Some("resumed" | "restarted" | "recovered_program") => "restarted_shell",
        _ => "live",
    }
}

/// What became of the saved layout at this start (#147), from what the loader recorded. Taken once
/// when the state is loaded: a later rollback or freeze does not rewrite what happened then.
/// - `ok`: it loaded, or there was none.
/// - `recovered_previous`: it was damaged; the last good snapshot was used, so the newest changes
///   may be missing.
/// - `started_empty`: it was damaged and there was no usable snapshot.
/// - `left_untouched`: it could not be used and stays as it is on disk (`reason`: `newer_format` or
///   `unreadable`), so this service saves no layout.
///
/// `set_aside` names the damaged file kept beside the state files (a name, never a path).
pub(crate) fn layout_outcome(s: &crate::persistence::persist::Status) -> Value {
    let reason = s
        .frozen
        .as_deref()
        .map(frozen_reason_code)
        .filter(|r| matches!(*r, "newer_format" | "unreadable"));
    let outcome = if s.recovered_from.is_some() {
        "recovered_previous"
    } else if s.quarantined.is_some() {
        "started_empty"
    } else if reason.is_some() {
        "left_untouched"
    } else {
        "ok"
    };
    let set_aside = s
        .quarantined
        .as_deref()
        .and_then(std::path::Path::file_name)
        .map(|n| n.to_string_lossy().into_owned());
    json!({"outcome": outcome, "reason": reason, "set_aside": set_aside})
}

impl Runtime {
    /// Saved panes whose shell could not be started, by [`Runtime::cold_restore`] or by
    /// `pane.restore`, and that still have none. A pane given a shell since, or closed, is no
    /// longer one.
    fn panes_without_shell(&self) -> HashSet<String> {
        let failed = self.st.restore_failed.locked().clone();
        if failed.is_empty() {
            return failed;
        }
        let sessions = self.sessions.locked();
        self.model
            .locked()
            .panes
            .iter()
            .map(|p| &p.session)
            .filter(|s| failed.contains(*s) && !sessions.contains_key(*s))
            .cloned()
            .collect()
    }

    /// Restored sessions whose program that ended with the restart can still be resumed, for
    /// [`continuity_of`]: one of the records the pane came back with is still there, unexpired,
    /// and the person has not typed in it yet. A record reported after the restore belongs to a
    /// program running there now, so it never makes the pane `agent_unavailable`.
    pub(crate) fn sessions_with_resume_record(&self) -> std::collections::HashSet<String> {
        let restored: Vec<(String, Vec<String>)> = self
            .st
            .restored_untouched
            .locked()
            .iter()
            .map(|(s, ids)| (s.clone(), ids.clone()))
            .collect();
        if restored.is_empty() {
            return Default::default();
        }
        let now = crate::platform::now_ms();
        let d = self.more.core.d.locked();
        let live: std::collections::HashSet<&str> = d
            .restore
            .records
            .iter()
            .filter(|r| r.expires_ms > now)
            .map(|r| r.id.as_str())
            .collect();
        restored
            .into_iter()
            .filter(|(_, ids)| ids.iter().any(|id| live.contains(id.as_str())))
            .map(|(s, _)| s)
            .collect()
    }

    /// `restore.summary`: counts for the one-time "what came back" card. Read only.
    pub(crate) fn restore_summary(&self) -> Value {
        let with_record = self.sessions_with_resume_record();
        let failed_panes = self.panes_without_shell().len();
        let running: HashSet<String> = self.sessions.locked().keys().cloned().collect();
        let setting = self
            .settings
            .locked()
            .get("core.restore")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let model = self.model.locked();
        let meta = self.st.meta.locked();
        let tabs: usize = model.workspaces.iter().map(|w| w.tabs.len()).sum();
        let mut counts = std::collections::BTreeMap::<&str, u64>::new();
        for p in &model.panes {
            // No session at all (its shell failed, or `core.restore` is off and no window has
            // started one yet): never counted as live or as a fresh shell.
            if !running.contains(&p.session) {
                continue;
            }
            let origin = meta.get(&p.session).and_then(|m| m.origin);
            let c = continuity_of(origin, with_record.contains(&p.session));
            *counts.entry(c).or_default() += 1;
        }
        let n = |k: &str| counts.get(k).copied().unwrap_or(0);
        let recovered_programs = self.st.recovered_programs.load(Ordering::Relaxed);
        json!({
            "tabs": tabs, "panes": model.panes.len(),
            "live": n("live"), "fresh_shells": n("restored_layout"),
            "restarted_shells": n("restarted_shell"),
            "resumable_agents": n("agent_unavailable"),
            "failed_panes": failed_panes,
            "layout": self.st.layout_outcome,
            "restore_setting": setting,
            "recovered_programs": recovered_programs,
            "nothing_rerun": recovered_programs == 0,
            "note": "panes contain fresh shells or new instances of selected programs",
        })
    }
}

/// Runs `f` at a boundary. A panic is recorded (see `core.health`) and swallowed so one bad
/// connection, hook or thread cannot take the daemon or other sessions down.
pub fn contain<T>(rt: &Runtime, place: &str, f: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".into());
            // The panic may have left locks poisoned: make them usable so one failed operation
            // does not turn every later one into a panic. What it half-did is reported, not undone.
            let repaired = rt.repair_poisoned_locks();
            // A panic message may carry whatever the failing code was holding: never a secret.
            let message = rt.redact_text(&message);
            let mut q = rt.st.faults.lock().unwrap_or_else(|e| e.into_inner());
            if q.len() >= MAX_FAULTS {
                q.pop_front();
            }
            q.push_back(Fault {
                at: crate::security::token::now(),
                place: place.into(),
                message,
                repaired,
            });
            None
        }
    }
}

use crate::store_schema::frozen_reason_code;

impl Runtime {
    /// Raises `store.frozen_change_dropped` once for each frozen store that has dropped a change:
    /// the store keeps the change in memory, and a restart loses it. Called on the save-retry timer
    /// and at shutdown, so the event follows the first dropped change by a few seconds at most.
    pub(crate) fn report_dropped_changes(&self) {
        let mut told: Vec<(&str, String)> = vec![];
        let layout = self.st.persist.locked().take_drop_report();
        told.extend(layout.map(|w| ("layout", w)));
        let settings = self.settings.locked().store.take_drop_report();
        told.extend(settings.map(|w| ("settings", w)));
        let work = self
            .packs
            .review()
            .opened()
            .and_then(|w| w.store.locked().store.take_drop_report());
        told.extend(work.map(|w| ("work", w)));
        let tokens = self.st.tokens.locked().store.take_drop_report();
        told.extend(tokens.map(|w| ("tokens", w)));
        told.extend(
            self.more
                .take_drop_reports()
                .into_iter()
                .map(|w| ("more", w)),
        );
        // Stores a pack owns (saved hosts) report through the pack, before the keys.
        told.extend(self.packs.take_dropped_changes(self));
        let keys = self.st.keys.locked().take_drop_report();
        told.extend(keys.map(|w| ("keys", w)));
        let privacy = self.st.redact_store.locked().take_drop_report();
        told.extend(privacy.map(|w| ("privacy", w)));
        for (store, why) in told {
            self.emit(
                "store.frozen_change_dropped",
                json!({"store": store, "reason": frozen_reason_code(&why)}),
            );
        }
    }

    /// Names of `*.corrupt-*` files (set aside by recovery) next to the state files.
    fn quarantined_files(&self) -> Vec<String> {
        let Some(base) = &self.st.dir else {
            return vec![];
        };
        let mut out = vec![];
        for d in [
            base.clone(),
            base.join("ext"),
            base.join("work"),
            base.join("more"),
            base.join("jobs"),
        ] {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.contains(".corrupt-") || n.ends_with(".corrupt") {
                    out.push(n);
                }
            }
        }
        out.sort();
        out
    }

    /// The file `core.stop {restore:false}` leaves for the next start only.
    fn skip_restore_mark(&self) -> Option<std::path::PathBuf> {
        Some(
            self.state_file
                .as_ref()?
                .parent()?
                .join(crate::roots::SKIP_RESTORE),
        )
    }

    /// Called with the layout write lock held. Stage the layout beside its original path so
    /// failure to remove either file leaves the previous layout and recovery choices together.
    fn discard_saved_layout(&self) -> std::io::Result<()> {
        use std::{fs, io::ErrorKind, os::unix::fs::DirBuilderExt};

        let Some(layout) = &self.state_file else {
            return self.delete_saved_program_recovery();
        };
        match fs::symlink_metadata(layout) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    "the saved layout is not a regular file",
                ));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return self.delete_saved_program_recovery();
            }
            Err(error) => return Err(error),
        }

        let staging = layout.with_extension("discard-staged");
        fs::DirBuilder::new().mode(0o700).create(&staging)?;
        let staged = staging.join("layout");
        if let Err(error) = fs::rename(layout, &staged) {
            let _ = fs::remove_dir(staging);
            return Err(error);
        }
        if let Err(error) = self.delete_saved_program_recovery() {
            // Recreate the original name without clobbering a file installed out of band.
            if let Err(rollback) = fs::hard_link(&staged, layout) {
                self.st.persist.locked().frozen = Some("discard rollback failed".into());
                return Err(std::io::Error::new(
                    rollback.kind(),
                    "could not restore the saved layout; its staged copy was retained",
                ));
            }
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_dir(staging);
            return Err(error);
        }
        // Both original names are gone. A cleanup failure leaves a private backup in place.
        if let Err(error) = fs::remove_file(&staged).and_then(|()| fs::remove_dir(staging)) {
            eprintln!(
                "could not clean up discarded layout staging ({:?})",
                error.kind()
            );
        }
        Ok(())
    }

    /// Restore missing panes after a daemon restart. An authorized recovery choice starts a new
    /// program. Other panes get fresh login shells under their saved session IDs.
    pub fn cold_restore(self: &Arc<Self>) -> Value {
        // Messages that waited for agents come back as unsent (read once per start).
        self.load_waiting();
        // Used up by this start whatever the setting says.
        let mut skip_once = false;
        if let Some(mark) = self.skip_restore_mark() {
            match std::fs::remove_file(mark) {
                Ok(()) => skip_once = true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return json!({
                        "restored": [],
                        "skipped": "could not clear the next-start no-restore marker",
                        "cleanup_error": format!("{:?}", error.kind()),
                    });
                }
            }
        }
        let on = self
            .settings
            .locked()
            .get("core.restore")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        if on == "off" {
            return json!({"restored": [], "skipped": "core.restore is off"});
        }
        if skip_once {
            return json!({"restored": [], "skipped": "the last stop asked for no restore"});
        }
        let want: Vec<_> = {
            let live = self.sessions.locked();
            self.model
                .locked()
                .panes
                .iter()
                .filter(|p| !live.contains_key(&p.session))
                .map(|p| {
                    (
                        p.id.clone(),
                        p.session.clone(),
                        p.cwd.clone(),
                        p.saved_host.is_none() && p.environment.is_none(),
                    )
                })
                .collect()
        };
        let mut recovery = match super::auto_restore::Recovery::load(self) {
            Ok(recovery) => Some(recovery),
            Err(message) => {
                if self.st.dir.is_some() {
                    self.st
                        .note_side_write("program-recovery", &Err(std::io::Error::other(message)));
                }
                None
            }
        };
        let (mut done, mut failed) = (vec![], vec![]);
        for (pane, session, cwd, local) in want {
            let mut recovery_error = None;
            if let Some(recovery) = &mut recovery {
                match recovery.begin(self, &pane, &session, local) {
                    Ok(Some(launch)) => {
                        let started = self.spawn_session_for_with_meta(
                            &session,
                            &launch.argv,
                            None,
                            None,
                            Some(&launch.cwd),
                            &launch.env,
                            crate::pane_env::PaneRef::Resume,
                            SessMeta {
                                origin: Some("recovered_program"),
                                ..Default::default()
                            },
                        );
                        if started.is_ok() {
                            if let Err(message) = recovery.finish(&session) {
                                self.st.note_side_write(
                                    "program-recovery",
                                    &Err(std::io::Error::other(message)),
                                );
                            }
                            self.st.recovered_programs.fetch_add(1, Ordering::Relaxed);
                            if let Some(model) =
                                self.model.locked().panes.iter_mut().find(|p| p.id == pane)
                            {
                                model.note = None;
                            }
                            self.emit(
                                "session.recovered_program",
                                json!({"session":session,"pane":pane}),
                            );
                            done.push(session);
                            continue;
                        }
                        recovery_error = Some("the selected program could not start");
                    }
                    Ok(None) => {}
                    Err(message) => recovery_error = Some(message),
                }
            }
            // The new shell starts where the old one was, when that directory still exists.
            let cwd = cwd
                .map(std::path::PathBuf::from)
                .filter(|d| d.is_absolute() && d.is_dir());
            match self.spawn_session_for_with_meta(
                &session,
                &[],
                None,
                None,
                cwd.as_deref(),
                &[],
                crate::pane_env::PaneRef::Existing(&pane),
                SessMeta {
                    origin: Some("restored"),
                    note: Some(RESTORED_NOTE.into()),
                    recovery_error,
                    ..Default::default()
                },
            ) {
                Ok(()) => {
                    if let Some(p) = self.model.locked().panes.iter_mut().find(|p| p.id == pane) {
                        p.note = Some(RESTORED_NOTE.into());
                    }
                    self.emit(
                        "session.restored",
                        json!({"session": session, "pane": pane, "note": RESTORED_NOTE}),
                    );
                    crate::persistence::restore::on_restored(self, &session);
                    done.push(session);
                }
                Err(e) => failed.push(json!({"session": session, "error": e.message})),
            }
        }
        // Replaced, not added to: every pane without a session was just tried again, so this list
        // is the whole answer.
        *self.st.restore_failed.locked() = failed
            .iter()
            .filter_map(|f| f["session"].as_str().map(String::from))
            .collect();
        self.save_layout();
        json!({"restored": done, "failed": failed, "note": RESTORED_NOTE})
    }

    /// Marks this runtime as standalone: no daemon, nothing outlives the process.
    pub fn set_standalone(&self) {
        self.st.standalone.store(true, Ordering::SeqCst);
    }

    pub fn restart_requested(&self) -> bool {
        self.st.restart.load(Ordering::SeqCst)
    }

    fn busy_reasons(&self) -> Vec<String> {
        let mut why = vec![];
        // Packs report what they run; a job is the only live object of a kind named `job`.
        let running = self
            .packs
            .live_objects()
            .iter()
            .filter(|o| o["kind"] == "job")
            .filter_map(|o| o["id"].as_str().map(String::from))
            .collect::<Vec<_>>();
        if !running.is_empty() {
            why.push(format!("jobs running: {}", running.join(",")));
        }
        for (id, s) in self.sessions.locked().iter() {
            if !s.snapshot().exited && s.quiet_for().is_some_and(|q| q < QUIET) {
                why.push(format!("session {id} is active"));
            }
        }
        why
    }

    pub(crate) fn lifecycle_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "core.stop" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct A {
                    #[serde(default)]
                    if_idle: bool,
                    #[serde(default)]
                    discard: bool,
                    confirm: Option<String>,
                    restore: Option<bool>,
                    #[serde(default)]
                    restart: bool,
                }
                let a: A = params(p)?;
                if a.discard && a.confirm.as_deref() != Some("discard") {
                    return Err(err(
                        "confirm_required",
                        "discard deletes the saved layout; repeat with confirm:\"discard\"",
                    ));
                }
                if a.discard && a.restart {
                    return Err(err(
                        "invalid_params",
                        "discard and restart cannot be combined",
                    ));
                }
                if a.discard {
                    self.refuse_layout_if_handed_off()?;
                }
                let hook = self.sx.shutdown.locked();
                if hook.is_none() {
                    return Err(err(
                        "unsupported",
                        "not running under seyald; nothing to stop",
                    ));
                }
                if a.if_idle {
                    let why = self.busy_reasons();
                    if !why.is_empty() {
                        return Err(err("busy", format!("not idle: {}", why.join("; "))));
                    }
                }
                if a.discard {
                    // Keep the layout write lock through deletion and freeze: a waiting save
                    // sees the freeze before it can recreate the file.
                    let _writes = self.save_written.locked();
                    self.refuse_layout_if_handed_off()?;
                    self.discard_saved_layout().map_err(|error| {
                        err("io", format!("could not discard the saved layout: {error}"))
                    })?;
                    self.st.persist.locked().frozen = Some("discarded".into());
                } else {
                    self.save_layout();
                    // A discarded layout cannot restore, and does not need a second write
                    // that could fail after the discard has already taken effect.
                    if a.restore == Some(false)
                        && let Some(mark) = self.skip_restore_mark()
                    {
                        crate::private::write_durable(&mark, b"1").map_err(|error| {
                            err(
                                "io",
                                format!(
                                    "could not note to skip the next restore ({:?})",
                                    error.kind()
                                ),
                            )
                        })?;
                    }
                }
                crate::persistence::restore::save_all(self);
                // Nobody will be here to answer: a request still waiting is denied now, so the
                // agent behind it hears "stopped" instead of waiting for a service that is gone.
                let withdrawn = self.withdraw_pending_requests("stopped");
                self.st.restart.store(a.restart, Ordering::SeqCst);
                if let Some(h) = hook.as_ref() {
                    h();
                }
                Ok(
                    json!({"stopping": true, "restart": a.restart, "discarded": a.discard,
                    "requests_withdrawn": withdrawn,
                    "restore_next_start": a.restore != Some(false) && !a.discard}),
                )
            }
            "core.health" => {
                let mut faults: Vec<Value> = self
                    .st
                    .faults
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .map(|f| json!({"at": f.at, "where": f.place, "message": f.message, "repaired_locks": f.repaired}))
                    .collect();
                // A session whose engine thread panicked ended on its own: say so (SYS-05).
                for (id, s) in self.sessions.locked().iter() {
                    if let Some(message) = s.engine_fault() {
                        faults.push(json!({"at": crate::security::token::now(), "where": format!("session {id} engine"), "message": self.redact_text(&message), "repaired_locks": []}));
                    }
                }
                let mut packs = self.packs.store_status(self);
                let work = packs.take("work");
                let mut poisoned: Vec<&str> = [
                    ("sessions", self.sessions.is_poisoned()),
                    ("tokens", self.st.tokens.is_poisoned()),
                    ("model", self.model.is_poisoned()),
                    ("settings", self.settings.is_poisoned()),
                ]
                .into_iter()
                // The work store (the Review pack's) sits before `more`, as it did.
                .chain(work.poisoned.iter().map(|n| (*n, true)))
                .chain([("more", self.more.poisoned())])
                // The stores packs own sit between `more` and `keys`, as they did.
                .chain(packs.poisoned.iter().map(|n| (*n, true)))
                .chain([
                    ("ext", self.ext.inner.is_poisoned()),
                    ("keys", self.st.keys.is_poisoned()),
                    ("plugins", self.px_pack().poisoned()),
                    ("requests", self.requests.is_poisoned()),
                    ("agents", self.agents.is_poisoned()),
                ])
                .filter(|(_, p)| *p)
                .map(|(n, _)| n)
                .collect();
                // Packs report their own poisoned locks (Automation: the job table).
                poisoned.extend(self.packs.locks(false));
                // A frozen store (rolled back, discarded, deleted, or newer than this build) never
                // writes to disk again until a restart: its later changes live in memory only.
                // A store whose lock a panic poisoned is frozen too (see `runtime::POISONED`).
                let or_poisoned = |poisoned: bool, why: Option<String>| {
                    why.or_else(|| poisoned.then(|| crate::runtime::POISONED.to_string()))
                };
                let layout_frozen = self.st.persist.locked().frozen.clone();
                let settings_frozen = self.settings.locked().store.frozen.clone();
                let tokens_frozen = self.tokens().store.frozen.clone();
                let keys_frozen = self.st.keys.locked().frozen.clone();
                let privacy_frozen = self.st.redact_store.locked().frozen.clone();
                let frozen: Vec<Value> = [
                    (
                        "layout",
                        or_poisoned(self.model.is_poisoned(), layout_frozen),
                    ),
                    ("settings", settings_frozen),
                    ("tokens", tokens_frozen),
                ]
                .into_iter()
                .chain(work.frozen.iter().map(|(n, why)| (*n, Some(why.clone()))))
                .chain(packs.frozen.iter().map(|(n, why)| (*n, Some(why.clone()))))
                .chain([
                    ("keys", or_poisoned(self.st.keys.is_poisoned(), keys_frozen)),
                    (
                        "privacy",
                        or_poisoned(self.st.redact_store.is_poisoned(), privacy_frozen),
                    ),
                ])
                .filter_map(|(store, why)| {
                    why.map(|why| json!({"store": store, "reason": frozen_reason_code(&why)}))
                })
                // One entry per frozen `more/` file: a damaged file freezes that file only.
                .chain(self.more.frozen_files().into_iter().map(|(file, why)| {
                    json!({"store": "more", "file": file, "reason": frozen_reason_code(&why)})
                }))
                .collect();
                // A save that failed: memory holds state the disk does not (it is retried by the
                // next change). The reason is an error kind (StorageFull, PermissionDenied ...).
                let layout_error = self.st.persist.locked().write_error.clone();
                let settings_error = self.settings.locked().store.write_error.clone();
                let tokens_error = self.tokens().store.write_error.clone();
                let failing: Vec<Value> = [
                    ("layout", layout_error),
                    ("settings", settings_error),
                    ("tokens", tokens_error),
                ]
                .into_iter()
                .chain(work.failing.iter().map(|(n, e)| (*n, Some(e.clone()))))
                .filter_map(|(store, e)| e.map(|e| json!({"store": store, "error": e})))
                .chain(
                    self.more
                        .write_errors()
                        .into_iter()
                        .map(|e| json!({"store": "more", "error": e})),
                )
                .collect();
                // The smaller files: hosts, keys, the capture index, job logs (error kind only).
                let mut failing = failing;
                failing.extend(
                    packs
                        .failing
                        .iter()
                        .map(|(store, e)| json!({"store": store, "error": e})),
                );
                let keys_err = self.st.keys.locked().write_error.clone();
                failing.extend(keys_err.map(|e| json!({"store": "keys", "error": e})));
                let privacy_err = self.st.redact_store.locked().write_error.clone();
                failing.extend(privacy_err.map(|e| json!({"store": "privacy", "error": e})));
                for (name, e) in self.st.side_writes.locked().iter() {
                    failing.push(json!({"store": name, "error": e}));
                }
                failing.extend(self.packs.write_failures());
                // Files set aside as unusable (kept whole, never deleted by Seyal): names only, in the
                // state directory and the stores' subdirectories. Nothing bounds how many pile up;
                // see docs/recovery.md.
                let aside = self.quarantined_files();
                // Panic text and store errors can hold another session's or repository's text, so
                // a caller that is not the person gets counts and places only (HND-01).
                let (mut faults, mut failing) = (faults, failing);
                if !crate::access::acts_for_person(&crate::access::current()) {
                    for f in faults.iter_mut() {
                        if let Some(o) = f.as_object_mut() {
                            o.remove("message");
                        }
                    }
                    for f in failing.iter_mut() {
                        if let Some(o) = f.as_object_mut() {
                            o.remove("error");
                        }
                    }
                }
                let descriptors = {
                    let (limit, open) = crate::platform::sys::open_files();
                    json!({"limit": limit, "open": open, "headroom": open.map(|n| limit.saturating_sub(n as u64))})
                };
                let privacy_note = self
                    .st
                    .redact_unloaded
                    .load(std::sync::atomic::Ordering::SeqCst)
                    .then_some(
                        "privacy.json could not be used: your own redaction patterns are inactive (built-in masking of credential shapes still runs)",
                    );
                let failed_panes = self.panes_without_shell().len();
                let degraded = failed_panes > 0
                    || !faults.is_empty()
                    || !poisoned.is_empty()
                    || !frozen.is_empty()
                    || !failing.is_empty()
                    || !aside.is_empty();
                Ok(
                    json!({"status": if degraded {"degraded"} else {"ok"}, "faults": faults,
                    "poisoned_locks": poisoned, "frozen_stores": frozen, "write_failures": failing, "quarantined": aside.iter().take(64).collect::<Vec<_>>(), "quarantined_total": aside.len(),
                    "restore_failed_panes": failed_panes,
                    "service_interruption": self.st.service_interruption.load(std::sync::atomic::Ordering::Relaxed).then_some(&self.st.boot),
                    "action": if !poisoned.is_empty() { json!("restart the daemon: core.stop {restart:true}") }
                        else if faults.iter().any(|f| f["repaired_locks"].as_array().is_some_and(|a| !a.is_empty())) {
                            json!("locks were repaired after a panic; what the failed operation half-did is not undone, so restart when convenient: core.stop {restart:true}")
                        } else { Value::Null },
                    "state_lock": self.state_lock_status(),
                    "privacy_note": privacy_note,
                    "uptime_secs": self.sx.started.elapsed().as_secs(),
                    "limits": crate::limits::global().snapshot(),
                    "bulk_transfers": crate::bulk::open_count(self),
                    "descriptors": descriptors,
                    "sessions": self.sessions.locked().len()}),
                )
            }
            "restore.summary" => Ok(self.restore_summary()),
            "state.info" => {
                let s = self.st.persist.locked().clone();
                let settings_store = self.settings.locked().store.clone();
                let tokens_store = self.tokens().store.clone();
                let work_store = self.work().locked().store.clone();
                let more_store = self.more.status_json();
                let keys_store = {
                    let k = self.st.keys.locked();
                    crate::store_schema::StoreStatus {
                        frozen: k.frozen.clone(),
                        write_error: k.write_error.clone(),
                        ..k.loaded.clone()
                    }
                };
                let privacy_store = self.st.redact_store.locked().clone();
                Ok(
                    json!({"schema": crate::persistence::persist::SCHEMA, "found": s.found,
                    "migrated_from": s.migrated_from, "backup": s.backup,
                    "frozen": s.frozen, "quarantined": s.quarantined, "recovered_from": s.recovered_from,
                    "layout_revision": self.layout_revision(), "file": self.state_file,
                    "stores": {"settings": settings_store,
                        "tokens": tokens_store,
                        "work": work_store,
                        "more": more_store,
                        "keys": keys_store,
                        "privacy": privacy_store}}),
                )
            }
            "state.rollback" if p["store"].as_str().is_some_and(|s| s != "layout") => {
                if p["store"].as_str() == Some("tokens") {
                    return Err(err(
                        "unsupported",
                        "token grants cannot be rolled back in place: schema 3 is fenced from older writers. For a cold downgrade, keep this tokens.json unchanged, start the older build with a separate state copy, and reissue grants there; do not restore the schema 0 backup over this file.",
                    ));
                }
                let dir = self
                    .st
                    .dir
                    .clone()
                    .ok_or_else(|| err("unsupported", "no state directory"))?;
                // Each store is frozen *before* its file is put back, and the store's own write
                // lock is held across both, so no save can land between them or after them (a
                // save checks `frozen` under that same lock). A failed restore unfreezes.
                const FROZEN: &str = "rolled back";
                let bak = match p["store"].as_str().unwrap_or("") {
                    "settings" => {
                        let _writes = self.settings_w.hold();
                        let mut g = self.settings.locked();
                        let prev = g.store.frozen.replace(FROZEN.into());
                        crate::store_schema::rollback(&dir.join("settings.json"))
                            .inspect_err(|_| g.store.frozen = prev)
                    }
                    "tokens" => {
                        let mut g = self.st.tokens.locked();
                        let prev = g.store.frozen.replace(FROZEN.into());
                        crate::store_schema::rollback(&dir.join("ext").join("tokens.json"))
                            .inspect_err(|_| g.store.frozen = prev)
                    }
                    "more" => {
                        // The files are the successor's: nothing is put back over them.
                        self.more.refuse_if_handed_off()?;
                        self.more.rollback()
                    }
                    // An older build reads the envelope as an empty list and its next save would
                    // replace the file: put the bare list back and stop saving until restart.
                    "keys" => {
                        let mut g = self.st.keys.locked();
                        let prev = g.frozen.replace(FROZEN.into());
                        crate::store_schema::rollback(&dir.join("keybindings.json"))
                            .inspect_err(|_| g.frozen = prev)
                    }
                    "privacy" => {
                        let mut g = self.st.redact_store.locked();
                        let prev = g.frozen.replace(FROZEN.into());
                        crate::store_schema::rollback(&dir.join("privacy.json"))
                            .inspect_err(|_| g.frozen = prev)
                    }
                    // A pack's store (the Review pack's `work`).
                    other => match self.packs.rollback(self, other, &dir) {
                        Some(r) => r,
                        None => {
                            return Err(err(
                                "invalid_params",
                                format!(
                                    "unknown store {other}; layout, settings, tokens, work, more, keys or privacy"
                                ),
                            ));
                        }
                    },
                }
                .map_err(|e| err("not_found", e))?;
                Ok(json!({"store": p["store"], "restored_from": bak, "restart_required": true}))
            }
            "state.rollback" => {
                let Some(f) = &self.state_file else {
                    return Err(err("unsupported", "no state file"));
                };
                // Frozen first, under the layout write lock (every save checks `frozen` there), so
                // no snapshot can overwrite the restored file; a failed restore unfreezes.
                let _writes = self.save_written.locked();
                let prev = self
                    .st
                    .persist
                    .locked()
                    .frozen
                    .replace("rolled back; restart with the older build".into());
                let bak = crate::persistence::persist::rollback(f)
                    .inspect_err(|_| self.st.persist.locked().frozen = prev)
                    .map_err(|e| err("not_found", e))?;
                Ok(json!({"restored_from": bak, "restart_required": true}))
            }
            "session.resume" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct A {
                    session: String,
                    argv: Vec<String>,
                }
                let a: A = params(p)?;
                if a.argv.first().is_none_or(|c| c.is_empty())
                    || a.argv.iter().any(|x| x.contains('\0'))
                {
                    return Err(err(
                        "ambiguous",
                        "resume needs an explicit argv from the caller; commands are never taken from terminal output",
                    ));
                }
                let (incumbent, restored) = {
                    let sessions = self.sessions.locked();
                    let incumbent = sessions.get(&a.session).cloned();
                    let meta = self.st.meta.locked();
                    let restored = meta
                        .get(&a.session)
                        .is_some_and(|m| m.origin == Some("restored"));
                    (incumbent, restored)
                };
                if !restored {
                    return Err(err(
                        "not_resumable",
                        format!(
                            "{} is not a restored session; only restored sessions can be resumed",
                            a.session
                        ),
                    ));
                }
                let incumbent = incumbent
                    .ok_or_else(|| err("not_found", format!("no session {}", a.session)))?;
                let note = format!("resumed by request: {}", a.argv[0]);
                self.spawn_session_for_with_meta_checked(
                    &a.session,
                    &a.argv,
                    None,
                    None,
                    None,
                    &[],
                    crate::pane_env::PaneRef::Resume,
                    SessMeta {
                        origin: Some("resumed"),
                        note: Some(note.clone()),
                        ..Default::default()
                    },
                    Some(&incumbent),
                )?;
                // The person chose to start the program: the record it was started from now
                // describes what runs there, so typing in it must not drop that record.
                self.st.restored_untouched.locked().remove(&a.session);
                for pane in self.model.locked().panes.iter_mut() {
                    if pane.session == a.session {
                        pane.note = Some(note.clone());
                    }
                }
                self.save_layout();
                self.emit(
                    "session.resumed",
                    json!({"session": a.session, "argv": a.argv, "requested": true}),
                );
                Ok(json!({"session": a.session, "origin": "resumed", "requested": true}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::contain;
    use crate::runtime::Runtime;
    use crate::sync::LockExt;
    use serde_json::json;

    /// The job table the Automation pack owns.
    fn jobs_lock(rt: &Runtime) -> &std::sync::Mutex<crate::jobs::Jobs> {
        rt.packs
            .state::<crate::packs::automation::AutomationPack>("automation")
            .and_then(|p| p.jobs_for_test())
            .unwrap()
    }

    /// A thread that panics while holding a core lock poisons it. Before repair, every later call
    /// that needs the lock would panic too; now the boundary clears the poison and says so. (The
    /// locks of persisted stores are not cleared: they stay frozen, see `f19_state_tests`.)
    #[test]
    fn a_panic_holding_core_locks_is_repaired_and_the_daemon_keeps_serving() {
        let rt = Runtime::new();
        let s = rt
            .call(
                "session.create",
                json!({"argv":["/bin/sh","-c","sleep 20"]}),
            )
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
        let r2 = rt.clone();
        // The job table lives in the Automation pack; start it so there is a lock to poison.
        rt.call("job.list", json!({})).unwrap();
        let out = std::thread::spawn(move || {
            contain(&r2, "an action holding locks", || {
                let _a = r2.sessions.lock().unwrap();
                let _b = r2.agents.lock().unwrap();
                let _c = jobs_lock(&r2).lock().unwrap();
                let _d = r2.st.meta.lock().unwrap();
                panic!("died holding four locks");
            })
        })
        .join()
        .unwrap();
        assert!(out.is_none());
        assert!(
            !rt.sessions.is_poisoned()
                && !rt.agents.is_poisoned()
                && !jobs_lock(&rt).is_poisoned()
                && !rt.st.meta.is_poisoned()
        );
        // Everything that needs those locks still answers, including the untouched session.
        assert!(rt.call("work.list", json!({})).unwrap().is_array());
        assert!(rt.call("job.list", json!({})).unwrap().is_array());
        assert_eq!(rt.call("session.list", json!({})).unwrap()[0]["session"], s);
        assert!(rt.call("session.read", json!({"session": s})).is_ok());
        let h = rt.call("core.health", json!({})).unwrap();
        assert_eq!(h["status"], "degraded", "a fault is still reported");
        let repaired = h["faults"][0]["repaired_locks"].as_array().unwrap();
        for name in ["sessions", "agents", "jobs", "meta"] {
            assert!(repaired.iter().any(|x| x == name), "{name}: {h}");
        }
        assert_eq!(h["poisoned_locks"], json!([]));
        assert!(
            h["action"]
                .as_str()
                .unwrap()
                .contains("restart when convenient")
        );
    }

    /// A rollback holds the store's write lock across freezing and restoring: with the lock held
    /// elsewhere (a save in progress) it waits, and it finishes when the lock is released. A
    /// failed rollback (no backup) leaves the store unfrozen.
    #[test]
    fn rollback_waits_for_the_write_lock_and_a_failed_one_unfreezes() {
        use std::time::{Duration, Instant};
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = crate::test_support::remove_own(&self.0);
            }
        }
        let dir =
            TempDir(crate::test_support::root().join(format!("sy-f07-rb-{}", std::process::id())));
        let _ = crate::test_support::remove_own(&dir.0);
        std::fs::create_dir_all(&dir.0).unwrap();
        let rt = Runtime::with_state(Some(dir.0.join("layout.json")));
        for (store, hold) in [("layout", 0), ("more", 1)] {
            let guard = if hold == 0 {
                rt.save_written.lock().unwrap_or_else(|e| e.into_inner())
            } else {
                rt.more.save_written_for_test()
            };
            let r2 = rt.clone();
            let h = std::thread::spawn(move || r2.call("state.rollback", json!({"store": store})));
            let end = Instant::now() + Duration::from_millis(300);
            while Instant::now() < end {
                assert!(
                    !h.is_finished(),
                    "{store}: rollback did not wait for the write lock"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(guard);
            // No backup exists: the rollback fails, and the store is not left frozen.
            assert_eq!(h.join().unwrap().unwrap_err().code, "not_found", "{store}");
        }
        assert!(rt.st.persist.locked().frozen.is_none());
        assert!(rt.more.core.store.locked().frozen.is_none());
    }

    /// `core.stop {discard}` and `privacy.delete {layout}` freeze the layout store and remove its
    /// file under the layout write lock: with that lock held elsewhere (a snapshot waiting to be
    /// written) they wait, so that snapshot cannot recreate what was just removed. With the old
    /// order (remove, then freeze, no lock) neither call waits and this test fails.
    #[test]
    fn discard_and_delete_layout_wait_for_the_write_lock_and_leave_no_file() {
        use std::time::{Duration, Instant};
        for (method, params) in [
            ("core.stop", json!({"discard": true, "confirm": "discard"})),
            (
                "privacy.delete",
                json!({"what": ["layout"], "confirm": "delete"}),
            ),
        ] {
            let dir = crate::test_support::root()
                .join(format!("sy-f07-dd-{}-{method}", std::process::id()));
            let _ = crate::test_support::remove_own(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            struct Cleanup(std::path::PathBuf);
            impl Drop for Cleanup {
                fn drop(&mut self) {
                    let _ = crate::test_support::remove_own(&self.0);
                }
            }
            let _cleanup = Cleanup(dir.clone());
            let layout = dir.join("layout.json");
            let rt = Runtime::with_state(Some(layout.clone()));
            rt.set_shutdown_hook(|| {}); // `core.stop` needs a daemon's hook; this one does nothing
            rt.save_layout();
            assert!(layout.exists(), "{method}: a layout is on disk to discard");
            let guard = rt.save_written.lock().unwrap_or_else(|e| e.into_inner());
            let r2 = rt.clone();
            let p2 = params.clone();
            let h = std::thread::spawn(move || r2.call(method, p2));
            let end = Instant::now() + Duration::from_millis(300);
            while Instant::now() < end {
                if h.is_finished() {
                    panic!(
                        "{method} did not wait for the layout write lock: {:?}",
                        h.join().unwrap()
                    );
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // A snapshot waiting for the same lock goes next; it must not bring the file back.
            let r3 = rt.clone();
            let saver = std::thread::spawn(move || r3.save_layout());
            drop(guard);
            h.join().unwrap().unwrap();
            saver.join().unwrap();
            assert!(!layout.exists(), "{method}: the layout file was recreated");
            assert!(rt.st.persist.locked().frozen.is_some());
        }
    }

    #[test]
    fn failed_discard_keeps_the_layout_and_recovery_choices() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let dir = crate::test_support::unique_dir("discard-rollback");
        let layout = dir.join("layout.json");
        let recovery = dir.join("more/program-recovery.json");
        let rt = Runtime::with_state(Some(layout.clone()));
        let stopped = Arc::new(AtomicBool::new(false));
        let called = stopped.clone();
        rt.set_shutdown_hook(move || called.store(true, Ordering::SeqCst));
        rt.save_layout();
        let original = std::fs::read(&layout).unwrap();
        let discard = || rt.call("core.stop", json!({"discard": true, "confirm": "discard"}));

        std::fs::create_dir_all(recovery.parent().unwrap()).unwrap();
        std::fs::write(&recovery, b"original choices").unwrap();
        std::fs::remove_file(&layout).unwrap();
        std::fs::create_dir(&layout).unwrap();
        assert_eq!(discard().unwrap_err().code, "io");
        assert_eq!(std::fs::read(&recovery).unwrap(), b"original choices");

        std::fs::remove_dir(&layout).unwrap();
        std::fs::write(&layout, &original).unwrap();
        std::fs::remove_file(&recovery).unwrap();
        std::fs::create_dir(&recovery).unwrap();
        assert_eq!(discard().unwrap_err().code, "io");
        assert_eq!(std::fs::read(&layout).unwrap(), original);
        assert!(recovery.is_dir());
        assert!(!layout.with_extension("discard-staged").exists());
        assert!(rt.st.persist.locked().frozen.is_none());
        assert!(!stopped.load(Ordering::SeqCst));
    }

    #[test]
    fn the_handoff_predecessor_cannot_remove_saved_recovery_choices() {
        let dir = crate::test_support::unique_dir("program-recovery-handoff");
        let layout = dir.join("layout.json");
        let rt = Runtime::with_state(Some(layout.clone()));
        rt.set_shutdown_hook(|| {});
        let pane = rt.call("pane.new", json!({})).unwrap()["pane"].clone();
        rt.call(
            "resume.recovery",
            json!({"pane":pane,"argv":["/bin/sh"],"cwd":dir,"confirm":true}),
        )
        .unwrap();
        let store = dir.join("more/program-recovery.json");
        assert!(store.is_file());
        rt.st.persist.locked().frozen = Some("layout already frozen".into());
        rt.release_state_lock();
        for (method, params) in [
            ("core.stop", json!({"discard":true,"confirm":"discard"})),
            (
                "privacy.delete",
                json!({"what":["layout"],"confirm":"delete"}),
            ),
        ] {
            assert_eq!(rt.call(method, params).unwrap_err().code, "unavailable");
            assert!(store.is_file() && layout.is_file());
        }
        rt.shutdown(std::time::Duration::from_secs(5));
    }

    fn dropped_events(rt: &Runtime) -> Vec<String> {
        rt.events_after(0, std::time::Duration::ZERO)
            .into_iter()
            .filter(|e| e.kind == "store.frozen_change_dropped")
            .map(|e| e.data["store"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// CNC-01: health shows how many descriptors are left.
    #[test]
    fn health_shows_descriptor_headroom() {
        let rt = Runtime::new();
        let h = rt.call("core.health", json!({})).unwrap();
        let d = &h["descriptors"];
        assert!(d["limit"].as_u64().unwrap() > 0, "{h}");
        assert!(d["headroom"].as_u64().unwrap() > 0, "{h}");
    }

    /// ARCH-F19-04: a frozen store makes the daemon degraded, and the first change it drops is
    /// announced once per store.
    #[test]
    fn a_frozen_store_is_degraded_and_its_first_dropped_change_is_announced_once() {
        let d = crate::test_support::unique_dir("f19-frozen-event");
        let rt = Runtime::with_state(Some(d.join("layout.json")));
        assert_eq!(rt.call("core.health", json!({})).unwrap()["status"], "ok");
        rt.settings.locked().store.frozen = Some("rolled back".into());
        rt.st.persist.locked().frozen = Some("newer than this build".into());
        let h = rt.call("core.health", json!({})).unwrap();
        assert_eq!(h["status"], "degraded", "{h}");
        assert_eq!(h["frozen_stores"].as_array().unwrap().len(), 2, "{h}");
        // Nothing dropped yet: nothing announced.
        rt.retry_failed_saves();
        assert!(dropped_events(&rt).is_empty());
        for _ in 0..3 {
            rt.call(
                "settings.set",
                json!({"key": "activity.show_args", "value": true}),
            )
            .unwrap();
            rt.call("workspace.create", json!({"name": "w"})).unwrap();
            rt.retry_failed_saves();
        }
        let mut told = dropped_events(&rt);
        told.sort();
        assert_eq!(told, ["layout", "settings"], "once per store");
        let e = rt
            .events_after(0, std::time::Duration::ZERO)
            .into_iter()
            .find(|e| e.kind == "store.frozen_change_dropped" && e.data["store"] == "settings")
            .unwrap();
        assert_eq!(e.data["reason"], "rolled_back");
    }

    /// The other stores announce their first dropped change too: work, `more`, hosts and tokens
    /// (a revocation a frozen token store could not save).
    #[test]
    fn work_more_hosts_and_tokens_announce_their_dropped_changes() {
        let d = crate::test_support::unique_dir("f19-frozen-events-more");
        // An unreadable hosts file freezes the hosts store at start.
        std::fs::create_dir_all(d.join("ext").join("hosts.json")).unwrap();
        let rt = Runtime::with_state(Some(d.join("layout.json")));
        let (id, _) = rt
            .tokens()
            .issue("a", "device", "x", vec!["read".into()], None, 600)
            .unwrap();
        rt.work().locked().store.frozen = Some("rolled back".into());
        rt.more.core.store.locked().frozen = Some("rolled back".into());
        rt.st.tokens.locked().store.frozen = Some("rolled back".into());
        rt.call("task.create", json!({"title": "a"})).unwrap();
        rt.more.core.save();
        rt.rx().save_hosts(&rt.rx().hosts.locked());
        rt.tokens().revoke(&id);
        rt.retry_failed_saves();
        rt.retry_failed_saves();
        let mut told = dropped_events(&rt);
        told.sort();
        assert_eq!(told, ["hosts", "more", "tokens", "work"]);
    }
}
