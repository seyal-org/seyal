//! Volatile correlation between one managed task submission and its provider hook reply.
//! Hook claims never change run lifecycle or submission authority.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::{agent::Agent, sync::LockExt};

const RETIRED_LIMIT: usize = 64;
const RUN_LIMIT: usize = 256;
const SETTLE_GRACE: Duration = Duration::from_secs(3);
const REPLY_LIMIT: usize = 16 * 1024;

#[derive(Default)]
pub(crate) struct HookJoin {
    runs: HashMap<String, RunJoin>,
}

#[derive(Default)]
struct RunJoin {
    active: Option<Binding>,
    retired: HashSet<(String, String)>,
    disabled: bool,
}

struct Binding {
    run_id: String,
    task_id: String,
    agent: String,
    kind: String,
    pane: Option<String>,
    session: String,
    generation: u64,
    digest: String,
    profile_revision: String,
    provider_session: Option<String>,
    provider_key: Option<String>,
    transcript_cursor: Option<crate::agents::transcript::AppendCursor>,
    reply: Option<String>,
    settled_at: Option<Instant>,
}

pub(crate) struct HookJoinEvent<'a> {
    pub name: &'a str,
    pub pane: &'a str,
    pub session: &'a str,
    pub kind: &'a str,
    pub provider_session: &'a str,
    pub provider_key: &'a str,
    pub profile_revision: &'a str,
}

fn safe_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}

impl crate::runtime::Runtime {
    /// Arms only after guarded prompt admission succeeded, for a task whose own ID is in the
    /// exact bytes sent. This in-memory join authority is never persisted.
    pub(crate) fn arm_hook_join(
        &self,
        agent: &Agent,
        task_id: &str,
        generation: u64,
        text: &str,
        profile_revision: Option<&str>,
    ) {
        if task_id.is_empty() || !text.contains(task_id) {
            return;
        }
        let Some(profile_revision) = profile_revision else {
            return;
        };
        let digest = crate::work::sha256_hex(text.as_bytes());
        let mut joins = self.hook_joins.locked();
        if !joins.runs.contains_key(&agent.run.id) && joins.runs.len() >= RUN_LIMIT {
            return;
        }
        let run = joins.runs.entry(agent.run.id.clone()).or_default();
        if run.disabled {
            return;
        }
        if let Some(old) = run.active.take()
            && let (Some(provider_session), Some(provider_key)) =
                (old.provider_session.as_deref(), old.provider_key.as_deref())
        {
            if run.retired.len() >= RETIRED_LIMIT {
                run.disabled = true;
                return;
            }
            run.retired
                .insert((provider_session.into(), provider_key.into()));
        }
        run.active = Some(Binding {
            run_id: agent.run.id.clone(),
            task_id: task_id.into(),
            agent: agent.name.clone(),
            kind: agent.kind.clone(),
            pane: agent.pane.clone(),
            session: agent.session.clone(),
            generation,
            digest,
            provider_session: None,
            provider_key: None,
            transcript_cursor: None,
            reply: None,
            settled_at: None,
            profile_revision: profile_revision.to_owned(),
        });
    }

    pub(crate) fn accept_hook_join_submit(&self, event: HookJoinEvent<'_>, digest: &str) {
        let HookJoinEvent {
            name,
            pane,
            session,
            kind,
            provider_session,
            provider_key,
            profile_revision,
        } = event;
        if !safe_key(provider_session)
            || !safe_key(provider_key)
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return;
        }
        let identity = self
            .agents
            .locked()
            .get(name)
            .filter(|a| {
                a.session == session
                    && a.pane.as_deref() == Some(pane)
                    && a.kind == kind
                    && a.provider_session
                        .as_deref()
                        .is_none_or(|bound| bound == provider_session)
            })
            .map(|a| {
                (
                    a.run.id.clone(),
                    a.submission_generation,
                    a.provider_session
                        .as_deref()
                        .filter(|id| *id == provider_session)
                        .and(a.transcript.as_ref())
                        .cloned(),
                )
            });
        let Some((run_id, generation, named)) = identity else {
            return;
        };
        let cursor = named.and_then(|named| {
            let profile = self.x_inner(|i| {
                i.manifest
                    .active
                    .kind(kind)
                    .and_then(|k| k.transcript.clone())
            })?;
            profile.reply.as_ref()?;
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            crate::agents::transcript::append_cursor(&named.path, &profile, home.as_deref()).ok()
        });
        let mut joins = self.hook_joins.locked();
        let Some(run) = joins.runs.get_mut(&run_id).filter(|r| !r.disabled) else {
            return;
        };
        let key = (provider_session.to_owned(), provider_key.to_owned());
        if run.retired.contains(&key) {
            return;
        }
        let Some(binding) = run.active.as_mut().filter(|b| {
            b.generation == generation
                && b.run_id == run_id
                && !b.task_id.is_empty()
                && b.agent == name
                && b.session == session
                && b.pane.as_deref() == Some(pane)
                && b.kind == kind
                && b.profile_revision == profile_revision
        }) else {
            return;
        };
        if binding.digest != digest {
            return;
        }
        match (&binding.provider_session, &binding.provider_key) {
            (None, None) => {
                binding.provider_session = Some(provider_session.into());
                binding.provider_key = Some(provider_key.into());
                binding.transcript_cursor = cursor;
            }
            (Some(old_session), Some(old_key))
                if old_session == provider_session && old_key == provider_key => {}
            (Some(old_session), Some(old_key)) => {
                if run.retired.len().saturating_add(2) > RETIRED_LIMIT {
                    run.disabled = true;
                    run.active = None;
                    return;
                }
                run.retired.insert((old_session.clone(), old_key.clone()));
                run.retired.insert(key);
                run.active = None;
            }
            _ => {
                run.active = None;
            }
        }
    }

    pub(crate) fn accept_hook_join_stop(&self, event: HookJoinEvent<'_>, reply: &str) {
        let HookJoinEvent {
            name,
            pane,
            session,
            kind,
            provider_session,
            provider_key,
            profile_revision,
        } = event;
        if !safe_key(provider_session) || !safe_key(provider_key) {
            return;
        }
        let identity = self
            .agents
            .locked()
            .get(name)
            .filter(|a| {
                a.session == session
                    && a.pane.as_deref() == Some(pane)
                    && a.kind == kind
                    && a.provider_session
                        .as_deref()
                        .is_none_or(|bound| bound == provider_session)
            })
            .map(|a| (a.run.id.clone(), a.submission_generation));
        let Some((run_id, generation)) = identity else {
            return;
        };
        let mut joins = self.hook_joins.locked();
        let Some(run) = joins.runs.get_mut(&run_id).filter(|r| !r.disabled) else {
            return;
        };
        let Some(binding) = run.active.as_mut().filter(|b| {
            b.run_id == run_id
                && b.generation == generation
                && b.agent == name
                && !b.task_id.is_empty()
                && b.session == session
                && b.pane.as_deref() == Some(pane)
                && b.kind == kind
                && b.profile_revision == profile_revision
                && b.provider_session.as_deref() == Some(provider_session)
                && b.provider_key.as_deref() == Some(provider_key)
                && b.reply.is_none()
        }) else {
            return;
        };
        let cleaned = crate::agents::manifest::redact(reply).0;
        binding.reply = Some(crate::agents::sanitize(&cleaned, REPLY_LIMIT, true));
    }

    /// Returns true during a short grace after the first independently settled observation while
    /// a matching Stop is still pending. The caller must not cache screen evidence in that time.
    pub(crate) fn hook_join_wait(&self, name: &str, session: &str, generation: u64) -> bool {
        let run_id = {
            let agents = self.agents.locked();
            let Some(agent) = agents
                .get(name)
                .filter(|a| a.session == session && a.submission_generation == generation)
            else {
                return false;
            };
            agent.run.id.clone()
        };
        let mut joins = self.hook_joins.locked();
        let Some(run) = joins.runs.get_mut(&run_id) else {
            return false;
        };
        let Some(binding) = run
            .active
            .as_mut()
            .filter(|b| b.generation == generation && b.reply.is_none())
        else {
            return false;
        };
        let at = binding.settled_at.get_or_insert_with(Instant::now);
        if at.elapsed() < SETTLE_GRACE {
            return true;
        }
        let Some(old) = run.active.take() else {
            return false;
        };
        if let (Some(provider_session), Some(provider_key)) =
            (old.provider_session, old.provider_key)
        {
            if run.retired.len() >= RETIRED_LIMIT {
                run.disabled = true;
            } else {
                run.retired.insert((provider_session, provider_key));
            }
        }
        false
    }

    /// Consumes a qualified reply only after the caller independently proved the exact generation
    /// settled. Tombstones prevent duplicate or stale Stop replay.
    pub(crate) fn take_hook_join_reply(
        &self,
        name: &str,
        session: &str,
        generation: u64,
    ) -> Option<String> {
        let run_id = {
            let agents = self.agents.locked();
            let agent = agents
                .get(name)
                .filter(|a| a.session == session && a.submission_generation == generation)?;
            agent.run.id.clone()
        };
        let mut joins = self.hook_joins.locked();
        let run = joins.runs.get_mut(&run_id)?;
        let binding = run
            .active
            .as_ref()
            .filter(|b| b.generation == generation && b.reply.is_some())?;
        let key = (
            binding.provider_session.clone()?,
            binding.provider_key.clone()?,
        );
        let reply = binding.reply.clone()?;
        if run.retired.len() >= RETIRED_LIMIT {
            run.disabled = true;
            run.active = None;
            return None;
        }
        run.retired.insert(key);
        run.active = None;
        Some(reply)
    }

    /// Exact provider turn identity accepted for the current task submission. This remains
    /// process-local and is available only to internal evidence extraction.
    pub(crate) fn hook_join_provider_identity(
        &self,
        name: &str,
        session: &str,
        task_id: &str,
        generation: u64,
    ) -> Option<(String, String, crate::agents::transcript::AppendCursor)> {
        let run_id = {
            let agents = self.agents.locked();
            let agent = agents
                .get(name)
                .filter(|a| a.session == session && a.submission_generation == generation)?;
            agent.run.id.clone()
        };
        let joins = self.hook_joins.locked();
        let binding = joins.runs.get(&run_id)?.active.as_ref().filter(|b| {
            b.task_id == task_id && b.generation == generation && b.session == session
        })?;
        Some((
            binding.provider_session.clone()?,
            binding.provider_key.clone()?,
            binding.transcript_cursor.clone()?,
        ))
    }

    pub(crate) fn clear_hook_join(&self, name: &str, session: &str) {
        self.hook_joins.locked().runs.retain(|_, run| {
            !run.active
                .as_ref()
                .is_some_and(|b| b.agent == name && b.session == session)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (
        std::sync::Arc<crate::runtime::Runtime>,
        String,
        String,
        String,
        String,
        String,
        u64,
        String,
    ) {
        use crate::agents::manifest::{
            HookCorrelation, HookEvent, HookOut, HookProfile, HookRule, KindManifest,
        };

        let rt = crate::runtime::Runtime::new();
        rt.x_inner(|i| {
            let profile = KindManifest {
                command: vec!["/bin/sh".into()],
                hooks: Some(HookProfile {
                    shared_server: None,
                    settings: vec![".fixture-agent".into(), "hooks.json".into()],
                    events: vec![
                        HookEvent {
                            event: "UserPromptSubmit".into(),
                            report: "hook".into(),
                        },
                        HookEvent {
                            event: "Stop".into(),
                            report: "hook".into(),
                        },
                    ],
                    rules: vec![
                        HookRule {
                            event: "UserPromptSubmit".into(),
                            when: None,
                            out: HookOut::Working,
                        },
                        HookRule {
                            event: "Stop".into(),
                            when: None,
                            out: HookOut::Idle {
                                background: None,
                                reply: Some("last_assistant_message".into()),
                            },
                        },
                    ],
                    correlation: Some(HookCorrelation {
                        submit_event: "UserPromptSubmit".into(),
                        stop_event: "Stop".into(),
                        session_field: "session_id".into(),
                        submit_key_field: "prompt_id".into(),
                        prompt_field: "prompt".into(),
                        reply_field: "last_assistant_message".into(),
                        prompt_envelope: None,
                    }),
                    ..HookProfile::default()
                }),
                ..KindManifest::default()
            };
            i.manifest
                .active
                .manifest
                .kinds
                .insert("fixture-agent".into(), profile);
        });
        let started = rt
            .call(
                "agent.start",
                json!({"name":"join", "kind":"fixture-agent",
            "placement":"tab", "argv":["/bin/sh","-c","sleep 60"]}),
            )
            .unwrap();
        let pane = started["pane"].as_str().unwrap().to_owned();
        let session = started["session"].as_str().unwrap().to_owned();
        let generation = 42;
        let text = "Task core-task-17\nDo the bounded test.".to_owned();
        let revision = rt.x_inner(|i| {
            crate::hooks::profile_revision(
                i.manifest
                    .active
                    .kind("fixture-agent")
                    .unwrap()
                    .hooks
                    .as_ref()
                    .unwrap(),
            )
        });
        {
            let mut agents = rt.agents.locked();
            let agent = agents.get_mut("join").unwrap();
            agent.submission_generation = generation;
            rt.arm_hook_join(agent, "core-task-17", generation, &text, Some(&revision));
        }
        let digest = crate::work::sha256_hex(text.as_bytes());
        (
            rt,
            "join".into(),
            pane,
            session,
            "provider-session".into(),
            text,
            generation,
            format!("{revision}:{digest}"),
        )
    }

    #[test]
    fn a_matching_submit_stop_pair_is_one_use_and_bound_to_the_exact_identity() {
        let (rt, name, pane, session, provider_session, _text, generation, binding) = fixture();
        let (revision, digest) = binding.split_once(':').unwrap();
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "prompt-key-1",
                profile_revision: revision,
            },
            "too early",
        );
        assert!(
            rt.take_hook_join_reply(&name, &session, generation)
                .is_none()
        );
        rt.call("pane.report", json!({"pane":pane, "hook":{"kind":"fixture-agent",
            "event":"UserPromptSubmit", "revision":revision,
            "fields":{"session_id":provider_session, "prompt_id":"prompt-key-1", "prompt":digest}}})).unwrap();
        rt.call(
            "pane.report",
            json!({"pane":pane, "hook":{"kind":"fixture-agent",
            "event":"Stop", "revision":revision,
            "fields":{"session_id":provider_session, "prompt_id":"prompt-key-1",
                "last_assistant_message":"qualified reply"}}}),
        )
        .unwrap();
        assert_eq!(
            rt.take_hook_join_reply(&name, &session, generation)
                .as_deref(),
            Some("qualified reply")
        );
        assert!(
            rt.take_hook_join_reply(&name, &session, generation)
                .is_none()
        );
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "prompt-key-1",
                profile_revision: revision,
            },
            "duplicate",
        );
        assert!(
            rt.take_hook_join_reply(&name, &session, generation)
                .is_none()
        );
    }

    #[test]
    fn mismatched_pane_profile_session_digest_and_conflicting_submit_keys_withhold_reply() {
        let (rt, name, pane, session, provider_session, _text, generation, binding) = fixture();
        let (revision, digest) = binding.split_once(':').unwrap();
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: "other-pane",
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            digest,
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: "replaced-session",
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            digest,
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "other-fixture",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            digest,
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: "other-provider-session",
                provider_key: "key-a",
                profile_revision: revision,
            },
            digest,
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            &"0".repeat(64),
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: "stale-profile-revision",
            },
            digest,
        );
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            "unmatched",
        );
        assert!(
            rt.take_hook_join_reply(&name, &session, generation)
                .is_none()
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            digest,
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-b",
                profile_revision: revision,
            },
            digest,
        );
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-a",
                profile_revision: revision,
            },
            "old key",
        );
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: &name,
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: &provider_session,
                provider_key: "key-b",
                profile_revision: revision,
            },
            "conflicting key",
        );
        assert!(
            rt.take_hook_join_reply(&name, &session, generation)
                .is_none()
        );
    }

    #[test]
    fn repeated_task_bodies_get_distinct_digests_and_cold_runtime_has_no_join_authority() {
        let (rt, _name, _pane, _session, _provider_session, text, generation, first) = fixture();
        let (revision, first_digest) = first.split_once(':').unwrap();
        let second_text = text.replace("core-task-17", "core-task-18");
        let second_digest = crate::work::sha256_hex(second_text.as_bytes());
        assert_ne!(first_digest, second_digest);
        {
            let mut agents = rt.agents.locked();
            let agent = agents.get_mut("join").unwrap();
            agent.submission_generation = generation + 1;
            rt.arm_hook_join(
                agent,
                "core-task-18",
                generation + 1,
                &second_text,
                Some(revision),
            );
        }
        let cold = crate::runtime::Runtime::new();
        assert!(
            cold.take_hook_join_reply("join", "missing", generation + 1)
                .is_none()
        );
        let pane = rt
            .agents
            .locked()
            .get("join")
            .unwrap()
            .pane
            .clone()
            .unwrap();
        let session = rt.agents.locked().get("join").unwrap().session.clone();
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: "join",
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: "provider-session",
                provider_key: "key-2",
                profile_revision: revision,
            },
            first_digest,
        );
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: "join",
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: "provider-session",
                provider_key: "key-2",
                profile_revision: revision,
            },
            "stale task reply",
        );
        assert!(
            rt.take_hook_join_reply("join", &session, generation + 1)
                .is_none()
        );
        rt.accept_hook_join_submit(
            HookJoinEvent {
                name: "join",
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: "provider-session",
                provider_key: "key-2",
                profile_revision: revision,
            },
            &second_digest,
        );
        rt.accept_hook_join_stop(
            HookJoinEvent {
                name: "join",
                pane: &pane,
                session: &session,
                kind: "fixture-agent",
                provider_session: "provider-session",
                provider_key: "key-2",
                profile_revision: revision,
            },
            "second task reply",
        );
        assert_eq!(
            rt.take_hook_join_reply("join", &session, generation + 1)
                .as_deref(),
            Some("second task reply")
        );
    }

    #[test]
    fn correlated_stop_reply_never_enters_the_ordinary_agent_report() {
        let (rt, name, pane, _session, _provider_session, _text, _generation, _binding) = fixture();
        rt.call(
            "pane.report",
            json!({"pane":pane, "hook":{"kind":"fixture-agent", "event":"Stop",
            "fields":{"session_id":"provider-session", "prompt_id":"orphan-key",
                "last_assistant_message":"unbound reply must not be public"}}}),
        )
        .unwrap();
        let agents = rt.agents.locked();
        let agent = agents.get(&name).unwrap();
        assert!(agent.report.as_ref().is_none_or(|r| r.reply.is_none()));
        assert!(
            agent
                .submission_report
                .as_ref()
                .is_none_or(|r| r.reply.is_none())
        );
    }
}
