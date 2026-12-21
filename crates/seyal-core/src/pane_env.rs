//! Terminal identity and login-shell integration for child processes.
//!
//! Pane tokens bind the CLI and MCP to the pane and its session with read, input and
//! subtree spawning. A scoped detached child gets read and input for its session.
//! Core revokes these credentials when a session closes or the daemon restarts.

use crate::sync::LockExt;
use std::{
    ffi::{OsStr, OsString},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

/// Prefix of the subject of every pane token.
pub(crate) const SUBJECT: &str = "pane-session:";
/// Variable that turns shell integration off for one spawn (`0`), e.g. in `pane.split {env}`.
pub(crate) const INTEGRATION_VAR: &str = "SEYAL_SHELL_INTEGRATION";
const TOKEN_TTL_SECS: u64 = 30 * 24 * 3600;

/// Which pane a new session belongs to.
#[derive(Clone, Copy)]
pub(crate) enum PaneRef<'a> {
    /// A session with no pane (or one that is bound later).
    None,
    /// A pane that is about to be created for the session: its id is reserved now.
    New,
    /// A pane that exists and gets a new session.
    Existing(&'a str),
    /// An SSH child without Seyal runtime context or credentials.
    Uncredentialed,
    /// A restored session being explicitly resumed. Keep existing placement and no pane
    /// credentials, but give it the current session identity and CLI path.
    Resume,
}

impl Runtime {
    pub(crate) fn register_pane_agent(&self, pane: &str, session: &str) -> String {
        let mut agents = self.agents.locked();
        if let Some(agent) = agents.values().find(|a| a.session == session) {
            return agent.name.clone();
        }
        let mut name = format!("pane-{pane}");
        while agents.contains_key(&name) {
            name.push('_');
        }
        let now = std::time::Instant::now();
        agents.insert(
            name.clone(),
            crate::agent::Agent {
                name: name.to_string(),
                kind: "reported".into(),
                pane: Some(pane.to_string()),
                session: session.to_string(),
                parent: None,
                role: None,
                lifetime: crate::agent::Lifetime::Persistent,
                report: None,
                provider_session: None,
                created: now,
                state_since: now,
                last_state: crate::agent::State::Unknown,
                last_wait: None,
                wait_since: now,
            },
        );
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
        let uncredentialed = matches!(pane, PaneRef::Uncredentialed | PaneRef::Resume);
        let has_session_context = !matches!(pane, PaneRef::Uncredentialed);
        let pane_id = match pane {
            PaneRef::None => None,
            PaneRef::New => Some(self.model.locked().reserve_pane(session)),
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
                )
            });
        }
        if has_session_context {
            env.push(("SEYAL_SESSION".into(), session.into()));
            if let Some(cli) = crate::platform::process::cli_path() {
                env.push(("SEYAL_CLI".into(), cli));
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
        Ok(argv)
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

    /// A detached session started by a pane gets a token too, with no pane or spawn scope.
    fn issue_terminal_token(
        &self,
        session: &str,
        pane: Option<&str>,
    ) -> Result<String, crate::proto::ErrorBody> {
        let subject = format!("{SUBJECT}{session}");
        let mut tokens = self.tokens();
        let mut scopes = vec!["read".into(), "input".into()];
        if pane.is_some() {
            scopes.push("spawn".into());
        }
        let label = pane.map_or_else(|| format!("session {session}"), |p| format!("pane {p}"));
        tokens
            .issue_pane(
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
        self.tokens().remove_pane_sessions(sessions);
    }

    /// Cleans up setup for a session that failed before publication, preserving any earlier
    /// credential unless this attempt issued a specific replacement secret.
    pub(crate) fn cleanup_unpublished_session(&self, session: &str, pane_token: Option<&str>) {
        let incumbent = self.sessions.locked().contains_key(session);
        if !incumbent {
            self.pane_tree.locked().end(session);
        }
        if let Some(secret) = pane_token {
            self.tokens().remove_pane_credential(session, secret);
        }
        if !incumbent {
            self.model.locked().release_pane(session);
        }
    }

    /// At start: tokens of sessions that no longer exist are gone.
    pub(crate) fn drop_stale_pane_tokens(&self) {
        let live: std::collections::HashSet<String> =
            self.sessions.locked().keys().cloned().collect();
        self.tokens().remove_stale_pane_sessions(&live);
    }

    /// `pane.report`: the program in a pane says what it is doing. It becomes the report of the
    /// agent on that pane's session (one is registered if there is none): a claim, never proof.
    pub(crate) fn pane_report(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(Deserialize)]
        struct Rep {
            pane: String,
            state: Value,
            message: Option<String>,
            #[serde(default)]
            seq: u64,
            wait: Option<Value>,
        }
        let a: Rep = params(p)?;
        let session = self
            .model
            .locked()
            .panes
            .iter()
            .find(|x| x.id == a.pane)
            .map(|x| x.session.clone())
            .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
        let name = self.register_pane_agent(&a.pane, &session);
        self.agent_call(
            "agent.report",
            json!({"agent": name, "state": a.state, "message": a.message, "seq": a.seq, "wait": a.wait}),
        )
        .map(|r| json!({"agent": name, "applied": r["applied"]}))
    }
}
