//! Background detection of agent processes in existing terminal sessions.
use super::*;

impl Runtime {
    /// The name the session's foreground process runs under (`ps comm`), read through a cache.
    pub(super) fn foreground_name(&self, sid: &str, fg: i32) -> Option<String> {
        let pid = u32::try_from(fg).ok()?;
        let exe = crate::platform::process::foreground_executable(pid, pid)?;
        if let Some((cached_fg, cached_exe, name)) = self.detect_names.locked().get(sid)
            && *cached_fg == fg
            && *cached_exe == exe
        {
            return Some(name.clone());
        }
        let name = crate::agents::discover::process_comm(fg)?;
        self.detect_names
            .locked()
            .insert(sid.to_string(), (fg, exe, name.clone()));
        Some(name)
    }

    /// Supervisor tick: auto-detect agents from foreground processes and create records.
    pub(crate) fn sweep_auto_detect(&self) {
        let enabled = self
            .settings
            .locked()
            .get("agents.autodetect")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !enabled {
            return;
        }
        let interval_ms = self.setting_u64("agents.detect_interval_ms", 1000);
        if interval_ms == 0 {
            return;
        }
        let mut last = self.last_auto_detect.locked();
        if last.elapsed() < Duration::from_millis(interval_ms) {
            return;
        }
        *last = Instant::now();
        drop(last);

        let manifest = self.x_inner(|i| i.manifest.active.clone());
        let sessions: Vec<String> = self.sessions.locked().keys().cloned().collect();
        let mut detected: HashMap<String, String> = HashMap::new();
        let live: std::collections::HashSet<String> = sessions.iter().cloned().collect();
        // Records this sweep itself made earlier (not a person's or an agent's own start). Read
        // here, before `agents` is locked below, so the two locks keep one order.
        let auto_names: std::collections::HashSet<String> =
            self.observed_agents.locked().values().cloned().collect();

        // A session an agent was started or registered on already has its agent: a record seen
        // from the foreground program would be a second one for the same pane, with its own
        // (unknown) state. The registered agent is the one; detection only fills the gaps.
        let registered: std::collections::HashSet<String> = {
            let observed: std::collections::HashSet<String> =
                self.observed_agents.locked().values().cloned().collect();
            self.agents
                .locked()
                .values()
                .filter(|a| !observed.contains(&a.name))
                .map(|a| a.session.clone())
                .collect()
        };

        'session_sweep: for sid in sessions {
            if registered.contains(&sid) {
                continue;
            }
            if let Ok(s) = self.get(&sid) {
                let (_, fg_pid) = s.pids();
                // The foreground group's leader. The kernel names its executable without a fork; the
                // name it runs under (a launcher link's name, which `ps` reports) costs one targeted
                // `ps`, asked only when the leader or its executable changed since the last sweep:
                // an idle shell at its prompt never forks anything.
                if let Some(fg) = fg_pid
                    && let Some(comm) = self.foreground_name(&sid, fg)
                {
                    // The one identification service: the executable, and for an interpreter or
                    // launcher its command line.
                    let found = crate::agents::identify::kind_of(
                        &manifest.manifest,
                        &comm,
                        || crate::agents::discover::process_args(fg),
                        None,
                    )
                    .map(|i| i.kind);
                    for kind in manifest.manifest.kinds.keys() {
                        if found.as_deref() == Some(kind.as_str()) {
                            let agent_name = format!("{}-{:x}", kind, fg as u32);
                            // An explicit start reserves this session from its placement return
                            // through publication. Hold the reservation set while publishing the
                            // observed map and record so a start cannot see one without the other.
                            let starting = self.agent_starting_sessions.locked();
                            if starting.contains(&sid) {
                                continue 'session_sweep;
                            }
                            let mut observed = self.observed_agents.locked();
                            let mut agents = self.agents.locked();
                            // Keep the old observed identity until its process is gone and any
                            // approval guard has cleared. A new label is not proof of retirement.
                            if observed
                                .get(&sid)
                                .is_some_and(|previous| previous != &agent_name)
                            {
                                continue 'session_sweep;
                            }
                            // One record per occupant: a session that already holds an agent (a
                            // manual start, a hook's registration) is that agent. A second record
                            // from the process name alone would show the same program twice.
                            if agents.values().any(|a| {
                                a.session == sid
                                    && a.name != agent_name
                                    && !auto_names.contains(&a.name)
                            }) {
                                break;
                            }
                            detected.insert(sid.clone(), agent_name.clone());
                            let inserted = !agents.contains_key(&agent_name);
                            if !agents.contains_key(&agent_name) {
                                let now = Instant::now();
                                let pane = self
                                    .model
                                    .locked()
                                    .panes
                                    .iter()
                                    .find(|p| p.session == sid)
                                    .map(|p| p.id.clone());
                                agents.insert(
                                    agent_name.clone(),
                                    crate::agent::Agent {
                                        run: self.provisional_run(&sid),
                                        name: agent_name.clone(),
                                        kind: kind.clone(),
                                        pane,
                                        session: sid.clone(),
                                        unplaced_start: false,
                                        discovered_pgid: Some(fg),
                                        parent: None,
                                        role: None,
                                        lifetime: crate::agent::Lifetime::Persistent,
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
                                        last_state: crate::agent::State::Unknown,
                                        last_display_state: crate::agent::State::Unknown,
                                        last_wait: None,
                                        wait_since: now,
                                        turn_record: Default::default(),
                                        conversation: Default::default(),
                                    },
                                );
                            }
                            let run_id = agents.get(&agent_name).map(|agent| {
                                self.register_run(agent, "observed");
                                agent.run.id.clone()
                            });
                            observed.insert(sid.clone(), agent_name.clone());
                            drop(agents);
                            drop(observed);
                            drop(starting);
                            if inserted {
                                self.emit(
                                    "agent.detected",
                                    json!({
                                        "agent": agent_name,
                                        "kind": kind,
                                        "session": sid,
                                        "run_id":run_id,
                                        "source": "observed",
                                        // The program's name matched; nothing on screen was
                                        // checked and nothing was reported. Not authority.
                                        "evidence": "process_name",
                                    }),
                                );
                                #[cfg(test)]
                                self.checkpoint_agent_detect_after_insert(&sid, &agent_name);
                            }
                            break;
                        }
                    }
                }
            }
        }

        self.detect_names
            .locked()
            .retain(|sid, _| live.contains(sid));
        // Ending a record deletes its mail and delegations, so missing the program once is not
        // enough: while its process lives (suspended, or a lookup that failed) the record stays.
        // The name ends in the process id it was detected with.
        for (sid, name) in self.observed_agents.locked().iter() {
            let alive = name
                .rsplit_once('-')
                .and_then(|(_, hex)| u32::from_str_radix(hex, 16).ok())
                .is_some_and(|pid| crate::platform::sys::exists(pid as i32));
            if alive
                && live.contains(sid)
                && !detected.contains_key(sid)
                && self
                    .agents
                    .locked()
                    .get(name)
                    .is_some_and(|a| a.session == *sid)
            {
                detected.insert(sid.clone(), name.clone());
            }
        }
        let _dispatch = self.defer_dispatch();
        {
            let mut observed = self.observed_agents.locked();
            let agents = self.agents.locked();
            detected
                .retain(|sid, name| agents.get(name).is_some_and(|agent| agent.session == *sid));
            let gone: Vec<(String, String)> = observed
                .iter()
                .filter(|(_, name)| !detected.values().any(|n| n == *name))
                .map(|(sid, name)| (sid.clone(), name.clone()))
                .collect();
            drop(agents);
            // Serialize retirement with explicit starts, which take observed_agents first.
            let mut deferred = HashMap::new();
            for (sid, agent_name) in gone {
                match self.finish_observed_agent(&agent_name, &sid) {
                    Ok(true) => self.emit(
                        "agent.removed",
                        json!({
                            "agent": agent_name,
                            "source": "observed",
                        }),
                    ),
                    Ok(false) => {
                        deferred.insert(sid, agent_name);
                    }
                    Err(_) => {}
                }
            }
            detected.extend(deferred);
            *observed = detected;
        }
    }
}
