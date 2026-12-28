//! Bounded exact settled reply selection from one retained run snapshot.

use super::{actions::require_id, record::Source};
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
        let settled = snapshot
            .events
            .iter()
            .filter(|event| event.kind == "turn_ended" && event.data["settled"] == true)
            .filter_map(|event| event.data["generation"].as_u64())
            .collect::<Vec<_>>();
        let generation = requested.or_else(|| settled.iter().copied().max());
        let Some(generation) = generation else {
            return Ok(RetainedReply {
                generation: None,
                settled: false,
                text: None,
                source: None,
            });
        };
        let turn_settled = settled.contains(&generation);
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
            .and_then(|event| event.data["text"].as_str().map(str::to_owned));
        Ok(RetainedReply {
            generation: Some(generation),
            settled: turn_settled,
            text,
            source,
        })
    }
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
}
