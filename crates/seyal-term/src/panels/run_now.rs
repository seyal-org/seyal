//! What a run's Summary (the `Now` view) says, as plain data: the state pill, the context line,
//! the "Needs you" card, the linked fact rows and the low-level Details. Nothing here draws or
//! touches the window, so every wording rule is unit-tested. The drawing is in `right/run_evidence.rs`.

use super::activity::RunState;
use super::right::activity_groups::{duration_words, files_words, kind_words};
use super::right::local_time::local;
use super::{RunEvidence, RunView, plain};
use crate::app::appearance::Status;

/// The segments of a run's views, in the order they are drawn, with the key that opens each.
pub(in crate::app) const RUN_SEGMENTS: [(RunView, &str, char); 5] = [
    (RunView::Now, "Summary", 'N'),
    (RunView::Timeline, "Timeline", 'T'),
    (RunView::Changes, "Changes", 'C'),
    (RunView::Reply, "Reply", 'V'),
    (RunView::Tasks, "Tasks", 'K'),
];

/// One segment of the row that switches between a run's views.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct RunSegment {
    pub view: RunView,
    pub label: &'static str,
    pub key: char,
    /// False when the run recorded nothing for this view. The view is still reachable by its key,
    /// where it says what is missing, so a disabled segment is a hint and not a lock.
    pub enabled: bool,
    /// Open tasks plus pending approvals on Tasks.
    pub badge: Option<usize>,
}

impl RunSegment {
    /// The spoken name: label, count and whether there is anything to show.
    pub(in crate::app) fn spoken(&self, current: bool) -> String {
        let mut text = self.label.to_owned();
        if let Some(count) = self.badge {
            text.push_str(&format!(", {count} need attention"));
        }
        if current {
            text.push_str(", current view");
        } else if !self.enabled {
            text.push_str(", nothing recorded");
        }
        text.push_str(&format!(". Press {}.", self.key));
        text
    }
}

pub(in crate::app) fn run_segments(run: &RunEvidence) -> [RunSegment; 5] {
    let open = open_tasks(run) + run.approvals.len();
    RUN_SEGMENTS.map(|(view, label, key)| RunSegment {
        view,
        label,
        key,
        enabled: view == run.view || segment_has_content(run, view),
        badge: (view == RunView::Tasks && open > 0).then_some(open),
    })
}

fn segment_has_content(run: &RunEvidence, view: RunView) -> bool {
    match view {
        RunView::Now => true,
        RunView::Timeline => {
            !run.timeline.is_empty() || run.timeline_error.is_some() || run.timeline_more
        }
        // Unknown evidence is not "none": only a run known to have no Git evidence is disabled.
        RunView::Changes => !run.worktrees_known || run.worktrees > 0 || run.git_loaded,
        RunView::Reply => {
            !run.reply_turns.is_empty()
                || run.turns.is_some_and(|turns| turns > 0)
                || run.reply_text.is_some()
                || run.reply_loading
        }
        RunView::Tasks => {
            !run.tasks.is_empty()
                || !run.approvals.is_empty()
                || run.task_count.is_some_and(|count| count > 0)
                || run.approvals_error.is_some()
        }
    }
}

/// Tasks not yet resolved: the shown receipts plus older unresolved ones the list omits.
fn open_tasks(run: &RunEvidence) -> usize {
    run.tasks
        .iter()
        .filter(|task| super::task_is_open(&task.status))
        .count()
        + run.unresolved_tasks_omitted
}

/// The state pill: plain words and the status colour class that goes with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct StatePill {
    pub words: String,
    pub status: Status,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct NeedsYou {
    pub title: String,
    /// Absent when nothing in the run lists what to review.
    pub hint: Option<&'static str>,
}

/// What a run's Details offer to do with the whole run. Each is also a key that works anywhere in
/// the run's views: `E`, Space and Delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum RunAction {
    Export,
    Pin,
    Prune,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum NowRowKind {
    Fact,
    /// The "Details" disclosure.
    Toggle,
    /// A low-level line shown once Details is open.
    Detail,
    /// An action on the whole run, shown once Details is open.
    Action(RunAction),
}

/// A button under the Summary's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum NowButtonKind {
    /// Opens the run's Git changes.
    Review,
    /// Writes a request to the same agent.
    Ask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct NowButton {
    pub kind: NowButtonKind,
    pub label: String,
    pub primary: bool,
    /// False when it cannot work now; pressing it says why.
    pub enabled: bool,
}

/// A paragraph of the run's story: what it was asked, what it answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct StoryBlock {
    pub heading: &'static str,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct NowRow {
    pub kind: NowRowKind,
    pub label: String,
    pub value: String,
    /// The view Enter or a click opens.
    pub link: Option<RunView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct NowSummary {
    pub name: String,
    pub pill: StatePill,
    /// One muted line of facts; empty when none is known.
    pub context: String,
    pub needs: Option<NeedsYou>,
    /// The sentence that stands in for rows of "0 ... recorded".
    pub nothing_note: Option<String>,
    pub rows: Vec<NowRow>,
    pub details_open: bool,
    /// What it was asked and what it answered, when Core kept the words.
    pub story: Vec<StoryBlock>,
    /// Said instead of the story when the run had turns but their words were not kept.
    pub story_note: Option<String>,
    pub buttons: Vec<NowButton>,
}

impl NowSummary {
    /// How many rows the keyboard reaches: the list, then each button that can be pressed.
    pub(in crate::app) fn selectable(&self) -> usize {
        self.rows.len() + self.buttons.iter().filter(|button| button.enabled).count()
    }

    /// The button the keyboard selection `selected` stands for, as an index into `buttons`.
    pub(in crate::app) fn button_at(&self, selected: usize) -> Option<usize> {
        let at = selected.checked_sub(self.rows.len())?;
        self.buttons
            .iter()
            .enumerate()
            .filter(|(_, button)| button.enabled)
            .nth(at)
            .map(|(index, _)| index)
    }
}

/// The words under the Details row: what opening it shows.
pub(in crate::app) const DETAILS_HINT: &str = "Ids and times for a bug report";

pub(in crate::app) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

/// "12s", "4m", "3h" or "2d" between `since_ms` and `now_ms`.
pub(in crate::app) fn elapsed(now_ms: u64, since_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(since_ms) / 1_000;
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3_600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3_600)
    } else {
        format!("{}d", seconds / 86_400)
    }
}

fn known(value: &str) -> bool {
    !value.is_empty() && !value.eq_ignore_ascii_case("unknown")
}

fn leaf(path: &str) -> &str {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
}

fn plural(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The exact live agent's projected state, or a retained run's recorded outcome.
fn state_pill(run: &RunEvidence, now_ms: u64) -> StatePill {
    let pill = state_pill_of(run, now_ms);
    // A run that would say Done while a task of it failed says Failed.
    if run.task_failed && pill.words == "Done" {
        return StatePill {
            words: "Failed".into(),
            status: Status::Failed,
        };
    }
    pill
}

fn state_pill_of(run: &RunEvidence, _now_ms: u64) -> StatePill {
    let pill = |words: &str, status| StatePill {
        words: words.to_owned(),
        status,
    };
    let state = run.run_state.as_str();
    let ended = matches!(run.disposition.as_str(), "closed" | "orphaned");
    if !ended {
        if !run.approvals.is_empty() {
            return pill("Needs you", Status::AwaitingInput);
        }
        if let Some(mark) = &run.state_mark {
            return pill(&mark.word, mark.status);
        }
        if run.has_state_projection {
            return pill("", Status::Idle);
        }
        if run.attention.is_some() || state.eq_ignore_ascii_case("blocked") {
            return pill("Needs you", Status::AwaitingInput);
        }
    }
    // The worst proven outcome wins: a failed task of this run outranks a clean process exit.
    if ended && run.task_failed {
        return pill("Failed", Status::Failed);
    }
    match run.disposition.as_str() {
        // Core sets `orphaned` when the service restarted under the run; it does not check tasks.
        "orphaned" => return pill("Ended at restart", Status::Exited),
        "closed" => {
            // A closed run can still have unfinished work, so only a recorded outcome is named.
            return match RunState::parse(state) {
                RunState::Failed => pill("Failed", Status::Failed),
                RunState::Completed => pill("Done", Status::Completed),
                _ => pill("Ended", Status::Exited),
            };
        }
        _ => {}
    }
    match state {
        "working" if run.stalled == Some(true) => pill("Stalled", Status::Stale),
        "working" => pill("Working", Status::Working),
        "idle" => pill("", Status::Idle),
        "done" => pill("Done", Status::Completed),
        "failed" => pill("Failed", Status::Failed),
        _ => pill("State unknown", Status::Stale),
    }
}

/// When a run started, for a sentence: `at 10:02` on the day of `now_ms`, else `on 3 Mar at 10:02`.
fn at_phrase(at_ms: u64, now_ms: u64) -> String {
    let (at, now) = (local(at_ms), local(now_ms));
    if at.day == now.day {
        format!("at {}", at.clock())
    } else {
        format!("on {} at {}", at.date(), at.clock())
    }
}

/// The line under the run's name, in sentences: what it is, who gave it and when, how long it
/// took. Only what the record holds; a part Core did not record is left out.
fn context_line(run: &RunEvidence, now_ms: u64) -> String {
    let mut who = Vec::new();
    if run.title.is_some() && !run.agent.is_empty() {
        who.push(plain(&run.agent, 24));
    }
    if known(&run.kind) && !run.kind.eq_ignore_ascii_case(&run.agent) {
        who.push(kind_words(&run.kind));
    }
    let place = leaf(&run.path);
    if !place.is_empty() {
        who.push(plain(place, 32));
    }
    let mut sentences = Vec::new();
    if !who.is_empty() {
        sentences.push(who.join(", "));
    }
    if let Some(started) = run.started_ms {
        let when = at_phrase(started, now_ms);
        sentences.push(match (&run.parent_agent, &run.parent_run_id) {
            (Some(parent), _) if run.task_given => {
                format!("Given by {} {when}", plain(parent, 32))
            }
            (Some(parent), _) => format!("Started by {} {when}", plain(parent, 32)),
            (None, Some(id)) if !id.is_empty() && run.task_given => {
                format!("Given by another agent {when}")
            }
            (None, Some(id)) if !id.is_empty() => format!("Started by another agent {when}"),
            _ => format!("Started {when}"),
        });
    }
    match (run.started_ms, run.ended_ms) {
        (Some(started), Some(ended)) if ended >= started => {
            sentences.push(format!(
                "Took {}",
                duration_words((ended - started) / 1_000)
            ));
            // "Finished" only for a run that recorded it finished; an unknown or failed outcome
            // says only when it ended.
            let finished = RunState::parse(&run.run_state) == RunState::Completed
                && !run.task_failed
                && run.disposition != "orphaned";
            sentences.push(format!(
                "{} {}",
                if finished { "Finished" } else { "Ended" },
                at_phrase(ended, now_ms)
            ));
        }
        _ => {
            if let Some(last) = run.last_activity_ms
                && now_ms.saturating_sub(last) >= 60_000
                && !matches!(run.disposition.as_str(), "closed" | "orphaned")
            {
                sentences.push(format!(
                    "Last activity {} ago",
                    duration_words(now_ms.saturating_sub(last) / 1_000)
                ));
            }
        }
    }
    if run.source == "observed" {
        sentences.push("Seyal watched it in a terminal".into());
    }
    if run.pinned_known && run.pinned {
        sentences.push("Pinned".into());
    }
    if sentences.is_empty() {
        String::new()
    } else {
        format!("{}.", sentences.join(". "))
    }
}

fn needs_you(run: &RunEvidence) -> Option<NeedsYou> {
    let ended = matches!(run.disposition.as_str(), "closed" | "orphaned");
    if ended {
        return None;
    }
    if let Some(first) = run.approvals.first() {
        let more = run.approvals.len() - 1;
        return Some(NeedsYou {
            title: if more == 0 {
                first.title.clone()
            } else {
                format!("{} and {more} more", first.title)
            },
            hint: Some("Press K to review"),
        });
    }
    if let Some(attention) = &run.attention {
        return Some(NeedsYou {
            title: plain(&attention.replace('_', " "), 80),
            hint: run
                .tasks
                .iter()
                .any(|task| super::task_is_open(&task.status))
                .then_some("Press K to review"),
        });
    }
    let needs_you = if run.has_state_projection {
        run.state_mark
            .as_ref()
            .is_some_and(|mark| mark.status.needs_you())
    } else {
        run.run_state.eq_ignore_ascii_case("blocked")
    };
    needs_you.then(|| NeedsYou {
        title: if run.wait.is_empty() {
            "The agent needs you".into()
        } else {
            plain(&run.wait, 80)
        },
        hint: None,
    })
}

fn nothing_note(run: &RunEvidence) -> Option<String> {
    let mut absent = Vec::new();
    if run.turns == Some(0) {
        absent.push("turns");
    }
    if run.tools == Some(0) {
        absent.push("tools");
    }
    if run.worktrees_known && run.worktrees == 0 {
        absent.push("file changes");
    }
    if run.task_count == Some(0) {
        absent.push("tasks");
    }
    if absent.is_empty() {
        return None;
    }
    let list = match absent.as_slice() {
        [one] => (*one).to_owned(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
        [] => unreachable!(),
    };
    Some(if run.source == "observed" {
        format!(
            "Seyal only watched this run in a terminal. It reported no {list}, so there is nothing more to show."
        )
    } else {
        format!("This run recorded no {list}, so there is nothing more to show.")
    })
}

/// The Tasks view's heading: every receipt, how many are still open and what waits for review.
pub(in crate::app) fn tasks_heading(run: &RunEvidence) -> String {
    let total = run.task_count.unwrap_or(run.tasks.len());
    let review = (!run.approvals.is_empty()).then(|| {
        format!(
            "{} to review",
            plural(run.approvals.len() as u64, "approval", "approvals")
        )
    });
    // Without a task count only the approvals are known, so say just that.
    if total == 0
        && let Some(review) = &review
    {
        return review.clone();
    }
    let mut text = format!(
        "{} \u{b7} {} open",
        plural(total as u64, "task", "tasks"),
        open_tasks(run)
    );
    if let Some(review) = review {
        text.push_str(" \u{b7} ");
        text.push_str(&review);
    }
    text
}

fn reply_is_latest(run: &RunEvidence) -> bool {
    if (!run.reply_follow_latest && !run.reply_history_complete)
        || run.reply_loading
        || run.reply_refresh_pending
        || run.reply_history_refresh_pending
        || run.reply_text_turns != run.turns
    {
        return false;
    }
    let newest = run.reply_turns.iter().map(|turn| turn.generation).max();
    match (run.reply_generation, newest) {
        (Some(loaded), Some(newest)) => {
            loaded == newest || (run.reply_follow_latest && loaded > newest)
        }
        (_, None) => run.reply_follow_latest && run.reply_text_turns.is_some(),
        (None, Some(_)) => false,
    }
}

fn fact_rows(run: &RunEvidence, answered_shown: bool) -> Vec<NowRow> {
    let fact = |label: &str, value: String, link| NowRow {
        kind: NowRowKind::Fact,
        label: label.into(),
        value,
        link,
    };
    let mut rows = Vec::new();
    if run.worktrees_known && run.worktrees > 0 {
        let value = match run.files_touched {
            Some(0) => "No file changes recorded".into(),
            Some(count) => files_words(Some(count as u64)).unwrap_or_default(),
            None => "File change count unavailable".into(),
        };
        rows.push(fact("Changed", value, Some(RunView::Changes)));
    }
    // The loaded text belongs to the turn Reply last showed, so it stands for the run's last
    // reply only while Reply follows the newest turn.
    if !answered_shown
        && reply_is_latest(run)
        && let Some(text) = &run.reply_text
        && let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty())
    {
        rows.push(fact("Last reply", plain(line, 100), Some(RunView::Reply)));
    }
    let open = open_tasks(run);
    let total = run.task_count.unwrap_or(run.tasks.len());
    if total > 0 || !run.approvals.is_empty() {
        let mut value = if total > 0 {
            format!("{open} open of {total}")
        } else {
            String::new()
        };
        if !run.approvals.is_empty() {
            if !value.is_empty() {
                value.push_str(" \u{b7} ");
            }
            value.push_str(&format!(
                "{} to review",
                plural(run.approvals.len() as u64, "approval", "approvals")
            ));
        }
        rows.push(fact("Tasks", value, Some(RunView::Tasks)));
    }
    let turns = run.turns.unwrap_or(0);
    let tools = run.tools.unwrap_or(0);
    if turns > 0 || tools > 0 {
        let mut parts = Vec::new();
        if turns > 0 {
            parts.push(plural(turns, "turn", "turns"));
        }
        if tools > 0 {
            parts.push(plural(tools, "tool call", "tool calls"));
        }
        rows.push(fact("Activity", parts.join(", "), None));
    }
    if let Some(usage) = &run.usage {
        rows.push(fact("Usage", usage.clone(), None));
    }
    rows
}

/// The low-level lines of the run: the Details of the Summary. Everything the view showed before
/// the Summary existed is here, in its original words.
pub(in crate::app) fn detail_lines(run: &RunEvidence, now_ms: u64) -> Vec<String> {
    let mut state_parts = vec![
        run.state_mark
            .as_ref()
            .map(|mark| mark.word.clone())
            .or_else(|| {
                (!run.has_state_projection && known(&run.run_state))
                    .then(|| plain(&run.run_state, 24))
            }),
        known(&run.disposition).then(|| plain(&run.disposition, 24)),
        known(&run.source).then(|| plain(&run.source, 24)),
        (run.pinned_known && run.pinned).then(|| "pinned".into()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if state_parts.is_empty() {
        state_parts.push("Run state not recorded".into());
    }
    let mut rows = vec![run.run_id.chars().take(12).collect::<String>()];
    rows.push(state_parts.join(" \u{b7} "));
    if let Some(age) = run.state_since_ms.map(|since| elapsed(now_ms, since)) {
        rows.push(format!("In this state for {age}"));
    }
    if let Some(age) = run.last_activity_ms.map(|since| elapsed(now_ms, since)) {
        rows.push(format!("Last activity {age} ago"));
    }
    if run.stalled == Some(true) {
        rows.push("Stalled \u{b7} no recent progress recorded".into());
    }
    let mut run_stats = Vec::new();
    if let Some(driver) = &run.driver
        && !driver.eq_ignore_ascii_case("unknown")
    {
        run_stats.push(format!("Driver {}", plain(driver, 24)));
    }
    if let Some(turns) = run.turns {
        run_stats.push(format!("{turns} turn{}", if turns == 1 { "" } else { "s" }));
    }
    if let Some(tools) = run.tools {
        run_stats.push(format!("{tools} tool{}", if tools == 1 { "" } else { "s" }));
    }
    if !run_stats.is_empty() {
        rows.push(run_stats.join(" \u{b7} "));
    }
    if let Some(parent) = run
        .parent_run_id
        .as_ref()
        .filter(|parent| !parent.is_empty())
    {
        rows.push(format!(
            "Parent {} \u{b7} root {}",
            parent.chars().take(12).collect::<String>(),
            run.root_run_id.chars().take(12).collect::<String>()
        ));
    } else if !run.root_run_id.is_empty() {
        rows.push(format!(
            "Root {}",
            run.root_run_id.chars().take(12).collect::<String>()
        ));
    }
    if run.worktrees_known {
        if run.worktrees == 0 {
            rows.push("No Git snapshot recorded".into());
        } else {
            let path = leaf(&run.path);
            rows.push(format!(
                "Worktree {}/{}{}",
                run.worktree + 1,
                run.worktrees,
                if path.is_empty() {
                    String::new()
                } else {
                    format!(" \u{b7} {path}")
                }
            ));
            rows.push(if run.link_kind.is_empty() {
                "Git evidence recorded".into()
            } else {
                format!(
                    "Git evidence recorded \u{b7} link {}",
                    plain(&run.link_kind, 20)
                )
            });
        }
    }
    if let Some(home) = &run.home_path {
        let name = std::path::Path::new(home)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(home);
        rows.push(format!("Run home \u{b7} {name}"));
    }
    if let Some(count) = run.repo_count {
        rows.push(format!(
            "{} repo location{} recorded",
            count,
            if count == 1 { "" } else { "s" }
        ));
    }
    if let Some(count) = run.task_count {
        let status = run
            .tasks
            .iter()
            .find(|task| known(&task.status))
            .map(|task| {
                let word = if task.state_word.is_empty() {
                    &task.status
                } else {
                    &task.state_word
                };
                format!(" \u{b7} recent status {}", plain(word, 20))
            })
            .unwrap_or_default();
        rows.push(format!(
            "{count} task receipt{} recorded{status}",
            if count == 1 { "" } else { "s" }
        ));
    }
    if !run.known_files.is_empty() {
        let names = run
            .known_files
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(format!(
            "Known files \u{b7} {}{}",
            names,
            if run.known_files.len() > 3 {
                " \u{b7} more"
            } else {
                ""
            }
        ));
    }
    if let Some(activity) = &run.reported_activity {
        rows.push(format!("Activity \u{b7} {activity}"));
    }
    if let Some(wait) = (!run.wait.is_empty()).then(|| plain(&run.wait, 64)) {
        rows.push(format!("Waiting \u{b7} {wait}"));
    }
    if let Some(attention) = &run.attention {
        rows.push(format!("Needs attention \u{b7} {}", plain(attention, 80)));
    }
    if let Some(health) = &run.adapter_health {
        rows.push(format!("Adapter health \u{b7} {health}"));
    }
    if let Some(plan) = &run.reported_plan {
        rows.push(format!("Reported plan \u{b7} {plan}"));
    }
    if let Some(usage) = &run.usage {
        rows.push(format!("Reported usage \u{b7} {usage}"));
    }
    if run.subagents.is_empty() {
        rows.push("No native subagents recorded".into());
    } else {
        rows.extend(
            run.subagents
                .iter()
                .map(|agent| format!("Native subagent \u{b7} {agent}")),
        );
    }
    for approval in &run.approvals {
        rows.push(format!(
            "Pending approval \u{b7} {} \u{b7} {} \u{b7} {} \u{b7} K to review",
            approval.title, approval.kind, approval.id
        ));
    }
    rows
}

/// The newest request and its answer that Core kept, when the words were kept. While older
/// events are not loaded yet the newest turn is not known, so the first one is told and named so.
fn story_blocks(run: &RunEvidence) -> Vec<StoryBlock> {
    let complete = !run.timeline_more && !run.timeline_gap;
    let pick = |turns: Vec<u64>| {
        if complete {
            turns.into_iter().max()
        } else {
            turns.into_iter().min()
        }
    };
    let Some(generation) = pick(run.prompt_excerpts.iter().map(|(g, _)| *g).collect()) else {
        return Vec::new();
    };
    let asked = run
        .prompt_excerpts
        .iter()
        .find(|(g, _)| *g == generation)
        .map(|(_, text)| text.as_str())
        .unwrap_or_default();
    let mut blocks = vec![StoryBlock {
        heading: if complete {
            "What it was asked"
        } else {
            "What it was first asked"
        },
        text: quoted(asked),
    }];
    // The answer of that exact turn: never the text of another one.
    let answered = run
        .reply_excerpts
        .iter()
        .find(|(g, _)| *g == generation)
        .map(|(_, text)| text.clone())
        .or_else(|| {
            (complete && reply_is_latest(run) && run.reply_generation == Some(generation))
                .then_some(run.reply_text.as_deref())
                .flatten()
                .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
                .map(str::to_owned)
        });
    if let Some(answer) = answered {
        blocks.push(StoryBlock {
            heading: "What it answered",
            text: quoted(&answer),
        });
    }
    blocks
}

fn quoted(text: &str) -> String {
    let text = super::right::story::cut_at_word(text, 400);
    format!("\u{201c}{text}\u{201d}")
}

fn buttons(run: &RunEvidence) -> Vec<NowButton> {
    let mut buttons = Vec::new();
    if run.worktrees_known && run.worktrees > 0 {
        buttons.push(NowButton {
            kind: NowButtonKind::Review,
            label: match run.files_touched {
                Some(1) => "Review 1 File".into(),
                Some(count) if count > 1 => format!("Review {count} Files"),
                _ => "Review Changes".into(),
            },
            primary: true,
            enabled: true,
        });
    }
    let live = run.disposition == "live" && !run.agent.is_empty();
    buttons.push(NowButton {
        kind: NowButtonKind::Ask,
        label: "Ask for a Change\u{2026}".into(),
        primary: buttons.is_empty() && live,
        enabled: live,
    });
    buttons
}

pub(in crate::app) fn now_summary(run: &RunEvidence, now_ms: u64) -> NowSummary {
    let story = story_blocks(run);
    let answered_shown = story
        .iter()
        .any(|block| block.heading == "What it answered");
    let mut rows = fact_rows(run, answered_shown);
    let nothing_note = rows.is_empty().then(|| nothing_note(run)).flatten();
    let story_note = (story.is_empty() && run.turns.is_some_and(|turns| turns > 0)).then(|| {
        "The words of its requests and answers were not saved. Saving run text is off by default."
            .to_owned()
    });
    rows.push(NowRow {
        kind: NowRowKind::Toggle,
        label: "Details".into(),
        value: DETAILS_HINT.into(),
        link: None,
    });
    if run.details_open {
        rows.extend(detail_lines(run, now_ms).into_iter().map(|line| NowRow {
            kind: NowRowKind::Detail,
            label: String::new(),
            value: line,
            link: None,
        }));
        let action = |action, label: &str, value: &str| NowRow {
            kind: NowRowKind::Action(action),
            label: label.into(),
            value: value.into(),
            link: None,
        };
        rows.push(action(
            RunAction::Export,
            "Export",
            "Copy this run as Markdown (E)",
        ));
        rows.push(action(
            RunAction::Pin,
            if run.pinned_known && run.pinned {
                "Unpin"
            } else {
                "Pin"
            },
            "Keep it when old runs are pruned (Space)",
        ));
        rows.push(action(
            RunAction::Prune,
            "Prune",
            "Remove its saved record, after a preview (Delete)",
        ));
        // Every recorded event as Core kept it: the timeline tells them in sentences.
        if !run.raw_events.is_empty() {
            rows.push(NowRow {
                kind: NowRowKind::Detail,
                label: String::new(),
                value: format!("Recorded events \u{b7} {}", run.raw_events.len()),
                link: None,
            });
            rows.extend(run.raw_events.iter().map(|line| NowRow {
                kind: NowRowKind::Detail,
                label: String::new(),
                value: line.clone(),
                link: None,
            }));
        }
    }
    NowSummary {
        name: match (&run.title, run.agent.is_empty()) {
            (Some(title), _) => plain(title, 48),
            (None, true) => "Run".into(),
            (None, false) => plain(&run.agent, 24),
        },
        pill: state_pill(run, now_ms),
        context: context_line(run, now_ms),
        needs: needs_you(run),
        nothing_note,
        rows,
        details_open: run.details_open,
        story,
        story_note,
        buttons: buttons(run),
    }
}

#[cfg(test)]
#[path = "run_now_tests.rs"]
mod tests;
