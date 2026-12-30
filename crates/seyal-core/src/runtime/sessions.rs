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

/// The ended session a new one takes the place of, in the pane that shows it, and what the pane
/// carries from now on. The new session is held at its start until `Session::release`.
pub(crate) struct Replacing<'a> {
    pub old: &'a str,
    pub pane: &'a str,
    pub environment: Option<String>,
    pub saved_host: Option<crate::layout::SavedHost>,
}

/// Puts a new session into its pane. Runs under the session table, token table and model locks of
/// the publication, so it takes none of them; an error publishes nothing.
pub(crate) type AttachPane<'a> =
    Box<dyn FnOnce(&mut crate::layout::Model, &str) -> Result<(), ErrorBody> + 'a>;

/// What a session's publication announces and attaches in the same step, so that a concurrent
/// close always comes after it.
enum Publish<'a> {
    /// A restored or resumed session keeps its id: the caller says what happened to it.
    Known,
    /// `session.created`, with the pane a layout action makes for the session, if any.
    Created(Option<AttachPane<'a>>),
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
        self.new_session_for_with_meta(
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            PaneRef::None,
            crate::runtime::state::SessMeta::default(),
            None,
        )
    }

    /// Like `new_session_with`, for a session a layout action shows in a pane: `attach` puts it
    /// there in the step that publishes it, so nobody can close the session in between. When
    /// `attach` refuses, the program is ended and no session was ever created.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per child launch field plus the pane it goes to"
    )]
    pub(crate) fn new_session_in_pane<'a>(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        origin: Option<&'static str>,
        attach: impl FnOnce(&mut crate::layout::Model, &str) -> Result<(), ErrorBody> + 'a,
    ) -> Result<String, ErrorBody> {
        self.new_session_for_with_meta(
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            pane,
            crate::runtime::state::SessMeta {
                origin,
                ..Default::default()
            },
            Some(Box::new(attach)),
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
            None,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per child launch field plus metadata published with the session"
    )]
    fn new_session_for_with_meta(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        cwd: Option<&Path>,
        extra_env: &[(String, String)],
        pane: PaneRef<'_>,
        metadata: crate::runtime::state::SessMeta,
        attach: Option<AttachPane<'_>>,
    ) -> Result<String, ErrorBody> {
        self.refuse_layout_if_handed_off()?;
        if self.occupied_session_count() >= self.max_sessions() {
            return Err(err("busy", "too many sessions"));
        }
        self.grant_kind_admit("session")?;
        let id = self.reserve_session_id()?;
        // `session.created` is logged under the publication's locks and dispatched when this
        // returns, with none of them held.
        let _late_dispatch = self.defer_dispatch();
        self.spawn_session_transaction(
            &id,
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            pane,
            metadata,
            None,
            None,
            None,
            Publish::Created(attach),
        )?;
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

    /// A new session that takes the slot and the pane of one that has ended (`replacing`): at
    /// `core.max_sessions` it needs no free one. Publishing it, giving it the pane and retiring
    /// the ended session are one step under the same locks; a failure publishes nothing and
    /// leaves the old session in place.
    pub(crate) fn new_session_replacing(
        &self,
        argv: &[String],
        cols: Option<u16>,
        rows: Option<u16>,
        metadata: crate::runtime::state::SessMeta,
        replacing: Replacing<'_>,
    ) -> Result<String, ErrorBody> {
        self.refuse_layout_if_handed_off()?;
        self.grant_kind_admit("session")?;
        self.admit_replacement(&replacing)?;
        let id = self.reserve_session_id()?;
        self.spawn_session_transaction(
            &id,
            argv,
            cols,
            rows,
            None,
            &[],
            // As the open it repeats (`spawn_placed_session`): no Seyal context or credential.
            PaneRef::Uncredentialed,
            metadata,
            None,
            None,
            Some(replacing),
            Publish::Created(None),
        )?;
        Ok(id)
    }

    /// What would refuse a replacement, looked at before its program is started. Publication
    /// looks again.
    fn admit_replacement(&self, replacing: &Replacing<'_>) -> Result<(), ErrorBody> {
        let cap = self.max_sessions();
        {
            let sessions = self.sessions.locked();
            let ended = sessions.get(replacing.old);
            let freed = ended.is_some_and(|old| old.exited_now());
            if self.occupied_session_count_with_active(&sessions) - usize::from(freed) >= cap {
                return Err(err("busy", "too many sessions"));
            }
        }
        let shown = |p: &crate::layout::Pane| p.id == replacing.pane && p.session == replacing.old;
        if !self.model.locked().panes.iter().any(shown) {
            return Err(err("not_found", format!("no pane {}", replacing.pane)));
        }
        Ok(())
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
            id,
            argv,
            cols,
            rows,
            cwd,
            extra_env,
            pane,
            metadata,
            incumbent,
            None,
            None,
            Publish::Known,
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
            None,
            Publish::Created(None),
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
        replacing: Option<Replacing<'_>>,
        publish: Publish<'_>,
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
        self.remember_launch(id, &env);
        // Core decides the colours, so a program that asks for them right away gets the answer
        // (a client that draws re-applies the same theme).
        let theme = self.start_theme();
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
        let agent_wait = Arc::clone(&self.agent_wait);
        let agent_wait_session = id.to_owned();
        let bell = Arc::clone(&self.screens.bell);
        let cursor = self.cursor_default();
        let rebind = replacing.map(|r| (r.old, r.pane, r.environment, r.saved_host));
        let replaces = rebind.as_ref().map(|r| r.0);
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
                // A replacement's output waits until the old lines are above it.
                hold: rebind.is_some(),
            },
            move || {
                // Runs on the session's engine thread: never with a runtime lock held.
                crate::lockrank::assert_none_held("a session output callback");
                agent_wait.publish_session(&agent_wait_session);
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
        let edits_layout = placement.is_some() || rebind.is_some();
        let mut credential_sessions = vec![id.to_owned()];
        if let Some((old, ..)) = rebind.as_ref() {
            credential_sessions.push((*old).to_owned());
        }
        credential_sessions.sort();
        credential_sessions.dedup();
        let pane_token_ids = self
            .pane_token_ids(&credential_sessions)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        let pane_effect_gates = pane_token_ids
            .iter()
            .map(|token_id| self.tokens().effect_gate(token_id))
            .collect::<Vec<_>>();
        let _pane_effect_guards = pane_effect_gates
            .iter()
            .map(|gate| gate.lock().unwrap_or_else(|p| p.into_inner()))
            .collect::<Vec<_>>();
        #[cfg(test)]
        self.checkpoint_session_start(
            crate::runtime::SessionStartCheckpoint::PaneTokenGatesAcquired,
            s.pids().0.and_then(|pid| i32::try_from(pid).ok()),
        );
        let _late_dispatch = edits_layout.then(|| self.defer_dispatch());
        let layout_gate = edits_layout.then(|| {
            self.st
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        if edits_layout && let Err(error) = self.refuse_layout_if_handed_off() {
            drop(layout_gate);
            drop(_pane_effect_guards);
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
            drop(_pane_effect_guards);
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
        // The slot of the ended session this one replaces, counted under the same lock.
        let freed = replaces.is_some_and(|old| m.get(old).is_some_and(|s| s.exited_now()));
        if occupied - usize::from(freed) >= session_cap && (!m.contains_key(id) || replacing_live) {
            drop(m);
            drop(layout_gate);
            drop(_pane_effect_guards);
            self.cleanup_unpublished_session(id, pane_token.as_deref());
            rejected_permit.dispose(s);
            return Err(err("busy", "too many sessions"));
        }
        let live: std::collections::HashSet<String> = m.keys().cloned().collect();
        let mut tokens = self.tokens();
        let current_pane_token_ids = tokens
            .items
            .iter()
            .filter(|grant| {
                matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if credential_sessions.contains(owner))
            })
            .map(|grant| grant.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        if current_pane_token_ids != pane_token_ids {
            drop(tokens);
            drop(m);
            drop(layout_gate);
            drop(_pane_effect_guards);
            if incumbent.is_none() {
                self.cleanup_unpublished_session(id, pane_token.as_deref());
            }
            rejected_permit.dispose(s);
            return Err(err(
                "conflict",
                "pane credentials changed while the session was being published",
            ));
        }
        let newly_reserved = match self.admit_session_publication(&mut tokens, &live, id) {
            Ok(newly_reserved) => newly_reserved,
            Err(error) => {
                drop(tokens);
                drop(m);
                drop(layout_gate);
                drop(_pane_effect_guards);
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
                drop(_pane_effect_guards);
                if incumbent.is_none() {
                    self.cleanup_unpublished_session(id, pane_token.as_deref());
                }
                rejected_permit.dispose(s);
                return Err(error);
            }
            tokens = self.tokens();
            let current_pane_token_ids = tokens
                .items
                .iter()
                .filter(|grant| {
                    matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if credential_sessions.contains(owner))
                })
                .map(|grant| grant.id.clone())
                .collect::<std::collections::BTreeSet<_>>();
            if current_pane_token_ids != pane_token_ids {
                self.rollback_session_publication(&mut tokens, id, newly_reserved);
                drop(tokens);
                drop(m);
                drop(layout_gate);
                drop(_pane_effect_guards);
                if incumbent.is_none() {
                    self.cleanup_unpublished_session(id, pane_token.as_deref());
                }
                rejected_permit.dispose(s);
                return Err(err(
                    "conflict",
                    "pane credentials changed during consent revalidation",
                ));
            }
            let reserved = tokens.owned.get(&opt_in).is_some_and(|entries| {
                entries
                    .iter()
                    .any(|entry| entry.0 == "session" && entry.1 == id)
            });
            if !reserved {
                drop(tokens);
                drop(m);
                drop(layout_gate);
                drop(_pane_effect_guards);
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
        let (created, attach) = match publish {
            Publish::Known => (false, None),
            Publish::Created(attach) => (true, attach),
        };
        let mut model = (edits_layout || attach.is_some()).then(|| self.model.locked());
        let placement_commit = match (placement.as_ref(), model.as_mut()) {
            (Some((target, held)), Some(model)) => {
                // A pane that only names a host (`remote.open_typed`) is not a saved-host pane.
                let typed = metadata.pane_origin.is_none() && metadata.host.is_some();
                let saved = (!typed).then(|| crate::layout::SavedHost {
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
                });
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
        // The pane must still show the session being replaced.
        let placement_commit = placement_commit.and_then(|placed| match &rebind {
            Some((old, pane, ..))
                if !model.as_ref().is_some_and(|model| {
                    model
                        .panes
                        .iter()
                        .any(|p| p.id == *pane && p.session == *old)
                }) =>
            {
                Err(err("not_found", format!("no pane {pane}")))
            }
            _ => Ok(placed),
        });
        let placement_commit =
            placement_commit.and_then(|placed| match (attach, model.as_deref_mut()) {
                (Some(attach), Some(model)) => attach(model, id).map(|()| placed),
                _ => Ok(placed),
            });
        let placement_result = match placement_commit {
            Ok(result) => result,
            Err(error) => {
                self.rollback_session_publication(&mut tokens, id, newly_reserved);
                drop(model);
                drop(tokens);
                drop(m);
                drop(layout_gate);
                drop(_pane_effect_guards);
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
        let mut retired_credentials =
            tokens.replace_pane_credentials_in_memory(id, pane_token.as_deref());
        if let Some((old, ..)) = rebind.as_ref() {
            retired_credentials += tokens.remove_pane_sessions_in_memory(&[(*old).to_owned()]);
        }
        drop(_pane_effect_guards);
        // The pane moves to the new session and the old one leaves the table in this same step.
        let mut retired_session = None;
        if let Some((old, pane, environment, saved_host)) = rebind {
            if let Some(model) = model.as_mut()
                && let Some(record) = model.panes.iter_mut().find(|p| p.id == pane)
            {
                record.session = id.to_string();
                record.environment = environment;
                record.saved_host = saved_host;
            }
            let ended = m.remove(old);
            if let Some(ended) = &ended {
                self.closing_sessions
                    .locked()
                    .entry(old.to_string())
                    .or_default()
                    .push(Arc::clone(ended));
            }
            retired_session = Some((old.to_string(), ended));
        }
        // The metadata table is unranked and never takes the session lock. Publish metadata in
        // the same transaction so readers cannot observe a live session without its launch data.
        let mut table = self.st.meta.locked();
        table.insert(id.to_string(), metadata);
        drop(table);
        if created {
            // Logged while the session table is still locked, so `session.closed` of a concurrent
            // close always comes after it. Its callbacks are deferred until the locks are gone.
            self.emit("session.created", json!({"session": id}));
        }
        drop(model);
        drop(tokens);
        drop(m);
        #[cfg(test)]
        self.checkpoint_session_start(crate::runtime::SessionStartCheckpoint::Published, None);
        if let Some(old) = replaced {
            #[cfg(test)]
            self.checkpoint_session_end(id);
            old.terminate();
            drop(old);
        }
        if edits_layout {
            self.st
                .revision
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.save_layout();
            let action = match retired_session {
                Some(_) => "remote.reopen_session",
                None => "remote.open_session",
            };
            self.emit("layout.changed", json!({ "action": action }));
        }
        drop(layout_gate);
        if let Some((old, ended)) = retired_session {
            if retired_credentials > 0 {
                self.tokens().save_current();
            }
            self.packs.on_session_end(self, &old);
            self.finish_ended_session(&old, ended);
        } else if retired_credentials > 0 {
            self.tokens().save_current();
        }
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
        let (ended, retired_credentials) = loop {
            let credential_sessions = vec![id.to_owned()];
            let pane_token_ids = self
                .pane_token_ids(&credential_sessions)
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>();
            let pane_effect_gates = pane_token_ids
                .iter()
                .map(|token_id| self.tokens().effect_gate(token_id))
                .collect::<Vec<_>>();
            let pane_effect_guards = pane_effect_gates
                .iter()
                .map(|gate| gate.lock().unwrap_or_else(|p| p.into_inner()))
                .collect::<Vec<_>>();
            let mut sessions = self.sessions.locked();
            let mut tokens = self.tokens();
            let current_pane_token_ids = tokens
                .items
                .iter()
                .filter(|grant| {
                    matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == id)
                })
                .map(|grant| grant.id.clone())
                .collect::<std::collections::BTreeSet<_>>();
            if current_pane_token_ids != pane_token_ids {
                drop(tokens);
                drop(sessions);
                drop(pane_effect_guards);
                continue;
            }
            let retired = tokens.remove_pane_sessions_in_memory(&credential_sessions);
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
            drop(tokens);
            drop(sessions);
            drop(pane_effect_guards);
            break (ended, retired);
        };
        if retired_credentials > 0 {
            self.tokens().save_current();
        }
        self.finish_ended_session(id, ended);
    }

    /// What ending a session still needs once it is out of the table.
    fn finish_ended_session(&self, id: &str, ended: Option<Arc<Session>>) {
        #[cfg(test)]
        if ended.is_some() {
            self.checkpoint_session_end(id);
        }
        // Every way a session ends comes through here (its own close, its pane's, tab's or
        // workspace's, an expired undo), so nothing kept for it outlives it. Before the program
        // is stopped: a capture file is finished by the reply.
        self.sx
            .modes
            .locked()
            .retain(|key, _| key.rsplit('\0').next() != Some(id));
        self.packs.on_session_forget(self, id);
        if let Some(session) = &ended {
            session.terminate();
        }
        self.cleanup_ended_session_env(id);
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

    /// Keeps the sessions of a closed tab for the undo window, as one group that one reopen brings
    /// back. The oldest groups go first when the queue is full, always whole.
    pub(super) fn keep_closed_tab(&self, entries: Vec<ClosedPane>) {
        let evicted = {
            let mut q = self.undo_closed.locked();
            q.extend(entries);
            let mut gone = Vec::new();
            while q.len() > MAX_UNDO_CLOSED {
                let Some(first) = q.pop_front() else { break };
                let tab = first.tab_info.is_some().then(|| first.tab.clone());
                gone.push(first);
                if let Some(tab) = tab {
                    while q
                        .front()
                        .is_some_and(|c| c.tab_info.is_some() && c.tab == tab)
                    {
                        gone.extend(q.pop_front());
                    }
                }
            }
            gone
        };
        for old in evicted {
            self.end_session(&old.pane.session);
            self.prune_session_meta(&old.pane.session);
        }
    }

    /// The undo entries of panes closed one by one out of `tab`, regrouped as the closed tab's own,
    /// when together they are exactly the panes its layout had. Anything else stays where it is.
    pub(super) fn take_closed_panes_of_tab(&self, tab: &str, place: &ClosedTab) -> Vec<ClosedPane> {
        let mut q = self.undo_closed.locked();
        let mine = |c: &ClosedPane| c.tab == tab && c.tab_info.is_none();
        let Some(first) = q.iter().find(|c| mine(c)) else {
            return Vec::new();
        };
        let mut wanted = Vec::new();
        if let Some(root) = &first.before.root {
            root.panes(&mut wanted);
        }
        let mut have: Vec<String> = q.iter().filter(|c| mine(c)).map(|c| c.pane.id.clone()).collect();
        wanted.sort();
        have.sort();
        if wanted != have {
            return Vec::new();
        }
        let before = first.before.clone();
        let (taken, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *q).into_iter().partition(|c| mine(c));
        *q = rest.into();
        taken
            .into_iter()
            .map(|mut c| {
                c.before = before.clone();
                c.tab_info = Some(place.clone());
                c
            })
            .collect()
    }

    /// Brings back the tab whose last entry is `last`, with every pane it had. All of its sessions
    /// must still be alive: a tab with a pane missing is dropped instead of coming back half.
    pub(super) fn reopen_tab(&self, last: ClosedPane) -> Result<Value, ErrorBody> {
        let mut group = vec![last];
        {
            let mut q = self.undo_closed.locked();
            while q.back().is_some_and(|c| {
                c.tab_info.is_some() && c.tab == group[0].tab
            }) {
                group.extend(q.pop_back());
            }
        }
        group.reverse();
        let live = {
            let sessions = self.sessions.locked();
            group
                .iter()
                .all(|c| sessions.contains_key(&c.pane.session))
        };
        if !live {
            for c in &group {
                self.end_session(&c.pane.session);
                self.prune_session_meta(&c.pane.session);
            }
            return Err(err("not_found", "closed tab session has expired"));
        }
        let Some(info) = group[0].tab_info.clone() else {
            return Err(err("not_found", "no closed tab to reopen"));
        };
        let tab = group[0].before.clone();
        let panes = group.iter().map(|c| c.pane.clone()).collect::<Vec<_>>();
        let restored = self.model.locked().restore_closed_tab(
            &info.workspace,
            info.index,
            tab.clone(),
            info.kept_empty.as_ref(),
            panes,
        );
        if let Err(e) = restored {
            self.undo_closed.locked().extend(group);
            return Err(super::layout_call::le(e));
        }
        self.save_layout();
        Ok(json!({
            "tab": tab.id,
            "panes": group.iter().map(|c| c.pane.id.clone()).collect::<Vec<_>>(),
            "pane": group[0].pane.id,
            "session": group[0].pane.session,
        }))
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
    saved_host: Option<crate::layout::SavedHost>,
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
    record.saved_host = saved_host;
    record.environment = environment;
    Ok(PlacedSession { pane, tab })
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
