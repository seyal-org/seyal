//! Read a reported command result through the normal session access gate.

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    engine::vt::command_results::{Part, Query, Reply},
    runtime::{ActionSpec, CallResult, Runtime, err, params},
};

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "session.command_results",
        description: "List finished shell-reported commands, newest first, with retained rows, line counts, duration and exit status",
        scope: "read",
        params: "{session}",
    },
    ActionSpec {
        name: "session.copy_command",
        description: "Read retained plain command output and/or the exact command when the shell reported it; defaults to the latest result and output only",
        scope: "read",
        params: "{session, id?:integer, part?:output|command|both, offset?, revision?:string}",
    },
];

#[derive(Deserialize)]
struct List {
    session: String,
}

#[derive(Deserialize)]
struct Copy {
    session: String,
    id: Option<u64>,
    #[serde(default)]
    part: Part,
    #[serde(default)]
    offset: usize,
    revision: Option<String>,
}

impl Runtime {
    pub(crate) fn command_results_call(&self, method: &str, value: Value) -> CallResult {
        if method == "session.command_results" {
            let args: List = params(value)?;
            let reply = self.get(&args.session)?.command_results(Query::List)?;
            return Ok(match reply {
                Reply::List(items) => json!({"items":items}),
                _ => json!({"items":[]}),
            });
        }
        let args: Copy = params(value)?;
        let Reply::Copy(mut copy) = self.get(&args.session)?.command_results(Query::Copy {
            id: args.id,
            part: args.part,
        })?
        else {
            return Err(err(
                "command_unavailable",
                "The requested command text or output is unavailable",
            ));
        };
        copy.text = self.redact_text(&copy.text);
        // Bound the wire reply even when every byte of the chunk needs JSON escaping.
        let max = seyal_protocol::limits::SCREEN_FRAME_BYTES / 8;
        if args.offset > copy.text.len() || !copy.text.is_char_boundary(args.offset) {
            return Err(err(
                "invalid_params",
                "offset must be a UTF-8 boundary in the redacted text",
            ));
        }
        let end = copy
            .text
            .floor_char_boundary(args.offset.saturating_add(max).min(copy.text.len()));
        let next = (end < copy.text.len()).then_some(end);
        let revision = (next.is_some() || args.offset > 0)
            .then(|| format!("{:x}", Sha256::digest(copy.text.as_bytes())));
        if args.offset > 0 {
            if args.id.is_none() || args.revision.is_none() {
                return Err(err(
                    "invalid_params",
                    "a continuation needs the result id and revision",
                ));
            }
            if args.revision != revision {
                return Err(err(
                    "command_changed",
                    "The retained text has changed since the previous page",
                ));
            }
        }
        copy.text = copy.text[args.offset..end].to_owned();
        let mut result = json!(copy);
        result["next_offset"] = json!(next);
        result["revision"] = json!(revision);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Caller, with_caller};

    #[test]
    fn command_results_read_grant_cannot_target_another_session() {
        let runtime = Runtime::new();
        let spawn = || {
            let opened = runtime
                .call("session.create", json!({"argv":["/bin/sh"]}))
                .unwrap();
            opened["session"].as_str().unwrap().to_owned()
        };
        let own = spawn();
        let other = spawn();
        let grant: Caller =
            serde_json::from_value(json!({"scopes":["read"], "sessions":[own]})).unwrap();
        with_caller(Some(grant), || {
            assert_eq!(
                runtime
                    .call("session.command_results", json!({"session":own}))
                    .unwrap(),
                json!({"items":[]})
            );
            assert_eq!(
                runtime
                    .call("session.copy_command", json!({"session":own}))
                    .unwrap_err()
                    .code,
                "command_unavailable"
            );
            for method in ["session.command_results", "session.copy_command"] {
                assert_eq!(
                    runtime
                        .call(method, json!({"session":other}))
                        .unwrap_err()
                        .code,
                    "denied"
                );
            }
        });
    }
}
