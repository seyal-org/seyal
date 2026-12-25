//! Session lifecycle: spawn, lookup and end, with the working directory a new pane inherits.

use super::*;
use crate::sync::LockExt;

#[derive(Debug)]
pub(crate) enum PanePlacement {
    Split {
        anchor: String,
        dir: crate::layout::Dir,
    },
    NewTab {
        anchor: String,
    },
}

impl PanePlacement {
    /// Parses saved-host pane placement in the runtime layer that owns layout directions.
    pub(crate) fn parse(
        anchor: String,
        placement: &str,
        direction: Option<&str>,
    ) -> Result<Self, ErrorBody> {
        let direction = match direction {
            Some("right") => Some(crate::layout::Dir::Right),
            Some("down") => Some(crate::layout::Dir::Down),
            Some(_) => return Err(err("invalid_params", "dir must be right or down")),
            None => None,
        };
        match placement {
            "split" => Ok(Self::Split {
                anchor,
                dir: direction.unwrap_or(crate::layout::Dir::Right),
            }),
            "new_tab" if direction.is_none() => Ok(Self::NewTab { anchor }),
            "new_tab" => Err(err(
                "invalid_params",
                "dir is only valid for split placement",
            )),
            _ => Err(err("invalid_params", "placement must be split or new_tab")),
        }
    }
}

/// Layout ids a pack-placed launch (a saved-host pane) took before its program started (the tab only for a new tab).
pub(crate) struct HeldIds {
    pane: String,
    tab: Option<String>,
}

#[derive(Debug)]
pub(crate) struct PlacedSession {
    pub pane: String,
    pub tab: String,
}

impl Runtime {
    pub(crate) fn occupied_session_count(&self) -> usize {
        self.occupied_session_count_with_active(&self.sessions.locked())
    }

    /// Live sessions allowed at once (`core.max_sessions`, 256 unless a person set it). Reads the
    /// settings: call it with no sessions lock held.
    pub(crate) fn max_sessions(&self) -> usize {
        self.settings
            .locked()
            .int("core.max_sessions")
            .map_or(MAX_SESSIONS, |n| n as usize)
    }

    /// The connection and waiting-request caps a person set, `None` while a setting is at its
    /// default (so a listener built with its own limits keeps them).
    pub(crate) fn limit_overrides(&self) -> (Option<usize>, Option<usize>) {
        let s = self.settings.locked();
        let set = |key: &str| {
            let explicit = s
                .get_for(key, None)
                .is_some_and(|(_, from)| from != "default");
            explicit.then(|| s.int(key).map(|n| n as usize)).flatten()
        };
        (set("core.max_connections"), set("core.max_waiting"))
    }

    fn occupied_session_count_with_active(
        &self,
        active: &std::collections::HashMap<String, Arc<Session>>,
    ) -> usize {
        // A closing session whose child has exited holds no process: it only waits for the
        // supervisor sweep to drop it, so it must not refuse a new session in the meantime.
        // Callers may hold the session table: the check never waits on a child lock, and a
        // child being signalled right now still counts.
        let closing: Vec<Arc<Session>> = self
            .closing_sessions
            .locked()
            .values()
            .flatten()
            .cloned()
            .collect();
        active.len()
            + closing
                .iter()
                .filter(|session| !session.exited_now())
                .count()
    }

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

    /// A session whose program talks to `host` (an ssh pane opened by `remote.session`): no pane
    /// yet, and the host recorded in its metadata.
    pub(crate) fn new_session_on_host(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        host: &str,
    ) -> Result<String, ErrorBody> {
        self.new_session_for_with_meta(
            argv,
            cols,
            rows,
            None,
            &[],
            PaneRef::None,
            crate::runtime::state::SessMeta {
                host: Some(host.to_owned()),
                // CONN-004: a destination a saved host also uses carries its label.
                environment: self.destination_environment(host),
                ..Default::default()
            },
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
        if self.occupied_session_count() >= self.max_sessions() {
            return Err(err("busy", "too many sessions"));
        }
        self.grant_kind_admit("session")?;
        let id = self.reserve_session_id()?;
        self.spawn_session_for_with_meta(&id, argv, cols, rows, cwd, extra_env, pane, metadata)?;
        self.emit("session.created", json!({"session": id}));
        Ok(id)
    }

    pub(crate) fn reserve_session_id(&self) -> Result<String, ErrorBody> {
        if let Some(why) = &self.ids_blocked {
            return Err(err(
                "unavailable",
                format!(
                    "no session can be created: {why}; repair or remove it in the state directory, then restart"
                ),
            ));
        }
        let mut ids = self.next.locked();
        let used_up = || {
            err(
                "unavailable",
                "the session id space is used up; start with a fresh state directory",
            )
        };
        let n = ids.next.checked_add(1).ok_or_else(used_up)?;
        // Ids are reserved in blocks: the mark is durable before any id under it is used, so
        // a restart never reissues one. A full disk stops creation only when the reserved block
        // is used up, and only because the reservation cannot be extended.
        if n > ids.reserved
            && let Some(d) = &self.st.dir
        {
            self.refuse_layout_if_handed_off()?;
            let to = n.checked_add(ids.block.max(1) - 1).ok_or_else(used_up)?;
            crate::private::write_durable(&d.join(super::SESSION_HWM), to.to_string().as_bytes())
                .map_err(|e| {
                err(
                    "unavailable",
                    format!("cannot record the session id: {e} (free disk space if it is full)"),
                )
            })?;
            ids.reserved = to;
        }
        ids.next = n;
        Ok(format!("s{n}"))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per stored session field plus its launch metadata"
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
    ) -> Result<(), ErrorBody> {
        self.spawn_session_for_with_meta_checked(
            id, argv, cols, rows, cwd, extra_env, pane, metadata, None,
        )
    }

    /// Replacement variant: the incumbent is revalidated at the short publication commit.
    /// Preparing the child never holds a per-session or runtime-wide replacement lock.
    #[allow(
        clippy::too_many_arguments,
        reason = "replacement carries launch fields and incumbent"
    )]
    pub(crate) fn spawn_session_for_with_meta_checked(
        &self,
        id: &str,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        metadata: crate::runtime::state::SessMeta,
        incumbent: Option<&Arc<Session>>,
    ) -> Result<(), ErrorBody> {
        self.spawn_session_transaction(
            id, argv, cols, rows, cwd, extra_env, pane, metadata, incumbent, None,
        )
        .map(|_| ())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "placement launch carries its child and layout transaction"
    )]
    pub(crate) fn spawn_placed_session(
        &self,
        id: &str,
        argv: &[String],
        placement: PanePlacement,
        metadata: crate::runtime::state::SessMeta,
    ) -> Result<PlacedSession, ErrorBody> {
        // The layout ids first: a launch refused for them never starts ssh.
        let held = {
            let mut model = self.model.locked();
            match &placement {
                PanePlacement::Split { .. } => model
                    .issue_pane_id()
                    .map(|pane| HeldIds { pane, tab: None }),
                PanePlacement::NewTab { .. } => model.issue_tab_ids().map(|(tab, pane)| HeldIds {
                    pane,
                    tab: Some(tab),
                }),
            }
            .map_err(crate::layout::LayoutError::into_error)?
        };
        self.spawn_session_transaction(
            id,
            argv,
            None,
            None,
            None,
            &[],
            PaneRef::Uncredentialed,
            metadata,
            None,
            Some((placement, held)),
        )?
        .ok_or_else(|| err("internal", "saved-host placement was not committed"))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "transaction carries all child and layout fields"
    )]
    fn spawn_session_transaction(
        &self,
        id: &str,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        metadata: crate::runtime::state::SessMeta,
        incumbent: Option<&Arc<Session>>,
        placement: Option<(PanePlacement, HeldIds)>,
    ) -> Result<Option<PlacedSession>, ErrorBody> {
        check_grid(cols.unwrap_or(80), rows.unwrap_or(24))?;
        #[cfg(test)]
        if self
            .test_rejected_cleanup_saturated
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(err(
                "busy",
                "unpublished session cleanup is at capacity; no child was started",
            ));
        }
        let rejected_permit = crate::session::RejectedPermit::reserve().ok_or_else(|| {
            err(
                "busy",
                "unpublished session cleanup is at capacity; no child was started",
            )
        })?;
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
        let session_cap = self.max_sessions();
        let scrollback = self.setting_scrollback();
        let wake = self.session_wake.locked().clone();
        let bell = Arc::clone(&self.screens.bell);
        // The cursor shape and blink the settings choose, until a program asks for another.
        let cursor = (
            crate::screen_sync::cursor_style_named(&self.setting_str("term.cursor_style"))
                .unwrap_or(crate::engine::api::CursorStyle::Block),
            self.settings
                .locked()
                .get("term.cursor_blink")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        );
        // The shell runs from the fork on: until it is in `sessions` below, a connection from it
        // waits for this start (see `pane_peer::Starting`).
        let _starting = self.starting.begin();
        let mut s = Session::spawn_themed(
            argv,
            cols.unwrap_or(80),
            rows.unwrap_or(24),
            cwd,
            &env,
            crate::session::Start {
                theme,
                scrollback,
                cursor: Some(cursor),
            },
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
        // A program runs from here: a person's yes spent for this call is spent for good.
        crate::pane_spawn::mark_started();
        s.set_login_shell(login_shell);
        #[cfg(test)]
        self.checkpoint_session_start(
            crate::runtime::SessionStartCheckpoint::ProcessStarted,
            s.pids().0.and_then(|pid| i32::try_from(pid).ok()),
        );
        let _late_dispatch = placement.as_ref().map(|_| self.defer_dispatch());
        let layout_gate = placement.as_ref().map(|_| {
            self.st
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        if placement.is_some()
            && let Err(error) = self.refuse_layout_if_handed_off()
        {
            drop(layout_gate);
            self.cleanup_unpublished_session(id, pane_token.as_deref());
            rejected_permit.dispose(s);
            return Err(error);
        }
        let shape_before = placement.as_ref().map(|_| self.model.locked().shapes());
        let balance = placement.as_ref().map(|_| {
            self.settings
                .locked()
                .get("layout.autobalance")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        });
        // Re-check the cap where we insert, so concurrent creates cannot exceed it.
        let mut m = self.sessions.locked();
        if incumbent.is_some_and(|expected| {
            m.get(id)
                .is_none_or(|current| !Arc::ptr_eq(current, expected))
        }) || (metadata.origin == Some("resumed") && !m.contains_key(id))
        {
            drop(m);
            drop(layout_gate);
            if incumbent.is_none() {
                self.cleanup_unpublished_session(id, pane_token.as_deref());
            }
            rejected_permit.dispose(s);
            return Err(err(
                "not_found",
                format!("restored session {id} was closed before it could be resumed"),
            ));
        }
        let occupied = self.occupied_session_count_with_active(&m);
        let replacing_live = m.get(id).is_some_and(|session| !session.exited_now());
        if occupied >= session_cap && (!m.contains_key(id) || replacing_live) {
            drop(m);
            drop(layout_gate);
            self.cleanup_unpublished_session(id, pane_token.as_deref());
            rejected_permit.dispose(s);
            return Err(err("busy", "too many sessions"));
        }
        let live: std::collections::HashSet<String> = m.keys().cloned().collect();
        let mut tokens = self.tokens();
        let newly_reserved = match self.admit_session_publication(&mut tokens, &live, id) {
            Ok(newly_reserved) => newly_reserved,
            Err(error) => {
                drop(tokens);
                drop(m);
                drop(layout_gate);
                if incumbent.is_none() {
                    self.cleanup_unpublished_session(id, pane_token.as_deref());
                }
                rejected_permit.dispose(s);
                return Err(error);
            }
        };
        if let Some(opt_in) = Self::grant_token().filter(|t| crate::profiles::is_opt_in(t)) {
            // Shared consent may change without the token lock. Keep sessions serialized while
            // rechecking it, then reacquire tokens and verify opt-out did not withdraw ownership.
            drop(tokens);
            if let Err(error) = self.check_session_publication_consent() {
                let mut rollback_tokens = self.tokens();
                self.rollback_session_publication(&mut rollback_tokens, id, newly_reserved);
                drop(rollback_tokens);
                drop(m);
                drop(layout_gate);
                if incumbent.is_none() {
                    self.cleanup_unpublished_session(id, pane_token.as_deref());
                }
                rejected_permit.dispose(s);
                return Err(error);
            }
            tokens = self.tokens();
            let reserved = tokens.owned.get(&opt_in).is_some_and(|entries| {
                entries
                    .iter()
                    .any(|entry| entry.0 == "session" && entry.1 == id)
            });
            if !reserved {
                drop(tokens);
                drop(m);
                drop(layout_gate);
                if incumbent.is_none() {
                    self.cleanup_unpublished_session(id, pane_token.as_deref());
                }
                rejected_permit.dispose(s);
                return Err(err(
                    "denied",
                    "session ownership was withdrawn before publication",
                ));
            }
        }
        let mut model = placement.as_ref().map(|_| self.model.locked());
        let placement_commit = match (placement.as_ref(), model.as_mut()) {
            (Some((target, held)), Some(model)) => {
                let saved = crate::layout::SavedHost {
                    id: metadata
                        .pane_origin
                        .as_ref()
                        .map(|o| o.id.clone())
                        .unwrap_or_default(),
                    label: metadata
                        .pane_origin
                        .as_ref()
                        .map(|o| o.label.clone())
                        .unwrap_or_default(),
                    endpoint: metadata.host.clone().unwrap_or_default(),
                };
                let environment = metadata.environment.clone();
                commit_pane_placement(model, id, target, held, saved, environment).map(|result| {
                    if let Some(before) = shape_before.as_ref() {
                        model.remember_active_tab();
                        model.settle_topology(before, balance.unwrap_or(true));
                    }
                    Some(result)
                })
            }
            (Some(_), None) => Err(err(
                "internal",
                "saved-host placement model guard unavailable",
            )),
            (None, _) => Ok(None),
        };
        let placement_result = match placement_commit {
            Ok(result) => result,
            Err(error) => {
                self.rollback_session_publication(&mut tokens, id, newly_reserved);
                drop(model);
                drop(tokens);
                drop(m);
                drop(layout_gate);
                self.cleanup_unpublished_session(id, pane_token.as_deref());
                rejected_permit.dispose(s);
                return Err(error);
            }
        };
        let replaced = m.insert(id.to_string(), Arc::new(s));
        if let Some(old) = &replaced {
            // A replacement can publish a new process under the same session id. Keep the old
            // process identity alongside it until its child exits, just like an explicit close;
            // one that has exited already is handed on by the sweep to anything it left running
            // (and no longer counts against the cap).
            self.closing_sessions
                .locked()
                .entry(id.to_string())
                .or_default()
                .push(Arc::clone(old));
        }
        let retired_credentials =
            tokens.replace_pane_credentials_in_memory(id, pane_token.as_deref());
        // The metadata table is unranked and never takes the session lock. Publish metadata in
        // the same transaction so readers cannot observe a live session without its launch data.
        let mut table = self.st.meta.locked();
        table.insert(id.to_string(), metadata);
        drop(table);
        if placement_result.is_some() {
            // This is part of publishing the saved-host pane: persist the event while the
            // session transaction is still held, with callbacks deferred by the caller.
            self.emit("session.created", json!({"session": id}));
        }
        drop(model);
        drop(tokens);
        drop(m);
        if let Some(old) = replaced {
            #[cfg(test)]
            self.checkpoint_session_end(id);
            old.terminate();
            drop(old);
        }
        if retired_credentials > 0 {
            self.tokens().save_current();
        }
        if placement_result.is_some() {
            self.st
                .revision
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.save_layout();
            self.emit("layout.changed", json!({"action": "remote.open_session"}));
        }
        drop(layout_gate);
        Ok(placement_result)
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
            .is_none_or(crate::runtime::state::SessMeta::off_this_machine)
        {
            return None; // a remote (or unknown) path means nothing here
        }
        let cwd = PathBuf::from(crate::runtime::state::verified_cwd(
            &*self.session(&session)?,
        )?);
        (cwd.is_absolute() && cwd.is_dir()).then_some(cwd)
    }

    /// Closes the pane of each session whose program has exited, as `mux.close_on_exit` says
    /// (typing `exit` at a shell prompt). It runs the typed `pane.terminate` action, so the layout,
    /// events are the same as for any other close. Only default interactive shells close: a
    /// program started with an explicit command (`run_command`, `pane.new` with `argv`) stays
    /// readable after it exits, and agent sessions are left alone too.
    pub(crate) fn close_exited_panes(
        self: &Arc<Self>,
        sessions: &[(String, Arc<crate::session::Session>)],
        tried: &mut std::collections::HashSet<String>,
    ) {
        let mode = self.setting_str("mux.close_on_exit");
        if mode == "never" {
            return;
        }
        for (id, s) in sessions {
            if !s.is_login_shell() || !s.has_exited() || self.agent_of_session(id).is_some() {
                continue;
            }
            let clean = matches!(s.exit_info(), Some((0, None)));
            if mode != "always" && !clean {
                continue;
            }
            if tried.contains(id) {
                continue;
            }
            let Some(pane) = self
                .model
                .locked()
                .panes
                .iter()
                .find(|p| &p.session == id)
                .map(|p| p.id.clone())
            else {
                continue;
            };
            tried.insert(id.clone());
            let _ = self.call(
                "pane.terminate",
                json!({"pane": pane, "confirm": true, "close_empty_workspace": true}),
            );
        }
    }

    pub(crate) fn end_session(&self, id: &str) {
        self.packs.on_session_end(self, id);
        let (ended, retired_credentials) = {
            let mut sessions = self.sessions.locked();
            let ended = sessions.remove(id);
            if let Some(session) = &ended {
                // Publish the process identity before it leaves the table read by peer
                // classification. The session lock makes this transfer atomic to that reader.
                self.closing_sessions
                    .locked()
                    .entry(id.to_string())
                    .or_default()
                    .push(Arc::clone(session));
            }
            let retired = self
                .tokens()
                .remove_pane_sessions_in_memory(&[id.to_string()]);
            (ended, retired)
        };
        #[cfg(test)]
        if ended.is_some() {
            self.checkpoint_session_end(id);
        }
        if let Some(session) = &ended {
            session.terminate();
        }
        self.cleanup_ended_session_env(id);
        if retired_credentials > 0 {
            self.tokens().save_current();
        }
        self.agent_session_ended(id);
        // A `kube.open_pane` pane's front kubeconfig goes with its session.
        let kube = self
            .st
            .meta
            .locked()
            .get_mut(id)
            .and_then(|m| m.kube.take());
        if let Some(k) = &kube {
            crate::kube::session_ended(k);
        }
        if ended.is_some() {
            self.model.locked().session_names.remove(id);
            self.emit("session.closed", json!({"session": id}));
        }
        self.prune_session_meta(id);
    }

    /// Releases closed-session identities only after the child is confirmed exited and what it
    /// left behind has been read. The session is dropped outside the map lock because its
    /// destructor joins the PTY engine thread.
    ///
    /// Any session's child (open, replaced or closed) that exits leaving other processes in its
    /// terminal session (background jobs) hands them to `orphans`, which keeps them classified as
    /// that session's pane until the last one exits. Until a session's leftovers are settled,
    /// peer classification places its terminal session through the session itself, so the
    /// hand-off has no gap.
    pub(crate) fn sweep_closing_sessions(&self) {
        let (active, closing) = {
            let active = self.sessions.locked();
            let closing = self.closing_sessions.locked();
            let active: Vec<(String, Arc<Session>)> = active
                .iter()
                .map(|(id, s)| (id.clone(), Arc::clone(s)))
                .collect();
            let closing: Vec<(String, Arc<Session>)> = closing
                .iter()
                .flat_map(|(id, sessions)| {
                    sessions.iter().map(move |s| (id.clone(), Arc::clone(s)))
                })
                .collect();
            (active, closing)
        };
        // No table lock is held from here until the results are applied. An open session counts
        // as exited once its exit is recorded (no system call per session each tick); until then
        // its child holds the terminal session, whose id cannot be reused. Closing sessions, few
        // and short-lived, are asked directly.
        let exited_closing: Vec<(String, Arc<Session>)> = closing
            .into_iter()
            .filter(|(_, s)| s.exit_info().is_some())
            .collect();
        let unsettled: Vec<(String, Arc<Session>, Option<i32>)> = active
            .into_iter()
            .filter(|(_, s)| !s.leftovers_settled() && s.exit_recorded())
            .chain(
                exited_closing
                    .iter()
                    .filter(|(_, s)| !s.leftovers_settled())
                    .cloned(),
            )
            .map(|(id, s)| {
                let leader = s.leader_pid();
                (id, s, leader)
            })
            .collect();

        // Tracked members are rechecked with one system call each; the process table is read
        // only for a child that has just exited or a session whose known members are all gone,
        // at most once a second.
        let (tracked, due) = {
            let orphans = self.orphans.locked();
            let tracked: Vec<(i32, Vec<i32>)> = orphans
                .tracked
                .iter()
                .map(|(sid, o)| (*sid, o.members.clone()))
                .collect();
            let due = orphans
                .read_at
                .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(1));
            (tracked, due)
        };
        let tracked: Vec<(i32, Vec<i32>)> = tracked
            .into_iter()
            .map(|(sid, members)| {
                let members = members
                    .into_iter()
                    .filter(|&pid| crate::platform::process::session_of(pid) == Some(sid))
                    .collect();
                (sid, members)
            })
            .collect();
        let wanted: std::collections::HashSet<i32> = unsettled
            .iter()
            .filter_map(|(_, _, leader)| *leader)
            .chain(
                tracked
                    .iter()
                    .filter(|(_, members)| members.is_empty())
                    .map(|(sid, _)| *sid),
            )
            .collect();
        let read = (due && !wanted.is_empty()).then(|| {
            crate::platform::process::pids().map(|pids| {
                let mut found: HashMap<i32, Vec<i32>> = HashMap::new();
                for pid in pids {
                    if let Some(sid) = crate::platform::process::session_of(pid)
                        && wanted.contains(&sid)
                    {
                        found.entry(sid).or_default().push(pid);
                    }
                }
                found
            })
        });

        let retired = {
            let mut closing = self.closing_sessions.locked();
            let mut orphans = self.orphans.locked();
            if read.is_some() {
                orphans.read_at = Some(std::time::Instant::now());
            }
            for (sid, members) in tracked {
                let members = if members.is_empty() {
                    match &read {
                        Some(Some(found)) => found.get(&sid).cloned().unwrap_or_default(),
                        // Every process it knew of is gone, and the table cannot be read to
                        // find ones they started since: stop tracking rather than keep a stale
                        // session id indefinitely.
                        Some(None) => Vec::new(),
                        // Not due yet: keep it until the next read.
                        None => continue,
                    }
                } else {
                    members
                };
                if members.is_empty() {
                    orphans.tracked.remove(&sid);
                } else if let Some(o) = orphans.tracked.get_mut(&sid) {
                    o.members = members;
                }
            }
            // Settled under the orphan lock, which peer classification holds while it reads
            // these flags, together with the tracked entries they hand over to.
            for (id, session, leader) in unsettled {
                let Some(leader) = leader else {
                    session.settle_leftovers();
                    continue;
                };
                match &read {
                    Some(Some(found)) => {
                        let members = found.get(&leader).cloned().unwrap_or_default();
                        if members.is_empty() {
                            session.settle_leftovers();
                        } else if orphans.tracked.len() < MAX_SESSIONS
                            || orphans.tracked.contains_key(&leader)
                        {
                            orphans.tracked.insert(
                                leader,
                                Orphaned {
                                    session: id,
                                    members,
                                },
                            );
                            session.settle_leftovers();
                        }
                        // Full: stays unsettled, still placed through its session.
                    }
                    Some(None) => session.leftovers_read_failed(ORPHAN_READ_ATTEMPTS),
                    None => {}
                }
            }
            drop(orphans);

            // A closing session goes only once its leftovers are settled: until then it is what
            // places them.
            let mut retired = Vec::new();
            for (id, session) in exited_closing {
                if !session.leftovers_settled() {
                    continue;
                }
                let Some(sessions) = closing.get_mut(&id) else {
                    continue;
                };
                let Some(at) = sessions.iter().position(|s| Arc::ptr_eq(s, &session)) else {
                    continue;
                };
                retired.push(sessions.swap_remove(at));
                if sessions.is_empty() {
                    closing.remove(&id);
                }
            }
            retired
        };
        if !retired.is_empty() {
            let _ = std::thread::Builder::new()
                .name("seyal-close-reap".into())
                .spawn(move || drop(retired));
        }
    }

    pub(super) fn cleanup_ended_session_env(&self, id: &str) {
        self.pane_tree.locked().end(id);
        self.model.locked().release_pane(id);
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
            self.st.restored_untouched.locked().remove(id);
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

fn commit_pane_placement(
    model: &mut crate::layout::Model,
    session: &str,
    placement: &PanePlacement,
    held: &HeldIds,
    saved_host: crate::layout::SavedHost,
    environment: Option<String>,
) -> Result<PlacedSession, ErrorBody> {
    let (pane, tab) = match placement {
        PanePlacement::Split { anchor, dir } => {
            let tab = model
                .workspaces
                .iter()
                .flat_map(|workspace| &workspace.tabs)
                .find(|tab| {
                    tab.root.as_ref().is_some_and(|root| {
                        let mut panes = Vec::new();
                        root.panes(&mut panes);
                        panes.iter().any(|id| id == anchor)
                    })
                })
                .map(|tab| tab.id.clone())
                .ok_or_else(|| err("not_found", format!("no pane {anchor}")))?;
            // The pane id taken before ssh started (released with the session on failure).
            model.hold_pane(session, &held.pane);
            let pane = model
                .split(anchor, *dir, 0.5, session)
                .map_err(super::layout_call::le)?;
            (pane, tab)
        }
        PanePlacement::NewTab { anchor } => {
            let workspace = model
                .workspace_of_pane(anchor)
                .ok_or_else(|| err("not_found", format!("no pane {anchor}")))?;
            let tab = held
                .tab
                .clone()
                .ok_or_else(|| err("internal", "new-tab placement without a tab id"))?;
            model.hold_pane(session, &held.pane);
            let (tab, pane) = model
                .create_tab_held(&workspace, None, "ssh", session, tab)
                .map_err(super::layout_call::le)?;
            (pane, tab)
        }
    };
    let record = model
        .panes
        .iter_mut()
        .find(|entry| entry.id == pane)
        .ok_or_else(|| err("internal", "new saved-host pane was not recorded"))?;
    record.saved_host = Some(saved_host);
    record.environment = environment;
    Ok(PlacedSession { pane, tab })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_host_placement_parser_owns_layout_direction_and_validation() {
        assert!(matches!(
            PanePlacement::parse("p1".into(), "split", None),
            Ok(PanePlacement::Split {
                dir: crate::layout::Dir::Right,
                ..
            })
        ));
        assert!(matches!(
            PanePlacement::parse("p1".into(), "split", Some("down")),
            Ok(PanePlacement::Split {
                dir: crate::layout::Dir::Down,
                ..
            })
        ));
        assert!(matches!(
            PanePlacement::parse("p1".into(), "new_tab", None),
            Ok(PanePlacement::NewTab { .. })
        ));
        assert_eq!(
            PanePlacement::parse("p1".into(), "new_tab", Some("right"))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            PanePlacement::parse("p1".into(), "split", Some("left"))
                .unwrap_err()
                .code,
            "invalid_params"
        );
    }

    #[test]
    fn failed_saved_host_placement_rolls_back_quota_and_emits_no_partial_commit() {
        let rt = Runtime::new();
        let issued = rt
            .call(
                "token.issue",
                json!({"label":"placement test","kind":"agent","subject":"placement-test","scopes":["control"],"ttl_secs":600}),
            )
            .unwrap();
        let token = issued["token_id"].as_str().unwrap().to_string();
        let mut caller = crate::access::Caller::full();
        caller.scopes = vec!["control".into()];
        caller.token = Some(token.clone());
        let child_pid = Arc::new(std::sync::Mutex::new(None));
        *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
            let child_pid = Arc::clone(&child_pid);
            move |_, point, pid| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    *child_pid.lock().unwrap() = pid;
                }
            }
        }));
        let cursor = rt.last_seq();
        let error = crate::access::with_caller(Some(caller), || {
            rt.spawn_placed_session(
                "s900",
                &["/bin/sh".into(), "-c".into(), "exec sleep 30".into()],
                PanePlacement::Split {
                    anchor: "missing-pane".into(),
                    dir: crate::layout::Dir::Right,
                },
                crate::runtime::state::SessMeta {
                    pane_origin: Some(crate::runtime::state::PaneOrigin {
                        pack: "remote",
                        id: "h1".into(),
                        label: "saved".into(),
                        route: "h1|host".into(),
                    }),
                    host: Some("me@host".into()),
                    ..Default::default()
                },
            )
            .unwrap_err()
        });
        assert_eq!(error.code, "not_found");
        assert!(!rt.sessions.locked().contains_key("s900"));
        assert!(!rt.st.meta.locked().contains_key("s900"));
        assert!(rt.model.locked().panes.is_empty());
        assert!(rt.tokens().owned.get(&token).is_none_or(Vec::is_empty));
        assert!(
            rt.events_after(cursor, Duration::ZERO)
                .iter()
                .all(|event| event.kind != "session.created" && event.kind != "layout.changed")
        );
        let pid = child_pid
            .lock()
            .unwrap()
            .expect("unpublished child started");
        let until = Instant::now() + Duration::from_secs(3);
        while crate::platform::sys::exists(pid) {
            assert!(Instant::now() < until, "rejected child was not reaped");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = rt.shutdown(Duration::from_secs(1));
    }

    /// A program's DECSCUSR choice survives the configured default, however early it prints: the
    /// start is held after the fork until the engine has answered a query sent after the choice.
    #[test]
    fn the_default_cursor_never_overrides_a_shape_the_program_chose_first() {
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key": "term.cursor_style", "value": "underline"}),
        )
        .unwrap();
        let answered = crate::test_support::root().join(format!("cursor-{}", std::process::id()));
        let _ = std::fs::remove_file(&answered);
        *rt.session_start_checkpoint.locked() = Some(Arc::new({
            let answered = answered.clone();
            move |_, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    let until = Instant::now() + Duration::from_secs(30);
                    while !answered.exists() {
                        assert!(Instant::now() < until, "the program got no cursor report");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        }));
        // Bar, then a cursor position query: its 6-byte reply means both were processed.
        let script = format!(
            "stty raw -echo; printf '\\033[5 q\\033[6n'; dd bs=1 count=6 >/dev/null 2>&1; \
             : > '{}'; dd bs=1 count=1 >/dev/null 2>&1; printf CHOSEN; \
             dd bs=1 count=1 >/dev/null 2>&1; printf '\\033[0 qRESET'; exec sleep 30",
            answered.display()
        );
        let made = rt
            .call("session.create", json!({"argv": ["/bin/sh", "-c", script]}))
            .unwrap();
        let sid = made["session"].as_str().unwrap().to_string();
        // Each step is read from a screen published after the start finished.
        let step = |marker: &str| {
            rt.call("session.send_text", json!({"session": sid, "text": "g"}))
                .unwrap();
            let waited = rt
                .call(
                    "session.wait",
                    json!({"session": sid, "contains": marker, "timeout_ms": 30000}),
                )
                .unwrap();
            assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
            let v = rt.call("session.screen", json!({"session": sid})).unwrap();
            (v["cursor_style"].clone(), v["cursor_blink"].clone())
        };
        assert_eq!(step("CHOSEN"), (json!("bar"), json!(true)));
        assert_eq!(step("RESET").0, json!("underline"));
        let _ = std::fs::remove_file(&answered);
        let _ = rt.shutdown(Duration::from_secs(1));
    }

    #[test]
    fn metadata_tracks_real_detach_close_and_undo_lifecycle_actions() {
        let rt = Runtime::new();
        assert!(rt.st.meta.locked().is_empty());
        let first = rt
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        let first_session = first["session"].as_str().unwrap().to_string();
        let first_pane = first["pane"].as_str().unwrap().to_string();
        rt.st.meta.locked().get_mut(&first_session).unwrap().host =
            Some("saved-host-distinctive".into());
        assert!(rt.st.meta.locked().contains_key(&first_session));
        assert_eq!(
            rt.call("session.list", json!({})).unwrap()[0]["host"],
            "saved-host-distinctive"
        );

        rt.call("pane.detach", json!({"pane": first_pane})).unwrap();
        assert!(rt.st.meta.locked().contains_key(&first_session));
        assert!(rt.session(&first_session).is_some());
        rt.call("session.close", json!({"session": first_session}))
            .unwrap();
        assert!(rt.st.meta.locked().is_empty());

        let second = rt
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        let session = second["session"].as_str().unwrap().to_string();
        let pane = second["pane"].as_str().unwrap().to_string();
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
        let listing = rt.call("session.list", json!({})).unwrap();
        assert_eq!(
            listing
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["session"] == session)
                .unwrap()["origin"],
            "created"
        );

        let reopened = rt.call("pane.reopen", json!({})).unwrap();
        assert_eq!(reopened["session"], session);
        assert!(rt.st.meta.locked().contains_key(&session));
        let pane = reopened["pane"].as_str().unwrap();
        rt.call("pane.detach", json!({"pane": pane})).unwrap();
        assert!(rt.st.meta.locked().contains_key(&session));
        rt.call("session.close", json!({"session": session}))
            .unwrap();
        assert!(rt.st.meta.locked().is_empty());
        let _ = rt.shutdown(Duration::from_secs(1));
    }

    #[test]
    fn closing_a_workspace_with_kept_closed_sessions_prunes_the_last_metadata_reference() {
        let rt = Runtime::new();
        let created = rt
            .call("pane.new", json!({"argv":["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        let session = created["session"].as_str().unwrap().to_string();
        let pane = created["pane"].as_str().unwrap().to_string();
        let workspace = rt.model.locked().workspace_of_pane(&pane).unwrap();
        rt.st.meta.locked().get_mut(&session).unwrap().host =
            Some("metadata-survivor-check".into());
        rt.call("session.close", json!({"session":session}))
            .unwrap();
        assert!(
            rt.st.meta.locked().contains_key(&session),
            "pane still refers to the closed session"
        );
        rt.call(
            "workspace.close",
            json!({"workspace":workspace,"confirm":true,"keep_sessions":true}),
        )
        .unwrap();
        assert!(!rt.st.meta.locked().contains_key(&session));
        let _ = rt.shutdown(Duration::from_secs(1));
    }

    #[test]
    fn full_legacy_token_store_does_not_block_cold_restore_or_explicit_reissue() {
        let dir = crate::test_support::unique_dir("full-legacy-cold-restore");
        let rt = Runtime::with_state(Some(dir.join("layout.json")));
        let created = rt
            .call("pane.new", json!({"argv":["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        let session = created["session"].as_str().unwrap().to_string();
        rt.end_session(&session);
        let file = dir.join("ext/tokens.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let rows = (1..=crate::security::token::MAX_TOKENS)
            .map(|i| crate::security::token::Grant {
                id: format!("t{i}"),
                label: format!("session s{i}"),
                kind: "agent".into(),
                subject: format!("pane-session:s{i}"),
                scopes: vec!["input".into(), "read".into()],
                sessions: Some(vec![format!("s{i}")]),
                panes: None,
                hosts: None,
                expires: crate::security::token::now() + 600,
                revoked: false,
                hash: crate::security::token::hash(&format!("legacy-{i}")),
                profile: None,
                actions: None,
                single_use: false,
                used: false,
                policy_revision: Some(crate::policy::POLICY_REVISION),
                origin: None,
                protected: false,
                kube_contexts: None,
                families: None,
            })
            .collect::<Vec<_>>();
        std::fs::write(
            &file,
            serde_json::to_vec(&json!({"store_schema":1,"data":rows})).unwrap(),
        )
        .unwrap();
        *rt.st.tokens.locked() = crate::security::token::Tokens::load(Some(file.clone()));

        let restored = rt.cold_restore();
        assert!(
            restored["restored"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == &session),
            "{restored}"
        );
        assert!(rt.session(&session).is_some());
        assert_eq!(
            rt.tokens()
                .items
                .iter()
                .filter(|g| g.unusable_reason(crate::security::token::now())
                    == Some("ambiguous_legacy_pane"))
                .count(),
            crate::security::token::MAX_TOKENS
        );
        assert!(rt.tokens().items.iter().any(|g| matches!(&g.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == &session)));

        rt.call(
            "session.resume",
            json!({"session":session,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
        assert!(!rt.tokens().items.iter().any(|g| matches!(&g.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == &session)), "resume must retire the old injected credential without issuing a replacement");
        let list = rt.call("token.list", json!({})).unwrap();
        assert_eq!(
            list.as_array()
                .unwrap()
                .iter()
                .filter(|g| g["unusable_reason"] == "ambiguous_legacy_pane")
                .count(),
            crate::security::token::MAX_TOKENS
        );
        let _ = rt.shutdown(Duration::from_secs(1));
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn replacing_a_live_session_is_capped_and_keeps_the_old_process_closing_until_it_exits() {
        let rt = Runtime::new();
        let created = rt
            .call(
                "pane.new",
                json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
            )
            .unwrap();
        let session = created["session"].as_str().unwrap().to_string();
        rt.st.meta.locked().get_mut(&session).unwrap().origin = Some("restored");
        let filler = rt
            .call(
                "session.create",
                json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
            )
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
        let filler = rt.session(&filler).unwrap();
        let old = rt.session(&session).unwrap();
        let resume = json!({"session":session,"argv":["/bin/sh","-c","exec sleep 300"]});

        // Reach the cap with live closing entries; spawning 256 real children would be slow.
        let padding = MAX_SESSIONS - rt.occupied_session_count();
        rt.closing_sessions
            .locked()
            .insert("cap-padding".into(), vec![Arc::clone(&filler); padding]);
        assert_eq!(rt.occupied_session_count(), MAX_SESSIONS);
        let refused = rt.call("session.resume", resume.clone()).unwrap_err();
        assert_eq!(refused.code, "busy");
        assert!(Arc::ptr_eq(&rt.session(&session).unwrap(), &old));
        assert!(
            old.exit_info().is_none(),
            "a refused replacement ended the live child"
        );
        assert!(!rt.closing_sessions.locked().contains_key(&session));

        rt.closing_sessions.locked().remove("cap-padding");
        // The supervisor sweep may drop the entry as soon as the killed child exits, so observe
        // the closing table just before the old process is signalled.
        let published = Arc::new(std::sync::Mutex::new(None));
        *rt.session_end_checkpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new({
            let published = Arc::clone(&published);
            let old = Arc::clone(&old);
            move |rt: &Runtime, id: &str| {
                let held = rt
                    .closing_sessions
                    .locked()
                    .get(id)
                    .is_some_and(|closing| closing.iter().any(|s| Arc::ptr_eq(s, &old)));
                *published
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some((held, old.exit_info().is_none()));
            }
        }));
        rt.call("session.resume", resume).unwrap();
        *rt.session_end_checkpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        assert!(!Arc::ptr_eq(&rt.session(&session).unwrap(), &old));
        assert_eq!(
            *published
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            Some((true, true)),
            "the live replaced process must be closing before it is signalled"
        );

        let until = Instant::now() + Duration::from_secs(60);
        // Before the sweep, an exited closing entry takes no slot once its child lock is free.
        let freed = || rt.occupied_session_count() == rt.sessions.locked().len();
        while old.exit_info().is_none() || !freed() {
            assert!(Instant::now() < until, "replaced child kept its slot");
            std::thread::sleep(Duration::from_millis(10));
        }
        rt.sweep_closing_sessions();
        assert!(!rt.closing_sessions.locked().contains_key(&session));
        let _ = rt.shutdown(Duration::from_secs(1));
    }
}
