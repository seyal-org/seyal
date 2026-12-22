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
