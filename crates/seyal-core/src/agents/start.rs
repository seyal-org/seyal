use super::*;

impl Runtime {
    pub(super) fn ext_start(self: &Arc<Self>, mut p: Value) -> CallResult {
        let (driver, decision) = self.choose_driver(&p, &p["driver"], None)?;
        let supplied_name = if p["name"].is_null() {
            p["agent_name"].as_str()
        } else {
            p["name"].as_str()
        };
        let automatic_name = supplied_name.is_none_or(str::is_empty);
        self.start_defaults(&mut p)?;
        launch::bind_name(self, p["name"].as_str().unwrap_or_default())?;
        if driver == drivers::Driver::Acp {
            return self.launch_structured(p);
        }
        let made = p["worktree_created"].clone();
        let mut started = self.ext_start_made(p);
        if automatic_name && let Ok(reply) = &started {
            self.remember_automatic_agent_name(reply);
        }
        if let (Ok(reply), Some(note)) = (&mut started, decision) {
            reply["driver_note"] = json!(note);
        }
        // A worktree made for a start that then failed goes again (it is new and clean; its
        // branch stays), so the same request can be retried as it is.
        if started.is_err()
            && let (Some(repo), Some(name)) = (made["repo"].as_str(), made["name"].as_str())
        {
            let _ = self.call("worktree.remove", json!({"repo": repo, "name": name}));
        }
        started
    }

    pub(in crate::agents) fn ext_start_pane_acp_task(
        self: &Arc<Self>,
        mut p: Value,
        permit: acp::managed::PaneTaskGrant,
    ) -> CallResult {
        let (driver, _) = self.choose_driver(&p, &p["driver"], Some(&permit))?;
        if driver != drivers::Driver::Acp {
            return Err(err("unsupported_driver", "pane task grant requires ACP"));
        }
        self.start_defaults(&mut p)?;
        launch::bind_name(self, p["name"].as_str().unwrap_or_default())?;
        self.launch_structured_task(p, Some(permit))
    }

    fn ext_start_made(self: &Arc<Self>, p: Value) -> CallResult {
        self.ext_start_made_with_run(p, None, None)
    }

    pub(crate) fn ext_start_made_with_run(
        self: &Arc<Self>,
        p: Value,
        stable_identity: Option<&runs::Identity>,
        takeover_session: Option<&str>,
    ) -> CallResult {
        let prompt = p["prompt"].as_str().map(String::from);
        let name = p["agent_name"]
            .as_str()
            .or_else(|| p["name"].as_str())
            .unwrap_or("")
            .to_string();
        let prior_session = self.agents.locked().get(&name).map(|a| a.session.clone());
        // Validate the program before anything starts: it must exist and be runnable, and the
        // arguments must be sane. A kind's own command is checked the same way.
        let explicit = launch::explicit_argv(&p["argv"])?;
        // Resolved once, here, and handed on as the argv to run: what is checked is what starts.
        // A kind that cannot be resolved (no command, no argv) is left to `agent.start`, which
        // reports it; a resume request that cannot be resolved fails here, before anything runs.
        let kind_name = p["kind"].as_str().unwrap_or("").to_string();
        let active_profile = self.x_inner(|i| i.manifest.active.clone());
        let resume = p["resume"].as_str().map(String::from);
        if !p["resume"].is_null() && resume.is_none() {
            return Err(err("invalid_params", "resume must be a string"));
        }
        let launch_override = launch::take_resolved(
            self,
            &name,
            &kind_name,
            explicit.as_deref(),
            &active_profile.sha256,
        )?;
        let screen_reply_profile = if explicit.is_none() {
            active_profile
                .kind(&kind_name)
                .and_then(crate::agents::screen_reply::profile_fingerprint)
        } else {
            None
        };
        let launch = match launch_override.map(Ok).unwrap_or_else(|| {
            active_profile.resolve_launch(&kind_name, explicit.as_deref(), resume.as_deref())
        }) {
            Ok(mut launch) => {
                launch.argv[0] = self.resolve_program(&launch.argv[0], launch.origin)?;
                self.add_private_server_flag(active_profile.kind(&kind_name), &mut launch);
                Some(launch)
            }
            Err(e) if resume.is_none() && e.code == "invalid_params" && explicit.is_none() => None,
            Err(e) => return Err(e),
        };
        let ready_wait = p["wait_ready"].as_bool().unwrap_or(false);
        let ready_ms = p["ready_timeout_ms"]
            .as_u64()
            .unwrap_or(READY_TIMEOUT_MS)
            .min(60_000);
        let token = random_token().map_err(|e| {
            err(
                "internal",
                format!("no randomness for the agent token: {e}"),
            )
        })?;
        let dir = report_dir(self.st.dir.as_deref())?;
        let path = dir.join(format!("{name}-{}.rep", &token[..8]));
        let kind = p["kind"].as_str().unwrap_or("").to_string();
        let control = dir.join(format!("{name}-{}.ctl", &token[..8]));
        let run_id = if let Some(identity) = stable_identity {
            if !identity.valid() {
                return Err(err("invalid_params", "run id is invalid"));
            }
            identity.id.clone()
        } else {
            runs::fresh_id()?
        };
        let mut env = vec![
            ("SEYAL_RUN".to_string(), run_id.clone()),
            ("SEYAL_AGENT_NAME".to_string(), name.clone()),
            ("SEYAL_AGENT_KIND".to_string(), kind),
            ("SEYAL_AGENT_TOKEN".to_string(), token.clone()),
            ("SEYAL_AGENT_REPORT".to_string(), path.display().to_string()),
            (
                "SEYAL_AGENT_CONTROL".to_string(),
                control.display().to_string(),
            ),
            ("SEYAL_AGENT_PROTOCOL".to_string(), "1".to_string()),
        ];
        if let Some(identity) = stable_identity {
            env.push(("SEYAL_ROOT_RUN".into(), identity.root.clone()));
            env.push((
                "SEYAL_PARENT_RUN".into(),
                identity.parent.clone().unwrap_or_default(),
            ));
        }
        // The agent's own PATH is the user's, not the app's short one.
        if let Some(path) = crate::agent_path::child_path_for(
            &self.setting_str("agents.command_path"),
            launch
                .as_ref()
                .is_some_and(|launch| launch.origin != launch::Origin::Explicit),
        ) {
            env.push(("PATH".to_string(), path));
        }
        let initial = stable_identity
            .is_none()
            .then(|| self.prepare_run_git(&p))
            .flatten();
        let r = {
            let _g = EnvGuard::set(self, run_id.clone(), env);
            self.start_agent_pty(p.clone(), launch, takeover_session)
        };
        let mut r = r?;
        let sid = r["session"].as_str().unwrap_or("").to_string();
        if let Some(prior) = prior_session.filter(|prior| prior != &sid) {
            self.discard_screen_reply(&prior, None);
        }
        let (child, _) = self.get(&sid).map(|s| s.pids()).unwrap_or((None, None));
        let screen_reply_peer = child.and_then(|pid| {
            crate::platform::process::start_identity(pid)
                .map(|start| team::ScreenReplyPeer { pid, start })
        });
        let rp = path.clone();
        let teamwork_active = self.pack_state("teamwork") != crate::packs::PackState::Off;
        self.x_per(&name, &sid, |per| {
            per.token = token;
            per.report_path = Some(rp);
            per.control_path = Some(control);
            per.child_pid = child;
            if teamwork_active {
                per.team().screen_reply_profile = screen_reply_profile;
                per.team().screen_reply_peer = screen_reply_peer;
            }
        });
        self.note_agent_home(&name, &sid, &p);
        if let Some(initial) = initial {
            self.install_run_git(&run_id, Some(initial));
        }
        if ready_wait {
            r["ready"] = self.wait_ready(&name, &sid, ready_ms);
        }
        if let Some(w) = p["worktree_created"].as_object() {
            r["worktree"] = json!(w);
        }
        // A first prompt is written when the agent is idle, never into a half-booted screen.
        if let Some(text) = prompt {
            self.deliver_initial_prompt_when_ready(&name, &sid, &run_id, &text, 120);
            r["prompt"] = json!("queued");
            r["initial_prompt"] = json!({"status":"waiting", "reason":"awaiting_readiness"});
        }
        r["report_channel"] = json!({"protocol": 1, "env": ["SEYAL_RUN", "SEYAL_AGENT_NAME", "SEYAL_AGENT_TOKEN", "SEYAL_AGENT_REPORT", "SEYAL_AGENT_CONTROL"],
            "format": "append one JSON object per line: {token, seq, state, message?, turn?, ack?, submission?, reply?}", "source": "reported"});
        Ok(r)
    }
}
