//! Validate, place and publish one explicit PTY occupancy.
use super::*;

impl Runtime {
    pub(crate) fn start_agent_pty(
        self: &Arc<Self>,
        p: Value,
        launch: Option<crate::agents::launch::Resolved>,
        takeover_session: Option<&str>,
        automatic_name: bool,
    ) -> CallResult {
        self.grant_work_admit()?;
        let mut a: Start = params(p)?;
        if !valid_name(&a.name) {
            return Err(err(
                "invalid_params",
                "name must match [a-z][a-z0-9_-]{0,31}",
            ));
        }
        if let Some(cwd) = a.place.cwd.as_deref() {
            if !std::path::Path::new(cwd).is_absolute() {
                return Err(err(
                    "invalid_params",
                    "cwd must be an existing absolute directory",
                ));
            }
            let canonical = std::fs::canonicalize(cwd).map_err(|_| {
                err(
                    "invalid_params",
                    "cwd must be an existing absolute directory",
                )
            })?;
            if !canonical.is_dir() {
                return Err(err(
                    "invalid_params",
                    "cwd must be an existing absolute directory",
                ));
            }
            let authorized = self.authorize_repo(&canonical)?;
            let authorized = std::fs::canonicalize(authorized)
                .map_err(|_| err("stale", "authorized cwd changed before launch"))?;
            if authorized != canonical {
                return Err(err("stale", "authorized cwd changed before launch"));
            }
            a.place.cwd = Some(canonical.to_string_lossy().into_owned());
        }
        if self.agents.locked().contains_key(&a.name) {
            return Err(err("conflict", format!("agent {} already exists", a.name)));
        }
        // The agent in the caller's own pane may have no record yet: it gets one below,
        // once something started.
        let own = self
            .caller_agent()
            .filter(|c| a.parent.as_ref() == Some(&c.name));
        let parent_run = a
            .parent
            .as_ref()
            .and_then(|n| self.agents.locked().get(n).map(|a| a.run.clone()));
        if let Some(parent) = &a.parent
            && own.is_none()
            && parent_run.is_none()
        {
            return Err(err("not_found", format!("no parent agent {parent}")));
        }
        let launching_identity = crate::agents::runs::launching_identity()?;
        let is_continuation = launching_identity.is_some();
        let run_id = launching_identity
            .as_ref()
            .map(|identity| identity.id.clone())
            .map_or_else(crate::agents::runs::launching_id, Ok)?;
        let launch = match launch {
            Some(resolved) => resolved,
            None => self.launch_for(&a.kind, a.argv.as_deref(), a.resume.as_deref())?,
        };
        let unplaced_start = a.place.placement.is_none() && a.place.workspace.is_none();
        let placed = if let Some(pane) = self.take_held_closed_agent_pane(&a.name) {
            let cwd = a.place.cwd.as_deref().map(std::path::Path::new);
            let session = self.start_held_closed_session(&launch.argv, cwd, &pane)?;
            // The staged pane becomes visible when the whole tab is published.
            crate::agents::lifecycle::Placed {
                session,
                pane: None,
                placement: None,
            }
        } else {
            a.place.request_parent.clone_from(&a.parent);
            self.place_agent(&a.name, &launch, &a.place, automatic_name)?
        };
        #[cfg(test)]
        self.checkpoint_agent_start_after_place(&placed.session);
        let (sid, pane) = (placed.session, placed.pane);
        // Without a pane of the layout, the agent keeps the id held for it: its hooks report
        // through it, and it is the id the agent gets when it is shown.
        let held = self.model.locked().reserved_pane(&sid).map(str::to_owned);
        let agent_pane = pane.clone().or(held);
        let continuation_pane = pane.clone();
        let _starting = self.reserve_agent_start(&sid);
        let now = Instant::now();
        // Decide occupancy through publication, following the shared lock order.
        let mut observed = self.observed_agents.locked();
        let mut agents = self.agents.locked();
        let parent_changed = a.parent.as_ref().is_some_and(|n| {
            (own.is_none() || parent_run.is_some())
                && agents.get(n).map(|a| &a.run) != parent_run.as_ref()
        });
        if parent_changed
            || agents
                .get(&a.name)
                .is_some_and(|existing| existing.session != sid)
        {
            drop(agents);
            drop(observed);
            match &pane {
                Some(p) => {
                    let _ =
                        self.call_implied("pane.terminate", json!({"pane": p, "confirm": true}));
                }
                None => self.end_session(&sid),
            }
            if parent_changed {
                return Err(err("agent_replaced", "the launching parent was replaced"));
            }
            return Err(err("conflict", format!("agent {} already exists", a.name)));
        }
        // Pane reports can create an unindexed record. Promote any provisional record
        // for this exact session in place so reports and approval facts stay on the same
        // occupant. The session reservation prevents a discovery insert racing this.
        let occupant = agents
            .values()
            .find(|agent| agent.session == sid)
            .map(|agent| agent.name.clone());
        if let Some(old_name) = &occupant {
            if old_name != &a.name {
                self.rename_agent_locked(&mut agents, old_name, &a.name)?;
            }
            let agent = agents
                .get_mut(&a.name)
                .ok_or_else(|| err("conflict", "the pane occupant changed"))?;
            if agent.kind != a.kind {
                agent.provider_session = None;
                agent.observed_provider_session = None;
                agent.transcript = None;
                self.clear_hook_join(&agent.name, &agent.session);
                agent.kind = a.kind.clone();
            }
            agent.pane = agent_pane.clone();
            agent.unplaced_start = unplaced_start;
            agent.discovered_pgid = None;
            agent.role = a.role.clone();
            agent.lifetime = a.lifetime;
        } else {
            agents.insert(
                a.name.clone(),
                Agent {
                    run: launching_identity.clone().unwrap_or_else(|| {
                        crate::agents::runs::Identity::new(run_id.clone(), parent_run.as_ref())
                    }),
                    name: a.name.clone(),
                    kind: a.kind,
                    pane: agent_pane,
                    unplaced_start,
                    session: sid.clone(),
                    discovered_pgid: None,
                    parent: None,
                    role: a.role,
                    lifetime: a.lifetime,
                    report: None,
                    approval_guard: None,
                    submission_generation: 0,
                    report_generation: 0,
                    submission_report: None,
                    submission_seq: 0,
                    awaiting_reported_idle: false,
                    reported_work: None,
                    completion_emitted: false,
                    provider_session: None,
                    observed_provider_session: None,
                    transcript: None,
                    created: now,
                    state_since: now,
                    state_since_ms: crate::agents::now_ms(),
                    observed_work_ended: None,
                    last_state: State::Unknown,
                    last_display_state: State::Unknown,
                    last_wait: None,
                    wait_since: now,
                    turn_record: Default::default(),
                    conversation: Default::default(),
                },
            );
        }
        let parent = match &own {
            Some(caller) => {
                Some(self.register_pane_agent_locked(&mut agents, &caller.pane, &caller.session))
            }
            None if let Some(identity) = &launching_identity => {
                identity.parent.as_ref().and_then(|parent_run| {
                    agents
                        .values()
                        .find(|agent| agent.run.id == *parent_run)
                        .map(|agent| agent.name.clone())
                })
            }
            None => a.parent.clone(),
        };
        let run = launching_identity.unwrap_or_else(|| {
            crate::agents::runs::Identity::new(
                run_id,
                parent.as_ref().and_then(|n| agents.get(n)).map(|a| &a.run),
            )
        });
        if let Some(agent) = agents.get_mut(&a.name) {
            agent.run = run.clone();
            agent.parent = parent;
            if let Some(provider_session) = takeover_session.or(a.resume.as_deref()) {
                agent.bind_control_session(provider_session.to_owned());
            }
            let starter = if own.is_some() {
                "pane"
            } else if crate::access::current().is_grant() {
                "grant"
            } else if agent.parent.is_some() {
                "parent"
            } else {
                "person"
            };
            self.publish_run(agent, starter);
        }
        if is_continuation {
            self.complete_acp_takeover(&run.id, &sid, continuation_pane.as_deref())?;
        }
        observed.remove(&sid);
        drop(agents); // the new name and its Core / pack state become visible together.
        drop(observed);
        if let Some(old_name) = occupant.filter(|old| old != &a.name) {
            self.emit(
                "agent.removed",
                json!({"agent": old_name, "replaced_by": a.name}),
            );
        }
        self.flush_run(&run.id);
        self.emit(
            "agent.started",
            json!({"agent": a.name, "session":sid, "run_id":run.id}),
        );
        let session = self.agents.locked().get(&a.name).map(|x| x.session.clone());
        self.note_owned("agent", &a.name, session);
        let mut result = self.agent_json(&a.name, false, None)?;
        if let Some(placement) = placed.placement {
            result["placement"] = json!(placement);
        }
        Ok(result)
    }
}
