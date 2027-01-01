use super::*;
use serde_json::json;

fn who(reports: bool) -> Who<'static> {
    Who {
        agent: "api",
        parent: Some("lead"),
        silent: !reports,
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
    assert_eq!(line.detail.as_deref(), Some("Seen by Seyal"));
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
