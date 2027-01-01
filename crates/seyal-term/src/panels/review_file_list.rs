//! The wide Review list can show the same file under more than one agent. File
//! selection and review actions still use the original file index and exact path.

use std::collections::{BTreeMap, BTreeSet};

use super::{FileItem, PanelsState, first_row};

pub(super) const UNKNOWN_CONTRIBUTOR: &str = "You, or not known";

pub(in crate::app) enum ListRow {
    Heading(String),
    File(usize),
}

pub(in crate::app) fn list_rows(state: &PanelsState, files: &[FileItem]) -> Vec<ListRow> {
    let mut by_agent = BTreeMap::<&str, Vec<usize>>::new();
    let mut unknown = Vec::new();
    for (index, file) in files.iter().enumerate() {
        if let Some(evidence) = state.changes.attribution.get(&file.path) {
            for agent in &evidence.contributors {
                let group = by_agent.entry(&agent.agent).or_default();
                if group.last().copied() != Some(index) {
                    group.push(index);
                }
            }
        } else {
            unknown.push(index);
        }
    }
    if by_agent.len() < 2 {
        return (0..files.len()).map(ListRow::File).collect();
    }
    // Use the same lineage and urgency order drawn in the Agents sidebar. Retained
    // agents absent from the sidebar follow, in stable name order.
    let sidebar: Vec<_> = state
        .activity
        .tree
        .iter()
        .filter_map(|index| state.activity.agents.get(*index))
        .filter_map(|agent| {
            let name = agent.name.as_str();
            by_agent.remove(name).map(|files| (name, files))
        })
        .collect();
    let mut rows = Vec::new();
    for (agent, group) in sidebar.into_iter().chain(by_agent) {
        rows.push(ListRow::Heading(agent.to_owned()));
        rows.extend(group.into_iter().map(ListRow::File));
    }
    if !unknown.is_empty() {
        rows.push(ListRow::Heading(UNKNOWN_CONTRIBUTOR.into()));
        rows.extend(unknown.into_iter().map(ListRow::File));
    }
    rows
}

pub(in crate::app) fn file_step_order(state: &PanelsState, files: &[FileItem]) -> Vec<usize> {
    let mut seen = BTreeSet::new();
    list_rows(state, files)
        .into_iter()
        .filter_map(|row| match row {
            ListRow::File(index) if seen.insert(index) => Some(index),
            _ => None,
        })
        .collect()
}

pub(in crate::app) fn file_list_row(
    state: &PanelsState,
    files: &[FileItem],
    index: usize,
    visible: usize,
) -> Option<usize> {
    if visible == 0 {
        return None;
    }
    let rows = list_rows(state, files);
    let matches = |row: &ListRow| matches!(row, ListRow::File(file) if *file == index);
    let first = first_row(state.review.view.file_first, rows.len(), visible);
    rows.iter()
        .skip(first)
        .take(visible)
        .position(matches)
        .map(|at| at + first)
        .or_else(|| rows.iter().position(matches))
}

/// Contributor for a narrow header, where the group name is off screen.
pub(super) fn file_contributor<'a>(state: &'a PanelsState, path: &str) -> Option<&'a str> {
    match state.changes.attribution.get(path) {
        Some(evidence) => evidence.only_contributor().map(|only| only.agent.as_str()),
        None => Some(UNKNOWN_CONTRIBUTOR),
    }
}
