//! Layout actions: workspace and tab actions.

use super::*;
use crate::sync::LockExt;

impl Runtime {
    pub(super) fn ws_tab_arms(self: &Arc<Self>, method: &str, p: Value) -> Result<Flow, ErrorBody> {
        let out = match method {
            "tab.select" => {
                #[derive(Deserialize)]
                struct A {
                    index: Option<usize>,
                    #[serde(default)]
                    last: bool,
                }
                let a: A = params(p)?;
                json!({"tab":self.model.locked().select_tab(a.index, a.last).map_err(le)?})
            }
            "tab.history" => {
                let a: Direction = params(p)?;
                let n = match a.direction.as_str() {
                    "back" => -1,
                    "forward" => 1,
                    _ => {
                        return Err(err("invalid_params", "direction must be back or forward"));
                    }
                };
                json!({"tab":self.model.locked().tab_history_step(n).map_err(le)?})
            }
            "tab.rename" => {
                let a: TabName = params(p)?;
                self.model
                    .locked()
                    .rename_tab(&a.tab, &a.name)
                    .map_err(le)?;
                Value::Null
            }
            "tab.navigate" => {
                let a: Direction = params(p)?;
                let n = if a.direction == "previous" {
                    -1
                } else if a.direction == "next" {
                    1
                } else {
                    return Err(err("invalid_params", "direction must be next or previous"));
                };
                json!({"tab":self.model.locked().navigate_tab(n).map_err(le)?})
            }
            "tab.reorder" => {
                let inputs = self.geometry_inputs(method, &p);
                self.geometry_edit(&mut self.model.locked(), method, p, inputs)?
            }
            "workspace.collapse" => {
                let a: WsCollapse = params(p)?;
                let mut model = self.model.locked();
                if let Some(tab) = a.tab {
                    model.collapse_tab(&a.workspace, &tab, a.collapsed)
                } else {
                    model.toggle_workspace(&a.workspace, a.collapsed)
                }
                .map_err(le)?;
                Value::Null
            }
            "workspace.slot" => {
                let a: WsSlot = params(p)?;
                self.model
                    .locked()
                    .set_slot(a.slot, &a.workspace)
                    .map_err(le)?;
                Value::Null
            }
            "workspace.activate_slot" => {
                let a: Slot = params(p)?;
                if !a.create {
                    json!({"workspace":self.model.locked().activate_slot(a.slot).map_err(le)?})
                } else {
                    let placement = self.preview_pane_placement(|model, session| {
                        let (id, _) = model.slot_workspace_or_create(a.slot).map_err(le)?;
                        if model.ws_mut(&id).map_err(le)?.tabs.is_empty() {
                            model
                                .create_tab_with_default(&id, None, "shell", session)
                                .map(|(_, pane)| pane)
                                .map_err(le)
                        } else {
                            Ok(String::new())
                        }
                    })?;
                    if let Some(refusal) = placement.as_ref().filter(|result| result.refused()) {
                        return answer(json!({"placement": refusal}));
                    }
                    let grid = placement.as_ref().and_then(|result| result.size());
                    // One caller at a time: two clients switching to an empty slot get one shell.
                    static FIRST_SHELL: Mutex<()> = Mutex::new(());
                    let _one = FIRST_SHELL.locked();
                    // Every id this issues (workspace, tab, pane) is taken under one model lock
                    // before the shell starts: a refusal changes nothing and starts nothing.
                    let (id, made, held) = {
                        let mut model = self.model.locked();
                        let need = match model
                            .workspaces
                            .iter()
                            .find(|w| w.quick_slot == Some(a.slot))
                        {
                            None => 3,
                            Some(w) if w.tabs.is_empty() => 2,
                            Some(_) => 0,
                        };
                        model.ensure_ids(need).map_err(le)?;
                        let (id, made) = model.slot_workspace_or_create(a.slot).map_err(le)?;
                        let empty = model
                            .workspaces
                            .iter()
                            .find(|w| w.id == id)
                            .is_some_and(|w| w.tabs.is_empty());
                        let held = if empty {
                            Some(model.issue_tab_ids().map_err(le)?)
                        } else {
                            None
                        };
                        (id, made, held)
                    };
                    let mut shell = Value::Null;
                    if let Some((tab, pane)) = held {
                        let mut made_tab = None;
                        let sid = self.new_session_in_pane(
                            &[],
                            grid.map(|g| g.0),
                            grid.map(|g| g.1),
                            None,
                            &[],
                            PaneRef::Held(&pane),
                            None,
                            |model, sid| {
                                made_tab = Some(
                                    model
                                        .create_tab_held(&id, None, "shell", sid, tab)
                                        .map_err(le)?,
                                );
                                Ok(())
                            },
                        )?;
                        if let Some((t, p)) = made_tab {
                            shell = json!({"tab": t, "pane": p, "session": sid});
                        }
                    }
                    shell = placement_reply(shell, placement);
                    json!({"workspace":id,"created_workspace":made,"shell":shell})
                }
            }
            "workspace.create" => {
                let a: NewWs = params(p)?;
                if a.suppress_initial_notice.as_deref().is_some_and(|notice| {
                    !crate::running::valid_notice(notice) || notice == "service-interruption"
                }) {
                    return Err(err("invalid_params", "expected a persistent notice name"));
                }
                if let Some(c) = &a.cwd
                    && !(Path::new(c).is_absolute() && Path::new(c).is_dir())
                {
                    return Err(err(
                        "invalid_params",
                        "cwd must be an existing absolute directory",
                    ));
                }
                let extra = self.refused_env_extra();
                if let Some(env) = &a.env
                    && (env.len() > 32
                        || env.iter().any(|(k, v)| {
                            !crate::layout_api::workspace_env_name_ok(k, &extra)
                                || v.len() > 4096
                                || v.contains('\0')
                        }))
                {
                    return Err(err(
                        "invalid_params",
                        "env: at most 32 variables with safe names (not PATH, HOME, SHELL, TERM, shell or runtime start-up, loader or SEYAL_ variables, nor a name in env.refused_names) and values of at most 4096 bytes",
                    ));
                }
                let requested = a.name.as_deref().filter(|n| !n.is_empty());
                if let Some(name) = requested {
                    crate::layout::check_name(name).map_err(le)?;
                }
                let adjectives = self.setting_str("workspace.name_adjectives");
                let nouns = self.setting_str("workspace.name_nouns");
                let mut model = self.model.locked();
                // A new workspace does not take the person's focus unless asked, or it is the first.
                let was = model.active_workspace;
                let first = model.workspaces.is_empty();
                let initial = first && model.id_mark() == 0;
                let names: std::collections::HashSet<_> =
                    model.workspaces.iter().map(|w| w.name.as_str()).collect();
                let name = match requested {
                    None => crate::workspace_names::generate(
                        &adjectives,
                        &nouns,
                        &names,
                        crate::workspace_names::seed(),
                    ),
                    Some(requested) if a.unique_name => {
                        let mut name = requested.to_owned();
                        for suffix in 2..=names.len() + 1 {
                            if !names.contains(name.as_str()) {
                                break;
                            }
                            name = format!("{requested} {suffix}");
                        }
                        crate::layout::check_name(&name).map_err(le)?;
                        name
                    }
                    Some(requested) => requested.to_owned(),
                };
                let id = model.create_workspace(&name).map_err(le)?;
                if !a.focus && !first {
                    model.active_workspace = was;
                }
                model.assign_free_slot(&id).map_err(le)?;
                let w = model.ws_mut(&id).map_err(le)?;
                w.cwd = a.cwd;
                w.env = a.env.unwrap_or_default();
                if initial {
                    model.initial_suppressed_notice = a.suppress_initial_notice;
                }
                json!({"workspace": id, "focused": a.focus || first})
            }
            "workspace.activate" => {
                let a: ActivateWorkspace = params(p)?;
                self.model
                    .locked()
                    .activate_workspace(&a.workspace)
                    .map_err(le)?;
                Value::Null
            }
            "tab.activate" => {
                let a: ActivateTab = params(p)?;
                self.model.locked().activate_tab(&a.tab).map_err(le)?;
                Value::Null
            }
            "workspace.close" => {
                let a: Ws = params(p)?;
                if !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        "workspace.close requires confirm:true",
                    ));
                }
                let (panes, sessions, tabs) = {
                    let mut m = self.model.locked();
                    let sess: Vec<String> = m.panes.iter().map(|p| p.session.clone()).collect();
                    let tabs: Vec<String> = m
                        .workspaces
                        .iter()
                        .filter(|w| w.id == a.workspace)
                        .flat_map(|w| w.tabs.iter().map(|t| t.id.clone()))
                        .collect();
                    let gone = m.close_workspace(&a.workspace).map_err(le)?;
                    let keep: Vec<String> = m.panes.iter().map(|p| p.session.clone()).collect();
                    (
                        gone,
                        sess.into_iter()
                            .filter(|s| !keep.contains(s))
                            .collect::<Vec<_>>(),
                        tabs,
                    )
                };
                self.forget_undo_in_tabs(&tabs, Some(&a.workspace));
                if !a.keep_sessions {
                    for s in &sessions {
                        self.end_session(s);
                    }
                } else {
                    for s in &sessions {
                        self.prune_session_meta(s);
                    }
                }
                json!({"closed_panes": panes, "kept_sessions": if a.keep_sessions { sessions } else { Vec::new() }})
            }
            "tab.create" => {
                let a: NewTab = params(p)?;
                let cwd = a.cwd.as_deref().map(PathBuf::from);
                if cwd.as_ref().is_some_and(|path| !path.is_dir()) {
                    return Err(err("invalid_params", "cwd must be an existing directory"));
                }
                // Explicit directory, else (if asked) the one the focused pane reports, else the
                // workspace's own; the workspace's variables always apply.
                let (ws_cwd, mut ws_env) = crate::layout_api::workspace_start(self, &a.workspace);
                // The caller's variables come after the workspace's, so they win.
                ws_env.extend(checked_env(a.env.clone())?);
                let source = self
                    .model
                    .locked()
                    .workspaces
                    .iter()
                    .find(|w| w.id == a.workspace)
                    .and_then(|w| w.tabs.get(w.active_tab))
                    .and_then(|t| t.focus.clone());
                let source = crate::pane_spawn::origin().map(|o| o.pane).or(source);
                let cwd = cwd
                    .or_else(|| source.and_then(|p| self.inherited_cwd(&p)))
                    .or(ws_cwd);
                // Before the program starts: a refused name must not have run anything.
                crate::layout::check_name(a.name.as_deref().unwrap_or("tab")).map_err(le)?;
                let placement = self.preview_pane_placement(|model, session| {
                    if let Some(o) = crate::pane_spawn::origin() {
                        o.check_workspace(model, &a.workspace).map_err(le)?;
                    }
                    model
                        .create_tab_with_default(&a.workspace, a.name.as_deref(), "tab", session)
                        .map(|(_, pane)| pane)
                        .map_err(le)
                })?;
                if let Some(refusal) = placement.as_ref().filter(|result| result.refused()) {
                    return answer(json!({"placement": refusal}));
                }
                let grid = placement.as_ref().and_then(|result| result.size());
                // Nor may one whose tab and pane ids cannot be issued.
                // Both ids are taken together before the program starts (refused as a pair), and
                // only for a workspace that exists.
                let (tab_id, pane_id) = {
                    let mut model = self.model.locked();
                    model.ws_mut(&a.workspace).map_err(le)?;
                    model.issue_tab_ids().map_err(le)?
                };
                let mut made = None;
                let sid = self.new_session_in_pane(
                    &a.argv,
                    grid.map(|g| g.0).or(a.cols),
                    grid.map(|g| g.1).or(a.rows),
                    cwd.as_deref(),
                    &ws_env,
                    PaneRef::Held(&pane_id),
                    None,
                    |model, sid| {
                        if let Some(o) = crate::pane_spawn::origin() {
                            o.check_workspace(model, &a.workspace).map_err(le)?;
                        }
                        // The workspace in front, and the tab in front of the target workspace.
                        let before = (
                            model.active_workspace,
                            model
                                .workspaces
                                .iter()
                                .find(|w| w.id == a.workspace)
                                .map(|w| w.active_tab),
                        );
                        made = Some(
                            model
                                .create_tab_held(
                                    &a.workspace,
                                    a.name.as_deref(),
                                    "tab",
                                    sid,
                                    tab_id,
                                )
                                .map_err(le)?,
                        );
                        // A hidden agent's tab opens in the background: what the person is
                        // looking at stays in front.
                        if crate::pane_spawn::origin().is_some_and(|o| o.home.is_some()) {
                            model.active_workspace = before.0;
                            if let (Some(w), Some(tab)) = (
                                model.workspaces.iter_mut().find(|w| w.id == a.workspace),
                                before.1,
                            ) {
                                w.active_tab = tab;
                            }
                        }
                        Ok(())
                    },
                )?;
                let (tab, pane) = made.unzip();
                placement_reply(json!({"tab": tab, "pane": pane, "session": sid}), placement)
            }
            "tab.close_others" => {
                let a: TabClose = params(p)?;
                if !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        "tab.close_others requires confirm:true",
                    ));
                }
                let (panes, sessions) = {
                    let mut model = self.model.locked();
                    let by_pane = model
                        .panes
                        .iter()
                        .map(|p| (p.id.clone(), p.session.clone()))
                        .collect::<HashMap<_, _>>();
                    let panes = model.close_other_tabs(&a.tab).map_err(le)?;
                    let still_live = model
                        .panes
                        .iter()
                        .map(|p| p.session.clone())
                        .collect::<std::collections::HashSet<_>>();
                    let sessions = panes
                        .iter()
                        .filter_map(|id| by_pane.get(id))
                        .filter(|id| !still_live.contains(*id))
                        .cloned()
                        .collect::<Vec<_>>();
                    (panes, sessions)
                };
                for id in &sessions {
                    self.end_session(id);
                }
                self.undo_closed
                    .locked()
                    .retain(|c| !sessions.contains(&c.pane.session));
                for id in &sessions {
                    self.prune_session_meta(id);
                }
                json!({"closed_panes":panes})
            }
            "tab.close" => {
                let a: TabClose = params(p)?;
                if !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        "tab.close requires confirm:true",
                    ));
                }
                let behavior = self
                    .settings
                    .locked()
                    .get("mux.last_tab_behavior")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "keep_empty".into());
                let retention = self
                    .settings
                    .locked()
                    .get("mux.undo_close_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(10)
                    .min(300);
                let (ids, sessions, kept_empty, mut undo, place) = {
                    let mut m = self.model.locked();
                    let (wi, ti) = m
                        .workspaces
                        .iter()
                        .enumerate()
                        .find_map(|(wi, w)| {
                            w.tabs.iter().position(|t| t.id == a.tab).map(|ti| (wi, ti))
                        })
                        .ok_or_else(|| err("not_found", format!("no tab {}", a.tab)))?;
                    let last = m.workspaces[wi].tabs.len() == 1;
                    let before = m.workspaces[wi].tabs[ti].clone();
                    let workspace = m.workspaces[wi].id.clone();
                    let map = m
                        .panes
                        .iter()
                        .map(|p| (p.id.clone(), p.session.clone()))
                        .collect::<HashMap<_, _>>();
                    let gone = m.panes.clone();
                    let ids = if last && behavior == "keep_empty" {
                        m.clear_tab(&a.tab)
                    } else {
                        m.close_tab(&a.tab)
                    }
                    .map_err(le)?;
                    let sessions = ids
                        .iter()
                        .filter_map(|id| map.get(id).cloned())
                        .collect::<Vec<_>>();
                    let kept = last && behavior == "keep_empty";
                    let after = kept
                        .then(|| {
                            m.workspaces[wi]
                                .tabs
                                .iter()
                                .find(|t| t.id == a.tab)
                                .cloned()
                        })
                        .flatten();
                    let info = ClosedTab {
                        workspace,
                        index: ti,
                        kept_empty: after.clone(),
                        group: crate::runtime::closed_tabs::next_group(),
                    };
                    // One expiry for the whole group, so it is never expired in part.
                    let expires = Instant::now() + Duration::from_secs(retention);
                    let place = info.clone();
                    let entries = ids
                        .iter()
                        .filter_map(|id| gone.iter().find(|p| &p.id == id).cloned())
                        .map(|pane| ClosedPane {
                            pane,
                            tab: a.tab.clone(),
                            workspace: info.workspace.clone(),
                            before: before.clone(),
                            after: after.clone().unwrap_or_else(|| before.clone()),
                            expires,
                            tab_info: Some(info.clone()),
                            tab_removed: false,
                        })
                        .collect::<Vec<_>>();
                    (ids, sessions, kept, entries, place)
                };
                if undo.is_empty() && !kept_empty && retention > 0 {
                    // The tab was already empty: its panes were closed one by one and the window
                    // removes the empty tab. Their undo entries become the closed tab's.
                    undo = self.take_closed_panes_of_tab(&a.tab, &place);
                }
                if !kept_empty {
                    // An earlier pane close can still bring its session back in a new tab.
                    self.forget_undo_in_tabs(std::slice::from_ref(&a.tab), None);
                }
                if retention == 0 || undo.is_empty() {
                    for id in &sessions {
                        self.end_session(id);
                    }
                    for id in &sessions {
                        self.prune_session_meta(id);
                    }
                } else {
                    self.keep_closed_tab(undo);
                }
                json!({"closed_panes":ids,"kept_empty_tab":kept_empty})
            }
            other => return Err(err("unknown_method", format!("no action {other}"))),
        };
        Ok(Flow::Settled(out))
    }
}
