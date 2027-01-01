//! The model edit for a pack-placed session.

use super::*;

pub(super) fn commit_pane_placement(
    model: &mut crate::layout::Model,
    session: &str,
    placement: &PanePlacement,
    held: &HeldIds,
    saved_host: Option<crate::layout::SavedHost>,
    environment: Option<String>,
) -> Result<PlacedSession, ErrorBody> {
    let (pane, tab) = match placement {
        PanePlacement::Split { anchor, dir } => {
            let tab = model
                .workspaces
                .iter()
                .flat_map(|workspace| &workspace.tabs)
                .find(|tab| {
                    tab.root.as_ref().is_some_and(|root| {
                        let mut panes = Vec::new();
                        root.panes(&mut panes);
                        panes.iter().any(|id| id == anchor)
                    })
                })
                .map(|tab| tab.id.clone())
                .ok_or_else(|| err("not_found", format!("no pane {anchor}")))?;
            // The pane id taken before ssh started (released with the session on failure).
            model.hold_pane(session, &held.pane);
            let pane = model
                .split(anchor, *dir, 0.5, session)
                .map_err(crate::runtime::layout_call::le)?;
            (pane, tab)
        }
        PanePlacement::NewTab { anchor } => {
            let workspace = model
                .workspace_of_pane(anchor)
                .ok_or_else(|| err("not_found", format!("no pane {anchor}")))?;
            let tab = held
                .tab
                .clone()
                .ok_or_else(|| err("internal", "new-tab placement without a tab id"))?;
            model.hold_pane(session, &held.pane);
            let (tab, pane) = model
                .create_tab_held(&workspace, None, "ssh", session, tab)
                .map_err(crate::runtime::layout_call::le)?;
            (pane, tab)
        }
    };
    let record = model
        .panes
        .iter_mut()
        .find(|entry| entry.id == pane)
        .ok_or_else(|| err("internal", "new saved-host pane was not recorded"))?;
    record.saved_host = saved_host;
    record.environment = environment;
    Ok(PlacedSession { pane, tab })
}

pub(crate) enum PlacementAttempt {
    Placed(
        PlacedSession,
        Option<crate::agents::lifecycle::PlacementResult>,
    ),
    Refused(crate::agents::lifecycle::PlacementResult),
}

impl Runtime {
    #[allow(
        clippy::too_many_arguments,
        reason = "placement launch carries its child and layout transaction"
    )]
    pub(crate) fn spawn_placed_session(
        &self,
        id: &str,
        argv: &[String],
        placement: PanePlacement,
        metadata: crate::runtime::state::SessMeta,
    ) -> Result<PlacedSession, ErrorBody> {
        self.spawn_checked_placed_session(id, argv, placement, metadata, None)
    }

    pub(super) fn spawn_checked_placed_session(
        &self,
        id: &str,
        argv: &[String],
        placement: PanePlacement,
        metadata: crate::runtime::state::SessMeta,
        fit: Option<((u16, u16), u64)>,
    ) -> Result<PlacedSession, ErrorBody> {
        // The layout ids first: a launch refused for them never starts ssh.
        let held = {
            let mut model = self.model.locked();
            match &placement {
                PanePlacement::Split { .. } => model.issue_pane_id().map(|pane| HeldIds {
                    pane,
                    tab: None,
                    revision: fit.map(|(_, revision)| revision),
                }),
                PanePlacement::NewTab { .. } => model.issue_tab_ids().map(|(tab, pane)| HeldIds {
                    pane,
                    tab: Some(tab),
                    revision: fit.map(|(_, revision)| revision),
                }),
            }
            .map_err(crate::layout::LayoutError::into_error)?
        };
        self.spawn_session_transaction(
            id,
            argv,
            fit.map(|(grid, _)| grid.0),
            fit.map(|(grid, _)| grid.1),
            None,
            &[],
            PaneRef::Uncredentialed,
            metadata,
            None,
            Some((placement, held)),
            None,
            Publish::Created(None),
        )?
        .ok_or_else(|| err("internal", "saved-host placement was not committed"))
    }

    pub(crate) fn attempt_placed_session(
        &self,
        id: &str,
        argv: &[String],
        placement: PanePlacement,
        metadata: crate::runtime::state::SessMeta,
    ) -> Result<PlacementAttempt, ErrorBody> {
        let revision = self.layout_revision();
        let outcome = self.preview_pane_placement(|model, session| {
            let held = match &placement {
                PanePlacement::Split { .. } => HeldIds {
                    pane: model
                        .issue_pane_id()
                        .map_err(crate::runtime::layout_call::le)?,
                    tab: None,
                    revision: None,
                },
                PanePlacement::NewTab { .. } => {
                    let (tab, pane) = model
                        .issue_tab_ids()
                        .map_err(crate::runtime::layout_call::le)?;
                    HeldIds {
                        pane,
                        tab: Some(tab),
                        revision: None,
                    }
                }
            };
            commit_pane_placement(model, session, &placement, &held, None, None)
                .map(|entry| entry.pane)
        })?;
        let Some(mut outcome) = outcome else {
            let placed = self.spawn_placed_session(id, argv, placement, metadata)?;
            return Ok(PlacementAttempt::Placed(placed, None));
        };
        if outcome.refused() {
            return Ok(PlacementAttempt::Refused(outcome));
        }
        let placed = self.spawn_checked_placed_session(
            id,
            argv,
            placement,
            metadata,
            outcome.size().map(|size| (size, revision)),
        )?;
        outcome.set_pane(&placed.pane);
        Ok(PlacementAttempt::Placed(placed, Some(outcome)))
    }
}
