//! Layout actions: pane focus, zoom, title and attach actions.

use super::*;

impl Runtime {
    pub(super) fn pane_focus_arms(
        self: &Arc<Self>,
        method: &str,
        p: Value,
    ) -> Result<Flow, ErrorBody> {
        if method.starts_with("pane.objective.")
            && !crate::access::objective_allowed(method, p["pane"].as_str().unwrap_or_default())
        {
            return Err(err(
                "denied",
                "a private objective requires local access or an explicit grant for this pane and action",
            ));
        }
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
                if let Some(refusal) = self
                    .preview_pane_removal(&a.pane, false)?
                    .filter(|result| result.refused())
                {
                    return answer(json!({"placement": refusal}));
                }
                let (session, empty) = self.model.locked().close_pane(&a.pane).map_err(le)?;
                self.prune_session_meta(&session);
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
                let placement = self.preview_pane_placement(None, |model, _| {
                    model.split(&a.pane, a.dir, 0.5, &a.session).map_err(le)
                })?;
                if let Some(refusal) = placement.as_ref().filter(|result| result.refused()) {
                    return answer(json!({"placement": refusal}));
                }
                let sessions = self.sessions.locked();
                if !sessions.contains_key(&a.session) {
                    return Err(err("not_found", format!("no session {}", a.session)));
                }
                if self
                    .model
                    .locked()
                    .panes
                    .iter()
                    .any(|x| x.session == a.session)
                {
                    return Err(err("invalid_state", "that session already has a pane"));
                }
                let environment = self
                    .st
                    .meta
                    .locked()
                    .get(&a.session)
                    .and_then(|m| m.environment.clone());
                let saved_host = self.st.meta.locked().get(&a.session).and_then(|metadata| {
                    metadata
                        .pane_origin
                        .as_ref()
                        .map(|origin| crate::layout::SavedHost {
                            id: origin.id.clone(),
                            label: origin.label.clone(),
                            endpoint: metadata.host.clone().unwrap_or_default(),
                        })
                });
                let id = {
                    let mut model = self.model.locked();
                    let id = model.split(&a.pane, a.dir, 0.5, &a.session).map_err(le)?;
                    if let Some(record) = model.panes.iter_mut().find(|pane| pane.id == id) {
                        if let Some(saved_host) = saved_host {
                            record.saved_host = Some(saved_host);
                        }
                        // The label travels with the session into its new pane (CONN-004).
                        record.environment = environment;
                    }
                    id
                };
                drop(sessions);
                // The session is on screen again: forget any undo entry left by the close it was
                // detached/closed from, so the undo timer cannot kill the now-visible session.
                self.forget_undo_for_session(&a.session);
                placement_reply(json!({"pane":id}), placement)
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
            "pane.objective.get" => {
                #[derive(Deserialize)]
                struct A {
                    pane: String,
                }
                let a: A = params(p)?;
                let (pane_id, session, objective) = {
                    let model = self.model.locked();
                    let pane = model
                        .panes
                        .iter()
                        .find(|pane| pane.id == a.pane)
                        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                    (
                        pane.id.clone(),
                        pane.session.clone(),
                        pane.objective.clone(),
                    )
                };
                let historical = !self.sessions.locked().contains_key(&session)
                    || self
                        .st
                        .meta
                        .locked()
                        .get(&session)
                        .is_some_and(|meta| meta.origin == Some("restored"));
                if objective.is_none()
                    && let Some((task, label)) = self.pane_assignment(&pane_id, &session)
                {
                    return answer(
                        json!({"pane":pane_id,"objective":label,"source":"assignment",
                        "task":task,"historical":false}),
                    );
                }
                let objective = objective.map(|text| self.scrub_text(&text));
                return answer(json!({"pane": pane_id, "objective": objective,
                    "source": objective.as_ref().map(|_| "manual"), "historical": historical}));
            }
            "pane.objective.set" => {
                #[derive(Deserialize)]
                struct A {
                    pane: String,
                    objective: String,
                }
                let a: A = params(p)?;
                if a.objective.len() > crate::layout::MAX_OBJECTIVE {
                    return Err(err("invalid_params", "objective is too long"));
                }
                let objective = self.scrub_text(&a.objective);
                self.model
                    .locked()
                    .set_objective(&a.pane, Some(objective))
                    .map_err(le)?;
                Value::Null
            }
            "pane.objective.clear" => {
                #[derive(Deserialize)]
                struct A {
                    pane: String,
                }
                let a: A = params(p)?;
                self.model
                    .locked()
                    .set_objective(&a.pane, None)
                    .map_err(le)?;
                Value::Null
            }
            "pane.multifocus" => {
                let a: PaneSelection = params(p)?;
                if a.selected {
                    // CONN-004: the set of panes typing reaches would include a protected one.
                    let after = {
                        let model = self.model.locked();
                        let mut probe = model.clone();
                        drop(model);
                        probe.set_selected(&a.pane, true).map_err(le)?;
                        probe
                            .workspaces
                            .iter()
                            .flat_map(|w| &w.tabs)
                            .find(|t| {
                                let mut ids = Vec::new();
                                if let Some(r) = &t.root {
                                    r.panes(&mut ids);
                                }
                                ids.contains(&a.pane)
                            })
                            .map(|t| probe.tab_selected_panes(&t.id))
                            .unwrap_or_default()
                    };
                    if after.len() > 1 {
                        // An agent without a protected grant is refused outright.
                        let sessions: Vec<String> = after.iter().map(|(_, s)| s.clone()).collect();
                        self.refuse_protected_sessions(
                            &crate::access::current(),
                            "pane.multifocus",
                            &sessions,
                        )?;
                    }
                    let protected = self.protected_panes(&after);
                    if after.len() > 1 && !protected.is_empty() && !a.confirm {
                        return Ok(Flow::Settled(Self::protected_broadcast_question(
                            protected,
                            json!({"pane": a.pane, "selected": true}),
                        )));
                    }
                }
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
                    let pane = model
                        .panes
                        .iter()
                        .find(|pane| pane.id == a.pane)
                        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                    if a.expected_session
                        .as_deref()
                        .is_some_and(|expected| expected != pane.session)
                    {
                        return Err(err(
                            "conflict",
                            "the pane session changed; reopen the request",
                        ));
                    }
                    if crate::pane_spawn::origin().is_none() {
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
