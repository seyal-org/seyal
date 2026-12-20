//! Session lifecycle: spawn, lookup and end, with the working directory a new pane inherits.

use super::*;
use crate::sync::LockExt;

pub(crate) struct SessionLaunch<'a> {
    pub(crate) id: &'a str,
    pub(crate) argv: &'a [String],
    pub(crate) cols: Option<u16>,
    pub(crate) rows: Option<u16>,
    pub(crate) cwd: Option<&'a Path>,
    pub(crate) extra_env: &'a [(String, String)],
    pub(crate) pane: PaneRef<'a>,
}

impl Runtime {
    /// Why `action` cannot do anything right now because of what exists (not who asks): a
    /// machine-readable code and a sentence for a person. `None` when it can run. Only actions
    /// whose effect is empty by the current state are listed; every other action is left to its
    /// own validation.
    pub(crate) fn state_unavailable(
        &self,
        action: &str,
        context: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<(&'static str, &'static str)> {
        match action {
            "pane.reopen" if self.undo_closed.locked().is_empty() => {
                Some(("nothing_to_reopen", "no pane has been closed recently"))
            }
            "tab.close_others" | "pane.close_others" => {
                let model = self.model.locked();
                let want = |k: &str| context.get(k).and_then(|v| v.as_str());
                // The pane or tab the context names; the active ones when it names none.
                let pane_tab = want("pane").and_then(|p| {
                    model.workspaces.iter().find_map(|w| {
                        w.tabs
                            .iter()
                            .find(|t| {
                                let mut panes = Vec::new();
                                if let Some(root) = &t.root {
                                    root.panes(&mut panes);
                                }
                                panes.iter().any(|id| id.as_str() == p)
                            })
                            .map(|t| (w, t))
                    })
                });
                let named_tab = want("tab").and_then(|id| {
                    model
                        .workspaces
                        .iter()
                        .find_map(|w| w.tabs.iter().find(|t| t.id == id).map(|t| (w, t)))
                });
                let named_workspace =
                    want("workspace").and_then(|id| model.workspaces.iter().find(|w| w.id == id));
                let active = model.workspaces.get(model.active_workspace);
                if action == "tab.close_others" {
                    let ws = named_tab
                        .map(|(w, _)| w)
                        .or(pane_tab.map(|(w, _)| w))
                        .or(named_workspace)
                        .or(active);
                    return ws
                        .is_none_or(|w| w.tabs.len() < 2)
                        .then_some(("only_one_tab", "this workspace has only one tab"));
                }
                let tab = pane_tab
                    .map(|(_, t)| t)
                    .or(named_tab.map(|(_, t)| t))
                    .or_else(|| {
                        named_workspace
                            .or(active)
                            .and_then(|w| w.tabs.get(w.active_tab))
                    });
                let mut panes = Vec::new();
                if let Some(root) = tab.and_then(|t| t.root.as_ref()) {
                    root.panes(&mut panes);
                }
                (panes.len() < 2).then_some(("only_one_pane", "this tab has only one pane"))
            }
            _ => None,
        }
    }

    pub(crate) fn new_session(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
    ) -> Result<String, ErrorBody> {
        self.new_session_in(argv, cols, rows, None)
    }

    pub(crate) fn new_session_in(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
    ) -> Result<String, ErrorBody> {
        self.new_session_with(argv, cols, rows, cwd, &[])
    }

    /// Like `new_session_in`, with extra environment variables for the child.
    pub(crate) fn new_session_with(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
    ) -> Result<String, ErrorBody> {
        self.new_session_for(argv, cols, rows, cwd, extra_env, PaneRef::None)
    }

    /// Like `new_session_with`, for a session whose pane is created right after (`PaneRef::New`).
    pub(crate) fn new_session_for(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
    ) -> Result<String, ErrorBody> {
        self.start_new_session(argv, (cols, rows), cwd, extra_env, pane, None)
    }

    pub(super) fn new_remote_session(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        meta: super::state::SessMeta,
    ) -> Result<String, ErrorBody> {
        // Reserve the whole SSH session start, including ID/meta setup, child creation, ownership
        // registration and publication. This covers saved and free-form starts, whether or not
        // the caller has a grant. begin_ssh_operation takes the unranked hosts mutex briefly and
        // releases it before start_new_session can take any ranked session/state lock; its guard
        // is only a counter token and holds no mutex. A pane open may already hold st.gate here.
        let _start_reservation = self.rx.begin_ssh_operation()?;
        let result =
            self.start_new_session(argv, (cols, rows), None, &[], PaneRef::None, Some(meta));
        drop(_start_reservation);
        result
    }

    fn start_new_session(
        &self,
        argv: &[String],
        size: (Option<u16>, Option<u16>),
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        meta: Option<super::state::SessMeta>,
    ) -> Result<String, ErrorBody> {
        self.refuse_layout_if_handed_off()?;
        if self.sessions.locked().len() >= MAX_SESSIONS {
            return Err(err("busy", "too many sessions"));
        }
        self.grant_kind_admit("session")?;
        if let Some(why) = &self.ids_blocked {
            return Err(err(
                "unavailable",
                format!(
                    "no session can be created: {why}; repair or remove it in the state directory, then restart"
                ),
            ));
        }
        let id = {
            let mut ids = self.next.locked();
            let used_up = || {
                err(
                    "unavailable",
                    "the session id space is used up; start with a fresh state directory",
                )
            };
            let n = ids.next.checked_add(1).ok_or_else(used_up)?;
            // Ids are reserved in blocks: the mark is durable before any id under it is used, so
            // a restart never reissues one. A full disk stops creation only when the reserved
            // block is used up, and only because the reservation cannot be extended.
            if n > ids.reserved
                && let Some(d) = &self.st.dir
            {
                // Checked again here, just before the mark is written: a handoff that landed
                // since the check above must not let this daemon lower the successor's mark.
                self.refuse_layout_if_handed_off()?;
                let to = n.checked_add(ids.block.max(1) - 1).ok_or_else(used_up)?;
                crate::private::write_durable(
                    &d.join(super::SESSION_HWM),
                    to.to_string().as_bytes(),
                )
                .map_err(|e| {
                    err(
                        "unavailable",
                        format!(
                            "cannot record the session id: {e} (free disk space if it is full)"
                        ),
                    )
                })?;
                ids.reserved = to;
            }
            ids.next = n;
            format!("s{n}")
        };
        // Session lookups and attach can see the child as soon as spawn publishes it.
        let has_meta = meta.is_some();
        if let Some(meta) = meta {
            self.st.meta.locked().insert(id.clone(), meta);
        }
        self.spawn_session_owned(SessionLaunch {
            id: &id,
            argv,
            cols: size.0,
            rows: size.1,
            cwd,
            extra_env,
            pane,
        })
        .inspect_err(|_| {
            if has_meta {
                self.st.meta.locked().remove(&id);
            }
        })?;
        self.emit("session.created", json!({"session": id}));
        Ok(id)
    }

    /// Starts `argv` as session `id` (replacing a session that already has that id).
    pub(crate) fn spawn_session(
        &self,
        id: &str,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
    ) -> Result<(), ErrorBody> {
        self.spawn_session_in(id, argv, cols, rows, None)
    }

    pub(crate) fn spawn_session_in(
        &self,
        id: &str,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
    ) -> Result<(), ErrorBody> {
        self.spawn_session_env(id, argv, cols, rows, cwd, &[])
    }

    pub(crate) fn spawn_session_env(
        &self,
        id: &str,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
    ) -> Result<(), ErrorBody> {
        self.spawn_session_for(SessionLaunch {
            id,
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            pane: PaneRef::None,
        })
    }

    pub(crate) fn spawn_session_for(&self, launch: SessionLaunch<'_>) -> Result<(), ErrorBody> {
        self.spawn_session_inner(launch, false)
    }

    fn spawn_session_owned(&self, launch: SessionLaunch<'_>) -> Result<(), ErrorBody> {
        self.spawn_session_inner(launch, true)
    }

    fn spawn_session_inner(
        &self,
        launch: SessionLaunch<'_>,
        record_owner: bool,
    ) -> Result<(), ErrorBody> {
        let SessionLaunch {
            id,
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            pane,
        } = launch;
        // Initialize the asynchronous drop worker before a child is spawned, so a worker startup
        // failure is a typed action error and cannot strand a live child.
        let reaper = session_reaper()?;
        // Output is coalesced by generation; clients follow it with session.wait.
        let mut env = crate::agents::spawn_env();
        // Core decides the colours, so a program that asks for them right away gets the answer
        // (a client that draws re-applies the same theme).
        let theme = self.effective_choice(None).ok().and_then(|(t, _)| t);
        if let Some(t) = &theme {
            // The convention programs without a colour query read (vim, mutt, ...): foreground;background.
            let dark =
                (u32::from(t.background.0) + u32::from(t.background.1) + u32::from(t.background.2))
                    < 3 * 128;
            env.push((
                "COLORFGBG".into(),
                if dark { "15;0" } else { "0;15" }.into(),
            ));
        }
        env.extend(extra_env.iter().cloned());
        // Before the shell integration rewrites an empty argv (bash gets a command line).
        let login_shell = argv.is_empty();
        session_start_checkpoint("before child setup", id);
        let argv = self
            .child_setup(id, argv, &mut env, pane)
            .inspect_err(|_| {
                self.drop_session_env(id);
            })?;
        let argv = argv.as_slice();
        let env: Vec<(&str, &std::ffi::OsStr)> = env
            .iter()
            .map(|(k, v)| (k.as_str(), std::ffi::OsStr::new(v.as_str())))
            .collect();
        let wake = self.session_wake.locked().clone();
        let bell = Arc::clone(&self.screens.bell);
        // The shell runs from the fork on: until it is in `sessions` below, a connection from it
        // waits for this start (see `pane_peer::Starting`).
        let _starting = self.starting.begin();
        let mut s = Session::spawn_themed(
            argv,
            cols.unwrap_or(80),
            rows.unwrap_or(24),
            cwd,
            &env,
            theme,
            move || {
                // Runs on the session's engine thread: never with a runtime lock held.
                crate::lockrank::assert_none_held("a session output callback");
                bell.ring();
                if let Some(wake) = &wake {
                    wake();
                }
            },
        )
        .map_err(|e| {
            self.drop_session_env(id);
            err("spawn_failed", e.to_string())
        })?;
        s.set_login_shell(login_shell);
        // The cursor shape and blink the settings choose, until a program asks for another.
        s.set_start_cursor(
            crate::screen_sync::cursor_style_named(&self.setting_str("term.cursor_style"))
                .unwrap_or(crate::engine::api::CursorStyle::Block),
            self.settings
                .locked()
                .get("term.cursor_blink")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        );
        session_start_checkpoint("before session publication", id);
        let session = Arc::new(s);
        if record_owner {
            session_start_checkpoint("before ownership registration", id);
        }
        let result = {
            // Re-check the cap where we insert, so concurrent creates cannot exceed it.
            let mut m = self.sessions.locked();
            // Shutdown sets its flag before draining this map. A spawn that reached its insert
            // first is drained by shutdown. Otherwise it cleans up locally.
            if self.life.stopping() {
                Err(err(
                    "shutting_down",
                    "the runtime is shutting down; no new work is admitted",
                ))
            } else if m.len() >= MAX_SESSIONS && !m.contains_key(id) {
                Err(err("busy", "too many sessions"))
            } else {
                let ownership = if record_owner {
                    self.record_live_session(id)
                } else {
                    Ok(())
                };
                ownership.map(|()| {
                    m.insert(id.to_string(), Arc::clone(&session));
                })
            }
        };
        if let Err(error) = result {
            session.terminate();
            let queued = reaper
                .send(session)
                .map_err(|_| err("internal", "session reaper stays alive"));
            self.drop_session_env(id);
            queued?;
            return Err(error);
        }
        Ok(())
    }

    /// The directory a new pane next to `pane` should start in, when `mux.cwd_inherit` is
    /// `source`: the one its process is in (this machine only, and it must still exist). What the shell reports
    /// is output a program controls and is not used.
    pub(crate) fn inherited_cwd(&self, pane: &str) -> Option<PathBuf> {
        if self.setting_str("mux.cwd_inherit") != "source" {
            return None;
        }
        let session = self
            .model
            .locked()
            .panes
            .iter()
            .find(|p| p.id == pane)?
            .session
            .clone();
        if self
            .st
            .meta
            .locked()
            .get(&session)
            .is_some_and(|m| m.host.is_some() || m.endpoint_unknown)
        {
            return None; // a remote path means nothing here
        }
        let cwd = PathBuf::from(crate::runtime::state::verified_cwd(
            &*self.session(&session)?,
        )?);
        (cwd.is_absolute() && cwd.is_dir()).then_some(cwd)
    }

    pub(crate) fn end_session(&self, id: &str) {
        let _ = self.end_session_checked(id);
    }

    pub(crate) fn end_session_checked(&self, id: &str) -> Result<(), ErrorBody> {
        // A reader that sees the session disappear must also see its credential revoked.
        // Terminating the PTY can take time, including while other callers hold its Arc.
        self.drop_session_env(id);
        let ended = self.sessions.locked().remove(id);
        if let Some(session) = &ended {
            // Reads and waits can hold an Arc past removal. End the child while this call
            // still owns the session, outside the sessions lock.
            session.terminate();
        }
        self.agent_session_ended(id);
        if ended.is_some() {
            self.model.locked().session_names.remove(id);
            self.emit("session.closed", json!({"session": id}));
        }
        if let Some(session) = ended {
            session_reaper()?
                .send(session)
                .map_err(|_| err("internal", "session reaper stays alive"))?;
        }
        Ok(())
    }

    /// Drops the undo entries of panes that were closed out of `tabs`, which no longer exist, and
    /// ends their kept sessions. Without this a later `pane.reopen` would fail on the missing tab
    /// and hold back older entries until they expire.
    pub(super) fn forget_undo_in_tabs(&self, tabs: &[String]) {
        let gone = {
            let mut queue = self.undo_closed.locked();
            let mut ids = Vec::new();
            queue.retain(|c| {
                let drop = tabs.contains(&c.tab);
                if drop {
                    ids.push(c.pane.session.clone());
                }
                !drop
            });
            ids
        };
        for id in &gone {
            self.end_session(id);
        }
    }

    pub(super) fn expire_closed(&self) {
        let now = Instant::now();
        let expired = {
            let mut queue = self.undo_closed.locked();
            let mut ids = Vec::new();
            let mut keep = VecDeque::new();
            while let Some(closed) = queue.pop_front() {
                if closed.expires <= now {
                    ids.push(closed.pane.session);
                } else {
                    keep.push_back(closed);
                }
            }
            *queue = keep;
            ids
        };
        for id in expired {
            self.end_session(&id);
        }
    }

    /// The live session behind an id: for in-process clients that render it (the terminal).
    /// Remote clients use `session.screen` / the protocol instead.
    pub fn session(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.locked().get(id).cloned()
    }

    pub(crate) fn get(&self, id: &str) -> Result<Arc<Session>, ErrorBody> {
        self.sessions
            .locked()
            .get(id)
            .cloned()
            .ok_or_else(|| err("not_found", format!("no session {id}")))
    }
}

fn session_reaper() -> Result<&'static std::sync::mpsc::Sender<Arc<Session>>, ErrorBody> {
    static REAPER: std::sync::OnceLock<Result<std::sync::mpsc::Sender<Arc<Session>>, ErrorBody>> =
        std::sync::OnceLock::new();
    REAPER
        .get_or_init(|| {
            let (sender, receiver) = std::sync::mpsc::channel::<Arc<Session>>();
            let _worker = std::thread::Builder::new()
                .name("seyal-session-reaper".into())
                .spawn(move || {
                    while let Ok(session) = receiver.recv() {
                        drop(session);
                    }
                })
                .map_err(|_| err("internal", "session reaper thread starts"))?;
            Ok(sender)
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn session_start_checkpoint(phase: &str, session: &str) {
    #[cfg(test)]
    super::f19_state_tests::session_start_checkpoint(phase, session);
    #[cfg(not(test))]
    let _ = (phase, session);
}
