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
