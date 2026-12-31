use super::{common, dir};
use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    runtime::Runtime,
};
use std::{path::PathBuf, sync::Arc};

fn ok(runtime: &Arc<Runtime>, action: &str, params: Value) -> Value {
    runtime
        .call(action, params)
        .unwrap_or_else(|error| panic!("{action}: {}", error.message))
}

struct Recording<'a> {
    kind: &'a str,
    fixture: &'a str,
    event: &'a str,
    session_field: &'a str,
    session: &'a str,
    /// Local path relative to the isolated HOME, provider transcript path field, and
    /// optional synthetic identity header for a masked excerpt that omitted its header.
    file: Option<(&'a str, &'a str, Option<Value>)>,
    expected: &'a str,
}

fn recordings() -> [Recording<'static>; 9] {
    [
        Recording {
            kind: "claude",
            fixture: "2.1.352-transcript.jsonl.txt",
            event: "Stop",
            session_field: "session_id",
            session: "replay",
            file: Some((".claude/projects/replay.jsonl", "transcript_path", None)),
            expected: "Hello from the local stand-in model.",
        },
        Recording {
            kind: "codex",
            fixture: "0.180.0-transcript.jsonl.txt",
            event: "Stop",
            session_field: "session_id",
            session: "replay",
            file: Some((".codex/sessions/replay.jsonl", "transcript_path", None)),
            expected: "Hello from the local stand-in model.",
        },
        Recording {
            kind: "gemini",
            fixture: "transcript-excerpt.json",
            event: "AfterAgent",
            session_field: "session_id",
            session: "replay",
            file: Some((
                ".gemini/tmp/replay.jsonl",
                "transcript_path",
                Some(json!({"sessionId": "replay"})),
            )),
            expected: "Local evidence reply.",
        },
        Recording {
            kind: "copilot",
            fixture: "transcript/events.jsonl",
            event: "userPromptSubmitted",
            session_field: "sessionId",
            session: "replay",
            file: Some((
                ".copilot/session-state/evidence/events.jsonl",
                "transcriptPath",
                None,
            )),
            expected: "Recorded local reply.",
        },
        Recording {
            kind: "opencode",
            fixture: "transcript-export.json",
            event: "session.execution.succeeded",
            session_field: "session_id",
            session: "replay",
            file: None,
            expected: "Recorded local reply.",
        },
        Recording {
            kind: "pi",
            fixture: "transcript-excerpt.json",
            event: "agent_settled",
            session_field: "session_id",
            session: "replay",
            file: Some((
                ".pi/agent/sessions/replay.jsonl",
                "transcript_path",
                Some(json!({"id": "replay"})),
            )),
            expected: "Local evidence reply.",
        },
        Recording {
            kind: "droid",
            fixture: "account-transcript-reply.jsonl",
            event: "PostToolUse",
            session_field: "session_id",
            session: "replay",
            file: Some((
                ".factory/sessions/replay.jsonl",
                "transcript_path",
                Some(json!({"id": "replay"})),
            )),
            expected: "Ran `touch approval-probe.txt` in the session working directory.",
        },
        Recording {
            kind: "amp",
            fixture: "account-export-reply.json",
            event: "session.start",
            session_field: "session_id",
            session: "T-00000000-0000-7000-8000-000000000001",
            file: None,
            expected: "one, two, three, four, five",
        },
        Recording {
            kind: "antigravity",
            fixture: "account-transcript-reply.jsonl",
            event: "SessionStart",
            session_field: "conversationId",
            session: "replay",
            file: Some((
                ".gemini/antigravity-cli/brain/replay/.system_generated/logs/transcript_full.jsonl",
                "transcriptPath",
                None,
            )),
            expected: "Ran `touch approval-probe.txt` (exit code 0)",
        },
    ]
}

pub(super) fn replay_paths() -> Vec<(String, &'static str)> {
    recordings()
        .iter()
        .map(|recording| (recording.kind.to_owned(), recording.fixture))
        .collect()
}

#[test]
fn recorded_provider_transcripts_are_read_through_the_bundled_profiles() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    for Recording {
        kind,
        fixture,
        event,
        session_field,
        session,
        file,
        expected,
    } in recordings()
    {
        let runtime = Runtime::new();
        let work = common::unique_dir(kind);
        let captured = std::fs::read_to_string(dir(kind).join(fixture)).unwrap();
        // Two captures use a placeholder that a real provider ID validator would reject.
        let mut captured = captured.replace("\"<session>\"", &json!(session).to_string());
        let mut fields = json!({session_field: session, "stop_reason": "stop", "running": false});
        if let Some((relative, path_field, header)) = file {
            if let Some(header) = header {
                captured = format!("{header}\n{captured}");
            }
            let path = home.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, captured).unwrap();
            fields[path_field] = json!(path);
        } else {
            // Stand in only for running the vendor's CLI. Use the bundled command and
            // selection rules to replay its recorded stdout through the real export reader.
            let args_guard = if kind == "amp" {
                "test \"$#\" -eq 3 && test \"$1\" = threads && test \"$2\" = export"
            } else {
                "test \"$#\" -eq 4 && test \"$1\" = session && test \"$2\" = export && test \"$3\" = --standalone"
            };
            common::write_program(
                &work.join(kind),
                format!("#!/bin/sh\n{args_guard} || exit 2\nexec /bin/cat result.json\n"),
            );
            std::fs::write(work.join("result.json"), captured).unwrap();
            ok(
                &runtime,
                "settings.set",
                json!({"key": "agents.command_path", "value": work}),
            );
        }

        let started = ok(
            &runtime,
            "agent.start",
            json!({"name": kind, "kind": kind, "placement": "tab", "cwd": work,
                   "argv": ["/bin/sh", "-c", "exec sleep 60"]}),
        );
        let caller = Caller {
            scopes: vec!["read".into(), "input".into()],
            sessions: Some(vec![started["session"].as_str().unwrap().to_owned()]),
            panes: Some(vec![started["pane"].as_str().unwrap().to_owned()]),
            ..Caller::full()
        };
        let read = || ok(&runtime, "thread.transcript", json!({"agent": kind}));
        assert_eq!(read()["available"], false, "{kind}");
        with_caller(Some(caller), || {
            ok(
                &runtime,
                "pane.report",
                json!({"pane": started["pane"], "hook": {
                    "kind": kind, "event": event, "fields": fields
                }}),
            );
        });
        let got = read();
        assert_eq!(got["available"], true, "{kind}: {got}");
        assert_eq!(got["source"], "transcript", "{kind}: {got}");
        let text = got["entries"][0]["text"].as_str().unwrap();
        assert!(text.starts_with(expected), "{kind}: {got}");
        ok(
            &runtime,
            "agent.close",
            json!({"agent": kind, "confirm": true}),
        );
    }
}
