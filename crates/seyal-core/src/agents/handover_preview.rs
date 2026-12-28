//! Owner-only, one-use source and destination binding for cross-folder hand-offs.
//!
//! Only replies already joined to a settled, managed task turn are eligible. The volatile preview
//! binds that reply (or its absence), the exact live pane occupancy, and the exact destination and
//! text the person reviewed. The final `agent.handover` call consumes and rechecks the binding.

use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    agents::{task_scope, team::TeamState},
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

const PREVIEW_TTL: Duration = Duration::from_secs(120);
const MAX_PREVIEWS: usize = 32;
const MAX_REPLY_BYTES: usize = 4096;

#[derive(Clone)]
pub(crate) struct Preview {
    pub(crate) agent: String,
    pane: String,
    pub(crate) session: String,
    run_id: String,
    submission_generation: u64,
    source_task: Option<String>,
    reply_source: String,
    reply_digest: Option<String>,
    source_cwd: Option<String>,
    source_identity: Option<(u64, u64)>,
    created: std::time::Instant,
    destination: Option<String>,
    destination_identity: Option<(u64, u64)>,
    confirmation_digest: Option<String>,
}

struct Reply {
    task: String,
    text: String,
    source: String,
}

/// Identity evidence carried from preview consumption into the task admission boundary.
/// These fields stay internal to the handover path and are rechecked by task admission.
#[derive(Debug)]
pub(crate) struct ConsumedPreview {
    pub(crate) destination_identity: (u64, u64),
    pub(crate) source_identity: Value,
}

impl Runtime {
    pub(crate) fn handover_preview_call(&self, p: &Value) -> CallResult {
        self.require_run_owner()?;
        if self.pack_state("teamwork") != crate::packs::PackState::On {
            return Err(err("pack_disabled", "Teamwork is disabled"));
        }
        if p.get("preview_id").is_some() && p["preview_id"].as_str().is_none_or(str::is_empty) {
            return Err(err(
                "invalid_params",
                "preview_id must be a non-empty string",
            ));
        }
        if p["preview_id"].as_str().is_some() {
            self.finish_handover_preview(p)
        } else {
            self.begin_handover_preview(p)
        }
    }

    fn begin_handover_preview(&self, p: &Value) -> CallResult {
        let agent = required(p, "agent")?;
        let pane = required(p, "pane")?;
        let session = required(p, "session")?;
        let run_id = required(p, "run_id")?;
        let (source_generation, reply) = {
            let agents = self.agents.locked();
            let a = agents
                .get(agent)
                .ok_or_else(|| err("not_found", "source agent is no longer present"))?;
            if a.pane.as_deref() != Some(pane) || a.session != session || a.run.id != run_id {
                return Err(err("stale_preview", "source pane or run changed"));
            }
            let reply = self
                .x_team(|team| latest_reply(team, agent, session, run_id, a.submission_generation));
            (a.submission_generation, reply)
        };
        let source_cwd = task_scope::target_cwd(self, agent, session);
        let source_identity = source_cwd
            .as_deref()
            .and_then(task_scope::physical_identity);
        let id = crate::private::random_hex(16)
            .map_err(|_| err("unavailable", "could not create a private hand-off preview"))?;
        let reply_source = reply
            .as_ref()
            .map_or("unavailable", |r| r.source.as_str())
            .to_owned();
        let reply_digest = reply.as_ref().map(|r| digest(r.text.as_bytes()));
        let reply_task = reply.as_ref().map(|r| r.task.clone());
        let record = Preview {
            agent: agent.to_owned(),
            pane: pane.to_owned(),
            session: session.to_owned(),
            run_id: run_id.to_owned(),
            submission_generation: source_generation,
            source_task: reply_task.clone(),
            reply_source: reply_source.clone(),
            reply_digest,
            source_cwd,
            source_identity,
            created: std::time::Instant::now(),
            destination: None,
            destination_identity: None,
            confirmation_digest: None,
        };
        self.x_team(|team| {
            reap(team);
            while team.handover_previews.len() >= MAX_PREVIEWS {
                let oldest = team
                    .handover_previews
                    .iter()
                    .min_by_key(|(_, item)| item.created)
                    .map(|(id, _)| id.clone());
                let Some(oldest) = oldest else { break };
                team.handover_previews.remove(&oldest);
            }
            team.handover_previews.insert(id.clone(), record);
        });
        // The digest above binds the exact stored reply. The preview is a read surface, so
        // apply the current privacy policy only to the projected text.
        let reply_text = reply.map_or_else(String::new, |r| {
            bound_bytes(&self.scrub_text(&r.text), MAX_REPLY_BYTES)
        });
        Ok(json!({
            "preview_id": id,
            "agent": agent,
            "pane": pane,
            "session": session,
            "run_id": run_id,
            "submission_generation": source_generation,
            "reply": reply_text,
            "reply_source": reply_source,
            "reply_task": reply_task,
            "availability": if reply_text_is_empty(&reply_text) { "unavailable" } else { "qualified" },
            "expires_in_ms": PREVIEW_TTL.as_millis() as u64,
        }))
    }

    fn finish_handover_preview(&self, p: &Value) -> CallResult {
        let id = required(p, "preview_id")?;
        let from = required(p, "from")?;
        let new = p
            .get("new")
            .filter(|v| v.is_object())
            .ok_or_else(|| err("invalid_params", "new is required"))?;
        let cwd = required(new, "cwd")?;
        check_text_limits(p)?;
        let identity = task_scope::physical_identity(cwd).ok_or_else(|| {
            err(
                "invalid_params",
                "destination must be an existing canonical local folder",
            )
        })?;
        let digest = confirmation_digest(p);
        let pending = self
            .x_team(|team| team.handover_previews.get(id).cloned())
            .ok_or_else(|| {
                err(
                    "stale_preview",
                    "hand-off preview expired or was already used",
                )
            })?;
        if pending.source_identity.is_none() {
            return Err(err(
                "unavailable",
                "the source folder identity cannot be verified",
            ));
        }
        let current_source_cwd = task_scope::target_cwd(self, &pending.agent, &pending.session);
        let agents = self.agents.locked();
        self.x_team(|team| {
            reap(team);
            let preview = team.handover_previews.get(id).cloned().ok_or_else(|| {
                err(
                    "stale_preview",
                    "hand-off preview expired or was already used",
                )
            })?;
            validate_source(&preview, &agents, team, current_source_cwd.as_deref())?;
            if preview.agent != from {
                return Err(err("stale_preview", "source agent changed"));
            }
            if preview.confirmation_digest.is_some() {
                return Err(err(
                    "stale_preview",
                    "this preview is already bound to a hand-off",
                ));
            }
            if preview.source_identity == Some(identity)
                || preview.source_cwd.as_deref() == Some(cwd)
            {
                return Err(err(
                    "invalid_params",
                    "destination must differ from the source folder",
                ));
            }
            let preview = team.handover_previews.get_mut(id).ok_or_else(|| {
                err(
                    "stale_preview",
                    "hand-off preview expired or was already used",
                )
            })?;
            preview.destination = Some(cwd.to_owned());
            preview.destination_identity = Some(identity);
            preview.confirmation_digest = Some(digest.clone());
            Ok(json!({"preview_id": id, "cwd": cwd, "bound": true}))
        })
    }

    /// Consumes a reviewed preview immediately before the existing handover admission path.
    pub(crate) fn consume_handover_preview(
        &self,
        p: &Value,
    ) -> Result<ConsumedPreview, crate::proto::ErrorBody> {
        self.require_run_owner()?;
        let id = required(p, "preview_id")?;
        let cwd = required(&p["new"], "cwd")?;
        let identity = task_scope::physical_identity(cwd).ok_or_else(|| {
            err(
                "stale_preview",
                "destination folder was replaced or is unavailable",
            )
        })?;
        let digest = confirmation_digest(p);
        check_text_limits(p)?;
        let pending = self
            .x_team(|team| team.handover_previews.get(id).cloned())
            .ok_or_else(|| {
                err(
                    "stale_preview",
                    "hand-off preview expired or was already used",
                )
            })?;
        let current_source_cwd = task_scope::target_cwd(self, &pending.agent, &pending.session);
        let agents = self.agents.locked();
        self.x_team(|team| {
            reap(team);
            let preview = team.handover_previews.get(id).ok_or_else(|| {
                err(
                    "stale_preview",
                    "hand-off preview expired or was already used",
                )
            })?;
            validate_source(preview, &agents, team, current_source_cwd.as_deref())?;
            if preview.confirmation_digest.as_deref() != Some(digest.as_str())
                || preview.destination.as_deref() != Some(cwd)
                || preview.destination_identity != Some(identity)
            {
                return Err(err(
                    "stale_preview",
                    "destination, brief, or selected content changed after review",
                ));
            }
            let destination_identity = preview
                .destination_identity
                .ok_or_else(|| err("stale_preview", "the hand-off destination was not bound"))?;
            let source_identity = json!({
                "agent": preview.agent,
                "pane": preview.pane,
                "session": preview.session,
                "run_id": preview.run_id,
                "submission_generation": preview.submission_generation,
                "source_cwd": preview.source_cwd,
                "source_directory_identity": preview.source_identity.map(|(dev, ino)| json!([dev, ino])),
                "reply_task": preview.source_task,
                "reply_source": if preview.source_task.is_some() { preview.reply_source.clone() } else { "unavailable".to_owned() },
                "reply_digest": preview.reply_digest,
            });
            team.handover_previews.remove(id);
            Ok(ConsumedPreview {
                destination_identity,
                source_identity,
            })
        })
    }
}

fn validate_source(
    preview: &Preview,
    agents: &std::collections::HashMap<String, crate::agent::Agent>,
    team: &TeamState,
    current_source_cwd: Option<&str>,
) -> Result<(), crate::proto::ErrorBody> {
    let a = agents
        .get(&preview.agent)
        .ok_or_else(|| err("stale_preview", "source agent ended"))?;
    if a.pane.as_deref() != Some(preview.pane.as_str())
        || a.session != preview.session
        || a.run.id != preview.run_id
        || a.submission_generation != preview.submission_generation
    {
        return Err(err(
            "stale_preview",
            "source pane, session, run, or turn changed",
        ));
    }
    let reply = latest_reply(
        team,
        &preview.agent,
        &preview.session,
        &preview.run_id,
        preview.submission_generation,
    );
    match (&preview.source_task, reply) {
        (Some(expected), Some(current))
            if expected == &current.task
                && preview.reply_source == current.source
                && preview.reply_digest.as_deref()
                    == Some(digest(current.text.as_bytes()).as_str()) => {}
        (None, None) => {}
        _ => return Err(err("stale_preview", "qualified reply changed after review")),
    }
    if preview.source_cwd.as_deref() != current_source_cwd
        || preview.source_identity != current_source_cwd.and_then(task_scope::physical_identity)
    {
        return Err(err("stale_preview", "source folder identity changed"));
    }
    Ok(())
}

fn latest_reply(
    team: &TeamState,
    agent: &str,
    session: &str,
    run_id: &str,
    generation: u64,
) -> Option<Reply> {
    let (id, task) = team
        .tasks
        .iter()
        .filter(|(_, task)| {
            task.child == agent
                && task.child_session == session
                && task.status == "done"
                && task.delivery == "delivered"
                && task.ext.as_ref().is_some_and(|ext| {
                    ext.correlate_reply
                        && ext.run_id.as_deref() == Some(run_id)
                        && ext.submission == Some(generation)
                        && matches!(
                            ext.source.as_str(),
                            "acp" | "hook" | "transcript" | "screen" | "result"
                        )
                })
                && task
                    .result
                    .as_ref()
                    .is_some_and(|(text, _)| !text.trim().is_empty())
        })
        .max_by_key(|(id, task)| {
            (
                task.result.as_ref().map_or(0, |(_, at)| *at),
                task.created_ms,
                (*id).clone(),
            )
        })?;
    let ext = task.ext.as_ref()?;
    let (text, _) = task.result.as_ref()?;
    Some(Reply {
        task: id.clone(),
        text: text.clone(),
        source: ext.source.clone(),
    })
}

fn confirmation_digest(p: &Value) -> String {
    digest(
        &serde_json::to_vec(&json!({
            "from":p["from"],
            "to":p["to"],
            "new":p["new"],
            "task":p["task"],
            "context":p["context"],
            "holder":p["holder"],
            "delivery_timeout_secs":p["delivery_timeout_secs"],
            "access":p["access"],
            "share":p["share"],
            "worktree":p["worktree"],
        }))
        .unwrap_or_default(),
    )
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn required<'a>(p: &'a Value, key: &str) -> Result<&'a str, crate::proto::ErrorBody> {
    p[key]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| err("invalid_params", format!("{key} is required")))
}

fn check_text_limits(p: &Value) -> Result<(), crate::proto::ErrorBody> {
    let task = required(p, "task")?;
    if task.len() > MAX_REPLY_BYTES {
        return Err(err(
            "invalid_params",
            "brief is limited to 4096 UTF-8 bytes",
        ));
    }
    if p["context"]["notes"]
        .as_str()
        .is_some_and(|notes| notes.len() > MAX_REPLY_BYTES)
    {
        return Err(err(
            "invalid_params",
            "selected content is limited to 4096 UTF-8 bytes",
        ));
    }
    Ok(())
}

fn bound_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

fn reap(team: &mut TeamState) {
    team.handover_previews
        .retain(|_, preview| preview.created.elapsed() < PREVIEW_TTL);
}

fn reply_text_is_empty(text: &str) -> bool {
    text.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{task::TaskExt, team::Task};
    use std::{fs, time::Duration};

    fn source() -> (
        std::sync::Arc<Runtime>,
        String,
        String,
        String,
        u64,
        std::path::PathBuf,
    ) {
        let rt = Runtime::new();
        let source_root = crate::test_support::unique_dir("handover-source-cwd");
        let source_cwd = source_root.join("source");
        fs::create_dir(&source_cwd).unwrap();
        let started = rt
            .call(
                "agent.start",
                json!({"name":"source","kind":"standin","cwd":source_cwd,"argv":["/bin/sh","-c","printf 'ready\\n'; exec sleep 60"],"placement":"tab"}),
            )
            .unwrap();
        let pane = started["pane"].as_str().unwrap().to_owned();
        let session = started["session"].as_str().unwrap().to_owned();
        let run_id = started["run_id"].as_str().unwrap().to_owned();
        let generation = rt
            .agents
            .locked()
            .get("source")
            .unwrap()
            .submission_generation;
        (rt, pane, session, run_id, generation, source_root)
    }

    fn insert_reply(rt: &Runtime, session: &str, run_id: &str, generation: u64, id: &str) {
        rt.x_team(|team| {
            let ext = TaskExt {
                run_id: Some(run_id.into()),
                submission: Some(generation),
                correlate_reply: true,
                source: "screen".into(),
                ..Default::default()
            };
            team.tasks.insert(
                id.into(),
                Task {
                    parent: "person".into(),
                    child: "source".into(),
                    parent_session: String::new(),
                    child_session: session.into(),
                    depth: 1,
                    status: "done".into(),
                    result: Some(("qualified settled answer".into(), 1)),
                    created_ms: 1,
                    summary: "synthetic test task".into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::new(ext)),
                },
            );
        });
    }

    fn confirmation(preview: &Value, cwd: &str) -> Value {
        json!({
            "preview_id": preview["preview_id"],
            "from":"source",
            "new":{"kind":"standin","name":"handoff-target","argv":["/bin/sh","-c","printf 'standin-ready\\n'; printf '> '; while IFS= read -r l; do printf 'got: %s\\n' \"$l\"; printf '> '; done"],"placement":"tab","cwd":cwd},
            "task":"qualified settled answer",
            "context":{"notes":"only selected notes"}
        })
    }

    #[test]
    fn preview_uses_only_exact_settled_source_and_consumes_exact_confirmation_once() {
        let (rt, pane, session, run_id, generation, source_root) = source();
        insert_reply(&rt, &session, &run_id, generation, "t-preview");
        let preview = rt
            .call(
                "agent.handover.preview",
                json!({"agent":"source","pane":pane,"session":session,"run_id":run_id}),
            )
            .unwrap();
        assert_eq!(preview["availability"], "qualified");
        assert_eq!(preview["reply"], "qualified settled answer");
        assert_eq!(preview["reply_source"], "screen");
        assert_eq!(preview["reply_task"], "t-preview");

        let sandbox = crate::test_support::unique_dir("handover-preview");
        let root = sandbox.join("destination");
        fs::create_dir(&root).unwrap();
        let cwd = root.to_string_lossy().into_owned();
        let confirm = confirmation(&preview, &cwd);
        let bound = rt.call("agent.handover.preview", confirm.clone()).unwrap();
        assert_eq!(bound["bound"], true);
        assert_eq!(
            rt.call("agent.handover.preview", confirm.clone())
                .unwrap_err()
                .code,
            "stale_preview",
            "one preview cannot bind a second hand-off"
        );
        let mut changed = confirm.clone();
        changed["share"] = json!(true);
        assert_eq!(
            rt.consume_handover_preview(&changed).unwrap_err().code,
            "stale_preview"
        );
        let mut changed = confirm.clone();
        changed["worktree"] = json!(true);
        assert_eq!(
            rt.consume_handover_preview(&changed).unwrap_err().code,
            "stale_preview"
        );
        let started = rt.call("agent.handover", confirm.clone()).unwrap();
        let task_id = started["task"].as_str().expect("new handover task");
        let recorded = rt.x_team(|team| {
            team.tasks
                .get(task_id)
                .and_then(|task| task.ext.as_ref())
                .and_then(|ext| ext.directory_identity)
        });
        assert_eq!(recorded, task_scope::physical_identity(&cwd));
        assert_eq!(
            rt.consume_handover_preview(&confirm).unwrap_err().code,
            "stale_preview"
        );
        let _ = rt.shutdown(Duration::from_secs(2));
        crate::test_support::remove_own(sandbox).unwrap();
        crate::test_support::remove_own(source_root).unwrap();
    }

    #[test]
    fn preview_applies_current_privacy_patterns_to_cached_reply_text() {
        let (rt, pane, session, run_id, generation, _source_root) = source();
        let secret = "late-preview-secret";
        insert_reply(&rt, &session, &run_id, generation, "t-private-preview");
        rt.x_team(|team| {
            team.tasks.get_mut("t-private-preview").unwrap().result =
                Some((format!("answer contains {secret}"), 1));
        });
        rt.call("privacy.config", json!({"redact":[secret]}))
            .unwrap();

        let preview = rt
            .call(
                "agent.handover.preview",
                json!({"agent":"source","pane":pane,"session":session,"run_id":run_id}),
            )
            .unwrap();
        assert_eq!(preview["availability"], "qualified");
        assert_eq!(preview["reply"], "answer contains ***");
        assert!(!preview["reply"].as_str().unwrap().contains(secret));
    }

    #[test]
    fn preview_refuses_grants_changed_turns_and_replaced_destinations() {
        let (rt, pane, session, run_id, generation, source_root) = source();
        insert_reply(&rt, &session, &run_id, generation, "t-stale");
        let params = json!({"agent":"source","pane":pane,"session":session,"run_id":run_id});
        // Keep the owner's non-destructive call first so a disabled-pack run reports the
        // actual lock reason to the pack inventory instead of the later scoped denial.
        let preview = rt
            .call("agent.handover.preview", params.clone())
            .unwrap_or_else(|error| {
                panic!(
                    "owner preview should be available under the normal Teamwork policy: {} {}",
                    error.code, error.message
                )
            });
        let mut grant = crate::access::Caller::full();
        grant.token = Some("test-grant".into());
        assert_eq!(
            crate::access::with_caller(Some(grant), || rt
                .call("agent.handover.preview", params.clone()))
            .unwrap_err()
            .code,
            "denied"
        );

        let sandbox = crate::test_support::unique_dir("handover-replace");
        let root = sandbox.join("destination");
        let old = sandbox.join("original");
        fs::create_dir(&root).unwrap();
        let cwd = root.to_string_lossy().into_owned();
        let confirm = confirmation(&preview, &cwd);
        rt.call("agent.handover.preview", confirm.clone()).unwrap();
        fs::rename(&root, &old).unwrap();
        fs::create_dir_all(&root).unwrap();
        assert_eq!(
            rt.consume_handover_preview(&confirm).unwrap_err().code,
            "stale_preview"
        );

        let mut agents = rt.agents.locked();
        let source = agents.get_mut("source").unwrap();
        let original_session = source.session.clone();
        source.session = "replacement-session".into();
        drop(agents);
        assert_eq!(
            rt.consume_handover_preview(&confirm).unwrap_err().code,
            "stale_preview"
        );
        let mut agents = rt.agents.locked();
        let source = agents.get_mut("source").unwrap();
        source.session = original_session;
        source.submission_generation += 1;
        drop(agents);
        assert_eq!(
            rt.consume_handover_preview(&confirm).unwrap_err().code,
            "stale_preview"
        );
        let _ = rt.shutdown(Duration::from_secs(2));
        crate::test_support::remove_own(sandbox).unwrap();
        crate::test_support::remove_own(source_root).unwrap();
    }

    #[test]
    fn task_claim_rechecks_the_consumed_source_occupant_and_reply() {
        for change in ["run", "reply", "cwd"] {
            let (rt, pane, session, run_id, generation, source_root) = source();
            insert_reply(&rt, &session, &run_id, generation, "t-preview");
            let preview = rt
                .call(
                    "agent.handover.preview",
                    json!({"agent":"source","pane":pane,"session":session,"run_id":run_id}),
                )
                .unwrap();
            let sandbox = crate::test_support::unique_dir("handover-source-claim");
            let root = sandbox.join("destination");
            fs::create_dir(&root).unwrap();
            let confirm = confirmation(&preview, &root.to_string_lossy());
            rt.call("agent.handover.preview", confirm.clone()).unwrap();

            let callback_rt = rt.clone();
            let callback_run = run_id.clone();
            let callback_source_root = source_root.clone();
            crate::agents::task_limits::set_admission_hook(&rt, move || {
                if change == "reply" {
                    insert_reply(
                        &callback_rt,
                        &session,
                        &callback_run,
                        generation,
                        "t-replacement",
                    );
                } else if change == "run" {
                    if let Some(source) = callback_rt.agents.locked().get_mut("source") {
                        source.run.id = "replaced-run-identity".into();
                    }
                } else {
                    let cwd = callback_source_root.join("source");
                    fs::rename(&cwd, callback_source_root.join("moved-source")).unwrap();
                    fs::create_dir(cwd).unwrap();
                }
            });
            let stale = rt
                .call("agent.handover", confirm)
                .expect_err("source changed after preview consumption");
            assert_eq!(stale.code, "stale_preview", "{stale:?}");
            assert!(
                rt.x_team(|team| team
                    .tasks
                    .values()
                    .all(|task| task.child != "handoff-target")),
                "stale source was admitted"
            );
            let _ = rt.shutdown(Duration::from_secs(2));
            crate::test_support::remove_own(sandbox).unwrap();
            crate::test_support::remove_own(source_root).unwrap();
        }
    }

    #[test]
    fn brief_and_selected_content_limits_count_utf8_bytes() {
        let text = "界".repeat(1366);
        let p = json!({"task":text,"context":{"notes":"selected"}});
        assert_eq!(check_text_limits(&p).unwrap_err().code, "invalid_params");
        let clipped = bound_bytes(&text, MAX_REPLY_BYTES);
        assert!(clipped.len() <= MAX_REPLY_BYTES);
        assert!(clipped.is_char_boundary(clipped.len()));
        assert!(check_text_limits(&json!({"task":"ok","context":{"notes":text}})).is_err());
    }
}
