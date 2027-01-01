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
                .tab_id_of_pane(anchor)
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

#[derive(PartialEq, Eq)]
struct PlacementAnchor {
    session: String,
    workspace: String,
    tab: Option<String>,
}

impl PlacementAnchor {
    fn capture(model: &crate::layout::Model, target: &PanePlacement) -> Option<Self> {
        let anchor = match target {
            PanePlacement::Split { anchor, .. } | PanePlacement::NewTab { anchor } => anchor,
        };
        let pane = model.panes.iter().find(|pane| &pane.id == anchor)?;
        Some(Self {
            session: pane.session.clone(),
            workspace: model.workspace_of_pane(anchor)?,
            tab: match target {
                PanePlacement::Split { .. } => Some(model.tab_id_of_pane(anchor)?),
                PanePlacement::NewTab { .. } => None,
            },
        })
    }
}

pub(super) struct ReservedPlacement {
    pub(super) target: PanePlacement,
    pub(super) held: HeldIds,
    anchor: PlacementAnchor,
    grid: Option<(u16, u16)>,
}

impl ReservedPlacement {
    /// The layout gate is held. Unrelated edits can proceed during startup, so check the
    /// destination and its actual fit instead of comparing the global layout revision.
    pub(super) fn revalidate(&self, runtime: &Runtime) -> Result<(), ErrorBody> {
        if PlacementAnchor::capture(&runtime.model.locked(), &self.target).as_ref()
            != Some(&self.anchor)
        {
            return Err(err(
                "conflict",
                "the target pane closed or moved during startup; the started session was stopped",
            ));
        }
        let fit = runtime.preview_pane_placement(|model, session| {
            commit_pane_placement(model, session, &self.target, &self.held, None, None)
                .map(|entry| entry.pane)
        });
        match fit {
            Ok(fit)
                if fit.as_ref().is_none_or(|fit| !fit.refused())
                    && fit.as_ref().and_then(|fit| fit.size()) == self.grid =>
            {
                Ok(())
            }
            _ => Err(err(
                "conflict",
                "the target layout changed during startup; the started session was stopped",
            )),
        }
    }
}

impl Runtime {
    #[cfg(test)]
    pub(crate) fn spawn_placed_session(
        &self,
        id: &str,
        argv: &[String],
        placement: PanePlacement,
        metadata: crate::runtime::state::SessMeta,
    ) -> Result<PlacedSession, ErrorBody> {
        match self.attempt_placed_session(id, argv, placement, metadata)? {
            PlacementAttempt::Placed(placed, _) => Ok(placed),
            PlacementAttempt::Refused(_) => panic!("test fixture has insufficient pane space"),
        }
    }

    pub(crate) fn attempt_placed_session(
        &self,
        id: &str,
        argv: &[String],
        placement: PanePlacement,
        metadata: crate::runtime::state::SessMeta,
    ) -> Result<PlacementAttempt, ErrorBody> {
        let _late_dispatch = self.defer_dispatch();
        let layout_gate = self.st.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.refuse_layout_if_handed_off()?;
        let outcome = self.preview_pane_placement(|model, session| {
            let held = HeldIds::issue(model, &placement)?;
            commit_pane_placement(model, session, &placement, &held, None, None)
                .map(|entry| entry.pane)
        })?;
        let mut outcome = match outcome {
            Some(fit) if fit.refused() => return Ok(PlacementAttempt::Refused(fit)),
            fit => fit,
        };
        let grid = outcome.as_ref().and_then(|fit| fit.size());
        let reserved = {
            let mut model = self.model.locked();
            let held = HeldIds::issue(&mut model, &placement)?;
            commit_pane_placement(&mut model.clone(), id, &placement, &held, None, None)?;
            let anchor = PlacementAnchor::capture(&model, &placement)
                .ok_or_else(|| err("internal", "saved-host placement anchor is missing"))?;
            ReservedPlacement {
                target: placement,
                held,
                anchor,
                grid,
            }
        };
        drop(layout_gate);
        let placed = self
            .spawn_session_transaction(
                id,
                argv,
                grid.map(|grid| grid.0),
                grid.map(|grid| grid.1),
                None,
                &[],
                PaneRef::Uncredentialed,
                metadata,
                None,
                Some(reserved),
                None,
                Publish::Created(None),
            )?
            .ok_or_else(|| err("internal", "saved-host placement was not committed"))?;
        if let Some(fit) = outcome.as_mut() {
            fit.set_pane(&placed.pane);
        }
        Ok(PlacementAttempt::Placed(placed, outcome))
    }
}

impl HeldIds {
    fn issue(
        model: &mut crate::layout::Model,
        placement: &PanePlacement,
    ) -> Result<Self, ErrorBody> {
        match placement {
            PanePlacement::Split { .. } => {
                model.issue_pane_id().map(|pane| Self { pane, tab: None })
            }
            PanePlacement::NewTab { .. } => model.issue_tab_ids().map(|(tab, pane)| Self {
                pane,
                tab: Some(tab),
            }),
        }
        .map_err(crate::runtime::layout_call::le)
    }
}
