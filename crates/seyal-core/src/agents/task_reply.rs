//! Exact reply reads for settled tasks.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    access::{self, Caller, acts_for_person},
    runtime::{CallResult, Runtime, err, params},
};

struct TaskReplyRecord {
    parent_session: String,
    status: String,
    recovered_at_restart: bool,
    result: Option<String>,
    run_id: Option<String>,
    generation: Option<u64>,
    source: Option<String>,
}

const DENIED: &str = "reply is unavailable to this caller";
impl Runtime {
    pub(crate) fn x_agent_reply(self: &Arc<Self>, p: &Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ReplyArgs {
            task: String,
        }
        let args: ReplyArgs = params(p.clone())?;
        if args.task.is_empty() {
            return Err(err("invalid_params", "task id must not be empty"));
        }
        self.task_reply(&args.task)
    }

    fn task_reply(self: &Arc<Self>, id: &str) -> CallResult {
        let owner = task_reply_owner(&access::current());
        let snapshot = self.x_team(|team| {
            team.tasks.get(id).map(|task| TaskReplyRecord {
                parent_session: task.parent_session.clone(),
                status: task.status.clone(),
                recovered_at_restart: task.ext.as_ref().is_some_and(|ext| ext.orphaned_at_restart),
                result: task.result.as_ref().map(|(text, _)| text.clone()),
                run_id: task.ext.as_ref().and_then(|ext| ext.run_id.clone()),
                generation: task.ext.as_ref().and_then(|ext| ext.submission),
                source: task
                    .ext
                    .as_ref()
                    .and_then(|ext| (!ext.source.is_empty()).then(|| ext.source.clone())),
            })
        });
        let Some(snapshot) = snapshot else {
            return if owner {
                Ok(unavailable(json!({"task":id}), None, None, "retained"))
            } else {
                Err(err("denied", DENIED))
            };
        };
        if !owner && !self.task_reply_allowed(&snapshot) {
            return Err(err("denied", DENIED));
        }
        let shown = self
            .shown_status(id)
            .unwrap_or_else(|| snapshot.status.clone());
        if shown == "done"
            && snapshot.result.is_some()
            && snapshot.source.as_deref() == Some("acp")
            && let (Some(run_id), Some(generation)) = (&snapshot.run_id, snapshot.generation)
            && let Some((text, exact_generation, truncated)) =
                self.exact_acp_reply(run_id, Some(generation))
            && exact_generation == generation
        {
            return Ok(
                json!({"task":id,"run_id":run_id,"generation":generation,"text":text,
                "source":"acp","untrusted":true,
                "availability":if truncated {"truncated"} else {"complete"},"provenance":"live"}),
            );
        }
        let Some(text) = snapshot
            .result
            .filter(|text| {
                (shown == "done" || (owner && snapshot.recovered_at_restart)) && !text.is_empty()
            })
        else {
            return Ok(unavailable(
                json!({"task":id,"run_id":snapshot.run_id,"generation":snapshot.generation}),
                snapshot.source.as_deref(),
                snapshot.generation,
                "retained",
            ));
        };
        let scrubbed = self.scrub_text(&text);
        let truncated = scrubbed.len() > crate::agents_api::REPLY_MAX;
        let text = crate::platform::clip(&scrubbed, crate::agents_api::REPLY_MAX);
        let source = snapshot.source;
        let availability = if truncated || text.len() >= crate::agents_api::REPLY_MAX {
            "truncated"
        } else {
            // Task storage contains the bounded, redacted result but does not persist whether its
            // source text was longer. Avoid claiming source-side completeness after restart.
            "unknown"
        };
        Ok(
            json!({"task":id,"run_id":snapshot.run_id,"generation":snapshot.generation,
            "text":text,"source":source,"untrusted":true,"availability":availability,
            "provenance":"retained"}),
        )
    }

    fn task_reply_allowed(&self, task: &TaskReplyRecord) -> bool {
        let caller = access::current();
        access::spawn_source(&caller).is_some_and(|(_, session)| session == task.parent_session)
    }
}

fn task_reply_owner(caller: &Caller) -> bool {
    acts_for_person(caller)
        && acts_for_person(&access::current())
        && access::ambient().is_none_or(|ambient| acts_for_person(&ambient))
}

fn unavailable(
    identity: Value,
    source: Option<&str>,
    generation: Option<u64>,
    provenance: &str,
) -> Value {
    let mut response = identity;
    if !response.is_object() {
        response = json!({});
    }
    if let Some(object) = response.as_object_mut() {
        object.insert(
            "generation".into(),
            generation.map_or(Value::Null, |value| json!(value)),
        );
        object.insert("text".into(), Value::Null);
        object.insert(
            "source".into(),
            source.map_or(Value::Null, |value| json!(value)),
        );
        object.insert("untrusted".into(), json!(true));
        object.insert("availability".into(), json!("unavailable"));
        object.insert("provenance".into(), json!(provenance));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{task_model::TaskExt, team::Task};

    fn seed_task(rt: &Arc<Runtime>, status: &str, result: Option<&str>) {
        let ext = TaskExt {
            run_id: Some("11111111111111111111111111111111".into()),
            submission: Some(7),
            source: "acp".into(),
            ..TaskExt::default()
        };
        rt.x_team(|team| {
            team.tasks.insert(
                "t1".into(),
                Task {
                    parent: "parent".into(),
                    child: "child".into(),
                    parent_session: "p-session".into(),
                    child_session: "c-session".into(),
                    depth: 1,
                    status: status.into(),
                    result: result.map(|text| (text.into(), 1)),
                    created_ms: 1,
                    summary: "fixture".into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::new(ext)),
                },
            );
        });
    }

    #[test]
    fn task_reply_preserves_exact_task_identity_and_untrusted_source() {
        let rt = Runtime::new();
        seed_task(&rt, "done", Some("final reply"));
        let reply = rt.call("agent.reply", json!({"task":"t1"})).unwrap();
        assert_eq!(reply["task"], "t1");
        assert_eq!(reply["run_id"], "11111111111111111111111111111111");
        assert_eq!(reply["generation"], 7);
        assert_eq!(reply["text"], "final reply");
        assert_eq!(reply["source"], "acp");
        assert_eq!(reply["untrusted"], true);
        assert_eq!(reply["availability"], "unknown");
        assert_eq!(reply["provenance"], "retained");

        rt.x_team(|team| {
            let task = team.tasks.get_mut("t1").unwrap();
            task.status = "running".into();
            task.result = None;
        });
        let pending = rt.call("agent.reply", json!({"task":"t1"})).unwrap();
        assert_eq!(pending["text"], Value::Null);
        assert_eq!(pending["availability"], "unavailable");
    }

    #[test]
    fn retained_task_reply_uses_current_literals_and_reply_byte_limit() {
        let rt = Runtime::new();
        seed_task(&rt, "done", Some("before ADDED-AFTER-RETENTION after"));
        rt.call(
            "privacy.config",
            json!({"redact":["ADDED-AFTER-RETENTION"]}),
        )
        .unwrap();
        let reply = rt.call("agent.reply", json!({"task":"t1"})).unwrap();
        assert_eq!(reply["text"], "before *** after");

        seed_task(&rt, "done", Some(&"é".repeat(crate::agents_api::REPLY_MAX)));
        let reply = rt.call("agent.reply", json!({"task":"t1"})).unwrap();
        let text = reply["text"].as_str().unwrap();
        assert!(text.len() <= crate::agents_api::REPLY_MAX);
        assert!(text.is_char_boundary(text.len()));
        assert_eq!(reply["availability"], "truncated");
    }

    #[test]
    fn task_reply_is_limited_to_the_exact_giving_pane_session() {
        let rt = Runtime::new();
        let task = TaskReplyRecord {
            parent_session: "p-session".into(),
            status: "done".into(),
            recovered_at_restart: false,
            result: Some("secret to siblings".into()),
            run_id: None,
            generation: None,
            source: None,
        };
        let mut giver = Caller::full();
        giver.scopes = vec!["read".into(), access::SPAWN_SCOPE.into()];
        giver.panes = Some(vec!["p1".into()]);
        giver.sessions = Some(vec!["p-session".into()]);
        assert!(access::with_caller(Some(giver), || rt.task_reply_allowed(&task)));

        let mut sibling = Caller::full();
        sibling.scopes = vec!["read".into(), access::SPAWN_SCOPE.into()];
        sibling.panes = Some(vec!["p2".into()]);
        sibling.sessions = Some(vec!["s-session".into()]);
        assert!(!access::with_caller(Some(sibling), || rt.task_reply_allowed(&task)));

        let mut worker = Caller::full();
        worker.scopes = vec!["read".into(), access::SPAWN_SCOPE.into()];
        worker.panes = Some(vec!["child-pane".into()]);
        worker.sessions = Some(vec!["c-session".into()]);
        assert!(!access::with_caller(Some(worker), || rt.task_reply_allowed(&task)));

        let mut no_spawn = Caller::full();
        no_spawn.scopes = vec!["read".into()];
        no_spawn.panes = Some(vec!["p1".into()]);
        no_spawn.sessions = Some(vec!["p-session".into()]);
        assert!(!access::with_caller(Some(no_spawn), || rt.task_reply_allowed(&task)));
    }

    #[test]
    fn task_selector_rejects_unknown_fields() {
        let rt = Runtime::new();
        let extra = rt.call("agent.reply", json!({"task":"t1","extra":true}));
        let error = extra.unwrap_err();
        assert_eq!(
            error.code, "invalid_params",
            "expected an unknown-field error, got {error:?}"
        );
    }
}
