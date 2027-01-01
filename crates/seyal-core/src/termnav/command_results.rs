//! Read a reported command result through the normal session access gate.

use serde::Deserialize;
use serde_json::{Value, json};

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
        let session = self.get(&args.session)?;
        let redactions = self.redactions();
        if args.offset != 0 {
            let (Some(id), Some(revision)) = (args.id, args.revision.as_deref()) else {
                return Err(err(
                    "invalid_params",
                    "a continuation needs the result id and revision",
                ));
            };
            return session.command_copy_continue(
                id,
                args.part,
                args.offset,
                revision,
                &redactions,
            );
        }
        match session.command_results(Query::Copy {
            id: args.id,
            part: args.part,
        })? {
            Reply::Copy(copy) => session.command_copy_start(args.part, copy, redactions),
            _ => Err(err(
                "command_unavailable",
                "The requested command text or output is unavailable",
            )),
        }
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
