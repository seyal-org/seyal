//! Terminal identity and login-shell integration for child processes.
//!
//! Pane tokens bind the CLI and MCP to the pane and its session with read, input and
//! subtree spawning. A scoped detached child gets read and input for its session.
//! Core revokes these credentials when a session closes or the daemon restarts.

use crate::{agents::transcript::outcome::PaneHookIdentity, sync::LockExt};
use std::{
    ffi::{OsStr, OsString},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

/// Prefix of the subject of every pane token.
pub(crate) const SUBJECT: &str = crate::security::token::PANE_SUBJECT_PREFIX;
/// Variable that turns shell integration off for one spawn (`0`), e.g. in `pane.split {env}`.
pub(crate) const INTEGRATION_VAR: &str = "SEYAL_SHELL_INTEGRATION";
const TOKEN_TTL_SECS: u64 = 30 * 24 * 3600;

/// Default of `terminal.pane_env`. Some agents pick their image and notification support from
/// `TERM_PROGRAM` alone; Seyal draws Kitty graphics (including virtual placements) and raises OSC 9
/// notifications, which is what such a program expects of `ghostty`. An agent's own variables are
/// not here: its profile declares them (`launch.pane_env`) and they join this list.
pub(crate) const DEFAULT_PANE_ENV: &str = "TERM_PROGRAM=ghostty";

/// `NAME=value` pairs from the setting, comma or newline separated. A malformed entry, a name
/// that is not a plain identifier and any name on the safety floor (`childenv::is_refused_env_name`:
/// `SEYAL_` names, loader and shell or runtime start-up variables, `PATH`) are skipped, so a
/// setting cannot forge Seyal's context or change what a pane's programs load. `extra` is the
/// user's own list (`env.refused_names`), which adds to the floor.
fn parse_pane_env(text: &str, extra: &[String]) -> Vec<(String, String)> {
    text.split([',', '\n'])
        .filter_map(|entry| crate::childenv::parse_env_entry(entry, extra))
        .collect()
}

/// Which pane a new session belongs to.
#[derive(Clone, Copy)]
pub(crate) enum PaneRef<'a> {
    /// A session with no pane (or one that is bound later).
    None,
    /// A pane that is about to be created for the session: its id is reserved now.
    New,
    /// A pane that is about to be created for the session, whose id the caller already issued
    /// (with the rest of the action's ids, before the program starts).
    Held(&'a str),
    /// A pane that exists and gets a new session.
    Existing(&'a str),
    /// An SSH child without Seyal runtime context or credentials.
    Uncredentialed,
    /// A restored session being explicitly resumed. Keep existing placement and no pane
    /// credentials, but give it the current session identity and CLI path.
    Resume,
}

/// The name of the agent on `session`, else a free one for its pane; and whether it exists.
pub(crate) fn pane_agent(
    agents: &std::collections::HashMap<String, crate::agent::Agent>,
    pane: &str,
    session: &str,
) -> (String, bool) {
    if let Some(agent) = agents.values().find(|a| a.session == session) {
        return (agent.name.clone(), true);
    }
    let mut name = format!("pane-{pane}");
    while agents.contains_key(&name) {
        name.push('_');
    }
    (name, false)
}

/// The name of the agent on `session`, which gets a record when it has none.
fn add_pane_agent(
    rt: &Runtime,
    agents: &mut std::collections::HashMap<String, crate::agent::Agent>,
    pane: &str,
    session: &str,
) -> String {
    let (name, exists) = pane_agent(agents, pane, session);
    if exists {
        return name;
    }
    let now = std::time::Instant::now();
    agents.insert(
        name.clone(),
        crate::agent::Agent {
            run: rt.provisional_run(session),
            name: name.clone(),
            kind: "reported".into(),
            pane: Some(pane.to_string()),
            session: session.to_string(),
            unplaced_start: false,
            discovered_pgid: None,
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
    name
}

impl Runtime {
    /// The pane's own approval arrived after a record retired. Protect exactly that
    /// still-live pane/session without assigning the report to its replacement.
    pub(crate) fn hold_changed_pane_approval(
        &self,
        agents: &mut std::collections::HashMap<String, crate::agent::Agent>,
        pane: &str,
        session: &str,
    ) -> Option<String> {
        let live = self.get(session).ok()?;
        if live.has_exited() {
            return None;
        }
        let model = self.model.locked();
        if !model.pane_seats(pane, session) {
            return None;
        }
        let name = add_pane_agent(self, agents, pane, session);
        agents.get_mut(&name)?.retain_ambiguous_approval();
        Some(name)
    }

    /// The agent on this pane, or the name its record would get. Creates nothing.
    pub(crate) fn pane_agent_name(&self, pane: &str, session: &str) -> String {
        pane_agent(&self.agents.locked(), pane, session).0
    }

    pub(crate) fn register_pane_agent(&self, pane: &str, session: &str) -> String {
        self.register_pane_agent_locked(&mut self.agents.locked(), pane, session)
    }

    /// Publish a pane-reported occupant and its identity under the same registry lock.
    pub(crate) fn register_pane_agent_locked(
        &self,
        agents: &mut std::collections::HashMap<String, crate::agent::Agent>,
        pane: &str,
        session: &str,
    ) -> String {
        let name = add_pane_agent(self, agents, pane, session);
        if let Some(agent) = agents.get(&name) {
            self.register_run(agent, "reported");
        }
        name
    }

    /// Environment for a session's child that says where it is, and the login-shell
    /// integration when `argv` is empty. Returns the program to start (empty: login shell).
    /// Asks, before a layout edit takes `st.gate`, the questions that starting a shell would
    /// otherwise put to a process under it: the version of every bash that edit might start (the
    /// login shell, and a `SHELL` given by the request or by a workspace's environment).
    pub(crate) fn prewarm_session_probes(&self, p: &serde_json::Value) {
        let mut shells = vec![crate::pty::login_shell_with(&[])];
        if let Some(s) = p["env"]["SHELL"].as_str() {
            shells.push(s.to_string());
        }
        shells.extend(
            self.model
                .locked()
                .workspaces
                .iter()
                .filter_map(|w| w.env.get("SHELL").cloned()),
        );
        shells.sort();
        shells.dedup();
        for s in shells {
            crate::shell_integ::prewarm(&s);
        }
    }

    pub(crate) fn child_setup(
        &self,
        session: &str,
        argv: &[String],
        env: &mut Vec<(String, String)>,
        pane: PaneRef<'_>,
    ) -> Result<Vec<String>, crate::proto::ErrorBody> {
        // Only the shell integration plan can enroll a PTY for private reports.
        env.retain(|(name, _)| name != crate::pty::COMMAND_REPORT_OPT_IN);
        let mut argv = argv.to_vec();
        if argv.is_empty() && self.integration_on(env) {
            let borrowed: Vec<(&str, &OsStr)> = env
                .iter()
                .map(|(k, v)| (k.as_str(), OsStr::new(v.as_str())))
                .collect();
            let shell = crate::pty::login_shell_with(&borrowed);
            let base = self
                .st
                .dir
                .clone()
                .unwrap_or_else(crate::shell_integ::fallback_base);
            let lookup = |name: &str| -> Option<OsString> {
                env.iter()
                    .rev()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| OsString::from(v))
                    .or_else(|| std::env::var_os(name))
            };
            if let Ok(Some(plan)) = crate::shell_integ::plan(&base, &shell, &lookup) {
                let plan_env = plan.env;
                if !plan.argv.is_empty() {
                    argv = plan.argv;
                }
                env.extend(plan_env);
            }
        }
        self.apply_pane_env(env);
        let uncredentialed = matches!(pane, PaneRef::Uncredentialed | PaneRef::Resume);
        let has_session_context = !matches!(pane, PaneRef::Uncredentialed);
        let pane_id = match pane {
            PaneRef::None => None,
            // Before the program starts: a pane id is never handed out without a durable mark.
            PaneRef::New => Some(
                self.model
                    .locked()
                    .reserve_pane(session)
                    .map_err(crate::layout::LayoutError::into_error)?,
            ),
            PaneRef::Held(p) => {
                self.model.locked().hold_pane(session, p);
                Some(p.to_string())
            }
            PaneRef::Existing(p) => Some(p.to_string()),
            PaneRef::Uncredentialed | PaneRef::Resume => None,
        };
        if !uncredentialed {
            self.pane_tree.locked().record(session, pane_id.clone());
        }
        if uncredentialed {
            env.retain(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "SEYAL_TOKEN"
                        | "SEYAL_PANE_TOKEN"
                        | "SEYAL_PANE"
                        | "SEYAL_SESSION"
                        | "SEYAL_CLI"
                        | "SEYAL_PANE_CHANNEL"
                        | crate::pane_route::ENV
                )
            });
        }
        if has_session_context {
            env.push(("SEYAL_SESSION".into(), session.into()));
            if let Some(cli) = crate::platform::process::cli_path() {
                // A path that survives an app move or update, and one `seyalctl` on PATH.
                let (cli, bin) = crate::cli_link::stable(self.st.dir.as_deref(), &cli);
                env.push(("SEYAL_CLI".into(), cli));
                if let Some(bin) = bin {
                    let inherited = env
                        .iter()
                        .rev()
                        .find(|(k, _)| k == "PATH")
                        .map(|(_, v)| std::ffi::OsString::from(v))
                        .or_else(|| std::env::var_os("PATH"))
                        .unwrap_or_default();
                    let mut dirs = vec![bin];
                    dirs.extend(std::env::split_paths(&inherited));
                    if let Ok(joined) = std::env::join_paths(dirs)
                        && let Some(joined) = joined.to_str()
                    {
                        env.push(("PATH".into(), joined.into()));
                    }
                }
            }
        }
        let scoped_spawn = !uncredentialed && crate::pane_spawn::origin().is_some();
        if scoped_spawn {
            env.retain(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "SEYAL_TOKEN" | "SEYAL_PANE_TOKEN" | "SEYAL_PANE"
                )
            });
        }
        if let Some(p) = &pane_id {
            env.push(("SEYAL_PANE".into(), p.clone()));
        }
        if (pane_id.is_some() && !uncredentialed) || scoped_spawn {
            let token = self.issue_terminal_token(session, pane_id.as_deref())?;
            env.push(("SEYAL_PANE_TOKEN".into(), token));
        }
        if has_session_context && let Some(route) = self.st.pane_route.get() {
            env.push((
                crate::pane_route::ENV.into(),
                crate::pane_route::env_value(route),
            ));
        }
        if has_session_context || (pane_id.is_some() && !uncredentialed) || scoped_spawn {
            env.push((
                seyal_client::channel::PANE_CHANNEL_VAR.into(),
                seyal_client::channel::DIR.into(),
            ));
        }
        Ok(argv)
    }

    /// The valid entries of `env.refused_names`: names refused on top of the code floor.
    pub(crate) fn refused_env_extra(&self) -> Vec<String> {
        let text = self
            .settings
            .locked()
            .get("env.refused_names")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        crate::childenv::parse_refused_extra(&text).0
    }

    /// Adds the variables of `terminal.pane_env`, then those of the active agent profiles
    /// (`launch.pane_env`, by kind name), that the pane's own environment does not set. The
    /// setting wins a name clash with a profile.
    fn apply_pane_env(&self, env: &mut Vec<(String, String)>) {
        let setting = self
            .settings
            .locked()
            .get("terminal.pane_env")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| DEFAULT_PANE_ENV.into());
        let extra = self.refused_env_extra();
        let mut profiles: Vec<(String, Vec<String>)> = self.x_inner(|i| {
            i.manifest
                .active
                .manifest
                .kinds
                .iter()
                .filter(|(_, k)| !k.pane_env.is_empty())
                .map(|(name, k)| (name.clone(), k.pane_env.clone()))
                .collect()
        });
        profiles.sort();
        let from_profiles = profiles
            .iter()
            .flat_map(|(_, entries)| entries)
            .filter_map(|entry| crate::childenv::parse_env_entry(entry, &extra));
        for (name, value) in parse_pane_env(&setting, &extra)
            .into_iter()
            .chain(from_profiles)
        {
            if !env.iter().any(|(k, _)| *k == name) {
                env.push((name, value));
            }
        }
    }

    fn integration_on(&self, env: &[(String, String)]) -> bool {
        let opted_out = env
            .iter()
            .rev()
            .find(|(k, _)| k == INTEGRATION_VAR)
            .is_some_and(|(_, v)| v == "0");
        !opted_out
            && self
                .settings
                .locked()
                .get("terminal.shell_integration")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
    }

    /// The session the current caller speaks for as its own pane: a pane token's subject, or a
    /// connection the server placed inside that pane by process ancestry (no token, capped to
    /// that one session, read and input only; see `server::capped_caller`). A token a person
    /// issued, even one limited to that session, is neither.
    pub(crate) fn caller_pane_token_session(&self) -> Option<String> {
        let c = crate::access::ambient()?;
        let Some(id) = c.token.as_deref() else {
            let one = c.sessions.as_deref()?;
            let ancestry = c.approved_for.is_none()
                && c.remote_grant.is_none()
                && c.actions.is_none()
                && !c.scopes.iter().any(|s| s != "read" && s != "input");
            return match one {
                [s] if ancestry => Some(s.clone()),
                _ => None,
            };
        };
        let tokens = self.tokens();
        let grant = tokens.items.iter().find(|g| g.id == id)?;
        grant.subject.strip_prefix(SUBJECT).map(String::from)
    }

    /// A detached session started by a pane gets a token too, with no pane or spawn scope.
    fn issue_terminal_token(
        &self,
        session: &str,
        pane: Option<&str>,
    ) -> Result<String, crate::proto::ErrorBody> {
        let subject = format!("{SUBJECT}{session}");
        let by_person = pane.is_some() && !self.tool_placement();
        let mut tokens = self.tokens();
        let mut scopes = vec!["read".into(), "input".into()];
        if pane.is_some() {
            scopes.push("spawn".into());
        }
        let label = pane.map_or_else(|| format!("session {session}"), |p| format!("pane {p}"));
        tokens
            .issue_pane_with_placement(
                &label,
                &subject,
                scopes,
                (
                    Some(vec![session.into()]),
                    pane.map(|p| vec![p.into()]),
                    None,
                ),
                TOKEN_TTL_SECS,
                session,
                by_person,
            )
            .map(|(_, secret)| secret)
            .map_err(|(code, message)| {
                err(&code, format!("cannot issue terminal token: {message}"))
            })
    }

    /// Shutdown variant: clear pane state for every ending session and persist credential
    /// retirement once, after all children have been signalled.
    pub(crate) fn drop_sessions_env(&self, sessions: &[String]) {
        for session in sessions {
            self.pane_tree.locked().end(session);
            self.model.locked().release_pane(session);
        }
        if self.retire_pane_tokens(sessions) > 0 {
            self.tokens().save_current();
        }
    }

    pub(crate) fn retire_pane_tokens(&self, sessions: &[String]) -> usize {
        self.with_pane_token_effect_gates(sessions, |tokens| {
            tokens.remove_pane_sessions_in_memory(sessions)
        })
    }

    pub(crate) fn pane_token_ids(&self, sessions: &[String]) -> Vec<String> {
        let mut ids = self
            .tokens()
            .items
            .iter()
            .filter(|grant| {
                matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if sessions.contains(owner))
            })
            .map(|grant| grant.id.clone())
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }

    fn with_pane_token_effect_gates<T>(
        &self,
        sessions: &[String],
        mut update: impl FnMut(&mut crate::security::token::Tokens) -> T,
    ) -> T {
        loop {
            let mut ids = self
                .tokens()
                .items
                .iter()
                .filter(|grant| {
                    matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if sessions.contains(owner))
                })
                .map(|grant| grant.id.clone())
                .collect::<Vec<_>>();
            ids.sort();
            let gates = ids
                .iter()
                .map(|id| self.tokens().effect_gate(id))
                .collect::<Vec<_>>();
            let guards = gates
                .iter()
                .map(|gate| gate.lock().unwrap_or_else(|p| p.into_inner()))
                .collect::<Vec<_>>();
            let mut tokens = self.tokens();
            let gated = ids.iter().collect::<std::collections::HashSet<_>>();
            let changed = tokens.items.iter().any(|grant| {
                matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if sessions.contains(owner))
                    && !gated.contains(&grant.id)
            });
            if changed {
                drop(tokens);
                drop(guards);
                continue;
            }
            return update(&mut tokens);
        }
    }

    /// Cleans up setup for a session that failed before publication, preserving any earlier
    /// credential unless this attempt issued a specific replacement secret.
    pub(crate) fn cleanup_unpublished_session(&self, session: &str, pane_token: Option<&str>) {
        let incumbent = self.sessions.locked().contains_key(session);
        if !incumbent {
            self.pane_tree.locked().end(session);
        }
        if let Some(secret) = pane_token {
            self.with_pane_token_effect_gates(&[session.to_owned()], |tokens| {
                tokens.remove_pane_credential(session, secret)
            });
        }
        if !incumbent {
            self.model.locked().release_pane(session);
        }
    }

    /// At start: tokens of sessions that no longer exist are gone.
    pub(crate) fn drop_stale_pane_tokens(&self) {
        let live: std::collections::HashSet<String> =
            self.sessions.locked().keys().cloned().collect();
        let stale = self
            .tokens()
            .items
            .iter()
            .filter_map(|grant| match &grant.origin {
                Some(crate::security::token::Origin::Pane(owner)) if !live.contains(owner) => {
                    Some(owner.clone())
                }
                _ => None,
            })
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        self.with_pane_token_effect_gates(&stale, |tokens| {
            tokens.remove_stale_pane_sessions(&live)
        });
    }

    /// Finish after the successor has accepted the incumbent's exact pane and agent receipts.
    pub(crate) fn finish_adoption_startup(&self) {
        let sessions: Vec<(String, Arc<crate::session::Session>)> = self
            .sessions
            .locked()
            .iter()
            .map(|(id, session)| (id.clone(), session.clone()))
            .collect();
        let adopted: Vec<String> = sessions.iter().map(|(id, _)| id.clone()).collect();
        // The receipt validation preserved current pane grants; only sessions that did not
        // survive adoption are stale. Agent report files are pruned selectively after their
        // validated paths have been restored.
        self.drop_stale_pane_tokens();
        for (_, session) in sessions {
            session.activate_after_handoff();
        }
        self.claim_pane_copies();
        crate::agents::live_adoption::sweep_unadopted_report_files(self, &adopted);
        self.recover_committed_pending_runs();
        self.adoption_pending
            .store(false, std::sync::atomic::Ordering::Release);
        self.reconcile_restored_runs();
    }

    /// `pane.report`: the program in a pane says what it is doing. It becomes the report of the
    /// agent on that pane's session (one is registered if there is none): a claim, never proof.
    pub(crate) fn pane_report(self: &Arc<Self>, p: Value) -> CallResult {
        /// A hook event of an agent kind the caller has no profile for: the daemon maps it with
        /// the `hooks` profile of the kind's manifest entry.
        #[derive(Deserialize)]
        struct Hook {
            kind: String,
            event: String,
            #[serde(default)]
            fields: Value,
            /// Asks which payload fields the profile reads for this event; nothing is applied.
            #[serde(default)]
            needs: bool,
            /// The hook command withheld its payload after its local ancestry check.
            #[serde(default)]
            ancestry_suppressed: bool,
            revision: Option<String>,
            edit_path: Option<String>,
        }
        #[derive(Deserialize)]
        struct Rep {
            pane: String,
            #[serde(default)]
            state: Value,
            message: Option<String>,
            #[serde(default)]
            seq: u64,
            reply: Option<String>,
            #[serde(flatten)]
            details: crate::agent::ReportDetails,
            hook: Option<Hook>,
        }
        let mut a: Rep = params(p)?;
        let report_session = || {
            let (shown, held) = {
                let model = self.model.locked();
                (
                    model
                        .panes
                        .iter()
                        .find(|x| x.id == a.pane)
                        .map(|x| x.session.clone()),
                    model.held_session(&a.pane).map(str::to_owned),
                )
            };
            let unknown = || err("not_found", format!("no pane {}", a.pane));
            let session = match (shown, held) {
                (Some(session), _) => session,
                // A pane that is not in the layout (a hidden agent): only the token of its own
                // session may speak for it, and only for an agent that exists. Anyone else is
                // told what they are told of an id nobody holds.
                (None, Some(session)) => {
                    if self.caller_pane_token_session().as_deref() != Some(session.as_str())
                        || !self.agents.locked().values().any(|x| x.session == session)
                    {
                        return Err(unknown());
                    }
                    session
                }
                (None, None) => return Err(unknown()),
            };
            if let Some(caller) = crate::access::ambient()
                && let Some(sessions) = caller.sessions
                && !sessions.contains(&session)
            {
                return Err(err("denied", "pane session changed"));
            }
            Ok(session)
        };
        let mut hooked_session = None;
        let mut supplied_wait = a.details.wait.take();
        let mut mapped_wait = None;
        let mut hook_correlation: Option<(
            String,
            String,
            crate::agents::manifest::HookCorrelation,
            Value,
            String,
            Option<String>,
        )> = None;
        // Only a declared, mapped provider hook can carry this identity.
        let mut hook_identity = None;
        if let Some(mut h) = a.hook.take() {
            if h.ancestry_suppressed {
                let Some(session) = self.caller_pane_token_session() else {
                    return Err(err(
                        "denied",
                        "hook diagnostics require the pane's own connection",
                    ));
                };
                self.note_ignored_hook(&a.pane, &session, "client_ancestry_guard");
                return Ok(json!({"applied":false,"ignored_reason":"client_ancestry_guard"}));
            }
            let (profile, marker, hook_kinds, transcript_anchor) = self
                .x_inner(|i| {
                    i.manifest.active.kind(&h.kind).and_then(|kind| {
                        let anchor = kind
                            .transcript
                            .as_ref()
                            .and_then(|t| t.outcome.as_ref())
                            .filter(|outcome| outcome.event == h.event)
                            .map(|outcome| outcome.anchor_field.clone());
                        Some((
                            kind.hooks.clone()?,
                            i.manifest.active_marker.clone(),
                            i.manifest.active.manifest.hook_profile_kinds(),
                            anchor,
                        ))
                    })
                })
                .ok_or_else(|| {
                    if h.revision.is_some() {
                        return err(
                            "hook_profile_changed",
                            "the fitted hook profile was removed",
                        );
                    }
                    err(
                        "invalid_params",
                        format!(
                            "agent kind {} has no hook profile in its manifest entry",
                            h.kind
                        ),
                    )
                })?;
            // A report cut to the fields one profile reads is mapped only by that profile: a
            // reload since the probe may make a field it left out decide the outcome.
            if let Some(fitted) = &h.revision
                && *fitted != crate::hooks::profile_revision(&profile)
            {
                return Err(err(
                    "hook_profile_changed",
                    format!(
                        "the hook profile of agent kind {} changed after this report was fitted; ask which fields it reads again (needs:true) and send it again",
                        h.kind
                    ),
                ));
            }
            if h.needs {
                return Ok(crate::hooks::needs_answer_with_anchor(
                    &profile,
                    &h.event,
                    transcript_anchor.as_deref(),
                ));
            }
            let (fields, submit_digest, submit) = crate::hooks::intake_fields(
                &profile,
                &h.event,
                &h.fields,
                transcript_anchor.as_deref(),
            );
            h.fields = fields;
            a.message = None;
            supplied_wait = None;
            let session = report_session()?;
            let kind_mismatch = self.agents.locked().values().any(|agent| {
                agent.session == session
                    && agent.pane.as_deref() == Some(a.pane.as_str())
                    && agent.kind != h.kind
                    && hook_kinds.contains(&agent.kind)
            });
            if kind_mismatch {
                self.note_ignored_hook(&a.pane, &session, "hook_kind_mismatch");
                return Ok(json!({"applied":false,"ignored_reason":"hook_kind_mismatch"}));
            }
            let edit_event = profile
                .edit
                .as_ref()
                .is_some_and(|edit| edit.event == h.event);
            let edit_binding = (edit_event
                && h.edit_path.is_some()
                && h.revision.is_some()
                && self.caller_pane_token_session().as_deref() == Some(session.as_str()))
            .then(|| self.pane_edit_binding(&a.pane, &session, &h.kind))
            .flatten();
            if let Some(peer) = crate::runtime::state::socket_peer()
                && let Some(own_session) = self.caller_pane_token_session()
            {
                if own_session != session {
                    return Err(err("denied", "pane session changed"));
                }
                let shell = self
                    .get(&session)
                    .ok()
                    .and_then(|pane| pane.leader_pid())
                    .and_then(|pid| u32::try_from(pid).ok());
                let rejection = match shell {
                    Some(shell) => {
                        let manifest = self.x_inner(|inner| {
                            (inner.manifest.active_marker == marker)
                                .then(|| inner.manifest.active.manifest.clone())
                        });
                        let Some(manifest) = manifest else {
                            return Err(err(
                                "hook_profile_changed",
                                "the hook profile changed during intake",
                            ));
                        };
                        crate::hooks::ancestry::pane_hook_rejection(&manifest, &h.kind, peer, shell)
                    }
                    None => Some(crate::hooks::ancestry::HookRejection::Unattributable),
                };
                if let Some(rejection) = rejection {
                    let reason = rejection.reason();
                    self.note_ignored_hook(&a.pane, &session, reason);
                    return Ok(json!({"applied":false,
                        "reason":"hook process is not attributable to the pane agent",
                        "ignored_reason":reason}));
                }
            }
            if self.x_inner(|inner| inner.manifest.active_marker != marker) {
                return Err(err(
                    "hook_profile_changed",
                    "the hook profile changed during intake",
                ));
            }
            if report_session()? != session {
                return Ok(json!({"applied":false,"reason":"pane occupant changed"}));
            }
            if edit_event && let Some(path) = h.edit_path.as_deref() {
                if let Some(binding) = edit_binding.as_ref() {
                    self.record_pane_edit(binding, &session, path);
                }
                h.fields = Value::Null;
            }
            hooked_session = Some(session);
            let fields = &h.fields;
            if let Some(correlation) = profile.correlation.clone()
                && (h.event == correlation.submit_event || h.event == correlation.stop_event)
            {
                hook_correlation = Some((
                    h.kind.clone(),
                    h.event.clone(),
                    correlation,
                    fields.clone(),
                    crate::hooks::profile_revision(&profile),
                    submit_digest,
                ));
            }
            // Metadata receipts require a declared event and an existing pane occupant. They
            // are inert evidence and are retained even when the event has no state mapping.
            if profile
                .events
                .iter()
                .any(|declared| declared.event == h.event)
            {
                let mut receipt_fields = if submit {
                    json!({"cwd":fields["cwd"]})
                } else {
                    h.fields.clone()
                };
                if let Some(c) = &profile.correlation
                    && let Some(fields) = receipt_fields.as_object_mut()
                {
                    fields.remove(&c.prompt_field);
                    fields.remove(&c.reply_field);
                }
                self.record_pane_hook_receipt(&a.pane, &h.kind, &h.event, &receipt_fields);
            }
            if let Some(queued) =
                self.queue_transcript_outcome(&a.pane, &h.kind, &h.event, fields, &profile)
            {
                return queued;
            }
            // An unmapped event changes nothing.
            let mapped = if submit {
                crate::hooks::map_submit_event(&profile, &h.event, fields)
            } else {
                crate::hooks::map_event(&profile, &h.event, fields)
            };
            let Some(m) = mapped else {
                return Ok(json!({"applied": false, "mapped": false}));
            };
            let session_field = profile
                .session_field
                .as_deref()
                .and_then(|field| fields.get(field))
                .filter(|value| !value.is_null());
            let provider_session = session_field
                .and_then(Value::as_str)
                .filter(|id| crate::agents::launch::resume_id_ok(id))
                .map(str::to_owned);
            let malformed_session = session_field.is_some() && provider_session.is_none();
            let transcript = crate::hooks::transcript_field_value(&profile, fields).map(|path| {
                crate::agent::TranscriptRef {
                    kind: h.kind.clone(),
                    path,
                }
            });
            hook_identity = Some(PaneHookIdentity {
                kind: h.kind,
                session: provider_session,
                malformed_session,
                transcript,
                header_bound: None,
                outcome_guard: None,
            });
            a.state = json!(m.state);
            mapped_wait = Some(m.wait.map(params).transpose()?);
            a.reply = if profile
                .correlation
                .as_ref()
                .is_some_and(|c| c.stop_event == h.event)
            {
                None
            } else {
                m.reply
            };
        }
        let state: crate::agent::State = params(a.state)?;
        state.validate_reply(a.reply.is_some())?;
        if let Some(wait) = &supplied_wait {
            wait.validate(state)?;
        }
        let session = report_session()?;
        if hooked_session.is_some_and(|sampled| sampled != session) {
            return Ok(json!({"applied":false,"reason":"pane occupant changed"}));
        }
        let (name, created) = if a.details.submission.is_some() {
            let agents = self.agents.locked();
            let Some(agent) = agents.values().find(|a| a.session == session) else {
                return Ok(json!({"applied": false, "reason": "stale submission"}));
            };
            (agent.name.clone(), agent.created)
        } else {
            let mut agents = self.agents.locked();
            let name = self.register_pane_agent_locked(&mut agents, &a.pane, &session);
            let created = agents
                .get(&name)
                .filter(|agent| agent.session == session)
                .map(|agent| agent.created)
                .ok_or_else(|| err("not_found", "pane occupant changed"))?;
            (name, created)
        };
        #[cfg(test)]
        if let Some(checkpoint) = self.pane_report_after_identity.locked().clone() {
            checkpoint();
        }
        // Verify a named header before taking the report commit locks. The read checks it again
        // on the descriptor that supplies the messages in case the file changed in the meantime.
        if let Some(identity) = &mut hook_identity {
            let profile = self.x_inner(|i| {
                i.manifest
                    .active
                    .kind(&identity.kind)
                    .and_then(|k| k.transcript.clone())
            });
            if let Some(profile) = profile.filter(|p| {
                p.command.is_empty() && (p.session_path.is_some() || p.session_file.is_some())
            }) {
                let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
                identity.header_bound = Some(
                    self.caller_pane_token_session().as_deref() == Some(&session)
                        && identity
                            .session
                            .as_deref()
                            .zip(identity.transcript.as_ref())
                            .is_some_and(|(id, named)| {
                                crate::agents::transcript::valid_session_header(
                                    &named.path,
                                    &profile,
                                    home.as_deref(),
                                    id,
                                )
                            }),
                );
            }
        }
        let mut report = json!({"agent": name, "state": state, "message": a.message, "seq": a.seq, "reply": a.reply});
        if let Some(wait) = mapped_wait.unwrap_or(supplied_wait) {
            report["wait"] = json!(wait);
        }
        if let Some(submission) = a.details.submission {
            report["submission"] = json!(submission);
        }
        let mut result =
            self.apply_agent_report(report, Some((&a.pane, &session, created, hook_identity)))?;
        if result["applied"] == true
            && let Some((kind, event, c, fields, revision, submit_digest)) = hook_correlation
            && self.agents.locked().get(&name).is_some_and(|agent| {
                agent.created == created && agent.session == session && agent.kind == kind
            })
        {
            let provider_session = fields[&c.session_field].as_str().unwrap_or("");
            let key = fields[&c.submit_key_field].as_str().unwrap_or("");
            let event_binding = crate::agents::hook_join::HookJoinEvent {
                name: &name,
                pane: &a.pane,
                session: &session,
                kind: &kind,
                provider_session,
                provider_key: key,
                profile_revision: &revision,
            };
            if event == c.submit_event {
                if let Some(digest) = submit_digest {
                    self.accept_hook_join_submit(event_binding, &digest);
                }
            } else {
                let reply = fields[&c.reply_field].as_str().unwrap_or("");
                self.accept_hook_join_stop(event_binding, reply);
            }
        }
        if result.get("agent").is_none() {
            result["agent"] = json!(name);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod refused_names_tests {
    use super::parse_pane_env;

    #[test]
    fn pane_env_drops_the_floor_and_the_users_own_refused_names() {
        let text = "A_OK=1,PATH=/x,SEYAL_Y=1,FOO_KEY=2,myco_tok=3,KEEP=4";
        let names = |extra: &[String]| -> Vec<String> {
            parse_pane_env(text, extra)
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        };
        assert_eq!(names(&[]), ["A_OK", "FOO_KEY", "myco_tok", "KEEP"]);
        let extra = vec!["FOO_KEY".to_owned(), "MYCO_*".to_owned()];
        assert_eq!(names(&extra), ["A_OK", "KEEP"]);
    }
}

#[cfg(test)]
mod report_race_tests {
    use super::*;

    #[test]
    fn pane_edit_binding_fences_a_reused_foreground_and_run() {
        let rt = Runtime::new();
        let dir = std::env::temp_dir().join(format!(
            "seyal-edit-binding-{}",
            crate::private::random_hex(8).unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        let git = |args: &[&str]| {
            crate::vcs::git(&dir, args, None).unwrap();
        };
        git(&["init", "-q"]);
        git(&["commit", "--allow-empty", "-qm", "test"]);
        std::fs::write(dir.join("edited.txt"), "changed").unwrap();
        let start = rt
            .call(
                "agent.start",
                json!({
                    "name":"writer", "kind":"worker", "placement":"tab",
                    "argv":["/bin/sh","-c","exec cat"], "cwd":dir
                }),
            )
            .unwrap();
        let pane = start["pane"].as_str().unwrap();
        let session = start["session"].as_str().unwrap();
        let binding = rt.pane_edit_binding(pane, session, "worker").unwrap();
        // A detection for a previous foreground process cannot qualify this hook.
        rt.agents
            .locked()
            .get_mut("writer")
            .unwrap()
            .discovered_pgid = Some(i32::MAX);
        assert!(rt.pane_edit_binding(pane, session, "worker").is_none());
        {
            let mut agents = rt.agents.locked();
            let agent = agents.get_mut("writer").unwrap();
            agent.discovered_pgid = None;
            agent.run =
                crate::agents::runs::Identity::new(crate::agents::runs::fresh_id().unwrap(), None);
        }
        // The prior hook cannot claim a write under either occupancy after replacement.
        rt.record_pane_edit(&binding, session, dir.join("edited.txt").to_str().unwrap());
        let changes = rt.call("changes.get", json!({"path":dir})).unwrap();
        assert!(changes["attribution"].is_null(), "{changes}");
        rt.shutdown(std::time::Duration::from_secs(5));
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn a_custom_wrapper_without_hooks_accepts_its_clis_hook() {
        let rt = Runtime::new();
        let manifest = json!({"version":1,"kinds":{"wrapper":{"command":["wrapper"]}}});
        rt.call("agent.manifest_load", json!({"json":manifest.to_string()}))
            .unwrap();
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"wrapper","kind":"wrapper","placement":"tab","argv":["/bin/sleep","20"]
                }),
            )
            .unwrap();
        let result = rt
            .call(
                "pane.report",
                json!({
                    "pane":started["pane"],"hook":{"kind":"gemini","event":"AfterAgent"}
                }),
            )
            .unwrap();
        rt.call("session.close", json!({"session":started["session"]}))
            .unwrap();
        assert_eq!(result["applied"], true, "{result}");
    }

    #[test]
    fn nested_process_cannot_replace_the_panes_hook_state_or_session() {
        use crate::access::{Caller, with_caller};
        use crate::runtime::state::{SocketPeer, with_socket_peer};
        use std::time::{Duration, Instant};

        let rt = Runtime::new();
        let config = json!({"version":1,"kinds":{"fixture":{"process_names":["bash"],"hooks":{
            "settings":[".fixture","hooks.json"],"session_field":"sid","transcript_field":"path",
            "events":[{"event":"Begin","report":"hook"},{"event":"Stop","report":"hook"}],
            "rules":[{"event":"Begin","out":{"state":"working"}},
                     {"event":"Stop","out":{"state":"failed","fields":["reason"]}}]
        }}}});
        rt.call("agent.manifest_load", json!({"json":config.to_string()}))
            .unwrap();
        // Two Bash instances in the pane's real process tree. Keeping the nested shell waiting
        // avoids an exec optimisation that would otherwise remove it from the chain.
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"fixture","kind":"fixture","placement":"tab","argv":["/bin/bash","-c",
                        r#"/bin/bash -c 'printf "nested:%s\n" "$$"; sleep 30; :' & wait"#]
                }),
            )
            .unwrap();
        let sid = started["session"].as_str().unwrap();
        let pane = started["pane"].as_str().unwrap();
        let session = rt.get(sid).unwrap();
        let leader = u32::try_from(session.leader_pid().unwrap()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let child = loop {
            let snap = session.snapshot();
            let text = crate::runtime::screen_text(&snap.screen);
            if let Some(pid) = text.lines().find_map(|line| {
                line.strip_prefix("nested:")
                    .and_then(|p| p.trim().parse::<u32>().ok())
            }) {
                break pid;
            }
            assert!(Instant::now() < deadline, "nested process did not start");
            session.wait_change(snap.generation, Duration::from_millis(50));
        };
        assert_eq!(crate::platform::process::parent(child), Some(leader));
        let caller = Caller {
            scopes: vec!["read".into(), "input".into()],
            panes: Some(vec![pane.to_owned()]),
            sessions: Some(vec![sid.to_owned()]),
            ..Caller::full()
        };
        let report = |pid: u32, event: &str, provider: &str, path: &str| {
            let start = crate::platform::process::start_identity(pid).unwrap();
            with_socket_peer(Some(SocketPeer { pid, start }), || {
                with_caller(Some(caller.clone()), || {
                    rt.call(
                        "pane.report",
                        json!({"pane":pane,"hook":{"kind":"fixture","event":event,
                    "fields":{"sid":provider,"path":path}}}),
                    )
                    .unwrap()
                })
            })
        };
        assert_eq!(
            report(
                leader,
                "Begin",
                "outer-thread",
                "/synthetic/outer-thread.jsonl"
            )["applied"],
            true
        );
        let before = rt.agents.locked()["fixture"].report.as_ref().unwrap().id;
        assert_eq!(
            report(
                child,
                "Stop",
                "nested-thread",
                "/synthetic/nested-thread.jsonl"
            )["applied"],
            false
        );
        let dropped = report(
            child,
            "Stop",
            "nested-thread",
            "/synthetic/nested-thread.jsonl",
        );
        assert_eq!(dropped["ignored_reason"], "nested_agent");
        let suppressed = with_caller(Some(caller.clone()), || {
            rt.call(
                "pane.report",
                json!({"pane":pane, "hook":{
                    "kind":"fixture","event":"Stop","ancestry_suppressed":true
                }}),
            )
            .unwrap()
        });
        assert_eq!(suppressed["ignored_reason"], "client_ancestry_guard");
        let view = rt.call("agent.get", json!({"agent":"fixture"})).unwrap();
        assert_eq!(
            view["diagnostics"]["ignored_reports"],
            json!({"nested_agent":2,"client_ancestry_guard":1})
        );
        {
            let agents = rt.agents.locked();
            let agent = &agents["fixture"];
            assert_eq!(agent.report.as_ref().unwrap().id, before);
            assert_eq!(
                agent.observed_provider_session.as_deref(),
                Some("outer-thread")
            );
            assert_eq!(
                agent.transcript.as_ref().map(|t| t.path.as_str()),
                Some("/synthetic/outer-thread.jsonl")
            );
        }
        for provider in ["cleared-thread", "resumed-thread"] {
            let path = format!("/synthetic/{provider}.jsonl");
            assert_eq!(
                report(leader, "Begin", provider, path.as_str())["applied"],
                true
            );
            let agents = rt.agents.locked();
            assert_eq!(
                agents["fixture"].observed_provider_session.as_deref(),
                Some(provider)
            );
            assert_eq!(
                agents["fixture"]
                    .transcript
                    .as_ref()
                    .map(|t| t.path.as_str()),
                Some(path.as_str())
            );
        }
    }

    #[test]
    fn an_approval_still_protects_its_pane_if_the_old_record_retires() {
        let rt = Runtime::new();
        let pane = rt
            .call("pane.new", json!({"argv":["/bin/sh","-c","sleep 60"]}))
            .unwrap();
        let registered = rt
            .call(
                "pane.report",
                json!({"pane":pane["pane"],"state":"working"}),
            )
            .unwrap();
        let old_name = registered["agent"].as_str().unwrap().to_owned();
        let old_created = rt.agents.locked()[&old_name].created;
        let weak_rt = Arc::downgrade(&rt);
        *rt.pane_report_after_identity.locked() = Some(Arc::new(move || {
            weak_rt
                .upgrade()
                .unwrap()
                .agents
                .locked()
                .remove(&old_name)
                .unwrap();
        }));

        let report = rt.call(
            "pane.report",
            json!({"pane":pane["pane"],"state":"blocked","wait":{"kind":"approval"},"message":"unattributed report"}),
        ).unwrap();
        assert_eq!(report["applied"], false);
        let current = report["agent"].as_str().unwrap();
        let agents = rt.agents.locked();
        let occupant = &agents[current];
        assert_ne!(occupant.created, old_created);
        assert_eq!(json!(occupant.session), pane["session"]);
        assert!(occupant.approval_guard.unwrap().ambiguous);
        assert!(occupant.report.is_none());
        drop(agents);

        let view = rt.call("agent.get", json!({"agent":current})).unwrap();
        assert_eq!(view["lifecycle_state"], "blocked");
        assert_eq!(view["approval_pending"], true);
    }
}

#[cfg(test)]
mod pane_retirement_gate_tests {
    use super::*;

    #[test]
    fn pane_retirement_waits_for_the_exact_grant_effect() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let runtime = Arc::new(Runtime::new());
        let (token_id, _) = runtime
            .tokens()
            .issue_pane(
                "pane",
                "pane-session:retirement",
                vec!["read".into(), "input".into()],
                (Some(vec!["retirement-session".into()]), None, None),
                600,
                "retirement-session",
            )
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let effect_runtime = runtime.clone();
        let effect_token = token_id.clone();
        let effect = std::thread::spawn(move || {
            effect_runtime.with_grant_effect(&effect_token, || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })
        });
        entered_rx.recv().unwrap();
        let retired = Arc::new(AtomicBool::new(false));
        let retirement_runtime = runtime.clone();
        let retired_flag = retired.clone();
        let retirement = std::thread::spawn(move || {
            assert_eq!(
                retirement_runtime.retire_pane_tokens(&["retirement-session".into()]),
                1
            );
            retired_flag.store(true, Ordering::Release);
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!retired.load(Ordering::Acquire));
        release_tx.send(()).unwrap();
        assert_eq!(effect.join().unwrap(), Some(()));
        retirement.join().unwrap();
        assert!(!runtime.grant_alive(&token_id));
    }

    #[test]
    fn ending_a_pane_session_waits_for_and_retires_its_live_grant() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let runtime = Arc::new(Runtime::new());
        let session = "retirement-session";
        runtime
            .spawn_session_for_with_meta_checked(
                session,
                &["/bin/sh".into(), "-c".into(), "exec sleep 60".into()],
                None,
                None,
                None,
                &[],
                PaneRef::Uncredentialed,
                crate::runtime::state::SessMeta::default(),
                None,
            )
            .unwrap();
        let (token_id, _) = runtime
            .tokens()
            .issue_pane(
                "pane",
                "pane-session:retirement",
                vec!["read".into(), "input".into()],
                (Some(vec![session.into()]), None, None),
                600,
                session,
            )
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let effect_runtime = Arc::clone(&runtime);
        let effect_token = token_id.clone();
        let effect = std::thread::spawn(move || {
            effect_runtime.with_grant_effect(&effect_token, || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })
        });
        entered_rx.recv().unwrap();
        let ended = Arc::new(AtomicBool::new(false));
        let ending_runtime = Arc::clone(&runtime);
        let ended_flag = Arc::clone(&ended);
        let ending = std::thread::spawn(move || {
            ending_runtime.end_session(session);
            ended_flag.store(true, Ordering::Release);
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!ended.load(Ordering::Acquire));
        release_tx.send(()).unwrap();
        assert_eq!(effect.join().unwrap(), Some(()));
        ending.join().unwrap();
        assert!(!runtime.grant_alive(&token_id));
        assert!(runtime.session(session).is_none());
        let _ = runtime.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn overlapping_old_and_new_pane_retirements_do_not_deadlock() {
        let runtime = std::sync::Arc::new(crate::runtime::Runtime::new());
        for session in ["old-session", "new-session"] {
            runtime
                .tokens()
                .issue_pane(
                    "retirement",
                    "test",
                    vec!["read".into()],
                    (None, None, None),
                    600,
                    session,
                )
                .unwrap();
        }
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let mut workers = Vec::new();
        for sessions in [
            vec!["old-session".to_owned(), "new-session".to_owned()],
            vec!["new-session".to_owned(), "old-session".to_owned()],
        ] {
            let runtime = std::sync::Arc::clone(&runtime);
            let barrier = std::sync::Arc::clone(&barrier);
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                runtime.retire_pane_tokens(&sessions)
            }));
        }
        barrier.wait();
        for worker in workers {
            worker.join().unwrap();
        }
        assert!(runtime.tokens().items.iter().all(|grant| {
            !matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == "old-session" || owner == "new-session")
        }));
        let _ = runtime.shutdown(std::time::Duration::from_secs(1));
    }
}
