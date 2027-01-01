//! Start fresh shells for a layout in a new tab. Only the new sessions can be
//! cleaned up on failure. The source tab and its sessions are never edited.

use super::*;
use arrange::map_panes;

impl Runtime {
    pub(super) fn authorize_new_layout_tab(&self) -> Result<(), ErrorBody> {
        if !crate::access::acts_for_person(&crate::access::current()) {
            return Err(err(
                "denied",
                "Opening a layout in a new tab needs local control of the workspace",
            ));
        }
        Ok(())
    }

    pub(super) fn open_layout_as_tab(
        &self,
        lease: &Lease,
        arrangement: &Arrangement,
        saved: Option<&str>,
    ) -> CallResult {
        self.authorize_new_layout_tab()?;
        let root = arrangement
            .root
            .as_ref()
            .ok_or_else(|| err("layout_unavailable", "This layout has no panes"))?;
        let slots = pane_ids(Some(root));
        if self.occupied_session_count().saturating_add(slots.len()) > self.max_sessions() {
            return Err(err("busy", "There is no room for the new tab's shells"));
        }
        let (ws_cwd, env) = crate::layout_api::workspace_start(self, &lease.workspace);
        let cwd = lease
            .tab
            .focus
            .as_deref()
            .and_then(|pane| self.inherited_cwd(pane))
            .or(ws_cwd);
        let (tab, pane_ids) = {
            let agents = self.agents.locked();
            let mut model = self.model.locked();
            lease.check(&model, &agents)?;
            model.ensure_ids(slots.len() as u64 + 1).map_err(le)?;
            let (tab, first) = model.issue_tab_ids().map_err(le)?;
            let mut panes = vec![first];
            for _ in 1..slots.len() {
                panes.push(model.issue_pane_id().map_err(le)?);
            }
            (tab, panes)
        };
        let by_slot: HashMap<_, _> = slots.iter().map(String::as_str).zip(&pane_ids).collect();
        let arranged = Arrangement {
            root: Some(map_panes(root, &|pane| {
                by_slot.get(pane).map(|id| (*id).clone())
            })?),
            overflow: Vec::new(),
            column_width: arrangement.column_width,
        };
        let mut started = Vec::new();
        let publish = (|| -> Result<(), ErrorBody> {
            for pane in &pane_ids {
                started.push(self.new_session_in_pane(
                    &[],
                    None,
                    None,
                    cwd.as_deref(),
                    &env,
                    PaneRef::Held(pane),
                    None,
                    |_, _| Ok(()),
                )?);
            }
            // Lock the staged sessions through publication, just as pane.attach does.
            self.refuse_layout_if_handed_off()?;
            let agents = self.agents.locked();
            let sessions = self.sessions.locked();
            if started.iter().any(|id| !sessions.contains_key(id)) {
                return Err(err(
                    "conflict",
                    "A shell closed while the new layout was opening",
                ));
            }
            let mut model = self.model.locked();
            lease.check(&model, &agents)?;
            if let Some(name) = saved {
                lease.check_template(&model, name)?;
            }
            let mut next = model.clone();
            let pairs = pane_ids.iter().zip(&started);
            for (i, (pane, session)) in pairs.enumerate() {
                next.hold_pane(session, pane);
                if i == 0 {
                    next.create_tab_held(&lease.workspace, None, "Terminal", session, tab.clone())
                        .map_err(le)?;
                } else {
                    next.split(&pane_ids[(i - 1) / 2], Dir::Right, 0.5, session)
                        .map_err(le)?;
                }
            }
            arranged.install(tab_mut(&mut next, &tab)?);
            next.activate_tab(&tab).map_err(le)?;
            next.remember_active_tab();
            *model = next;
            Ok(())
        })();
        if let Err(error) = publish {
            for id in &started {
                self.end_session_inner(id, true);
            }
            return Err(error);
        }
        self.record_new_layout_tab(&tab);
        self.emit("layout.changed", json!({"action":ACTION}));
        Ok(json!({"tab":tab,"overflow_tabs":[]}))
    }
}
