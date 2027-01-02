use super::*;
use crate::app::panels::{RunApproval, RunTask};

const NOW: u64 = 10_000_000;

fn base() -> RunEvidence {
    RunEvidence {
        run_id: "run-0123456789abcdef".into(),
        root_run_id: "run-0123456789abcdef".into(),
        agent: "lead".into(),
        run_state: "working".into(),
        disposition: "live".into(),
        source: "seyal".into(),
        ..Default::default()
    }
}

fn texts(summary: &NowSummary) -> String {
    let mut all = vec![
        summary.name.clone(),
        summary.pill.words.clone(),
        summary.context.clone(),
    ];
    all.extend(summary.nothing_note.clone());
    all.extend(summary.needs.iter().map(|n| n.title.clone()));
    all.extend(
        summary
            .rows
            .iter()
            .map(|r| format!("{} {}", r.label, r.value)),
    );
    all.join("\n")
}

#[test]
fn observed_run_with_nothing_says_one_plain_sentence_and_no_zero_rows() {
    let run = RunEvidence {
        source: "observed".into(),
        kind: "claude".into(),
        agent: "claude-1".into(),
        turns: Some(0),
        tools: Some(0),
        task_count: Some(0),
        worktrees_known: true,
        started_ms: Some(NOW - 12 * 60_000),
        last_activity_ms: Some(NOW - 2 * 60_000),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    assert_eq!(
        summary.nothing_note.as_deref(),
        Some(
            "Seyal only watched this run in a terminal. It reported no turns, tools, file changes or tasks, so there is nothing more to show."
        )
    );
    assert_eq!(summary.rows.len(), 1, "only the Details row remains");
    assert_eq!(summary.rows[0].kind, NowRowKind::Toggle);
    assert_eq!(
        summary.context,
        format!(
            "Claude. Started at {}. Last activity 2 min ago. Seyal watched it in a terminal.",
            local(NOW - 12 * 60_000).clock()
        )
    );
    let shown = texts(&summary);
    assert!(
        !shown.contains("0 turns") && !shown.contains("recorded"),
        "{shown}"
    );
}

#[test]
fn note_only_claims_what_is_known_to_be_absent() {
    let run = RunEvidence {
        turns: Some(0),
        ..base()
    };
    let note = now_summary(&run, NOW).nothing_note.unwrap();
    assert_eq!(
        note,
        "This run recorded no turns, so there is nothing more to show."
    );
    // Unknown counts are not zero.
    let run = RunEvidence {
        turns: Some(0),
        tools: Some(0),
        ..base()
    };
    assert_eq!(
        now_summary(&run, NOW).nothing_note.as_deref(),
        Some("This run recorded no turns or tools, so there is nothing more to show.")
    );
    let unknown = RunEvidence {
        turns: None,
        tools: None,
        ..base()
    };
    assert_eq!(now_summary(&unknown, NOW).nothing_note, None);
    // With nothing known to be absent, there is no sentence at all.
    let run = RunEvidence {
        turns: Some(2),
        tools: Some(1),
        ..base()
    };
    assert_eq!(now_summary(&run, NOW).nothing_note, None);
}

#[test]
fn last_reply_hides_when_reply_shows_an_older_turn() {
    use crate::app::panels::ReplyTurn;
    let turn = |generation| ReplyTurn {
        generation,
        ..Default::default()
    };
    let mut run = RunEvidence {
        reply_text: Some("old words".into()),
        reply_turns: vec![turn(1), turn(2), turn(3)],
        reply_selected_turn: Some(2),
        reply_generation: Some(2),
        reply_history_complete: true,
        reply_follow_latest: false,
        ..base()
    };
    let has = |run: &RunEvidence| {
        now_summary(run, NOW)
            .rows
            .iter()
            .any(|row| row.label == "Last reply")
    };
    assert!(!has(&run));
    run.reply_selected_turn = Some(3);
    run.reply_generation = Some(3);
    assert!(has(&run), "the newest turn is the last reply");
    run.reply_history_complete = false;
    assert!(
        !has(&run),
        "an incomplete list cannot establish the latest manually selected turn"
    );
    run.reply_selected_turn = Some(1);
    run.reply_generation = Some(1);
    run.reply_follow_latest = true;
    assert!(
        !has(&run),
        "following the latest turn does not refresh the cached payload"
    );
    run.reply_generation = Some(3);
    run.reply_refresh_pending = true;
    assert!(!has(&run), "an outstanding refresh invalidates the preview");
}

#[test]
fn last_reply_hides_after_another_turn_finished_while_reply_was_closed() {
    use crate::app::panels::ReplyTurn;
    let mut run = RunEvidence {
        reply_text: Some("first answer".into()),
        reply_generation: Some(1),
        reply_turns: vec![ReplyTurn {
            generation: 1,
            ..Default::default()
        }],
        reply_follow_latest: true,
        reply_text_turns: Some(1),
        turns: Some(1),
        ..base()
    };
    let has = |run: &RunEvidence| {
        now_summary(run, NOW)
            .rows
            .iter()
            .any(|row| row.label == "Last reply")
    };
    assert!(has(&run));
    // The agent finishes turn 2 while Reply is closed: the cached text is turn 1's.
    run.turns = Some(2);
    assert!(
        !has(&run),
        "a reply from an older turn is not the last reply"
    );
    // Reopening Reply loads turn 2 and records it.
    run.reply_text = Some("second answer".into());
    run.reply_text_turns = Some(2);
    run.reply_generation = Some(2);
    assert!(has(&run));
}

#[test]
fn tasks_heading_names_approvals_and_drops_an_unknown_task_count() {
    let approval = |id: &str| RunApproval {
        id: id.into(),
        title: "Allow?".into(),
        kind: "approval".into(),
    };
    let with_tasks = RunEvidence {
        task_count: Some(3),
        approvals: vec![approval("a"), approval("b")],
        ..base()
    };
    assert_eq!(
        tasks_heading(&with_tasks),
        "3 tasks \u{b7} 0 open \u{b7} 2 approvals to review"
    );
    let only_approval = RunEvidence {
        approvals: vec![approval("a")],
        ..base()
    };
    assert_eq!(tasks_heading(&only_approval), "1 approval to review");
}

#[test]
fn tasks_heading_says_what_it_counts() {
    let run = RunEvidence {
        task_count: Some(4),
        tasks: vec![
            RunTask {
                id: "t1".into(),
                status: "running".into(),
                ..Default::default()
            },
            RunTask {
                id: "t2".into(),
                status: "done".into(),
                ..Default::default()
            },
        ],
        unresolved_tasks_omitted: 1,
        ..base()
    };
    assert_eq!(tasks_heading(&run), "4 tasks \u{b7} 2 open");
}

#[test]
fn rich_run_links_changes_reply_tasks_and_usage() {
    let run = RunEvidence {
        path: "/work/seyal-app".into(),
        worktrees_known: true,
        worktrees: 1,
        files_touched: Some(3),
        reply_text: Some("\n  Done: the pricing page now builds.\nMore".into()),
        reply_follow_latest: true,
        reply_text_turns: Some(4),
        task_count: Some(3),
        tasks: vec![
            RunTask {
                id: "t3".into(),
                status: "running".into(),
                ..Default::default()
            },
            RunTask {
                id: "t2".into(),
                status: "done".into(),
                ..Default::default()
            },
            RunTask {
                id: "t1".into(),
                status: "done".into(),
                ..Default::default()
            },
        ],
        turns: Some(4),
        tools: Some(1),
        usage: Some("12k tokens".into()),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    let row = |label: &str| summary.rows.iter().find(|r| r.label == label).unwrap();
    assert_eq!(row("Changed").value, "3 files");
    assert_eq!(row("Changed").link, Some(RunView::Changes));
    assert_eq!(
        row("Last reply").value,
        "Done: the pricing page now builds."
    );
    assert_eq!(row("Last reply").link, Some(RunView::Reply));
    assert_eq!(row("Tasks").value, "1 open of 3");
    assert_eq!(row("Tasks").link, Some(RunView::Tasks));
    assert_eq!(row("Activity").value, "4 turns, 1 tool call");
    assert_eq!(row("Usage").value, "12k tokens");
    assert_eq!(row("Usage").link, None);
    assert_eq!(summary.nothing_note, None);
    assert_eq!(summary.pill.words, "Working");
    assert_eq!(summary.pill.status, Status::Working);
    let order = summary
        .rows
        .iter()
        .map(|r| r.label.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        [
            "Changed",
            "Last reply",
            "Tasks",
            "Activity",
            "Usage",
            "Details"
        ]
    );
}

#[test]
fn blocked_run_with_an_approval_leads_with_the_needs_you_card() {
    let run = RunEvidence {
        run_state: "blocked".into(),
        approvals: vec![
            RunApproval {
                id: "a1".into(),
                title: "Allow deploy to eu-west-2?".into(),
                kind: "approval".into(),
            },
            RunApproval {
                id: "a2".into(),
                title: "Second".into(),
                kind: "approval".into(),
            },
        ],
        task_count: Some(0),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    assert_eq!(summary.pill.words, "Needs you");
    assert_eq!(summary.pill.status, Status::AwaitingInput);
    let needs = summary.needs.unwrap();
    assert_eq!(needs.title, "Allow deploy to eu-west-2? and 1 more");
    assert_eq!(needs.hint, Some("Press K to review"));
    let tasks = summary.rows.iter().find(|r| r.label == "Tasks").unwrap();
    assert_eq!(tasks.value, "2 approvals to review");
    let segments = run_segments(&run);
    assert_eq!(segments[4].badge, Some(2));
    assert!(segments[4].enabled);
}

#[test]
fn blocked_without_anything_to_review_has_no_review_hint() {
    let run = RunEvidence {
        run_state: "blocked".into(),
        ..base()
    };
    let needs = now_summary(&run, NOW).needs.unwrap();
    assert_eq!(needs.title, "The agent needs you");
    assert_eq!(needs.hint, None);
}

#[test]
fn failed_finished_and_ended_runs_say_so_in_words() {
    let failed = RunEvidence {
        run_state: "failed".into(),
        ..base()
    };
    let pill = now_summary(&failed, NOW).pill;
    assert_eq!(
        (pill.words.as_str(), pill.status),
        ("Failed", Status::Failed)
    );
    let finished = RunEvidence {
        disposition: "closed".into(),
        run_state: "done".into(),
        ended_ms: Some(NOW - 4 * 60_000),
        ..base()
    };
    let pill = now_summary(&finished, NOW).pill;
    assert_eq!(pill.words, "Done");
    assert_eq!(pill.status, Status::Completed);
    let closed_failed = RunEvidence {
        disposition: "closed".into(),
        run_state: "failed".into(),
        ended_ms: Some(NOW - 90_000),
        ..base()
    };
    let pill = now_summary(&closed_failed, NOW).pill;
    assert_eq!(pill.words, "Failed");
    // A program that merely ended is not called a success.
    for state in ["working", "blocked", "unknown", ""] {
        let ended = RunEvidence {
            disposition: "closed".into(),
            run_state: state.into(),
            ended_ms: Some(NOW - 60_000),
            ..base()
        };
        let pill = now_summary(&ended, NOW).pill;
        assert_eq!(pill.words, "Ended", "state {state:?}");
        assert_eq!(pill.status, Status::Exited);
    }
    let orphaned = RunEvidence {
        disposition: "orphaned".into(),
        ..base()
    };
    let pill = now_summary(&orphaned, NOW).pill;
    assert_eq!(pill.words, "Ended at restart");
    assert!(now_summary(&orphaned, NOW).needs.is_none());
}

#[test]
fn stalled_and_unknown_states_stay_labelled() {
    let stalled = RunEvidence {
        stalled: Some(true),
        ..base()
    };
    let pill = now_summary(&stalled, NOW).pill;
    assert_eq!(
        (pill.words.as_str(), pill.status),
        ("Stalled", Status::Stale)
    );
    let unknown = RunEvidence {
        run_state: String::new(),
        disposition: String::new(),
        ..base()
    };
    let pill = now_summary(&unknown, NOW).pill;
    assert_eq!(
        (pill.words.as_str(), pill.status),
        ("State unknown", Status::Stale)
    );
    let details = detail_lines(&unknown, NOW);
    assert_eq!(details[0], "run-01234567");
    assert!(details[1].contains("seyal"), "{details:?}");
}

#[test]
fn details_are_collapsed_by_default_and_keep_every_old_line() {
    let mut run = RunEvidence {
        driver: Some("pty".into()),
        turns: Some(0),
        tools: Some(2),
        home_path: Some("/h/run-home".into()),
        adapter_health: Some("ok".into()),
        reported_plan: Some("ship".into()),
        reported_activity: Some("editing".into()),
        known_files: vec!["a.rs".into()],
        subagents: vec!["sub-1 \u{b7} agent \u{b7} active".into()],
        parent_run_id: Some("parent-0123456789".into()),
        worktrees_known: true,
        worktrees: 2,
        worktree: 1,
        path: "/w/tree".into(),
        link_kind: "created".into(),
        stalled: Some(true),
        ..base()
    };
    assert_eq!(
        now_summary(&run, NOW).rows.len(),
        3,
        "Changed, the tool count and the Details row"
    );
    run.details_open = true;
    let toggle = now_summary(&run, NOW)
        .rows
        .iter()
        .position(|r| r.kind == NowRowKind::Toggle)
        .unwrap();
    let summary = now_summary(&run, NOW);
    let lines = summary.rows[toggle + 1..]
        .iter()
        .map(|r| r.value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for expected in [
        "working \u{b7} live \u{b7} seyal",
        "Driver pty \u{b7} 0 turns \u{b7} 2 tools",
        "Parent parent-01234 \u{b7} root run-01234567",
        "Worktree 2/2 \u{b7} tree",
        "Git evidence recorded \u{b7} link created",
        "Run home \u{b7} run-home",
        "Known files \u{b7} a.rs",
        "Activity \u{b7} editing",
        "Adapter health \u{b7} ok",
        "Reported plan \u{b7} ship",
        "Native subagent \u{b7} sub-1",
        "Stalled \u{b7} no recent progress recorded",
    ] {
        assert!(lines.contains(expected), "missing {expected:?}\n{lines}");
    }
    assert_eq!(now_rows_len(&run), summary.selectable());
}

fn now_rows_len(run: &RunEvidence) -> usize {
    run.now_rows()
}

#[test]
fn technical_words_stay_out_of_the_summary_when_details_are_closed() {
    let run = RunEvidence {
        source: "observed".into(),
        driver: Some("pty".into()),
        turns: Some(0),
        ..base()
    };
    let shown = texts(&now_summary(&run, NOW));
    for banned in ["Driver", "live", "0 turns", "done \u{b7}"] {
        assert!(!shown.contains(banned), "{banned:?} in {shown}");
    }
}

#[test]
fn segments_disable_views_with_nothing_recorded_but_never_the_current_one() {
    let run = RunEvidence {
        worktrees_known: true,
        worktrees: 0,
        ..base()
    };
    let segments = run_segments(&run);
    let enabled = segments.iter().map(|s| s.enabled).collect::<Vec<_>>();
    // Summary, Timeline, Changes, Reply, Tasks
    assert_eq!(enabled, [true, false, false, false, false]);
    let on_timeline = RunEvidence {
        view: RunView::Timeline,
        ..run.clone()
    };
    assert!(run_segments(&on_timeline)[1].enabled);
    // Unknown Git evidence is not "none".
    let unknown = RunEvidence {
        worktrees_known: false,
        ..base()
    };
    assert!(run_segments(&unknown)[2].enabled);
    let with_timeline = RunEvidence {
        timeline: vec!["#1".into()],
        turns: Some(1),
        ..base()
    };
    let enabled = run_segments(&with_timeline).map(|s| s.enabled);
    assert!(enabled[1] && enabled[3]);
    assert_eq!(
        run_segments(&run)[0].spoken(true),
        "Summary, current view. Press N."
    );
    assert_eq!(
        run_segments(&run)[1].spoken(false),
        "Timeline, nothing recorded. Press T."
    );
}

#[test]
fn git_candidates_and_non_reviewable_attention_make_no_claim_about_an_outcome() {
    let run = RunEvidence {
        worktrees_known: true,
        worktrees: 2,
        files_touched: Some(0),
        attention: Some("waiting_for_input".into()),
        path: "/synthetic/one-checkout".into(),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    let changed = summary
        .rows
        .iter()
        .find(|row| row.label == "Changed")
        .unwrap();
    assert_eq!(changed.value, "No file changes recorded");
    assert!(summary.nothing_note.is_none());
    assert!(summary.needs.unwrap().hint.is_none());
}

#[test]
fn live_run_summary_uses_the_projected_word_and_hides_an_unmarked_state() {
    let mut run = RunEvidence {
        run_state: "idle".into(),
        has_state_projection: true,
        state_mark: crate::app::appearance::StateMark::parse(&serde_json::json!({
            "state_id":"waiting","state_word":"Waiting","state_priority":2
        })),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    assert_eq!(summary.pill.words, "Waiting");
    assert_eq!(summary.pill.status, Status::Waiting);
    run.state_mark = None;
    assert!(now_summary(&run, NOW).pill.words.is_empty());
}

fn told(run: &RunEvidence) -> Vec<(&'static str, String)> {
    now_summary(run, NOW)
        .story
        .into_iter()
        .map(|block| (block.heading, block.text))
        .collect()
}

#[test]
fn a_run_tells_what_it_was_asked_and_what_it_answered_when_the_words_were_kept() {
    let run = RunEvidence {
        turns: Some(1),
        prompt_excerpts: vec![(1, "Add POST /refunds to checkout.".into())],
        reply_excerpts: vec![(1, "POST /refunds works.".into())],
        ..base()
    };
    assert_eq!(
        told(&run),
        [
            (
                "What it was asked",
                "\u{201c}Add POST /refunds to checkout.\u{201d}".into()
            ),
            (
                "What it answered",
                "\u{201c}POST /refunds works.\u{201d}".into()
            ),
        ]
    );
    assert!(now_summary(&run, NOW).story_note.is_none());
}

#[test]
fn without_kept_words_the_run_says_so_and_shows_no_empty_heading() {
    let run = RunEvidence {
        turns: Some(2),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    assert!(
        summary.story.is_empty(),
        "no heading without words under it"
    );
    assert_eq!(
        summary.story_note.as_deref(),
        Some(
            "The words of its requests and answers were not saved. Saving run text is off by default."
        )
    );
    let quiet = RunEvidence {
        turns: Some(0),
        ..base()
    };
    assert!(
        now_summary(&quiet, NOW).story_note.is_none(),
        "no turns, nothing to say"
    );
}

#[test]
fn an_answer_is_never_taken_from_another_turn() {
    let run = RunEvidence {
        turns: Some(2),
        prompt_excerpts: vec![(1, "First".into()), (2, "Second".into())],
        reply_excerpts: vec![(1, "Answer to the first".into())],
        ..base()
    };
    assert_eq!(
        told(&run),
        [("What it was asked", "\u{201c}Second\u{201d}".into())],
        "turn 2 has no kept answer, and turn 1's is not borrowed"
    );
}

#[test]
fn while_older_events_are_unloaded_the_first_request_is_told_and_named() {
    let run = RunEvidence {
        turns: Some(9),
        timeline_more: true,
        prompt_excerpts: vec![(3, "Third".into()), (1, "First".into())],
        reply_excerpts: vec![(1, "Done".into())],
        ..base()
    };
    assert_eq!(
        told(&run),
        [
            ("What it was first asked", "\u{201c}First\u{201d}".into()),
            ("What it answered", "\u{201c}Done\u{201d}".into()),
        ]
    );
}

#[test]
fn the_header_says_who_gave_the_run_and_how_long_it_took_in_plain_words() {
    let run = RunEvidence {
        kind: "codex".into(),
        agent: "api".into(),
        parent_run_id: Some("run-lead".into()),
        parent_agent: Some("lead".into()),
        task_given: true,
        started_ms: Some(NOW - 4 * 60_000),
        ended_ms: Some(NOW),
        disposition: "closed".into(),
        run_state: "done".into(),
        ..base()
    };
    let at = local(NOW - 4 * 60_000).clock();
    assert_eq!(
        now_summary(&run, NOW).context,
        format!(
            "Codex. Given by lead at {at}. Took 4 min. Finished at {}.",
            local(NOW).clock()
        )
    );
    let unknown = RunEvidence {
        parent_agent: None,
        ..run
    };
    assert!(
        now_summary(&unknown, NOW)
            .context
            .contains("Given by another agent at")
    );
}

#[test]
fn review_and_ask_for_a_change_say_what_they_do_and_when_they_cannot() {
    let live = RunEvidence {
        agent: "api".into(),
        worktrees_known: true,
        worktrees: 1,
        files_touched: Some(2),
        ..base()
    };
    let buttons = now_summary(&live, NOW).buttons;
    assert_eq!(
        buttons
            .iter()
            .map(|b| (b.label.as_str(), b.primary, b.enabled))
            .collect::<Vec<_>>(),
        [
            ("Review 2 Files", true, true),
            ("Ask for a Change\u{2026}", false, true)
        ]
    );
    let closed = RunEvidence {
        disposition: "closed".into(),
        ..live
    };
    let buttons = now_summary(&closed, NOW).buttons;
    assert!(!buttons[1].enabled, "a finished run cannot be asked");
    let nothing = RunEvidence {
        agent: "api".into(),
        disposition: "closed".into(),
        ..base()
    };
    assert_eq!(
        now_summary(&nothing, NOW).selectable(),
        now_summary(&nothing, NOW).rows.len()
    );
}

#[test]
fn ids_and_run_actions_are_under_details_and_the_keys_are_not_on_the_first_view() {
    let mut run = RunEvidence {
        worktrees_known: true,
        worktrees: 1,
        ..base()
    };
    let closed = now_summary(&run, NOW);
    let shown = texts(&closed);
    assert!(!shown.contains("run-01234567"), "{shown}");
    assert!(
        !closed
            .rows
            .iter()
            .any(|row| matches!(row.kind, NowRowKind::Action(_)))
    );
    run.details_open = true;
    let open = now_summary(&run, NOW);
    assert!(texts(&open).contains("run-01234567"));
    let actions: Vec<_> = open
        .rows
        .iter()
        .filter(|row| matches!(row.kind, NowRowKind::Action(_)))
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(actions, ["Export", "Pin", "Prune"]);
}

#[test]
fn a_run_with_a_task_title_is_named_by_it_and_the_sentence_names_the_agent() {
    let run = RunEvidence {
        title: Some("Add refund endpoint".into()),
        agent: "api".into(),
        kind: "codex".into(),
        started_ms: Some(NOW - 4 * 60_000),
        ended_ms: Some(NOW),
        disposition: "closed".into(),
        run_state: "done".into(),
        ..base()
    };
    let summary = now_summary(&run, NOW);
    assert_eq!(summary.name, "Add refund endpoint");
    assert!(
        summary.context.starts_with("api, Codex. "),
        "{}",
        summary.context
    );
    assert_eq!(
        summary.pill.words, "Done",
        "the state word is only Done; the time is in the sentence"
    );
    assert!(summary.context.contains("Finished at"));
    let untitled = RunEvidence { title: None, ..run };
    assert_eq!(now_summary(&untitled, NOW).name, "api");
}

#[test]
fn p17_a_failed_task_outranks_a_clean_exit_and_unknown_stays_ended() {
    let closed = |task_failed: bool, run_state: &str| RunEvidence {
        disposition: "closed".into(),
        run_state: run_state.into(),
        started_ms: Some(NOW - 60_000),
        ended_ms: Some(NOW),
        task_failed,
        ..base()
    };
    assert_eq!(now_summary(&closed(false, "done"), NOW).pill.words, "Done");
    let failed = now_summary(&closed(true, "done"), NOW);
    assert_eq!(failed.pill.words, "Failed");
    assert!(!failed.context.contains("Finished"), "{}", failed.context);
    assert_eq!(now_summary(&closed(false, "idle"), NOW).pill.words, "Ended");
    let unknown = now_summary(&closed(false, "idle"), NOW);
    assert!(unknown.context.contains("Ended at"), "{}", unknown.context);
    assert!(!unknown.context.contains("Finished"));
}

#[test]
fn p17_started_by_unless_a_task_receipt_gave_it() {
    let run = RunEvidence {
        parent_agent: Some("lead".into()),
        parent_run_id: Some("run-lead".into()),
        started_ms: Some(NOW - 60_000),
        ..base()
    };
    let context = now_summary(&run, NOW).context;
    assert!(context.contains("Started by lead at"), "{context}");
    assert!(!context.contains("Given by"));
}

#[test]
fn p17_an_answer_is_shown_only_with_the_question_of_its_own_turn() {
    let run = RunEvidence {
        prompt_excerpts: vec![(2, "Second question".into())],
        reply_generation: Some(1),
        reply_text: Some("Answer of turn one".into()),
        reply_follow_latest: true,
        reply_text_turns: Some(2),
        turns: Some(2),
        reply_turns: vec![crate::app::panels::ReplyTurn {
            generation: 1,
            ..Default::default()
        }],
        ..base()
    };
    let blocks = now_summary(&run, NOW).story;
    assert!(
        blocks.iter().all(|b| !b.text.contains("turn one")),
        "{blocks:?}"
    );
}
