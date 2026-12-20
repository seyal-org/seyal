//! Session lifecycle: spawn, lookup and end, with the working directory a new pane inherits.

use super::*;
use crate::sync::LockExt;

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
        self.new_session_for_with_meta(
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            pane,
            crate::runtime::state::SessMeta::default(),
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per child launch field plus metadata published with the session"
    )]
    pub(crate) fn new_session_for_with_meta(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        metadata: crate::runtime::state::SessMeta,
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
        self.spawn_session_for_with_meta(
            &id, argv, cols, rows, cwd, extra_env, pane, metadata, None,
        )?;
        self.emit("session.created", json!({"session": id}));
        Ok(id)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per stored session field, metadata and optional incumbent identity"
    )]
    pub(crate) fn spawn_session_for_with_meta(
        &self,
        id: &str,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        metadata: crate::runtime::state::SessMeta,
        expected_incumbent: Option<Arc<Session>>,
    ) -> Result<(), ErrorBody> {
        let is_resume = metadata.origin == Some("resumed");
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
        let argv = match self.child_setup(id, argv, &mut env, pane) {
            Ok(argv) => argv,
            Err(error) => {
                self.cleanup_unpublished_session(id, None);
                return Err(error);
            }
        };
        let pane_token = env
            .iter()
            .rev()
            .find(|(key, _)| key == "SEYAL_PANE_TOKEN")
            .map(|(_, secret)| secret.clone());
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
            self.cleanup_unpublished_session(id, pane_token.as_deref());
            err("spawn_failed", e.to_string())
        })?;
        s.set_login_shell(login_shell);
        #[cfg(test)]
        self.checkpoint(
            crate::runtime::RuntimeCheckpoint::ProcessStarted,
            s.pids().0.and_then(|pid| i32::try_from(pid).ok()),
        );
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
        // Re-check the cap where we insert, so concurrent creates cannot exceed it.
        let mut m = self.sessions.locked();
        if is_resume
            && !expected_incumbent.as_ref().is_some_and(|expected| {
                m.get(id)
                    .is_some_and(|current| Arc::ptr_eq(current, expected))
            })
        {
            drop(m);
            return Err(self.reject_unpublished_session(
                id,
                s,
                pane_token.as_deref(),
                err(
                    "not_found",
                    format!("restored session {id} changed before it could be resumed"),
                ),
            ));
        }
        if m.len() >= MAX_SESSIONS && !m.contains_key(id) {
            drop(m);
            return Err(self.reject_unpublished_session(
                id,
                s,
                pane_token.as_deref(),
                err("busy", "too many sessions"),
            ));
        }
        let live: std::collections::HashSet<String> = m.keys().cloned().collect();
        if let Err(error) = self.admit_session_publication(&live, id) {
            drop(m);
            return Err(self.reject_unpublished_session(id, s, pane_token.as_deref(), error));
        }
        let replaced = m.insert(id.to_string(), Arc::new(s));
        // The metadata table is unranked and never takes the session lock. Publish metadata in
        // the same transaction so readers cannot observe a live session without its launch data.
        let mut table = self.st.meta.locked();
        table.insert(id.to_string(), metadata);
        drop(table);
        let retired = self
            .tokens()
            .retire_pane_credentials(id, pane_token.as_deref());
        drop(m);
        if retired > 0 {
            self.tokens().save_narrowing();
        }
        if let Some(old) = replaced {
            old.terminate();
            drop(old);
        }
        Ok(())
    }

    fn reject_unpublished_session(
        &self,
        id: &str,
        child: Session,
        pane_token: Option<&str>,
        error: ErrorBody,
    ) -> ErrorBody {
        // PR A (#439) handoff point: route rejected children to its bounded cleanup owner here.
        drop(child);
        self.cleanup_unpublished_session(id, pane_token);
        error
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
            .is_some_and(|m| m.host.is_some())
        {
            return None; // a remote path means nothing here
        }
        let cwd = PathBuf::from(crate::runtime::state::verified_cwd(
            &*self.session(&session)?,
        )?);
        (cwd.is_absolute() && cwd.is_dir()).then_some(cwd)
    }

    pub(crate) fn end_session(&self, id: &str) {
        let ended = self.sessions.locked().remove(id);
        self.drop_session_env(id);
        self.agent_session_ended(id);
        if ended.is_some() {
            self.model.locked().session_names.remove(id);
            self.emit("session.closed", json!({"session": id}));
        }
        self.prune_session_meta(id);
    }

    /// Retains launch metadata only while a session, pane or undo entry can still present it.
    pub(super) fn prune_session_meta(&self, id: &str) {
        let sessions = self.sessions.locked();
        let live = sessions.contains_key(id);
        let pane = self.model.locked().panes.iter().any(|p| p.session == id);
        let undo = self
            .undo_closed
            .locked()
            .iter()
            .any(|closed| closed.pane.session == id);
        if !live && !pane && !undo {
            self.st.meta.locked().remove(id);
        }
        drop(sessions);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_tracks_real_detach_close_undo_resume_and_workspace_removal() {
        let rt = Runtime::new();
        assert!(rt.st.meta.locked().is_empty());
        let first = rt
            .call(
                "pane.new",
                json!({"argv": ["/bin/sh", "-c", "exec sleep 30"]}),
            )
            .unwrap();
        let first_session = first["session"].as_str().unwrap().to_string();
        let first_pane = first["pane"].as_str().unwrap().to_string();
        assert!(rt.st.meta.locked().contains_key(&first_session));

        let held = Arc::new(std::sync::Mutex::new(Vec::new()));
        *rt.layout_gate_checkpoint.locked() = Some(Arc::new({
            let held = Arc::clone(&held);
            move |_, method| {
                if method == "pane.detach" {
                    *held.lock().unwrap() = crate::lockrank::held_names();
                }
            }
        }));
        rt.call("pane.detach", json!({"pane": first_pane})).unwrap();
        assert!(held.lock().unwrap().contains(&"st.gate"));
        *rt.layout_gate_checkpoint.locked() = None;
        assert!(rt.st.meta.locked().contains_key(&first_session));
        assert!(rt.session(&first_session).is_some());
        rt.st.meta.locked().get_mut(&first_session).unwrap().origin = Some("restored");
        rt.call(
            "session.resume",
            json!({"session":first_session,"argv":["/bin/sh","-c","exec sleep 30"]}),
        )
        .unwrap();
        let resumed = rt
            .call("session.list", json!({"match":first_session}))
            .unwrap();
        assert_eq!(resumed[0]["note"], "resumed by request: /bin/sh");
        rt.call("session.close", json!({"session": first_session}))
            .unwrap();
        assert!(rt.st.meta.locked().is_empty());

        let second = rt
            .call(
                "pane.new",
                json!({"argv": ["/bin/sh", "-c", "exec sleep 30"]}),
            )
            .unwrap();
        let session = second["session"].as_str().unwrap().to_string();
        let pane = second["pane"].as_str().unwrap().to_string();
        rt.st.meta.locked().get_mut(&session).unwrap().origin = Some("restored");
        rt.call("pane.close", json!({"pane": pane, "confirm": true}))
            .unwrap();
        assert!(rt.st.meta.locked().contains_key(&session));
        assert!(!rt.model.locked().panes.iter().any(|p| p.session == session));
        assert!(
            rt.undo_closed
                .locked()
                .iter()
                .any(|closed| closed.pane.session == session)
        );
        rt.call(
            "session.resume",
            json!({"session":session,"argv":["/bin/sh","-c","exec sleep 30"]}),
        )
        .unwrap();
        let listing = rt.call("session.list", json!({"match":session})).unwrap();
        assert_eq!(listing[0]["note"], "resumed by request: /bin/sh");
        let reopened = rt.call("pane.reopen", json!({})).unwrap();
        assert_eq!(reopened["session"], session);
        assert!(rt.st.meta.locked().contains_key(&session));
        rt.call("session.close", json!({"session": session}))
            .unwrap();
        assert!(rt.st.meta.locked().contains_key(&session));
        let workspace = rt.model.locked().workspaces[0].id.clone();
        rt.call(
            "workspace.close",
            json!({"workspace":workspace,"confirm":true,"keep_sessions":true}),
        )
        .unwrap();
        assert!(!rt.st.meta.locked().contains_key(&session));
        let _ = rt.shutdown(Duration::from_secs(1));
    }

    #[test]
    fn attach_and_undo_hold_session_liveness_through_layout_publication() {
        use std::sync::{Condvar, mpsc};
        use std::time::Duration;

        fn race_close(
            rt: &Arc<Runtime>,
            checkpoint: crate::runtime::RuntimeCheckpoint,
            action: serde_json::Value,
        ) {
            let reached = Arc::new((std::sync::Mutex::new(false), Condvar::new()));
            let release = Arc::new((std::sync::Mutex::new(false), Condvar::new()));
            *rt.runtime_checkpoint.locked() = Some(Arc::new({
                let reached = Arc::clone(&reached);
                let release = Arc::clone(&release);
                move |_, point, _| {
                    if point != checkpoint {
                        return;
                    }
                    assert!(crate::lockrank::held_names().contains(&"sessions"));
                    let (lock, cv) = &*reached;
                    *lock.lock().unwrap() = true;
                    cv.notify_all();
                    let (lock, cv) = &*release;
                    let mut go = lock.lock().unwrap();
                    while !*go {
                        go = cv.wait(go).unwrap();
                    }
                }
            }));
            let action_thread = {
                let rt = Arc::clone(rt);
                std::thread::spawn(move || {
                    rt.call(action["method"].as_str().unwrap(), action["params"].clone())
                })
            };
            {
                let (lock, cv) = &*reached;
                let mut did_reach = lock.lock().unwrap();
                let until = std::time::Instant::now() + Duration::from_secs(5);
                while !*did_reach {
                    let remaining = until.saturating_duration_since(std::time::Instant::now());
                    assert!(!remaining.is_zero(), "layout checkpoint timed out");
                    let (next, timed) = cv.wait_timeout(did_reach, remaining).unwrap();
                    did_reach = next;
                    assert!(
                        !timed.timed_out() || *did_reach,
                        "layout checkpoint timed out"
                    );
                }
            }
            let (done_tx, done_rx) = mpsc::channel();
            let closer = {
                let rt = Arc::clone(rt);
                let session = action["session"].as_str().unwrap().to_string();
                std::thread::spawn(move || {
                    let result = rt.call("session.close", json!({"session":session}));
                    let _ = done_tx.send(());
                    result
                })
            };
            assert!(
                done_rx.recv_timeout(Duration::from_millis(25)).is_err(),
                "close crossed the liveness gate"
            );
            {
                let (lock, cv) = &*release;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            }
            action_thread.join().unwrap().unwrap();
            closer.join().unwrap().unwrap();
            *rt.runtime_checkpoint.locked() = None;
            assert!(
                rt.model
                    .locked()
                    .panes
                    .iter()
                    .any(|pane| pane.session == action["session"].as_str().unwrap())
            );
            assert!(
                rt.st
                    .meta
                    .locked()
                    .contains_key(action["session"].as_str().unwrap())
            );
        }

        let rt = Runtime::new();
        let base = rt
            .call("pane.new", json!({"argv":["/bin/sh","-c","exec sleep 30"]}))
            .unwrap();
        let detached = rt
            .call(
                "session.create",
                json!({"argv":["/bin/sh","-c","exec sleep 30"]}),
            )
            .unwrap();
        let sid = detached["session"].as_str().unwrap();
        race_close(
            &rt,
            crate::runtime::RuntimeCheckpoint::PaneAttachLocked,
            json!({
                "method":"pane.attach", "session":sid, "params":{"session":sid,"pane":base["pane"],"dir":"right"}
            }),
        );
        let pane = rt
            .model
            .locked()
            .panes
            .iter()
            .find(|pane| pane.session == sid)
            .unwrap()
            .id
            .clone();
        rt.call("pane.detach", json!({"pane":pane})).unwrap();
        assert!(!rt.st.meta.locked().contains_key(sid));

        let undo = rt
            .call("pane.new", json!({"argv":["/bin/sh","-c","exec sleep 30"]}))
            .unwrap();
        let undo_session = undo["session"].as_str().unwrap();
        rt.call("pane.close", json!({"pane":undo["pane"],"confirm":true}))
            .unwrap();
        race_close(
            &rt,
            crate::runtime::RuntimeCheckpoint::PaneReopenLocked,
            json!({
                "method":"pane.reopen", "session":undo_session, "params":{}
            }),
        );
        let pane = rt
            .model
            .locked()
            .panes
            .iter()
            .find(|pane| pane.session == undo_session)
            .unwrap()
            .id
            .clone();
        rt.call("pane.detach", json!({"pane":pane})).unwrap();
        assert!(!rt.st.meta.locked().contains_key(undo_session));
        let _ = rt.shutdown(Duration::from_secs(1));
    }
}
