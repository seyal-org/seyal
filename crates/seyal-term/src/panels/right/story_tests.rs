use super::*;
use serde_json::json;

fn who(reports: bool) -> Who<'static> {
    Who {
        agent: "api",
        parent: Some("lead"),
        silent: !reports,
        tasked: true,
    }
}

fn say(event: serde_json::Value, reports: bool) -> Option<String> {
    timeline_line(&event, &who(reports)).map(|line| line.text)
}

#[test]
fn events_are_told_as_sentences_with_no_sequence_kind_or_source_words() {
    let at = 1_798_804_800_000u64;
    let managed = json!({"seq":2,"at_ms":at,"source":"seyal","kind":"managed",
        "data":{"parent_run_id":"r-lead","agent":"api","starter":"seyal"}});
    assert_eq!(say(managed, true).unwrap(), "lead gave this task to api");
    let started =
        json!({"seq":1,"at_ms":at,"source":"seyal","kind":"started","data":{"kind":"codex"}});
    let line = timeline_line(&started, &who(true)).unwrap();
    assert_eq!(
        (line.text.as_str(), line.detail.as_deref()),
        ("Started", Some("Codex"))
    );
    assert_eq!(line.at_ms, Some(at));
    let state =
        json!({"seq":5,"at_ms":at,"source":"observed","kind":"state","data":{"state":"working"}});
    let line = timeline_line(&state, &who(true)).unwrap();
    assert_eq!(line.text, "Started working");
    assert_eq!(
        line.detail, None,
        "no source words: the sentence says who stated it"
    );
    for event in [managed_without_parent(), state, started] {
        let line = timeline_line(&event, &who(true));
        for raw in ["#", "observed", "state \u{b7}", "seyal \u{b7}"] {
            assert!(
                line.iter().all(|l| !l.text.contains(raw)),
                "{raw}: {line:?}"
            );
        }
    }
}

fn managed_without_parent() -> serde_json::Value {
    json!({"seq":3,"source":"seyal","kind":"managed","data":{"parent_run_id":null}})
}

#[test]
fn a_task_from_an_agent_the_list_does_not_know_still_reads_plainly() {
    let event = json!({"source":"seyal","kind":"managed","data":{"parent_run_id":"r-x"}});
    let unknown = Who {
        parent: None,
        ..who(true)
    };
    assert_eq!(
        timeline_line(&event, &unknown).unwrap().text,
        "Another agent gave this task to api"
    );
    assert_eq!(
        say(managed_without_parent(), true),
        None,
        "nothing new to say"
    );
}

#[test]
fn the_words_of_a_request_appear_only_when_core_kept_them() {
    let kept = json!({"source":"seyal","kind":"prompt","data":{"generation":1,"text":"Add POST /refunds","text_retained":true}});
    assert_eq!(
        say(kept, true).unwrap(),
        "Was asked: \u{201c}Add POST /refunds\u{201d}"
    );
    let dropped = json!({"source":"seyal","kind":"prompt","data":{"generation":1,"text":null,"text_retained":false}});
    let line = timeline_line(&dropped, &who(true)).unwrap();
    assert_eq!(line.text, "Was given a request");
    assert_eq!(line.detail.as_deref(), Some("Its words were not saved"));
    let reply = json!({"source":"reported","kind":"reply","data":{"generation":1,"text":"Done","text_retained":true}});
    assert_eq!(say(reply, true).unwrap(), "Answered: \u{201c}Done\u{201d}");
}

#[test]
fn an_agent_without_reports_shows_only_start_finish_and_files() {
    let kinds = [
        ("started", json!({})),
        ("state", json!({"state":"working"})),
        ("prompt", json!({"text_retained":true,"text":"x"})),
        ("turn_ended", json!({"state":"done"})),
        (
            "path_receipt",
            json!({"path":"src/checkout.ts","source":"acp_location"}),
        ),
        ("worktree", json!({"home":{"path":"/r"}})),
        ("scanned", json!({})),
        ("closed", json!({"reason":"exit"})),
    ];
    let shown: Vec<_> = kinds
        .iter()
        .filter(|(kind, data)| {
            say(json!({"source":"observed","kind":kind,"data":data}), false).is_some()
        })
        .map(|(kind, _)| *kind)
        .collect();
    assert_eq!(shown, ["started", "turn_ended", "path_receipt", "closed"]);
}

#[test]
fn a_file_receipt_names_the_file_and_an_unknown_kind_is_named_not_guessed() {
    let file = json!({"source":"reported","kind":"path_receipt","data":{"path":"src/refunds.ts"}});
    assert_eq!(say(file, true).unwrap(), "Touched refunds.ts");
    let many = json!({"source":"reported","kind":"path_receipt","data":{"paths":[{"path":"a/x.ts"},{"path":"b/y.ts"}]}});
    let line = timeline_line(&many, &who(true)).unwrap();
    assert_eq!(
        (line.text.as_str(), line.detail.as_deref()),
        ("Touched 2 files", Some("x.ts, y.ts"))
    );
    let odd = json!({"source":"seyal","kind":"takeover_claimed","data":{}});
    assert_eq!(say(odd, true).unwrap(), "Takeover claimed");
}

#[test]
fn event_text_is_made_printable_and_bounded() {
    let text = format!("a\u{1b}[31mb{}", "x".repeat(400));
    let event = json!({"source":"seyal","kind":"prompt","data":{"text":text,"text_retained":true}});
    let said = say(event, true).unwrap();
    assert!(!said.contains('\u{1b}'));
    assert!(said.chars().count() < 140, "{}", said.chars().count());
}

#[test]
fn reply_excerpts_keep_only_retained_text_by_turn() {
    let items = [
        json!({"kind":"reply","data":{"generation":2,"text":"Two","text_retained":true}}),
        json!({"kind":"reply","data":{"generation":3,"text":null,"text_retained":false}}),
        json!({"kind":"prompt","data":{"generation":4,"text":"No","text_retained":true}}),
    ];
    assert_eq!(retained_reply_excerpts(&items), [(2, "Two".to_owned())]);
}

#[test]
fn one_moment_reads_once_and_the_agents_own_words_win() {
    let at = 1_798_804_800_000u64;
    let ev = |seq: u64, ms: u64, source: &str, kind: &str, data: serde_json::Value| json!({"seq":seq,"at_ms":at + ms,"source":source,"kind":kind,"data":data});
    let items = [
        ev(1, 0, "seyal", "started", json!({})),
        ev(2, 100, "reported", "report", json!({"state":"working"})),
        ev(3, 110, "reported", "state", json!({"state":"working"})),
        ev(4, 60_000, "reported", "report", json!({"state":"done"})),
        ev(5, 60_010, "reported", "state", json!({"state":"done"})),
        ev(
            6,
            60_020,
            "reported",
            "turn_ended",
            json!({"state":"done","stop_reason":"end","settled":true}),
        ),
        ev(
            7,
            61_000,
            "seyal",
            "closed",
            json!({"reason":"pane closed"}),
        ),
    ];
    let lines: Vec<_> = tell(&items, &who(true), None)
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert_eq!(
        lines,
        [
            "Started",
            "Started working",
            "Said it was done",
            "Ended. Its pane was closed."
        ]
    );
    for line in &lines {
        assert!(
            !line.contains("Reported:") && !line.contains("closed\""),
            "{line}"
        );
    }
}

#[test]
fn raw_events_stay_reachable_in_their_recorded_form() {
    let event = json!({"seq":5,"source":"observed","kind":"state","data":{"state":"idle"}});
    assert_eq!(raw_line(&event).unwrap(), "#5 \u{b7} state \u{b7} observed");
}

fn ev(kind: &str, data: serde_json::Value) -> serde_json::Value {
    json!({"seq":1,"at_ms":1_798_804_800_000u64,"source":"reported","kind":kind,"data":data})
}

#[test]
fn p17_a_turn_that_did_not_finish_is_not_told_as_finished() {
    for (data, want) in [
        (
            json!({"stop_reason":"end_turn","state":"idle","settled":true}),
            "Finished a request",
        ),
        (
            json!({"stop_reason":"cancelled","state":"idle","settled":true}),
            "Was cancelled",
        ),
        (
            json!({"stop_reason":"max_tokens","state":"idle","settled":true}),
            "Stopped at a limit",
        ),
        (
            json!({"stop_reason":"max_turn_requests","state":"idle","settled":true}),
            "Stopped at a limit",
        ),
        (
            json!({"stop_reason":"adapter_error","state":"unknown","settled":false}),
            "Lost its connection",
        ),
        (
            json!({"stop_reason":"refusal","state":"failed","settled":true}),
            "Stopped with an error",
        ),
        (
            json!({"stop_reason":"odd","state":"idle"}),
            "A request ended",
        ),
    ] {
        assert_eq!(
            say(ev("turn_ended", data.clone()), true).unwrap(),
            want,
            "{data}"
        );
    }
}

#[test]
fn p17_a_closed_run_is_ended_not_finished() {
    for (reason, want) in [
        ("pane closed", "Ended. Its pane was closed."),
        (
            "detached",
            "Seyal stopped following it. Its program kept running.",
        ),
        ("program exited", "Ended. Its program exited."),
        ("", "Ended."),
    ] {
        let got = say(ev("closed", json!({"reason":reason})), true).unwrap();
        assert_eq!(got, want);
        assert!(!got.contains("Finished"));
    }
}

#[test]
fn p17_given_only_with_a_task_receipt_otherwise_started() {
    let managed = json!({"source":"seyal","kind":"managed","data":{"parent_run_id":"r-lead"}});
    let untasked = Who {
        tasked: false,
        ..who(true)
    };
    assert_eq!(
        timeline_line(&managed, &untasked).unwrap().text,
        "lead started api"
    );
    assert_eq!(say(managed, true).unwrap(), "lead gave this task to api");
}

#[test]
fn p17_a_helper_that_ended_is_told_as_ended_with_its_kind() {
    let ended = say(
        ev(
            "subagent",
            json!({"id":"s1","kind":"explorer","active":false}),
        ),
        true,
    );
    assert_eq!(ended.unwrap(), "A helper agent ended");
    let line = timeline_line(
        &ev(
            "subagent",
            json!({"id":"s1","kind":"explorer","active":true}),
        ),
        &who(true),
    )
    .unwrap();
    assert_eq!(
        (line.text.as_str(), line.detail.as_deref()),
        ("Started a helper agent", Some("explorer"))
    );
}

#[test]
fn p17_merging_keeps_the_later_reason_and_never_mixes_tasks_or_details() {
    let at = 1_798_804_800_000u64;
    let e = |ms: u64, kind: &str, data: serde_json::Value| json!({"seq":ms,"at_ms":at + ms,"source":"reported","kind":kind,"data":data});
    let lines = tell(
        &[
            e(0, "report", json!({"state":"blocked"})),
            e(
                10,
                "state",
                json!({"state":"blocked","wait":"Which database version?"}),
            ),
        ],
        &who(true),
        None,
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].detail.as_deref(), Some("Which database version?"));
    let two_reasons = tell(
        &[
            e(
                0,
                "state",
                json!({"state":"blocked","wait":"First question"}),
            ),
            e(
                10,
                "state",
                json!({"state":"blocked","wait":"Second question"}),
            ),
        ],
        &who(true),
        None,
    );
    assert_eq!(
        two_reasons.len(),
        2,
        "different details are different facts"
    );
    let tasks = tell(
        &[
            e(
                0,
                "task",
                json!({"id":"t1","status":"failed","state_word":"failed"}),
            ),
            e(
                10,
                "task",
                json!({"id":"t2","status":"failed","state_word":"failed"}),
            ),
        ],
        &who(true),
        None,
    );
    assert_eq!(tasks.len(), 2, "two tasks are not one moment");
}

#[test]
fn p17_each_completed_request_keeps_its_own_finished_line() {
    let at = 1_798_804_800_000u64;
    let e = |ms: u64, kind: &str, data: serde_json::Value| json!({"seq":ms,"at_ms":at + ms,"source":"seyal","kind":kind,"data":data});
    let turn = json!({"stop_reason":"end_turn","state":"idle","settled":true});
    let lines = tell(
        &[
            e(0, "turn_ended", turn.clone()),
            e(60_000, "turn_ended", turn.clone()),
            e(120_000, "turn_ended", turn),
            e(121_000, "closed", json!({"reason":"pane closed"})),
        ],
        &who(true),
        None,
    );
    let texts: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Finished a request",
            "Finished a request",
            "Finished a request",
            "Ended. Its pane was closed."
        ]
    );
}

#[test]
fn p17_a_long_question_is_cut_at_the_end_of_a_word() {
    let text = "Please add a refund endpoint that validates the amount and records every attempt in the audit log before anything is sent to the payment provider";
    let said = say(
        json!({"source":"seyal","kind":"prompt","data":{"text":text,"text_retained":true}}),
        true,
    )
    .unwrap();
    assert!(said.ends_with("\u{2026}\u{201d}"), "{said}");
    let body = said
        .trim_start_matches("Was asked: \u{201c}")
        .trim_end_matches("\u{201d}")
        .trim_end_matches('\u{2026}');
    assert!(text.starts_with(body), "{body}");
    assert!(
        text[body.len()..].starts_with(' '),
        "not in the middle of a word: {body}"
    );
    assert_eq!(cut_at_word("short", 112), "short");
}
