//! Layout actions: pane structure: split, close, restore, move, resize, broadcast.

use super::*;
use crate::sync::LockExt;

/// The hosts a broadcast reaches, one entry per group. Two groups with one label are told apart
/// by the detail the owning pack gave (see `PackHooks::broadcast_target`).
fn broadcast_confirmation_hosts(
    hosts: &std::collections::BTreeMap<String, (String, Option<String>)>,
) -> Vec<String> {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for (label, _) in hosts.values() {
        *counts.entry(label).or_default() += 1;
    }
    hosts
        .values()
        .map(|(label, detail)| match detail {
            Some(detail) if counts.get(label.as_str()).copied().unwrap_or(0) > 1 => {
                format!("{label} ({detail})")
            }
            _ => label.clone(),
        })
        .collect()
}

impl Runtime {
    /// The broadcast group of one pane's session: (group key, (what to show, detail that tells
    /// two groups of one label apart)). A pack that launched the pane describes it through its
    /// hook; otherwise the machine it runs on, or this one.
    fn broadcast_host(
        &self,
        m: &crate::runtime::state::SessMeta,
    ) -> (String, (String, Option<String>)) {
        // A session whose location is not known is its own target, never this machine (#431), so
        // a broadcast that includes it asks first.
        if m.endpoint_unknown {
            return ("unknown".to_owned(), ("unknown location".to_owned(), None));
        }
        if let Some(origin) = &m.pane_origin
            && let Some(group) = self.packs.broadcast_target(self, origin, m.host.as_deref())
        {
            return group;
        }
        match &m.host {
            Some(destination) => (format!("adhoc|{destination}"), (destination.clone(), None)),
            None => ("local".to_owned(), ("local".to_owned(), None)),
        }
    }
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
                let mut pane = None;
                let sid = self.new_session_in_pane(
                    &a.argv,
                    None,
                    None,
                    cwd.as_deref(),
                    &[],
                    PaneRef::New,
                    None,
                    |model, sid| {
                        if let Some(o) = crate::pane_spawn::origin() {
                            o.check_anchor(model, &self.pane_tree, &a.pane)
                                .map_err(le)?;
                        }
                        pane = Some(
                            model
                                .auto_split_with(&a.pane, sid, a.cols.zip(a.rows), a.scheme)
                                .map_err(le)?,
                        );
                        Ok(())
                    },
                )?;
                json!({"pane": pane, "session": sid})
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
                    // Copied out first: a pack's hook runs with no runtime lock held.
                    let metas: Vec<Option<crate::runtime::state::SessMeta>> = {
                        let meta = self.st.meta.locked();
                        sessions
                            .iter()
                            .map(|(_, sid)| meta.get(sid).cloned())
                            .collect()
                    };
                    metas
                        .iter()
                        .map(|m| match m {
                            Some(m) => self.broadcast_host(m),
                            None => ("unknown".to_owned(), ("unknown location".to_owned(), None)),
                        })
                        .collect()
                };
                let mut reasons: Vec<&str> = reasons;
                if hosts.len() > 1 {
                    reasons.push("multi_host");
                }
                if hosts.contains_key("unknown") {
                    reasons.push("unknown_location");
                }
                // CONN-004: an agent without a protected grant is refused; anyone else is asked,
                // with the protected panes named.
                let ids: Vec<String> = sessions.iter().map(|(_, sid)| sid.clone()).collect();
                self.refuse_protected_sessions(
                    &crate::access::current(),
                    "pane.broadcast_text",
                    &ids,
                )?;
                let protected = self.protected_panes(&sessions);
                if !protected.is_empty() {
                    reasons.push("protected");
                }
                if !reasons.is_empty() && !a.confirm {
                    return answer(
                        json!({"sent": [], "needs_confirm": true, "reasons": reasons,
                        "unprotected_panes": plain,
                        "protected_panes": protected,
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
                let Some(old_session) = old_session else {
                    return Err(err("not_found", format!("no pane {}", a.pane)));
                };
                // The layout mutation gate serializes this check with other pane edits. An
                // automatic restore is conditional and never replaces an existing shell.
                if let Some(expected) = &a.expected_missing_session
                    && (expected != &old_session
                        || self.sessions.locked().contains_key(&old_session))
                {
                    return answer(json!({"pane":a.pane,"session":old_session,"skipped":true}));
                }
                // A new shell where a program ended: say so, so a window can tell it from the
                // original process (#147). Never claims the old program is running.
                let origin = if a.expected_missing_session.is_some() && a.argv.is_empty() {
                    "restored"
                } else {
                    "restarted"
                };
                let mut replaced = None;
                let session = self.new_session_in_pane(
                    &a.argv,
                    a.cols,
                    a.rows,
                    None,
                    &[],
                    PaneRef::Existing(&a.pane),
                    Some(origin),
                    |model, session| {
                        let pane = model
                            .panes
                            .iter_mut()
                            .find(|pane| pane.id == a.pane)
                            .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
                        pane.selected = false;
                        replaced = Some(std::mem::replace(&mut pane.session, session.into()));
                        Ok(())
                    },
                );
                let session = match session {
                    Ok(session) => session,
                    Err(error) => {
                        // Reported by `restore.summary` while the pane has no process at all. Only
                        // a plain shell for a pane without one: a refused program, or a pane whose
                        // process is still there, or a pane that is gone, lost nothing.
                        let shown = self.model.locked().panes.iter().any(|p| p.id == a.pane);
                        if shown
                            && a.argv.is_empty()
                            && !self.sessions.locked().contains_key(&old_session)
                        {
                            self.st.restore_failed.locked().insert(old_session);
                        }
                        return Err(error);
                    }
                };
                if let Some(old_session) = replaced {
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
                let env = checked_env(a.env.clone())?;
                let mut pane = None;
                let sid = self.new_session_in_pane(
                    &a.argv,
                    None,
                    None,
                    cwd.as_deref(),
                    &env,
                    PaneRef::New,
                    None,
                    |model, sid| {
                        if let Some(o) = crate::pane_spawn::origin() {
                            o.check_anchor(model, &self.pane_tree, &a.pane)
                                .map_err(le)?;
                        }
                        pane = Some(
                            model
                                .split_toward(&a.pane, &a.dir, a.ratio.unwrap_or(0.5), sid)
                                .map_err(le)?,
                        );
                        Ok(())
                    },
                )?;
                json!({"pane": pane, "session": sid})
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
                                tab_info: None,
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
                // sessions) instead of letting them block the older ones. A closed tab's entries
                // carry their own tab and need none.
                let closed = loop {
                    let Some(entry) = self.undo_closed.locked().pop_back() else {
                        return Err(err("not_found", "no closed pane is available to reopen"));
                    };
                    let tab_exists = entry.tab_info.is_some()
                        || self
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
                if closed.tab_info.is_some() {
                    return self.reopen_tab(closed).map(Flow::Settled);
                }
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
    fn broadcast_confirmation_distinguishes_same_label_groups_by_detail() {
        let hosts = BTreeMap::from([
            (
                "a".into(),
                ("builder".to_owned(), Some("port 22".to_owned())),
            ),
            (
                "b".into(),
                ("builder".to_owned(), Some("port 2222".to_owned())),
            ),
            ("c".into(), ("other".to_owned(), Some("port 22".to_owned()))),
            ("d".into(), ("local".to_owned(), None)),
        ]);
        let shown = broadcast_confirmation_hosts(&hosts);
        assert_eq!(
            shown,
            ["builder (port 22)", "builder (port 2222)", "other", "local"]
        );
    }
}
