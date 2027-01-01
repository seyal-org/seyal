//! Typed moves and their immediate inverse. Live sessions stay in the session registry.

use super::*;
use crate::layout::Workspace;
use std::collections::BTreeSet;

const MAX_PREVIOUS_RECTS: usize = 256;
// Leave room for the protocol envelope and the wrapper when a move runs through approval.run.
const MAX_MOVE_RESULT_BYTES: usize = 48 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: Option<Source>,
    destination: Option<Destination>,
    restore: Option<u64>,
    focus: Option<bool>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Pane { pane: String },
    Tab { tab: String },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Destination {
    NewTab {
        workspace: String,
        index: usize,
        name: Option<String>,
    },
    Beside {
        pane: String,
        edge: Edge,
    },
    Tab {
        tab: String,
    },
    NewWorkspace {
        name: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    fn name(&self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

#[derive(serde::Serialize)]
struct Previous<'a> {
    workspace: &'a str,
    workspace_index: usize,
    tab: &'a str,
    tab_index: usize,
    rects: Vec<PreviousRect>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    rects_truncated: bool,
}

#[derive(serde::Serialize)]
struct PreviousRect {
    pane: String,
    rect: [f32; 4],
}

pub(in crate::runtime) struct MoveUndo {
    revision: u64,
    caller: crate::access::Caller,
    workspaces: Vec<Workspace>,
    active_workspace: usize,
    selection: BTreeSet<String>,
    tab_history: (Vec<String>, usize),
    expected: Vec<Workspace>,
}

impl Runtime {
    pub(super) fn move_layout(&self, value: Value) -> Result<Flow, ErrorBody> {
        let request: Request = params(value)?;
        let original = self.model.locked().clone();
        let mut candidate = original.clone();
        let caller = crate::access::current();
        let mut undo = self
            .layout_move_undo
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (result, inverse) = match (request.source, request.destination, request.restore) {
            (Some(source), Some(destination), None) => {
                let from = source.tab(&original)?;
                let previous = previous_place(&original, &from, &source)?;
                let moved_pane = match &source {
                    Source::Pane { pane } => Some(pane.clone()),
                    Source::Tab { .. } => None,
                };
                let tab = source.move_to(&mut candidate, &from, destination)?;
                if request
                    .focus
                    .unwrap_or_else(|| crate::access::acts_for_person(&caller))
                {
                    candidate.activate_tab(&tab).map_err(le)?;
                    if request.focus == Some(true)
                        && let Some(pane) = moved_pane
                    {
                        candidate.focus(&pane).map_err(le)?;
                    }
                } else {
                    candidate.retain_move_view(&original, &tab);
                }
                candidate.remember_active_tab();
                let workspace = candidate
                    .workspaces
                    .iter()
                    .find(|w| w.tabs.iter().any(|t| t.id == tab))
                    .map(|w| w.id.as_str())
                    .ok_or_else(|| err("internal", "move destination disappeared"))?;
                let revision = self.layout_revision().saturating_add(1);
                let inverse = MoveUndo {
                    revision,
                    caller,
                    workspaces: original.workspaces.clone(),
                    active_workspace: original.active_workspace,
                    selection: original
                        .panes
                        .iter()
                        .filter(|p| p.selected)
                        .map(|p| p.id.clone())
                        .collect(),
                    tab_history: original.tab_history_snapshot(),
                    expected: candidate.workspaces.clone(),
                };
                (
                    json!({"workspace":workspace,"tab":tab,"previous":previous,"undo":revision}),
                    Some(inverse),
                )
            }
            (None, None, Some(revision)) if request.focus.is_none() => {
                let inverse = undo
                    .as_ref()
                    .filter(|record| {
                        record.revision == revision
                            && revision == self.layout_revision()
                            && record.caller == caller
                            && record.expected == original.workspaces
                    })
                    .ok_or_else(|| {
                        err(
                            "conflict",
                            "the move receipt is stale or belongs to another caller",
                        )
                    })?;
                candidate.workspaces.clone_from(&inverse.workspaces);
                candidate.active_workspace = inverse.active_workspace;
                for pane in &mut candidate.panes {
                    pane.selected = inverse.selection.contains(&pane.id);
                }
                candidate.restore_tab_history(&inverse.tab_history);
                (json!({"restored":true}), None)
            }
            _ => {
                return Err(err(
                    "invalid_params",
                    "give source and destination, or restore",
                ));
            }
        };
        let mut result = result;
        // A same-caller receipt at the exact revision restores an already admitted layout.
        if let Some(tab) = result["tab"].as_str()
            && let Some(placement) =
                self.placement_guard(&original, &candidate, Some(PlacementTarget::Tab(tab)))
        {
            if placement.refused() {
                return answer(json!({"placement":placement}));
            }
            result["placement"] = json!(placement);
        }
        if serde_json::to_vec(&result)
            .map_err(|e| err("internal", format!("could not encode layout move: {e}")))?
            .len()
            > MAX_MOVE_RESULT_BYTES
        {
            return Err(err("too_large", "the layout move result exceeds 48 KiB"));
        }
        self.publish_layout_candidate(&original, candidate)?;
        *undo = inverse;
        Ok(Flow::Settled(result))
    }
}

impl Source {
    fn tab(&self, model: &Model) -> Result<String, ErrorBody> {
        match self {
            Self::Tab { tab } => Ok(model.tab_ref(tab).map_err(le)?.id.clone()),
            Self::Pane { pane } => pane_tab(model, pane),
        }
    }

    fn move_to(
        self,
        model: &mut Model,
        from: &str,
        dest: Destination,
    ) -> Result<String, ErrorBody> {
        let tab = match dest {
            Destination::Beside { pane, edge } => {
                let tab = pane_tab(model, &pane)?;
                let source = match &self {
                    Self::Pane { pane } => Some(pane.as_str()),
                    Self::Tab { .. } => None,
                };
                model.prepare_edge_move(&tab, &pane, source).map_err(le)?;
                match &self {
                    Self::Pane { pane: moved } => {
                        if moved == &pane {
                            return Err(err("invalid_params", "a pane cannot move beside itself"));
                        }
                        model
                            .move_pane_beside(moved, &pane, edge.name())
                            .map_err(le)?;
                    }
                    Self::Tab { .. } => model
                        .merge_tab(from, &tab, Some((&pane, edge.name())))
                        .map_err(le)?,
                }
                tab
            }
            Destination::Tab { tab } => {
                match &self {
                    Self::Pane { pane } => model.move_pane(pane, &tab).map_err(le)?,
                    Self::Tab { .. } => model.merge_tab(from, &tab, None).map_err(le)?,
                }
                model.unzoom_move_target(&tab).map_err(le)?;
                tab
            }
            Destination::NewTab {
                workspace,
                index,
                name,
            } => {
                let tab = self.move_to_workspace(model, from, &workspace, name.as_deref())?;
                self.close_empty_source(model, from, &tab)?;
                model.reorder_tab(&tab, index).map_err(le)?;
                tab
            }
            Destination::NewWorkspace { name } => {
                crate::layout::check_name(&name).map_err(le)?;
                let selected = model.panes.iter().map(|p| p.selected).collect::<Vec<_>>();
                let workspace = model.create_workspace(&name).map_err(le)?;
                for (pane, was_selected) in model.panes.iter_mut().zip(selected) {
                    pane.selected = was_selected;
                }
                model.assign_free_slot(&workspace).map_err(le)?;
                self.move_to_workspace(model, from, &workspace, None)?
            }
        };
        self.close_empty_source(model, from, &tab)?;
        model.heal_floats();
        Ok(tab)
    }

    fn move_to_workspace(
        &self,
        model: &mut Model,
        from: &str,
        workspace: &str,
        name: Option<&str>,
    ) -> Result<String, ErrorBody> {
        match self {
            Self::Pane { pane } => {
                let tab = model.empty_move_tab(workspace, name).map_err(le)?;
                model.move_pane(pane, &tab).map_err(le)?;
                Ok(tab)
            }
            Self::Tab { .. } => {
                model.move_tab(from, workspace).map_err(le)?;
                if let Some(name) = name {
                    model.rename_tab(from, name).map_err(le)?;
                }
                Ok(from.into())
            }
        }
    }

    fn close_empty_source(&self, model: &mut Model, from: &str, to: &str) -> Result<(), ErrorBody> {
        if matches!(self, Self::Pane { .. })
            && from != to
            && model.tab_ref(from).is_ok_and(|t| t.root.is_none())
        {
            model.close_tab(from).map_err(le)?;
        }
        Ok(())
    }
}

fn pane_tab(model: &Model, pane: &str) -> Result<String, ErrorBody> {
    model
        .tab_id_of_pane(pane)
        .ok_or_else(|| err("not_found", format!("no pane {pane}")))
}

fn previous_place<'a>(
    model: &'a Model,
    tab: &str,
    source: &Source,
) -> Result<Previous<'a>, ErrorBody> {
    let (workspace_index, workspace, tab_index, tab) = model
        .workspaces
        .iter()
        .enumerate()
        .find_map(|(wi, w)| {
            w.tabs
                .iter()
                .enumerate()
                .find(|(_, t)| t.id == tab)
                .map(|(ti, t)| (wi, w, ti, t))
        })
        .ok_or_else(|| err("not_found", format!("no tab {tab}")))?;
    let mut unzoomed = model.clone();
    unzoomed.workspaces[workspace_index].tabs[tab_index].zoomed = None;
    let mut rects: Vec<_> = unzoomed
        .tab_rects(&tab.id)
        .map_err(le)?
        .into_iter()
        .filter(|(id, _)| match source {
            Source::Pane { pane } => id == pane,
            Source::Tab { .. } => true,
        })
        .take(MAX_PREVIOUS_RECTS + 1)
        .map(|(pane, rect)| PreviousRect { pane, rect })
        .collect();
    let rects_truncated = rects.len() > MAX_PREVIOUS_RECTS;
    rects.truncate(MAX_PREVIOUS_RECTS);
    Ok(Previous {
        workspace: &workspace.id,
        workspace_index,
        tab: &tab.id,
        tab_index,
        rects,
        rects_truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_tab_move_bounds_the_reply_and_restores_all_panes() {
        let rt = Runtime::new();
        let (workspace, tab, original) = {
            let mut model = rt.model.locked();
            let workspace = model.create_workspace("original").unwrap();
            let (tab, pane) = model
                .create_tab_with_default(&workspace, None, "shell", "s0")
                .unwrap();
            let mut panes = vec![pane];
            for n in 0..MAX_PREVIOUS_RECTS {
                panes.push(
                    model
                        .split(
                            &panes[n / 2],
                            crate::layout::Dir::Right,
                            0.5,
                            &format!("s{}", n + 1),
                        )
                        .unwrap(),
                );
            }
            (workspace, tab, model.workspaces.clone())
        };
        let moved = rt
            .call(
                "layout.move",
                json!({"source":{"kind":"tab","tab":tab},
            "destination":{"kind":"new_workspace","name":"elsewhere"}}),
            )
            .unwrap();
        assert_ne!(moved["workspace"], workspace);
        assert_eq!(
            moved["previous"]["rects"].as_array().unwrap().len(),
            MAX_PREVIOUS_RECTS
        );
        assert_eq!(moved["previous"]["rects_truncated"], true);
        let response = crate::proto::Response::success(u64::MAX, moved.clone());
        assert!(
            serde_json::to_vec(&response).unwrap().len()
                < seyal_protocol::limits::CONTROL_FRAME_BYTES
        );

        let restored = rt
            .call("layout.move", json!({"restore":moved["undo"]}))
            .unwrap();
        assert_eq!(restored["restored"], true);
        assert_eq!(rt.model.locked().workspaces, original);
    }
}
