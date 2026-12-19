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
}

/// Absolute path of the command-line client: `SEYAL_CLI` when the daemon was started with one
/// (the app that embeds the runtime sets it), else a `seyalctl` next to this program.
fn cli_path() -> Option<String> {
    let given = std::env::var_os("SEYAL_CLI").map(std::path::PathBuf::from);
    if let Some(p) = given.filter(|p| p.is_absolute() && p.is_file()) {
        return p.to_str().map(String::from);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // Test and bench binaries live one level down (`deps/`).
    [Some(dir), dir.parent()]
        .into_iter()
        .flatten()
        .map(|d| d.join("seyalctl"))
        .find(|p| p.is_file())
        .and_then(|p| p.to_str().map(String::from))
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
                transcript: None,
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
        let pane_id = match pane {
            PaneRef::None => None,
            PaneRef::New => Some(self.model.locked().reserve_pane(session)),
            PaneRef::Existing(p) => Some(p.to_string()),
        };
        self.pane_tree.locked().record(session, pane_id.clone());
        env.push(("SEYAL_SESSION".into(), session.into()));
        if let Some(cli) = cli_path() {
            env.push(("SEYAL_CLI".into(), cli));
        }
        let scoped_spawn = crate::pane_spawn::origin().is_some();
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
        if pane_id.is_some() || scoped_spawn {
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
        // A restored session replaces its previous credential.
        tokens.remove_subject(&subject);
        let mut scopes = vec!["read".into(), "input".into()];
        if pane.is_some() {
            scopes.push("spawn".into());
        }
        let label = pane.map_or_else(|| format!("session {session}"), |p| format!("pane {p}"));
        tokens
            .issue_targets(
                &label,
                "agent",
                &subject,
                scopes,
                (
                    Some(vec![session.into()]),
                    pane.map(|p| vec![p.into()]),
                    None,
                ),
                TOKEN_TTL_SECS,
            )
            .map(|(_, secret)| secret)
            .map_err(|(code, message)| {
                err(&code, format!("cannot issue terminal token: {message}"))
            })
    }

    /// Called when a session ends: its token goes, and so does an unused pane reservation.
    pub(crate) fn drop_session_env(&self, session: &str) {
        self.pane_tree.locked().end(session);
        self.rx
            .tokens
            .locked()
            .remove_subject(&format!("{SUBJECT}{session}"));
        self.model.locked().release_pane(session);
    }

    /// At start: tokens of sessions that no longer exist are gone.
    pub(crate) fn drop_stale_pane_tokens(&self) {
        self.tokens().remove_prefix(SUBJECT);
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
        }
        #[derive(Deserialize)]
        struct Rep {
            pane: String,
            #[serde(default)]
            state: Value,
            message: Option<String>,
            #[serde(default)]
            seq: u64,
            wait: Option<Value>,
            reply: Option<String>,
            hook: Option<Hook>,
            /// A built-in kind's hook, mapped by `seyalctl agent hook`, names its transcript here.
            transcript: Option<HookTranscript>,
        }
        #[derive(Deserialize)]
        struct HookTranscript {
            kind: String,
            path: String,
        }
        let mut a: Rep = params(p)?;
        // The transcript path this report names, if its hook carries one; kept only through
        // this pane-authenticated call (never `agent.report`), and only for a kind whose
        // `hooks.transcript_field` is set in the active manifest.
        let mut transcript: Option<(String, String)> = a.transcript.take().and_then(|t| {
            let named = self.x_inner(|i| {
                i.manifest
                    .active
                    .kind(&t.kind)
                    .and_then(|k| k.hooks.as_ref())
                    .is_some_and(|h| h.transcript_field.is_some())
            });
            (named && t.path.len() <= 4096 && !t.path.chars().any(|c| c.is_control()))
                .then_some((t.kind, t.path))
        });
        if let Some(h) = a.hook.take() {
            let profile = self
                .x_inner(|i| {
                    i.manifest
                        .active
                        .kind(&h.kind)
                        .and_then(|k| k.hooks.clone())
                })
                .ok_or_else(|| {
                    err(
                        "invalid_params",
                        format!(
                            "agent kind {} has no hook profile in its manifest entry",
                            h.kind
                        ),
                    )
                })?;
            let fields = crate::hooks::bound_fields(&h.fields);
            if let Some(path) = crate::hooks::transcript_field_value(&profile, &fields) {
                transcript = Some((h.kind.clone(), path));
            }
            // An event that says nothing about state changes nothing (its transcript path is
            // still the agent's own word about where its conversation is).
            let Some(m) = crate::hooks::map_event(&profile, &h.event, &fields) else {
                if let Some((kind, path)) = transcript.take() {
                    self.note_transcript(&a.pane, kind, path);
                }
                return Ok(json!({"applied": false, "mapped": false}));
            };
            a.state = json!(m.state);
            a.wait = m.wait;
            a.reply = m.reply;
        }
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
            json!({"agent": name, "state": a.state, "message": a.message, "seq": a.seq, "wait": a.wait, "reply": a.reply}),
        )
        .inspect(|_| {
            if let Some((kind, path)) = transcript {
                self.note_transcript(&a.pane, kind, path);
            }
        })
        .map(|r| json!({"agent": name, "applied": r["applied"]}))
    }

    /// Keeps `path` (a transcript file a hook of `kind` named) on the agent of `pane`'s session,
    /// privately: a new value replaces the old one, and nothing serializes it.
    fn note_transcript(&self, pane: &str, kind: String, path: String) {
        let Some(session) = self
            .model
            .locked()
            .panes
            .iter()
            .find(|x| x.id == pane)
            .map(|x| x.session.clone())
        else {
            return;
        };
        let name = self.register_pane_agent(pane, &session);
        if let Some(a) = self.agents.locked().get_mut(&name) {
            a.transcript = Some(crate::agent::TranscriptRef { kind, path });
        }
    }
}
