//! Layout actions: pane focus, zoom, title and attach actions.

use super::*;

impl Runtime {
    pub(super) fn pane_focus_arms(
        self: &Arc<Self>,
        method: &str,
        p: Value,
    ) -> Result<Flow, ErrorBody> {
        let out = match method {
            "pane.cycle" => {
                let a: PaneDirection = params(p)?;
                let n = if a.direction == "previous" {
                    -1
                } else if a.direction == "next" {
                    1
                } else {
                    return Err(err("invalid_params", "direction must be next or previous"));
                };
                let id = self
                    .model
                    .locked()
                    .cycle_focus(&a.pane, n, a.wrap)
                    .map_err(le)?;
                json!({"pane":id})
            }
            "pane.focus_previous" => {
                #[derive(Deserialize)]
                struct A {
                    tab: String,
                }
                let a: A = params(p)?;
                json!({"pane":self.model.locked().focus_previous(&a.tab).map_err(le)?})
            }
            "pane.detach" => {
                let a: P = params(p)?;
                let (session, empty) = self.model.locked().close_pane(&a.pane).map_err(le)?;
                // The session stays alive and keeps its name; nothing is terminated.
                json!({"session":session,"tab_empty":empty})
            }
            "pane.attach" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    pane: String,
                    dir: Dir,
                }
                let a: A = params(p)?;
                let remote = self
                    .st
                    .meta
                    .locked()
                    .get(&a.session)
                    .is_some_and(|m| m.host.is_some() || m.endpoint_unknown);
                let _operation = remote.then(|| self.rx.begin_ssh_operation()).transpose()?;
                // Hold the session entry through the split so teardown cannot remove it
                // between validation and committing the pane.
                let sessions = self.sessions.locked();
                if !sessions.contains_key(&a.session) {
                    return Err(err("not_found", format!("no session {}", a.session)));
                }
                before_pane_attach_seam();
                let mut model = self.model.locked();
                if model.panes.iter().any(|x| x.session == a.session) {
                    return Err(err("invalid_state", "that session already has a pane"));
                }
                let id = model.split(&a.pane, a.dir, 0.5, &a.session).map_err(le)?;
                json!({"pane":id})
            }
            "pane.focus_directional" => {
                let a: PaneDirectionWrap = params(p)?;
                let id = self
                    .model
                    .locked()
                    .focus_directional(&a.pane, &a.direction, a.wrap)
                    .map_err(le)?;
                json!({"pane":id})
            }
            "pane.title" => {
                let a: PaneTitle = params(p)?;
                self.model
                    .locked()
                    .set_title(&a.pane, a.title)
                    .map_err(le)?;
                Value::Null
            }
            "pane.multifocus" => {
                let a: PaneSelection = params(p)?;
                self.model
                    .locked()
                    .set_selected(&a.pane, a.selected)
                    .map_err(le)?;
                Value::Null
            }
            "pane.focus" => {
                let a: P = params(p)?;
                let policy = self.setting_str("mux.zoom_focus");
                let zoomed = {
                    let mut model = self.model.locked();
                    if crate::pane_spawn::origin().is_none()
                        && let Some(pane) = model.panes.iter().find(|p| p.id == a.pane)
                    {
                        self.check_owned_pane(pane)?;
                    }
                    model.focus_with_zoom_policy(&a.pane, &policy).map_err(le)?
                };
                json!({"zoomed": zoomed})
            }
            "pane.zoom" => {
                let a: Flag = params(p)?;
                let by = crate::runtime::state::current_ctx()
                    .and_then(|c| c["client"].as_str().map(String::from));
                self.model.locked().zoom_by(&a.pane, a.on, by).map_err(le)?;
                Value::Null
            }
            other => return Err(err("unknown_method", format!("no action {other}"))),
        };
        Ok(Flow::Settled(out))
    }
}

fn before_pane_attach_seam() {
    #[cfg(test)]
    crate::runtime::f19_state_tests::before_pane_attach();
}
