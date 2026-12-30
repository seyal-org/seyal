//! Bounded exact settled reply selection from one retained run snapshot.

use super::{
    actions::require_id,
    record::{Event, Source},
};
use crate::{
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
};
use serde::Deserialize;
use serde_json::json;

pub(crate) struct RetainedReply {
    pub generation: Option<u64>,
    pub settled: bool,
    pub text: Option<String>,
    pub source: Option<String>,
}

impl Runtime {
    pub(crate) fn run_reply(&self, p: &serde_json::Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            run_id: String,
            turn: Option<u64>,
        }
        let args: Args = params(p.clone())?;
        if args.run_id.is_empty() {
            return Err(err("invalid_params", "run_id must not be empty"));
        }
        if let Some((text, generation, truncated)) = self.exact_acp_reply(&args.run_id, args.turn) {
            return Ok(
                json!({"run_id":args.run_id,"generation":generation,"text":text,
                "source":"acp","untrusted":true,
                "availability":if truncated {"truncated"} else {"complete"},"provenance":"live"}),
            );
        }
        let retained = self.retained_run_reply(&args.run_id, args.turn)?;
        let Some(generation) = retained.generation else {
            return Ok(unavailable(&args.run_id, None, None));
        };
        let Some(text) = retained
            .text
            .filter(|text| !text.is_empty())
            .filter(|_| retained.settled)
        else {
            return Ok(unavailable(
                &args.run_id,
                retained.source.as_deref(),
                Some(generation),
            ));
        };
        Ok(
            json!({"run_id":args.run_id,"generation":generation,"text":text,
            "source":retained.source,"untrusted":true,
            "availability":"truncated","provenance":"retained"}),
        )
    }

    pub(crate) fn retained_run_reply(
        &self,
        run_id: &str,
        requested: Option<u64>,
    ) -> Result<RetainedReply, ErrorBody> {
        require_id(run_id)?;
        let snapshot = self.run_record(run_id)?;
        let terminal = snapshot
            .events
            .iter()
            .filter(|event| event.kind == "turn_ended")
            .filter_map(|event| event.data["generation"].as_u64())
            .collect::<Vec<_>>();
        let generation = requested.or_else(|| terminal.iter().copied().max());
        let Some(generation) = generation else {
            return Ok(RetainedReply {
                generation: None,
                settled: false,
                text: None,
                source: None,
            });
        };
        let turn_settled = snapshot
            .events
            .iter()
            .any(|event| qualified_turn(event, generation));
        let reply = snapshot.events.iter().rev().find(|event| {
            event.kind == "reply" && event.data["generation"].as_u64() == Some(generation)
        });
        let source = reply.map(|event| {
            event.data["source"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    match event.source {
                        Source::Seyal => "seyal",
                        Source::Observed => "observed",
                        Source::Reported => "reported",
                    }
                    .into()
                })
        });
        let text = reply
            .filter(|event| event.data["text_retained"] == true)
            .and_then(|event| event.data["text"].as_str())
            .map(|text| {
                let scrubbed = self.scrub_text(text);
                crate::platform::clip(&scrubbed, crate::agents_api::REPLY_MAX)
            });
        Ok(RetainedReply {
            generation: Some(generation),
            settled: turn_settled,
            text,
            source,
        })
    }
}

fn qualified_turn(event: &Event, generation: u64) -> bool {
    event.kind == "turn_ended"
        && event.data["generation"].as_u64() == Some(generation)
        && event.data["settled"] != false
        && event.data["state"]
            .as_str()
            .is_none_or(|state| matches!(state, "idle" | "done"))
        && event.data["stop_reason"]
            .as_str()
            .is_none_or(|reason| reason == "end_turn")
}

fn unavailable(run_id: &str, source: Option<&str>, generation: Option<u64>) -> serde_json::Value {
    json!({"run_id":run_id,"generation":generation,"text":null,"source":source,
        "untrusted":true,"availability":"unavailable","provenance":"retained"})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn run_reply_is_registered_and_rejects_extra_fields() {
        let runtime = Runtime::new();
        let err = runtime
            .call(
                "run.reply",
                json!({"run_id":"11111111111111111111111111111111","extra":true}),
            )
            .unwrap_err();
        assert_eq!(err.code, "invalid_params");
    }

    #[test]
    fn retained_turn_qualification_rejects_cancelled_and_unsuccessful_acp_turns() {
        let event = |generation, settled, state, reason| Event {
            run_id: "11111111111111111111111111111111".into(),
            seq: 1,
            at_ms: 1,
            source: Source::Reported,
            kind: "turn_ended".into(),
            data: json!({"generation":generation,"settled":settled,"state":state,"stop_reason":reason}),
        };
        assert!(qualified_turn(&event(7, true, "idle", "end_turn"), 7));
        assert!(!qualified_turn(&event(7, true, "idle", "cancelled"), 7));
        assert!(!qualified_turn(
            &event(7, false, "unknown", "adapter_error"),
            7
        ));
        assert!(!qualified_turn(&event(8, true, "idle", "end_turn"), 7));
    }
}
