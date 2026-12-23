//! Layout actions: pane structure: split, close, restore, move, resize, broadcast.

use super::*;
use crate::sync::LockExt;

fn broadcast_confirmation_hosts(
    hosts: &std::collections::BTreeMap<String, (String, Option<String>)>,
) -> Vec<String> {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for (label, _) in hosts.values() {
        *counts.entry(label).or_default() += 1;
    }
    hosts
        .values()
        .map(|(label, route)| {
            if counts.get(label.as_str()).copied().unwrap_or(0) > 1
                && let Some(route) = route
            {
                let mut fields = route.splitn(4, '|');
                let _id = fields.next();
                let _endpoint = fields.next();
                if let (Some(port), Some(jump)) = (fields.next(), fields.next()) {
                    return format!(
                        "{label} (port {port}, jump {})",
                        if jump.is_empty() {
                            "from SSH config"
                        } else {
                            jump
                        }
                    );
                }
            }
            label.clone()
        })
        .collect()
}

impl Runtime {
    pub(super) fn pane_edit_arms(
        self: &Arc<Self>,
        method: &str,
        p: Value,
    ) -> Result<Flow, ErrorBody> {
        let out = match method {
            "pane.resize" => {
                let a: PaneRatio = params(p)?;
                self.model.locked().resize(&a.pane, a.ratio).map_err(le)?;
                Value::Null
            }
            "pane.balance" => {
                let a: TabOnly = params(p)?;
                self.model.locked().balance(&a.tab).map_err(le)?;
                Value::Null
            }
            "pane.swap" => {
                let a: Swap = params(p)?;
                self.model.locked().swap_panes(&a.a, &a.b).map_err(le)?;
                Value::Null
            }
            "pane.retile" => {
                let a: PaneRetile = params(p)?;
                self.model
                    .locked()
                    .retile_pane(&a.pane, &a.target, &a.edge)
                    .map_err(le)?;
                Value::Null
            }
            "pane.move" => {
                let a: PaneTab = params(p)?;
                self.model.locked().move_pane(&a.pane, &a.tab).map_err(le)?;
                Value::Null
            }
            "pane.rotate_split" => {
                let a: P = params(p)?;
                self.model.locked().rotate_split(&a.pane).map_err(le)?;
                Value::Null
            }
            "pane.split_preselect" => {
                let a: Preselect = params(p)?;
                self.model
                    .locked()
                    .set_split_preselect(&a.tab, a.dir)
                    .map_err(le)?;
                Value::Null
            }
            "pane.resize_percent" => {
                let a: PercentResize = params(p)?;
                let min = a.min_cells.unwrap_or_else(|| {
                    self.settings
                        .locked()
                        .get("mux.minimum_pane_cells")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(8) as u16
                });
                let percent = match (a.percent, a.preset.as_deref()) {
                    (Some(p), None) => p,
                    (None, Some("quarter")) => 25,
                    (None, Some("third")) => 33,
                    (None, Some("half")) => 50,
                    (None, Some("two_thirds")) => 67,
                    (None, Some("three_quarters")) => 75,
                    _ => {
                        return Err(err(
                            "invalid_params",
                            "give percent, or a preset: quarter, third, half, two_thirds, three_quarters",
                        ));
                    }
                };
                let ratio = self
                    .model
                    .locked()
                    .resize_percent(&a.pane, percent, a.available_cells, min)
                    .map_err(le)?;
                // The size asked for, and the size got when the minimum cells held it back.
                let cells = (ratio * a.available_cells as f32).round() as u16;
                json!({"ratio":ratio,"requested_percent":percent,"actual_percent":(ratio*100.).round(),
                    "cells":cells,"constrained":(ratio*100.).round() as i32 != percent as i32})
            }
            "pane.resize_cells" => {
                let a: CellResize = params(p)?;
                let min = a.min_cells.unwrap_or_else(|| {
                    self.settings
                        .locked()
                        .get("mux.minimum_pane_cells")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(8) as u16
                });
                let ratio = self
                    .model
                    .locked()
                    .resize_cells(&a.pane, a.cells, a.available_cells, min)
                    .map_err(le)?;
                json!({"ratio":ratio})
            }
            "pane.reorder" => {
                let a: PaneIndex = params(p)?;
                self.model
                    .locked()
                    .reorder_pane(&a.pane, a.index)
                    .map_err(le)?;
                Value::Null
            }
            "pane.close_others" => {
                let a: ConfirmPane = params(p)?;
                if !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        "pane.close_others requires confirm:true",
                    ));
                }
                let ended = {
                    let mut m = self.model.locked();
                    let tab = m
                        .workspaces
                        .iter()
                        .flat_map(|w| &w.tabs)
                        .find(|t| {
                            t.root.as_ref().is_some_and(|r| {
                                let mut ids = Vec::new();
                                r.panes(&mut ids);
                                ids.contains(&a.pane)
                            })
                        })
                        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                    let mut ids = Vec::new();
                    if let Some(r) = &tab.root {
                        r.panes(&mut ids);
                    }
                    let ids = ids
                        .into_iter()
                        .filter(|id| id != &a.pane)
                        .collect::<Vec<_>>();
                    let mut ended = Vec::new();
                    for id in ids {
                        if let Ok((session, _)) = m.close_pane(&id) {
                            ended.push(session);
                        }
                    }
                    ended
                };
                for s in &ended {
                    self.end_session(s);
                }
                json!({"closed_sessions":ended})
            }
            "pane.split_auto" => {
                #[derive(Deserialize)]
                struct Auto {
                    pane: String,
                    #[serde(default)]
                    argv: Vec<String>,
                    cols: Option<u16>,
                    rows: Option<u16>,
                    cwd: Option<String>,
                    scheme: Option<crate::layout::InsertScheme>,
                }
                let a: Auto = params(p)?;
                let cwd = match &a.cwd {
                    Some(c) if Path::new(c).is_absolute() && Path::new(c).is_dir() => {
                        Some(PathBuf::from(c))
                    }
                    Some(_) => {
                        return Err(err(
                            "invalid_params",
                            "cwd must be an existing absolute directory",
                        ));
                    }
                    None => self.inherited_cwd(&a.pane),
                };
                let sid =
                    self.new_session_for(&a.argv, None, None, cwd.as_deref(), &[], PaneRef::New)?;
                let r = {
                    let mut model = self.model.locked();
                    crate::pane_spawn::origin()
                        .map_or(Ok(()), |o| o.check_pane(&model, &a.pane))
                        .and_then(|()| {
                            model.auto_split_with(&a.pane, &sid, a.cols.zip(a.rows), a.scheme)
                        })
                };
                match r {
                    Ok(id) => json!({"pane":id,"session":sid}),
                    Err(e) => {
                        self.end_session(&sid);
                        return Err(le(e));
                    }
                }
            }
            "pane.broadcast_text" => {
                #[derive(Deserialize)]
                struct Broadcast {
                    text: String,
                    #[serde(default)]
                    confirm: bool,
                }
                let a: Broadcast = params(p)?;
                let sessions = {
                    let m = self.model.locked();
                    let ids = m.selected_visible_panes().map_err(le)?;
                    let mut result = Vec::new();
                    for id in ids {
                        let p = m
                            .panes
                            .iter()
                            .find(|p| p.id == id)
                            .ok_or_else(|| err("not_found", "selected pane disappeared"))?;
                        result.push((p.id.clone(), p.session.clone()));
                    }
                    result
                };
                if sessions.is_empty() {
                    return Err(err("invalid_state", "no selected visible panes"));
                }
                let live = self.sessions.locked();
                if let Some((_, id)) = sessions.iter().find(|(_, id)| !live.contains_key(id)) {
                    return Err(err("not_found", format!("no live session {id}")));
                }
                let targets = sessions
                    .iter()
                    .filter_map(|(pane, id)| Some((pane.clone(), live.get(id)?.clone())))
                    .collect::<Vec<_>>();
                drop(live);
                // Panes whose program has bracketed paste on take multiline text as data; the
                // others would run it, so the unsafe-paste check applies to them.
                let plain: Vec<&String> = targets
                    .iter()
                    .filter(|(_, s)| !s.bracketed_paste())
                    .map(|(pane, _)| pane)
                    .collect();
                let reasons =
                    if plain.is_empty() || self.setting_str("term.paste_warning") == "never" {
                        Vec::new()
                    } else {
                        crate::terminal::paste::assess(&a.text)
                    };
                // Typing into panes of several machines at once is a mutation on each of them.
                let hosts: std::collections::BTreeMap<String, (String, Option<String>)> = {
                    let meta = self.st.meta.locked();
                    sessions
                        .iter()
                        .map(|(_, sid)| {
                            meta.get(sid).map_or_else(
                                || ("local".to_owned(), ("local".to_owned(), None)),
                                |m| {
                                    m.saved_host_route.as_ref().map_or_else(
                                        || {
                                            m.host.as_ref().map_or_else(
                                                || ("local".to_owned(), ("local".to_owned(), None)),
                                                |destination| {
                                                    (
                                                        format!("adhoc|{destination}"),
                                                        (destination.clone(), None),
                                                    )
                                                },
                                            )
                                        },
                                        |route| {
                                            (
                                                format!("saved|{route}"),
                                                (
                                                    format!(
                                                        "{} [{}]",
                                                        m.saved_host_label
                                                            .as_deref()
                                                            .unwrap_or("saved host"),
                                                        m.host.as_deref().unwrap_or("saved route")
                                                    ),
                                                    Some(route.clone()),
                                                ),
                                            )
                                        },
                                    )
                                },
                            )
                        })
                        .collect()
                };
                let mut reasons: Vec<&str> = reasons;
                if hosts.len() > 1 {
                    reasons.push("multi_host");
                }
                if !reasons.is_empty() && !a.confirm {
                    return answer(
                        json!({"sent": [], "needs_confirm": true, "reasons": reasons,
                        "unprotected_panes": plain,
                        "hosts": broadcast_confirmation_hosts(&hosts),
                        "next": "repeat with confirm:true to broadcast"}),
                    );
                }
                for (_, session) in &targets {
                    session.paste(a.text.clone());
                }
                json!({"sent":targets.iter().map(|(pane,_)|pane).collect::<Vec<_>>()})
            }
            "pane.restore" => {
                let a: RestorePane = params(p)?;
                let old_session = self
                    .model
                    .locked()
                    .panes
                    .iter()
                    .find(|pane| pane.id == a.pane)
                    .map(|pane| pane.session.clone());
                if old_session.is_none() {
                    return Err(err("not_found", format!("no pane {}", a.pane)));
                }
                let session = self.new_session_for(
                    &a.argv,
                    a.cols,
                    a.rows,
                    None,
                    &[],
                    PaneRef::Existing(&a.pane),
                );
                let session = match session {
                    Ok(session) => session,
                    Err(error) => {
                        // Reported by `restore.summary` while the pane has no process at all. Only
                        // a plain shell for a pane without one: a refused program, or a pane whose
                        // process is still there, lost nothing.
                        if a.argv.is_empty()
                            && let Some(old) = old_session
                            && !self.sessions.locked().contains_key(&old)
                        {
                            self.st.restore_failed.locked().insert(old);
                        }
                        return Err(error);
                    }
                };
                // A new shell where a program ended: say so, so a window can tell it from the
                // original process (#147). Never claims the old program is running.
                if let Some(m) = self.st.meta.locked().get_mut(&session) {
                    m.origin = Some("restarted");
                }
                let replaced = {
                    let mut model = self.model.locked();
                    model
                        .panes
                        .iter_mut()
                        .find(|pane| pane.id == a.pane)
                        .map(|pane| {
                            pane.selected = false;
                            std::mem::replace(&mut pane.session, session.clone())
                        })
                };
                let Some(old_session) = replaced else {
                    self.end_session(&session);
                    return Err(err("not_found", format!("no pane {}", a.pane)));
                };
                if old_session != session {
                    self.end_session(&old_session);
                }
                json!({"pane":a.pane,"session":session})
            }
            "pane.split" => {
                let a: Split = params(p)?;
                if !self.model.locked().panes.iter().any(|x| x.id == a.pane) {
                    return Err(err("not_found", format!("no pane {}", a.pane)));
                }
                let cwd = match &a.cwd {
                    Some(c) if Path::new(c).is_absolute() && Path::new(c).is_dir() => {
                        Some(PathBuf::from(c))
                    }
                    Some(_) => {
                        return Err(err(
                            "invalid_params",
                            "cwd must be an existing absolute directory",
                        ));
                    }
                    None => self.inherited_cwd(&a.pane),
                };
                let env: Vec<(String, String)> =
                    a.env.clone().unwrap_or_default().into_iter().collect();
                if env.len() > 32
                    || env.iter().any(|(k, v)| {
                        !crate::layout_api::env_name_ok(k) || v.len() > 4096 || v.contains('\0')
                    })
                {
                    return Err(err(
                        "invalid_params",
                        "env: at most 32 variables with safe names and values of at most 4096 bytes",
                    ));
                }
                let sid =
                    self.new_session_for(&a.argv, None, None, cwd.as_deref(), &env, PaneRef::New)?;
                let r = {
                    let mut model = self.model.locked();
                    crate::pane_spawn::origin()
                        .map_or(Ok(()), |o| o.check_pane(&model, &a.pane))
                        .and_then(|()| {
                            model.split_toward(&a.pane, &a.dir, a.ratio.unwrap_or(0.5), &sid)
                        })
                };
                match r {
                    Ok(pane) => json!({"pane": pane, "session": sid}),
                    Err(e) => {
                        self.end_session(&sid);
                        return Err(le(e));
                    }
                }
            }
            "pane.close" => {
                let a: ClosePane = params(p)?;
                if !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        "pane.close requires confirm:true",
                    ));
                }
                let retention = self
                    .settings
                    .locked()
                    .get("mux.undo_close_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(10)
                    .min(300);
                let (sid, empty, closed, closed_workspace, workspace_tabs) = {
                    let mut model = self.model.locked();
                    let pane = model
                        .panes
                        .iter()
                        .find(|p| p.id == a.pane)
                        .cloned()
                        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                    self.check_owned_pane(&pane)?;
                    let (tab_id, before) = model
                        .workspaces
                        .iter()
                        .flat_map(|w| &w.tabs)
                        .find(|t| {
                            t.root.as_ref().is_some_and(|r| {
                                let mut ids = Vec::new();
                                r.panes(&mut ids);
                                ids.contains(&a.pane)
                            })
                        })
                        .map(|t| (t.id.clone(), t.clone()))
                        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                    let workspace = model
                        .workspaces
                        .iter()
                        .find(|w| w.tabs.iter().any(|t| t.id == tab_id))
                        .map(|w| w.id.clone());
                    let (sid, empty) = model.close_pane(&a.pane).map_err(le)?;
                    let workspace_tabs = workspace
                        .as_ref()
                        .and_then(|id| model.workspaces.iter().find(|w| &w.id == id))
                        .map(|w| w.tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>())
                        .unwrap_or_default();
                    let closed_workspace = (a.close_empty_workspace && empty)
                        .then(|| workspace.and_then(|id| model.close_workspace_if_empty(&id)))
                        .flatten();
                    let after = model
                        .workspaces
                        .iter()
                        .flat_map(|w| &w.tabs)
                        .find(|t| t.id == tab_id)
                        .cloned();
                    (
                        sid,
                        empty,
                        // A closed workspace cannot take the pane back, so nothing is kept to undo.
                        after
                            .filter(|_| closed_workspace.is_none())
                            .map(|after| ClosedPane {
                                pane,
                                tab: tab_id,
                                before,
                                after,
                                expires: Instant::now() + Duration::from_secs(retention),
                            }),
                        closed_workspace,
                        workspace_tabs,
                    )
                };
                if closed_workspace.is_some() {
                    // Earlier undo entries from this workspace point at tabs that are gone.
                    self.forget_undo_in_tabs(&workspace_tabs);
                }
                if retention == 0 || closed_workspace.is_some() {
                    self.end_session(&sid);
                } else if let Some(closed) = closed {
                    let evicted = {
                        let mut q = self.undo_closed.locked();
                        q.push_back(closed);
                        (q.len() > MAX_UNDO_CLOSED).then(|| q.pop_front()).flatten()
                    };
                    if let Some(old) = evicted {
                        self.end_session(&old.pane.session);
                    }
                }
                let retained = if closed_workspace.is_some() {
                    0
                } else {
                    retention
                };
                json!({"tab_empty":empty,"closed_workspace":closed_workspace,"retained_secs":retained})
            }
            "pane.terminate" => {
                let a: ClosePane = params(p)?;
                if !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        "pane.terminate requires confirm:true",
                    ));
                }
                let (sid, empty, closed_workspace) = {
                    let mut model = self.model.locked();
                    let pane = model
                        .panes
                        .iter()
                        .find(|p| p.id == a.pane)
                        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                    self.check_owned_pane(pane)?;
                    let workspace = model.workspace_of_pane(&a.pane);
                    let (sid, empty) = model.close_pane(&a.pane).map_err(le)?;
                    let closed_workspace = (a.close_empty_workspace && empty)
                        .then(|| workspace.and_then(|id| model.close_workspace_if_empty(&id)))
                        .flatten();
                    (sid, empty, closed_workspace)
                };
                self.end_session(&sid);
                json!({"tab_empty":empty,"closed_workspace":closed_workspace})
            }
            "pane.reopen" => {
                self.expire_closed();
                // Entries whose tab is gone can never be restored: drop them (and their kept
                // sessions) instead of letting them block the older ones.
                let closed = loop {
                    let Some(entry) = self.undo_closed.locked().pop_back() else {
                        return Err(err("not_found", "no closed pane is available to reopen"));
                    };
                    let tab_exists = self
                        .model
                        .locked()
                        .workspaces
                        .iter()
                        .any(|w| w.tabs.iter().any(|t| t.id == entry.tab));
                    if tab_exists {
                        break entry;
                    }
                    self.end_session(&entry.pane.session);
                };
                let sessions = self.sessions.locked();
                if !sessions.contains_key(&closed.pane.session) {
                    drop(sessions);
                    self.prune_session_meta(&closed.pane.session);
                    return Err(err("not_found", "closed pane session has expired"));
                }
                let pane_id = closed.pane.id.clone();
                let session_id = closed.pane.session.clone();
                let restore = self.model.locked().restore_closed_pane(
                    &closed.tab,
                    &closed.after,
                    closed.before.clone(),
                    closed.pane.clone(),
                );
                if let Err(e) = restore {
                    drop(sessions);
                    self.undo_closed.locked().push_back(closed);
                    return Err(le(e));
                }
                drop(sessions);
                json!({"pane":pane_id,"session":session_id})
            }
            other => return Err(err("unknown_method", format!("no action {other}"))),
        };
        Ok(Flow::Settled(out))
    }
}

#[cfg(test)]
mod tests {
    use super::broadcast_confirmation_hosts;
    use std::collections::BTreeMap;

    #[test]
    fn broadcast_confirmation_distinguishes_same_label_port_and_jump_routes() {
        let label = "builder [me@build.example]".to_owned();
        let hosts = BTreeMap::from([
            (
                "saved|h1|me@build.example|ssh-config|jump-a".into(),
                (
                    label.clone(),
                    Some("h1|me@build.example|ssh-config|jump-a".into()),
                ),
            ),
            (
                "saved|h2|me@build.example|2222|jump-a".into(),
                (
                    label.clone(),
                    Some("h2|me@build.example|2222|jump-a".into()),
                ),
            ),
            (
                "saved|h3|me@build.example|2222|jump-b".into(),
                (label, Some("h3|me@build.example|2222|jump-b".into())),
            ),
            (
                "saved|h4|me@build.example|2222|".into(),
                (
                    "builder [me@build.example]".into(),
                    Some("h4|me@build.example|2222|".into()),
                ),
            ),
            (
                "saved|h5|me@build.example|2222|none".into(),
                (
                    "builder [me@build.example]".into(),
                    Some("h5|me@build.example|2222|none".into()),
                ),
            ),
        ]);
        let shown = broadcast_confirmation_hosts(&hosts);
        assert_eq!(shown.len(), 5);
        assert!(
            shown
                .iter()
                .any(|label| label.ends_with("port ssh-config, jump jump-a)"))
        );
        assert!(
            shown
                .iter()
                .any(|label| label.ends_with("port 2222, jump jump-a)"))
        );
        assert!(
            shown
                .iter()
                .any(|label| label.ends_with("port 2222, jump jump-b)"))
        );
        assert!(
            shown
                .iter()
                .any(|label| { label.ends_with("port 2222, jump from SSH config)") })
        );
        assert!(
            shown
                .iter()
                .any(|label| label.ends_with("port 2222, jump none)"))
        );
    }
}
