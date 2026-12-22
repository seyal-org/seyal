//! A pane's attention class: the one word every client shows for "what does this pane want from
//! me", with whether it is inferred. Pure and state-based: it reads the pane's current evidence,
//! never an event stream, so a reconnecting client that asks again gets the present state and can
//! not replay an old success.
//!
//! Classes: `running`, `needs_input`, `needs_approval`, `success`, `failed`, `exited`, `idle`,
//! `unknown`, `stale`. `success` is only said for evidence that states it: an agent's fresh
//! report of `done`, or a shell mark with exit code 0. A process that merely ended is `exited`;
//! a guess from the screen is never `success`.

use serde_json::{Value, json};

/// The words a client shows beside the class (a shape alone is not enough).
fn text(class: &str) -> &'static str {
    match class {
        "running" => "Running",
        "needs_input" => "Needs your input",
        "needs_approval" => "Needs approval",
        "success" => "Succeeded",
        "failed" => "Failed",
        "exited" => "Exited",
        "idle" => "Idle",
        "stale" => "Out of date",
        _ => "Unknown",
    }
}

fn row(class: &str, inferred: bool, source: &str) -> Value {
    json!({"class": class, "inferred": inferred, "source": source, "text": text(class)})
}

/// `status` is the pane's `(process_status, process_status_source)`; `agent` the pane's
/// `agent.list` entry (`state`, `source`, `report.stale`, `process.exited`), when one runs there.
pub(super) fn attention(status: Option<(&str, &str)>, agent: Option<&Value>) -> Value {
    if let Some((word, source)) = status {
        let class = match (word, source) {
            ("approval", _) => "needs_approval",
            ("awaiting_input", _) => "needs_input",
            ("working" | "running", _) => "running",
            ("idle", _) => "idle",
            ("failed", _) => "failed",
            // An agent's own claim of completion, or the shell's exit mark of zero.
            ("completed", "agent_report") | ("succeeded", "shell_integration") => "success",
            // The process ended: that says it is over, not that the work succeeded.
            ("succeeded" | "completed", _) => "exited",
            _ => "unknown",
        };
        // Reports, approvals, shell marks and exit codes are stated evidence, not guesses.
        return row(class, false, source);
    }
    let Some(agent) = agent else {
        return row("unknown", false, "none");
    };
    if agent["process"]["exited"] == true {
        // Seyal watched the process end; the last state seen says how.
        let class = if agent["state"] == "failed" {
            "failed"
        } else {
            "exited"
        };
        return row(class, false, "session_exit");
    }
    let observed = match agent["state"].as_str() {
        Some("working") => Some("running"),
        // A screen guess is only ever a question.
        Some("blocked") => Some("needs_input"),
        _ => None,
    };
    match observed {
        Some(class) => row(class, true, "screen_observation"),
        None if agent["report"]["stale"] == true => row("stale", true, "stale_report"),
        None => row("unknown", true, "screen_observation"),
    }
}

/// What tells one occurrence of an attention from the next, so a cleared item comes back when
/// there is new evidence: the shell's count of finished commands, the agent report's id, or
/// the session's one exit. Session ids are never reissued, so a key never names another process.
pub(super) enum Occurrence {
    /// Finished-command count from the shell's marks (0: none seen).
    Marks(u64),
    /// The Core-assigned id of the agent report that stated the class.
    Report(Option<u64>),
    /// The session's process ended.
    Exit,
}

/// The inbox key under which a pane's attention can be cleared or snoozed (`inbox.dismiss`,
/// `inbox.snooze`), or None. Only outcomes (`failed`, `exited`, `success`) are informational;
/// anything that needs a person, and any class without a stable occurrence, gets no key rather
/// than one that could hide the next occurrence.
pub(super) fn key(attention: &Value, session: &str, occurrence: Occurrence) -> Option<String> {
    let class = attention["class"].as_str()?;
    if session.is_empty() || !matches!(class, "failed" | "exited" | "success") {
        return None;
    }
    let which = match (attention["source"].as_str()?, occurrence) {
        ("shell_integration", Occurrence::Marks(n)) if n > 0 => format!("mark:{n}"),
        ("agent_report", Occurrence::Report(Some(seq))) if seq > 0 => format!("report:{seq}"),
        ("session_exit", Occurrence::Exit) => "exit".to_string(),
        _ => return None,
    };
    Some(format!("pane:{session}:{class}:{which}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(v: &Value) -> &str {
        v["class"].as_str().unwrap()
    }

    #[test]
    fn stated_evidence_maps_to_one_class_and_is_not_inferred() {
        for (word, source, want) in [
            ("approval", "runtime_approval", "needs_approval"),
            ("approval", "agent_report", "needs_approval"),
            ("awaiting_input", "agent_report", "needs_input"),
            ("working", "agent_report", "running"),
            ("running", "shell_integration", "running"),
            ("idle", "shell_integration", "idle"),
            ("completed", "agent_report", "success"),
            ("succeeded", "shell_integration", "success"),
            ("failed", "agent_report", "failed"),
            ("failed", "shell_integration", "failed"),
            ("failed", "session_exit", "failed"),
        ] {
            let a = attention(Some((word, source)), None);
            assert_eq!(class(&a), want, "{word} {source}");
            assert_eq!(a["inferred"], false);
            assert_eq!(a["source"], source);
        }
    }

    #[test]
    fn an_ended_process_is_exited_never_success() {
        for (word, source) in [
            ("succeeded", "session_exit"),
            ("completed", "shell_integration"),
        ] {
            assert_eq!(class(&attention(Some((word, source)), None)), "exited");
        }
    }

    #[test]
    fn unknown_words_and_no_evidence_stay_unknown() {
        assert_eq!(class(&attention(Some(("exploded", "x")), None)), "unknown");
        let none = attention(None, None);
        assert_eq!(
            (class(&none), none["inferred"].as_bool()),
            ("unknown", Some(false))
        );
    }

    #[test]
    fn screen_guesses_are_inferred_and_never_success() {
        for (state, want) in [("working", "running"), ("blocked", "needs_input")] {
            let a = attention(None, Some(&json!({"state": state, "source": "observed"})));
            assert_eq!(class(&a), want);
            assert_eq!(a["inferred"], true);
            assert_eq!(a["source"], "screen_observation");
        }
        for state in ["done", "idle", "failed", "unknown"] {
            let a = attention(None, Some(&json!({"state": state, "source": "observed"})));
            assert!(
                !matches!(class(&a), "success" | "failed"),
                "{state} guessed as {}",
                class(&a)
            );
            assert_eq!(a["inferred"], true);
        }
    }

    #[test]
    fn a_lapsed_report_is_stale_not_its_old_state() {
        let a = attention(
            None,
            Some(
                &json!({"state": "unknown", "report": {"state": "done", "stale": true},
                "process": {"exited": false}}),
            ),
        );
        assert_eq!(class(&a), "stale");
        assert_eq!(a["inferred"], true);
    }

    #[test]
    fn an_agent_whose_process_ended_is_exited_or_failed() {
        let ended = |state: &str| {
            attention(
                None,
                Some(&json!({"state": state, "process": {"exited": true}})),
            )
        };
        assert_eq!(class(&ended("done")), "exited");
        assert_eq!(class(&ended("working")), "exited");
        assert_eq!(class(&ended("failed")), "failed");
    }

    #[test]
    fn the_same_evidence_gives_the_same_answer() {
        let evidence = Some(("completed", "agent_report"));
        assert_eq!(attention(evidence, None), attention(evidence, None));
    }

    #[test]
    fn only_outcomes_with_a_stable_occurrence_have_a_key() {
        let a = |class: &str, source: &str| json!({"class": class, "source": source});
        assert_eq!(
            key(
                &a("failed", "shell_integration"),
                "s4",
                Occurrence::Marks(2)
            )
            .as_deref(),
            Some("pane:s4:failed:mark:2")
        );
        assert_eq!(
            key(
                &a("success", "agent_report"),
                "s4",
                Occurrence::Report(Some(9))
            )
            .as_deref(),
            Some("pane:s4:success:report:9")
        );
        assert_eq!(
            key(&a("exited", "session_exit"), "s4", Occurrence::Exit).as_deref(),
            Some("pane:s4:exited:exit")
        );
        // Needs-you classes are never clearable, and nothing is keyed without an occurrence.
        for (class, source, occ) in [
            ("needs_approval", "runtime_approval", Occurrence::Exit),
            ("needs_input", "agent_report", Occurrence::Report(Some(3))),
            ("running", "shell_integration", Occurrence::Marks(1)),
            ("failed", "shell_integration", Occurrence::Marks(0)),
            ("success", "agent_report", Occurrence::Report(None)),
            ("failed", "agent_report", Occurrence::Marks(5)),
        ] {
            assert_eq!(key(&a(class, source), "s4", occ), None, "{class} {source}");
        }
        assert_eq!(
            key(&a("failed", "session_exit"), "", Occurrence::Exit),
            None
        );
    }

    #[test]
    fn every_class_has_words() {
        for c in [
            "running",
            "needs_input",
            "needs_approval",
            "success",
            "failed",
            "exited",
            "idle",
            "unknown",
            "stale",
        ] {
            assert!(!text(c).is_empty());
        }
    }
}
