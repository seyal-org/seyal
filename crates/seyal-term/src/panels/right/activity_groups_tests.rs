use super::*;
use crate::app::panels::activity::parse_runs;
use crate::app::panels::{PanelsState, RightMode, parse_activity};
use serde_json::json;

/// Noon UTC on a fixed day: every zone from UTC-11 to UTC+11 reads it as the middle of a day.
const NOW: u64 = 1_798_804_800_000;
const DAY: u64 = 86_400_000;

fn state_with(runs: serde_json::Value) -> PanelsState {
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.sidebar_on = false;
    state.activity.runs = parse_runs(&json!({ "items": runs }));
    state
}

fn names(rows: &[ActRow]) -> Vec<&str> {
    rows.iter().map(|row| row.name.as_str()).collect()
}

#[test]
fn runs_are_grouped_by_the_day_they_finished_with_counts() {
    let state = state_with(json!([
        {"run_id":"a","agent":"fix","state":"done","disposition":"closed","started_ms":NOW-500_000,"ended_ms":NOW-60_000},
        {"run_id":"b","agent":"update","state":"done","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-70_000},
        {"run_id":"c","agent":"rate","state":"done","disposition":"closed","started_ms":NOW-DAY-900_000,"ended_ms":NOW-DAY-60_000},
        {"run_id":"d","agent":"old","state":"done","disposition":"closed","started_ms":NOW-5*DAY,"ended_ms":NOW-5*DAY+1000}
    ]));
    let rows = state.act_rows_at(NOW);
    assert_eq!(names(&rows), ["fix", "update", "rate", "old"]);
    assert_eq!(
        state.act_items_at(NOW),
        [
            ActItem::Caption(ActGroup::Today, 2),
            ActItem::Row(0),
            ActItem::Row(1),
            ActItem::Caption(ActGroup::Yesterday, 1),
            ActItem::Row(2),
            ActItem::Caption(ActGroup::Earlier, 1),
            ActItem::Row(3),
        ]
    );
    assert_eq!(ActGroup::Today.title(), "Finished today");
    assert_eq!(ActGroup::Background.title(), "Running without an agent");
}

#[test]
fn a_run_line_has_the_kind_the_files_and_the_time_of_today_but_not_of_yesterday() {
    let state = state_with(json!([
        {"run_id":"a","agent":"fix","kind":"claude","state":"done","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-60_000,"files_touched":11},
        {"run_id":"b","agent":"explain","kind":"copilot","state":"done","disposition":"closed","started_ms":NOW-DAY-600_000,"ended_ms":NOW-DAY-60_000,"files_touched":0},
        {"run_id":"c","agent":"old","kind":"codex","state":"done","disposition":"closed","started_ms":NOW-5*DAY,"ended_ms":NOW-5*DAY+1000,"files_touched":1}
    ]));
    let rows = state.act_rows_at(NOW);
    let clock = local_time::local(NOW - 60_000).clock();
    assert_eq!(rows[0].sub, format!("Claude, 11 files, {clock}"));
    assert_eq!(rows[1].sub, "Copilot, no files", "yesterday has no time");
    let date = local_time::local(NOW - 5 * DAY + 1000).date();
    assert_eq!(rows[2].sub, format!("Codex, 1 file, {date}"));
}

#[test]
fn older_service_data_shows_what_it_can_and_never_invents_the_rest() {
    let state = state_with(json!([
        {"run_id":"a","agent":"plain","state":"done","disposition":"closed","started_ms":NOW-60_000}
    ]));
    let rows = state.act_rows_at(NOW);
    let clock = local_time::local(NOW - 60_000).clock();
    assert_eq!(rows[0].sub, clock, "no kind, no file count, no empty parts");
    assert!(rows[0].chip.is_none());
    assert_eq!(
        state.act_items_at(NOW)[0],
        ActItem::Caption(ActGroup::Today, 1),
        "without an end time the start day is used"
    );
}

#[test]
fn a_finished_run_reads_one_word_in_the_done_colour_and_no_live() {
    let state = state_with(json!([
        {"run_id":"a","agent":"api","state":"done","disposition":"live","started_ms":NOW-600_000},
        {"run_id":"b","agent":"tests","state":"failed","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-1000},
        {"run_id":"c","agent":"docs","state":"done","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-1000}
    ]));
    let rows = state.act_rows_at(NOW);
    let live_done = rows.iter().find(|row| row.name == "api").unwrap();
    assert_eq!(live_done.chip, Some(("Done".into(), ChipTone::Done)));
    for row in &rows {
        for raw in ["Live", "Completed", "·"] {
            assert!(
                !row.name.contains(raw) && !row.sub.contains(raw),
                "{raw} in {row:?}"
            );
        }
    }
    let failed = rows.iter().find(|row| row.name == "tests").unwrap();
    assert_eq!(failed.chip, Some(("Failed".into(), ChipTone::Bad)));
    let done = rows.iter().find(|row| row.name == "docs").unwrap();
    assert!(done.chip.is_none(), "its group already says it finished");
}

#[test]
fn jobs_without_an_agent_come_first_and_read_where_and_for_how_long() {
    let mut state = state_with(json!([
        {"run_id":"a","agent":"fix","state":"done","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-60_000}
    ]));
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[
        {"label":"npm run dev","secs":2460,"pane":"p1","workspace":"w1","tab":"t1"}]}}));
    state.activity.runs = parse_runs(&json!({"items":[
        {"run_id":"a","agent":"fix","state":"done","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-60_000}]}));
    let rows = state.act_rows_at(NOW);
    assert_eq!(rows[0].name, "npm run dev");
    assert!(rows[0].chip.is_none());
    assert!(rows[0].sub.ends_with("41 min"), "{}", rows[0].sub);
    assert_eq!(
        state.act_items_at(NOW)[0],
        ActItem::Caption(ActGroup::Background, 1)
    );
}

#[test]
fn working_agents_stay_out_of_the_list_while_the_sidebar_shows_them() {
    let mut state = state_with(json!([
        {"run_id":"w","agent":"api","state":"working","disposition":"live","started_ms":NOW-600_000}
    ]));
    let rows = json!({"rows":[{"pane":"p0","agent":{"agent":"api","run_id":"w"}}],
        "activity":{"agents":[{"agent":"api","run_id":"w","pane":"p0","tab":"t1","workspace":"w1","state":"working"}],
        "background":[]}});
    state.replace_pane_rows(crate::app::panels::pane_rows(&rows));
    let runs = std::mem::take(&mut state.activity.runs);
    state.activity = parse_activity(&rows);
    state.activity.runs = runs;
    state.sidebar_on = true;
    assert!(state.act_footer().is_some());
    assert!(state.act_rows_at(NOW).is_empty(), "the sidebar has it");
    state.sidebar_on = false;
    assert!(state.act_footer().is_none());
    assert_eq!(names(&state.act_rows_at(NOW)), ["api"]);
    assert_eq!(
        state.act_items_at(NOW)[0],
        ActItem::Caption(ActGroup::Live, 1)
    );
}

#[test]
fn durations_are_plain_words() {
    assert_eq!(duration_words(5), "under a minute");
    assert_eq!(duration_words(41 * 60 + 9), "41 min");
    assert_eq!(duration_words(3 * 3600 + 5), "3 h");
    assert_eq!(duration_words(2 * 86_400), "2 days");
}

#[test]
fn a_run_with_a_task_title_is_listed_by_the_title() {
    let state = state_with(json!([
        {"run_id":"a","agent":"api","title":"Fix the login test","kind":"claude","state":"done","disposition":"closed","started_ms":NOW-600_000,"ended_ms":NOW-60_000,"files_touched":11},
        {"run_id":"b","agent":"plain","state":"done","disposition":"closed","started_ms":NOW-700_000,"ended_ms":NOW-90_000}
    ]));
    assert_eq!(
        names(&state.act_rows_at(NOW)),
        ["Fix the login test", "plain"]
    );
}

#[test]
fn p17_the_list_row_shows_the_worst_proven_outcome_and_who_only_started_it() {
    let state = state_with(json!([
        {"run_id":"lead","agent":"lead","state":"done","disposition":"closed","started_ms":NOW-900_000,"ended_ms":NOW-100_000},
        {"run_id":"a","agent":"api","state":"done","disposition":"closed","parent_run_id":"lead","task_given":true,"task_failed":true,"started_ms":NOW-500_000,"ended_ms":NOW-60_000},
        {"run_id":"b","agent":"docs","state":"done","disposition":"closed","parent_run_id":"lead","started_ms":NOW-400_000,"ended_ms":NOW-50_000}
    ]));
    let rows = state.act_rows_at(NOW);
    let row = |name: &str| rows.iter().find(|r| r.name.trim() == name).unwrap();
    assert_eq!(
        row("api").chip.as_ref().map(|c| c.0.as_str()),
        Some("Failed")
    );
    assert!(
        row("api").sub.contains("given by lead"),
        "{}",
        row("api").sub
    );
    assert_eq!(row("docs").chip, None, "a clean exit with no failed task");
    assert!(
        row("docs").sub.contains("started by lead"),
        "{}",
        row("docs").sub
    );
}

#[test]
fn p17_a_live_done_run_with_a_failed_task_says_failed_but_running_stays() {
    use crate::app::panels::RunState;
    let item = |state, task_failed| crate::app::panels::RunItem {
        run_id: "r".into(),
        disposition: "live".into(),
        state,
        task_failed,
        ..Default::default()
    };
    let word = |run| run_word(&run).map(|c| c.0);
    assert_eq!(
        word(item(RunState::Completed, true)).as_deref(),
        Some("Failed")
    );
    assert_eq!(
        word(item(RunState::Completed, false)).as_deref(),
        Some("Done")
    );
    assert_eq!(
        word(item(RunState::Running, true)).as_deref(),
        Some("Running")
    );
}
