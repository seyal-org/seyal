//! How Activity groups what it lists: work without an agent, then runs by the local day they
//! finished. Pure apart from reading the panel state; the drawing is in `activity_draw.rs`.
//!
//! A run is described only by what Core recorded: its kind, how many files its Git evidence
//! lists and when it ended. What Core did not say is left out of the line, not guessed.

use super::*;
use crate::app::panels::activity::{RunItem, RunState};
use local_time::local;

/// A group of the Activity list, in the order the list shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum ActGroup {
    /// Jobs and processes no agent owns.
    Background,
    /// Workflow runs, whatever state they are in.
    Workflows,
    /// Runs still live that the sidebar does not show (its agents are folded away or hidden).
    Live,
    Today,
    Yesterday,
    Earlier,
    /// Loading, failure and "more" rows of the run history.
    History,
}

impl ActGroup {
    pub(in crate::app) fn title(self) -> &'static str {
        match self {
            Self::Background => "Running without an agent",
            Self::Workflows => "Workflows",
            Self::Live => "Agents at work",
            Self::Today => "Finished today",
            Self::Yesterday => "Yesterday",
            Self::Earlier => "Earlier",
            Self::History => "Run history",
        }
    }

    /// Whether the caption carries a count (the history rows are not runs).
    pub(in crate::app) fn counted(self) -> bool {
        self != Self::History
    }
}

/// Where a run belongs at `now_ms`: a live run by itself, a finished one by the local day it
/// ended (the day it started when Core did not record the end).
pub(in crate::app) fn group_of(run: &RunItem, now_ms: u64) -> ActGroup {
    if run.disposition == "live" {
        return ActGroup::Live;
    }
    let ended = local(run.ended_ms.unwrap_or(run.started_ms)).day;
    match local(now_ms).day - ended {
        ..=0 => ActGroup::Today,
        1 => ActGroup::Yesterday,
        _ => ActGroup::Earlier,
    }
}

/// "under a minute", "41 min", "3 h" or "2 days": how long in plain words.
pub(in crate::app) fn duration_words(secs: u64) -> String {
    match secs {
        0..=59 => "under a minute".into(),
        60..=3_599 => format!("{} min", secs / 60),
        3_600..=86_399 => format!("{} h", secs / 3_600),
        _ => format!("{} days", secs / 86_400),
    }
}

/// The kind as a person reads it: its first letter capital. Kinds are data (a manifest can add
/// more), so no list of product names lives here.
pub(in crate::app) fn kind_words(kind: &str) -> String {
    let mut chars = plain(kind, 24).chars().collect::<Vec<_>>();
    if let Some(first) = chars.first_mut() {
        *first = first.to_uppercase().next().unwrap_or(*first);
    }
    chars.into_iter().collect()
}

/// `11 files`, `1 file` or `no files`; nothing when Core did not say.
pub(in crate::app) fn files_words(files: Option<u64>) -> Option<String> {
    files.map(|count| match count {
        0 => "no files".to_owned(),
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    })
}

/// The one word a run row shows, with its colour, or none when the group already says it.
/// A finished run that succeeded is not marked: its group is "Finished". A run that is still
/// open in a pane after it finished says `Done`, in the done colour, once.
pub(in crate::app) fn run_word(run: &RunItem) -> Option<(String, ChipTone)> {
    let live = run.disposition == "live";
    if live {
        // A run that says Done while a task of it failed says Failed; Working and Needs you stay.
        return match run_chip(run.state, run.needs_attention, true) {
            Some((word, _)) if run.task_failed && word == "Done" => {
                Some(("Failed".into(), ChipTone::Bad))
            }
            chip => chip,
        };
    }
    // A failed task of this run outranks a clean exit of its process.
    if run.task_failed {
        return Some(("Failed".into(), ChipTone::Bad));
    }
    match run.state {
        RunState::Completed => None,
        RunState::Failed => Some(("Failed".into(), ChipTone::Bad)),
        RunState::Cancelled => Some(("Cancelled".into(), ChipTone::Quiet)),
        _ => Some((
            super::super::activity::disposition_label(&run.disposition, run.state),
            ChipTone::Quiet,
        )),
    }
}

/// Under the list while the sidebar shows the agents at work.
const FOOTER_NOTE: &str =
    "Agents at work are in the list on the left. Click one to see its story here.";

impl PanelsState {
    /// The note under the Activity list, when the sidebar is where the working agents are.
    pub(crate) fn act_footer(&self) -> Option<&'static str> {
        self.sidebar_lists_agents().then_some(FOOTER_NOTE)
    }

    /// Whether the sidebar lists working agents, so Activity leaves them out.
    pub(crate) fn sidebar_lists_agents(&self) -> bool {
        self.sidebar_on
            && self.sidebar_fits.get()
            && !self.rail_shown()
            && (self.tabs_titlebar || !self.agents_collapsed)
    }

    /// The runs Activity lists, in group order (a stable sort keeps each group newest first).
    pub(super) fn grouped_runs(&self, now_ms: u64) -> Vec<(ActGroup, &RunItem)> {
        let listed = self.sidebar_lists_agents();
        let in_sidebar: std::collections::HashSet<_> = self
            .activity
            .agents
            .iter()
            .filter_map(|agent| agent.run_id.as_deref())
            .collect();
        let mut runs: Vec<_> = self
            .activity
            .runs
            .iter()
            .filter(|run| {
                !listed
                    || run.disposition != "live"
                    || !in_sidebar.contains(run.run_id.as_str())
                    || self
                        .run_evidence
                        .as_ref()
                        .is_some_and(|selected| selected.run_id == run.run_id)
            })
            .map(|run| (group_of(run, now_ms), run))
            .collect();
        runs.sort_by_key(|(group, _)| *group);
        runs
    }

    /// One line under a run's name: who gave it, what kind, how many files and when.
    fn run_sub(&self, group: ActGroup, run: &RunItem) -> String {
        // "Given" only when a task receipt says so; otherwise the parent only started it.
        let given_by = run
            .parent_run_id
            .as_ref()
            .and_then(|id| self.activity.runs.iter().find(|other| &other.run_id == id))
            .map(|parent| {
                format!(
                    "{} by {}",
                    if run.task_given { "given" } else { "started" },
                    parent.agent
                )
            });
        let when = match group {
            ActGroup::Today => Some(local(run.ended_ms.unwrap_or(run.started_ms)).clock()),
            ActGroup::Earlier => Some(local(run.ended_ms.unwrap_or(run.started_ms)).date()),
            _ => None,
        };
        [
            (!run.activity.is_empty() && group == ActGroup::Live).then(|| run.activity.clone()),
            (!run.kind.is_empty()).then(|| kind_words(&run.kind)),
            given_by,
            files_words(run.files),
            when,
            run.pinned.then(|| "Pinned".into()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }

    /// The rows of every run group and the words of the run history, in list order.
    pub(super) fn run_rows(&self, now_ms: u64) -> Vec<(ActGroup, ActRow)> {
        let mut rows: Vec<(ActGroup, ActRow)> = self
            .grouped_runs(now_ms)
            .into_iter()
            .map(|(group, run)| {
                let indent = "  ".repeat(run.depth);
                (
                    group,
                    ActRow {
                        key: None,
                        run_id: Some(run.run_id.clone()),
                        name: format!("{indent}{}", run.title.as_deref().unwrap_or(&run.agent)),
                        tile: Some("agent".into()),
                        chip: run_word(run),
                        age: None,
                        sub: self.run_sub(group, run),
                        place: None,
                    },
                )
            })
            .collect();
        if let Some(notice) = &self.activity.runs_notice {
            rows.push((
                ActGroup::History,
                ActRow {
                    key: None,
                    run_id: None,
                    name: "Run history unavailable".into(),
                    tile: Some("command".into()),
                    chip: None,
                    age: None,
                    sub: notice.clone(),
                    place: None,
                },
            ));
        }
        if self.activity.runs_loading || self.activity.runs_more {
            rows.push((
                ActGroup::History,
                ActRow {
                    key: Some("activity:more-runs".into()),
                    run_id: None,
                    name: if self.activity.runs_loading {
                        "Loading more runs…".into()
                    } else {
                        "More run history".into()
                    },
                    tile: Some("agent".into()),
                    chip: None,
                    age: None,
                    sub: if self.activity.runs_loading {
                        "Please wait".into()
                    } else {
                        "Load the next stable page".into()
                    },
                    place: None,
                },
            ));
        }
        rows
    }

    /// Every Activity row and its group at `now_ms`: jobs without an agent first.
    pub(crate) fn act_grouped_at(&self, now_ms: u64) -> Vec<(ActGroup, ActRow)> {
        let mut rows: Vec<(ActGroup, ActRow)> = act_background(self)
            .map(|row| (ActGroup::Background, row))
            .collect();
        rows.extend(
            self.workflow_rows
                .iter()
                .cloned()
                .map(|row| (ActGroup::Workflows, row)),
        );
        rows.extend(self.run_rows(now_ms));
        rows
    }
}

/// The captions with their counts, for rows already in group order.
pub(in crate::app) fn group_counts(
    groups: impl Iterator<Item = ActGroup>,
) -> Vec<(ActGroup, usize)> {
    let mut counts: Vec<(ActGroup, usize)> = Vec::new();
    for group in groups {
        match counts.last_mut() {
            Some((last, count)) if *last == group => *count += 1,
            _ => counts.push((group, 1)),
        }
    }
    counts
}

#[cfg(test)]
#[path = "activity_groups_tests.rs"]
mod tests;
