//! Rebuild panes by kind and publish their layout only once all of them are ready.

use std::{cell::RefCell, collections::HashMap, path::Path};

use super::layout_call::{PlacementTarget, le};
use super::{
    closed_items::can_resume_conversation,
    closed_store::{PaneInfo, Record},
    closed_tabs::ClosedPane,
    *,
};
use crate::layout::{Dir, Node};

struct ReadyPane {
    old_id: String,
    pane: Pane,
    started: bool,
    conversation: bool,
}

struct HeldAgent {
    runtime: *const Runtime,
    name: String,
    pane: String,
}

thread_local! {
    static HELD_AGENT: RefCell<Option<HeldAgent>> = const { RefCell::new(None) };
}

struct RestoreHeldAgent(Option<HeldAgent>);

impl Drop for RestoreHeldAgent {
    fn drop(&mut self) {
        HELD_AGENT.with(|held| held.replace(self.0.take()));
    }
}

impl Runtime {
    fn held_closed(&self, record: &Record) -> Vec<ClosedPane> {
        let queue = self.undo_closed.locked();
        let mut held = Vec::new();
        for id in &record.closed_panes {
            let Some(entry) = queue.iter().rev().find(|entry| {
                entry.pane.id == *id && entry.tab == record.tab && entry.expires > Instant::now()
            }) else {
                return Vec::new();
            };
            held.push(entry.clone());
        }
        if record.kind == "tab"
            && held.first().is_some_and(|first| {
                let group = first.tab_info.as_ref().map(|info| info.group);
                group.is_none()
                    || held
                        .iter()
                        .any(|entry| entry.tab_info.as_ref().map(|info| info.group) != group)
            })
        {
            return Vec::new();
        }
        held
    }

    pub(super) fn running_closed(&self, record: &Record) -> Vec<ClosedPane> {
        let held = self.held_closed(record);
        let sessions = self.sessions.locked();
        held.into_iter()
            .filter(|entry| {
                sessions
                    .get(&entry.pane.session)
                    .is_some_and(|session| !session.exited_now())
            })
            .collect()
    }

    pub(super) fn live_closed(&self, record: &Record) -> Option<Duration> {
        let running = self.running_closed(record);
        if running.len() != record.closed_panes.len() {
            return None;
        }
        running
            .iter()
            .map(|entry| entry.expires.saturating_duration_since(Instant::now()))
            .min()
    }

    pub(crate) fn take_held_closed_agent_pane(&self, name: &str) -> Option<String> {
        HELD_AGENT.with(|held| {
            let mut current = held.borrow_mut();
            if current
                .as_ref()
                .is_some_and(|agent| std::ptr::eq(agent.runtime, self) && agent.name == name)
            {
                current.take().map(|agent| agent.pane)
            } else {
                None
            }
        })
    }

    pub(crate) fn start_held_closed_session(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        pane_id: &str,
    ) -> Result<String, ErrorBody> {
        self.new_session_in_pane(
            argv,
            None,
            None,
            cwd,
            &[],
            PaneRef::Held(pane_id),
            Some("recently_closed"),
            // The credential is reserved here. The pane itself is published with its tab.
            |_, _| Ok(()),
        )
    }

    pub(super) fn reopen_live_closed(
        &self,
        record: &Record,
        person: bool,
    ) -> Result<Option<Value>, ErrorBody> {
        let _layout = self.st.gate.locked();
        self.refuse_layout_if_handed_off()?;
        let mut held = self.held_closed(record);
        let Some(first) = held.first() else {
            return Ok(None);
        };
        let mut regrouped = false;
        if record.kind == "pane"
            && person
            && !self.replaying_closed_edit(record.id)
            && let Some(info) = &first.tab_info
            && let Some(tree) = &first.before.root
        {
            let mut leaves = Vec::new();
            tree.panes(&mut leaves);
            let mut group = self
                .undo_closed
                .locked()
                .iter()
                .filter(|entry| {
                    entry
                        .tab_info
                        .as_ref()
                        .is_some_and(|place| place.group == info.group)
                })
                .cloned()
                .collect::<Vec<_>>();
            let now = Instant::now();
            if group.len() > 1
                && group.len() == leaves.len()
                && group
                    .iter()
                    .all(|entry| entry.expires > now && leaves.contains(&entry.pane.id))
            {
                group.sort_by_key(|entry| entry.pane.id != first.pane.id);
                held = group;
                regrouped = true;
            }
        }
        let first = &held[0];
        let ready = held
            .iter()
            .map(|entry| ReadyPane {
                old_id: entry.pane.id.clone(),
                pane: entry.pane.clone(),
                started: false,
                conversation: false,
            })
            .collect::<Vec<_>>();
        let minimum = if person {
            None
        } else {
            self.placement_minimum()
        };
        let sessions = self.sessions.locked();
        if held.iter().any(|entry| {
            sessions
                .get(&entry.pane.session)
                .is_none_or(|s| s.exited_now())
        }) {
            return Ok(None);
        }
        let mut model = self.model.locked();
        self.check_closed_edit_place(&model)?;
        let mut updated = model.clone();
        let exact = if let Some(info) = &first.tab_info {
            if !person {
                return Err(err(
                    "denied",
                    "Ask the person to restore this tab and its panes.",
                ));
            }
            let tab = if record.kind == "pane" && ready.len() == 1 {
                // Undo is one operation at a time. Put this pane back in the same tab, so
                // the previous close still sees the tab and pane it expects.
                let mut tab = first.after.clone();
                tab.root = Some(Node::Pane {
                    pane: first.pane.id.clone(),
                });
                tab.focus = Some(first.pane.id.clone());
                tab
            } else {
                first.before.clone()
            };
            updated.restore_closed_tab(
                &info.workspace,
                info.index,
                tab,
                info.kept_empty.as_ref(),
                ready.iter().map(|r| r.pane.clone()).collect(),
            )
        } else {
            updated.restore_closed_pane(
                &first.tab,
                &first.after,
                first.before.clone(),
                first.pane.clone(),
            )
        };
        let tab = if exact.is_ok() {
            if person {
                updated.activate_tab(&first.tab).map_err(le)?;
            }
            first.tab.clone()
        } else {
            if !person {
                return Err(err(
                    "conflict",
                    "The old tab has changed. Ask the person to restore the pane.",
                ));
            }
            if regrouped {
                return Ok(None);
            }
            place_closed(&mut updated, record, &ready)?
        };
        if let Some(needed) = minimum
            && let Some(refusal) = self
                .placement_with_grid(
                    &model,
                    &updated,
                    Some(PlacementTarget::Pane(&first.pane.id)),
                    needed,
                    |id| sessions.get(id)?.placement_grid(),
                )
                .filter(|placement| placement.refused())
        {
            return Ok(Some(json!({"placement": refusal})));
        }
        *model = updated;
        self.st.revision.fetch_add(1, Ordering::SeqCst);
        drop(model);
        drop(sessions);
        self.undo_closed.locked().retain(|entry| {
            !held.iter().any(|matched| {
                matched.pane.session == entry.pane.session && matched.expires == entry.expires
            })
        });
        self.save_layout();
        self.emit(
            "layout.changed",
            json!({"method": "closed.reopen", "tab": tab}),
        );
        let restored = reopened(record, &tab, &ready, "as it was");
        if regrouped {
            // Consume sibling records before another layout action can close the restored panes.
            // The claimed record itself is already hidden from this scan.
            self.forget_reopened_close(&restored);
        }
        Ok(Some(restored))
    }

    fn start_closed_host(
        &self,
        profile: &crate::remote::profile::Profile,
    ) -> Result<(String, crate::layout::SavedHost, Option<String>), ErrorBody> {
        self.refuse_layout_if_handed_off()?;
        self.grant_kind_admit("session")?;
        let id = self.reserve_session_id()?;
        let metadata = self.saved_host_meta(profile);
        let environment = metadata.environment.clone();
        // census: closed.reopen
        self.spawn_session_for_with_meta(
            &id,
            &crate::remote::ssh::pane_argv(profile),
            None,
            None,
            None,
            &[],
            PaneRef::Uncredentialed,
            metadata,
        )?;
        let host = crate::layout::SavedHost {
            id: profile.id.clone(),
            label: profile.label.clone(),
            endpoint: crate::remote::ssh::destination(profile),
        };
        Ok((id, host, environment))
    }

    pub(super) fn restore_ended_closed(
        self: &Arc<Self>,
        record: &Record,
        confirm: bool,
        edit_gate: Option<super::edit_history::EditGuard<'_>>,
    ) -> CallResult {
        self.check_closed_edit_place(&self.model.locked())?;
        let infos = record.closed().collect::<Vec<_>>();
        if infos.is_empty() || (record.kind == "pane" && infos.len() != 1) {
            return Err(err(
                "invalid_state",
                "The closed item is missing pane information. Choose another item.",
            ));
        }
        let running = self.running_closed(record);
        let hosts = infos
            .iter()
            .map(|info| {
                info.saved_host_id
                    .as_deref()
                    .filter(|_| !running.iter().any(|entry| entry.pane.id == info.id))
                    .map(|id| self.reopen_host_profile(id))
            })
            .collect::<Vec<_>>();
        if infos.len() == 1
            && let Some(error) = hosts
                .iter()
                .flatten()
                .filter_map(|host| host.as_ref().err())
                .find(|error| error.code == "busy")
        {
            return Err(error.clone());
        }
        let has_hosts = hosts.iter().flatten().any(Result::is_ok);
        if has_hosts && (!confirm || self.automated_edit_call()) {
            return Err(err(
                "confirmation_required",
                "A person must confirm reconnecting the saved hosts. Select the item in Recently Closed to confirm.",
            ));
        }
        let _handoff = if has_hosts {
            Some(self.origin_handoff.try_lock().map_err(|_| {
                err(
                    "busy",
                    "Try reopening the item after live handoff finishes.",
                )
            })?)
        } else {
            None
        };
        // The approved routes are now owned copies. Starting processes can wait on external
        // programs, so only the final layout mutation takes the edit gate again.
        drop(edit_gate);
        // Retire only sessions that already exited. Still-running panes participate in the
        // same layout commit as new panes, and are left alone if anything fails.
        let held = self.held_closed(record);
        for entry in &held {
            if self
                .session(&entry.pane.session)
                .is_some_and(|session| session.exited_now())
            {
                self.end_session_inner(&entry.pane.session, true);
            }
        }
        let mut ready = Vec::new();
        let mut notices = Vec::new();
        let missing = record.closed_panes.len().saturating_sub(infos.len());
        if missing > 0 {
            let noun = if missing == 1 { "pane" } else { "panes" };
            notices.push(format!(
                "Skipped {missing} {noun} with missing recovery details."
            ));
        }
        let result = (|| {
            for (info, host) in infos.into_iter().zip(hosts) {
                if let Some(entry) = running.iter().find(|entry| entry.pane.id == info.id) {
                    ready.push(ReadyPane {
                        old_id: info.id.clone(),
                        pane: entry.pane.clone(),
                        started: false,
                        conversation: false,
                    });
                    continue;
                }
                match self.start_closed_pane(info, host, &mut notices) {
                    Ok(pane) => ready.push(pane),
                    Err(error) => notices.push(format!(
                        "Couldn’t restore “{}”. {}",
                        info.title, error.message
                    )),
                }
            }
            let _edit = self.edit_guard("pane.reopen");
            let _layout = self.st.gate.locked();
            self.refuse_layout_if_handed_off()?;
            let sessions = self.sessions.locked();
            ready.retain(|entry| {
                let still_present = sessions.contains_key(&entry.pane.session);
                if !still_present {
                    notices.push(format!(
                        "“{}” ended before it could be restored.",
                        entry.pane.title_override.as_deref().unwrap_or("Pane")
                    ));
                }
                still_present
            });
            if ready.is_empty() {
                return Err(err("restore_failed", notices.join(" ")));
            }
            let mut model = self.model.locked();
            self.check_closed_edit_place(&model)?;
            let mut updated = model.clone();
            let tab = place_closed(&mut updated, record, &ready)?;
            for entry in &ready {
                updated.release_pane(&entry.pane.session);
            }
            *model = updated;
            self.st.revision.fetch_add(1, Ordering::SeqCst);
            drop(model);
            drop(sessions);
            {
                let mut agents = self.agents.locked();
                for entry in &ready {
                    if let Some(agent) = agents
                        .values_mut()
                        .find(|a| a.session == entry.pane.session)
                    {
                        agent.pane = Some(entry.pane.id.clone());
                    }
                }
            }
            self.undo_closed.locked().retain(|entry| {
                !held.iter().any(|matched| {
                    matched.pane.session == entry.pane.session && matched.expires == entry.expires
                })
            });
            for entry in ready.iter().filter(|entry| entry.started) {
                if let Some(host) = &entry.pane.saved_host {
                    self.stamp_closed_host_opened(&host.id);
                    self.emit(
                        "remote.session_opened",
                        json!({
                            "session": entry.pane.session, "pane": entry.pane.id, "tab": tab,
                            "host_id": host.id, "label": host.label, "endpoint": host.endpoint,
                            "placement": "recently_closed",
                        }),
                    );
                }
            }
            self.save_layout();
            self.emit(
                "layout.changed",
                json!({"method": "closed.reopen", "tab": tab}),
            );
            let restore = if ready.len() > 1 {
                "its layout"
            } else if !ready[0].started {
                "as it was"
            } else if ready[0].pane.saved_host.is_some() {
                "connects again"
            } else if ready[0].conversation {
                "its conversation"
            } else {
                "a new shell"
            };
            let mut reply = reopened(record, &tab, &ready, restore);
            if !notices.is_empty() {
                reply["notice"] = json!(notices.join(" "));
            }
            Ok(reply)
        })();
        if result.is_err() {
            for entry in ready.iter().filter(|entry| entry.started) {
                self.end_session_inner(&entry.pane.session, true);
            }
        }
        result
    }
    fn start_closed_pane(
        self: &Arc<Self>,
        info: &PaneInfo,
        host: Option<Result<crate::remote::profile::Profile, ErrorBody>>,
        notices: &mut Vec<String>,
    ) -> Result<ReadyPane, ErrorBody> {
        let pane_id = self.model.locked().issue_pane_id().map_err(le)?;
        let cwd = info
            .cwd
            .as_deref()
            .map(Path::new)
            .filter(|path| path.is_absolute() && path.is_dir());
        let preferred = match host {
            Some(host) => host
                .and_then(|host| self.start_closed_host(&host))
                .map(|(session, saved, environment)| (session, Some(saved), environment, false)),
            None if can_resume_conversation(info) => self
                .resume_closed_agent(info, cwd, &pane_id)
                .map(|(session, renamed)| {
                    if let Some(name) = renamed {
                        notices.push(format!(
                            "Resumed “{}” as “{name}” because its name was in use.",
                            info.title
                        ));
                    }
                    (session, None, None, true)
                }),
            None => self
                .start_held_closed_session(&[], cwd, &pane_id)
                .map(|session| (session, None, None, false)),
        };
        let (session, saved_host, environment, conversation) = match preferred {
            Ok(started) => started,
            Err(error) if info.saved_host_id.is_some() || can_resume_conversation(info) => {
                let session = self.start_held_closed_session(&[], cwd, &pane_id)?;
                notices.push(format!(
                    "Opened “{}” as a new shell. {}",
                    info.title, error.message
                ));
                (session, None, None, false)
            }
            Err(error) => return Err(error),
        };
        Ok(ReadyPane {
            old_id: info.id.clone(),
            pane: Pane {
                id: pane_id,
                session,
                title: String::new(),
                title_override: (info.title != "Pane").then(|| info.title.clone()),
                // Who chose the title was not kept: it counts as the saved one.
                agent_placement_title: None,
                objective: None,
                selected: false,
                note: None,
                icon: None,
                cwd: cwd.map(|path| path.to_string_lossy().into_owned()),
                saved_host,
                environment,
            },
            started: true,
            conversation,
        })
    }

    fn resume_closed_agent(
        self: &Arc<Self>,
        info: &PaneInfo,
        cwd: Option<&Path>,
        pane: &str,
    ) -> Result<(String, Option<String>), ErrorBody> {
        let saved_name = info
            .agent_name
            .as_deref()
            .filter(|name| crate::agent::valid_name(name))
            .unwrap_or("restored-agent");
        let name = {
            let agents = self.agents.locked();
            if agents.contains_key(saved_name) {
                (2..=agents.len() + 1)
                    .find_map(|index| {
                        let suffix = format!("-{index}");
                        let prefix = &saved_name[..saved_name.len().min(32 - suffix.len())];
                        let candidate = format!("{prefix}{suffix}");
                        (!agents.contains_key(&candidate)).then_some(candidate)
                    })
                    .ok_or_else(|| err("conflict", "No free name for the restored conversation."))?
            } else {
                saved_name.to_owned()
            }
        };
        let _held = RestoreHeldAgent(HELD_AGENT.with(|held| {
            held.replace(Some(HeldAgent {
                runtime: Arc::as_ptr(self),
                name: name.clone(),
                pane: pane.to_owned(),
            }))
        }));
        let result = self.call(
            "agent.start",
            json!({
                "kind": info.agent_kind, "name": name, "resume": info.provider_session, "cwd": cwd,
            }),
        )?;
        let session = result["session"].as_str().ok_or_else(|| {
            err(
                "invalid_state",
                "The provider did not start a terminal session.",
            )
        })?;
        Ok((session.to_owned(), (name != saved_name).then_some(name)))
    }
}

fn reopened(record: &Record, tab: &str, ready: &[ReadyPane], restore: &str) -> Value {
    json!({
        "closed_id": record.id.to_string(), "tab": tab, "restore": restore,
        "pane": ready[0].pane.id, "session": ready[0].pane.session,
        "panes": ready.iter().map(|entry| &entry.pane.id).collect::<Vec<_>>(),
    })
}

fn place_closed(
    model: &mut Model,
    record: &Record,
    ready: &[ReadyPane],
) -> Result<String, ErrorBody> {
    if ready.iter().any(|entry| {
        model
            .panes
            .iter()
            .any(|p| p.id == entry.pane.id || p.session == entry.pane.session)
    }) {
        return Err(err(
            "conflict",
            "A restored pane or session is already in use. Refresh Recently Closed.",
        ));
    }
    let ids = ready
        .iter()
        .map(|entry| (entry.old_id.as_str(), entry.pane.id.as_str()))
        .collect::<HashMap<_, _>>();
    let first = &ready[0].pane.id;
    let only_closed = if ready.len() == 1 {
        Node::Pane {
            pane: first.clone(),
        }
    } else {
        let root = record
            .layout
            .as_ref()
            .and_then(|tree| mapped_tree(tree, &ids))
            .ok_or_else(bad_tree)?;
        let mut leaves = Vec::new();
        root.panes(&mut leaves);
        if leaves.len() != ready.len() || !ready.iter().all(|entry| leaves.contains(&entry.pane.id))
        {
            return Err(bad_tree());
        }
        root
    };

    let existing = model
        .workspaces
        .iter()
        .flat_map(|w| &w.tabs)
        .find(|t| t.id == record.tab);
    let existing = existing.filter(|t| record.kind == "pane" || t.root.is_none());
    let tab = if let Some(existing) = existing {
        let mut next = existing.clone();
        next.root = match (next.root.take(), record.kind.as_str()) {
            (Some(root), "pane") => {
                let old_id = ready[0].old_id.as_str();
                let mut restored = root.clone();
                let inserted = record
                    .layout
                    .as_ref()
                    .is_some_and(|saved| restore_slot(saved, old_id, first, &mut restored).1);
                if !inserted {
                    restored = split(Dir::Right, 0.5, root, only_closed);
                }
                Some(restored)
            }
            _ => Some(only_closed),
        };
        if next.root.as_ref().is_some_and(|root| !valid_tree(root, 0)) {
            return Err(bad_tree());
        }
        next.focus = Some(first.clone());
        let id = next.id.clone();
        let tab = model
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == id)
            .ok_or_else(bad_tree)?;
        *tab = next;
        model
            .panes
            .extend(ready.iter().map(|entry| entry.pane.clone()));
        model.activate_tab(&id).map_err(le)?;
        id
    } else {
        let workspace = record
            .workspace
            .as_ref()
            .filter(|id| model.workspaces.iter().any(|w| w.id == **id))
            .or_else(|| model.workspaces.get(model.active_workspace).map(|w| &w.id))
            .cloned()
            .map_or_else(|| model.create_workspace("Restored").map_err(le), Ok)?;
        let (id, _) = model.issue_tab_ids().map_err(le)?;
        let label = if record.kind == "pane" && ready[0].pane.title_override.is_some() {
            ready[0]
                .pane
                .title_override
                .as_deref()
                .unwrap_or(&record.tab_name)
        } else {
            &record.tab_name
        };
        let mut tab = Tab::blank(id.clone(), label);
        if !valid_tree(&only_closed, 0) {
            return Err(bad_tree());
        }
        tab.root = Some(only_closed);
        tab.focus = Some(first.clone());
        let index = if record.kind == "tab" {
            record.tab_index.unwrap_or(usize::MAX)
        } else {
            usize::MAX
        };
        model
            .restore_closed_tab(
                &workspace,
                index,
                tab,
                None,
                ready.iter().map(|entry| entry.pane.clone()).collect(),
            )
            .map_err(le)?;
        id
    };
    Ok(tab)
}

fn split(dir: Dir, ratio: f32, a: Node, b: Node) -> Node {
    Node::Split {
        dir,
        ratio,
        a: Box::new(a),
        b: Box::new(b),
    }
}

fn mapped_tree(node: &Node, ids: &HashMap<&str, &str>) -> Option<Node> {
    match node {
        Node::Pane { pane } => Some(Node::Pane {
            pane: ids.get(pane.as_str())?.to_string(),
        }),
        Node::Split { dir, ratio, a, b } => match (mapped_tree(a, ids), mapped_tree(b, ids)) {
            (Some(a), Some(b)) => Some(split(*dir, *ratio, a, b)),
            (Some(one), None) | (None, Some(one)) => Some(one),
            (None, None) => None,
        },
    }
}

/// Walk toward the closed pane, then out toward the closest surviving sibling. Use the intact
/// sibling subtree if it still exists; after a retile use a surviving pane from that subtree.
fn restore_slot(saved: &Node, old: &str, new: &str, current: &mut Node) -> (bool, bool) {
    let Node::Split { dir, ratio, a, b } = saved else {
        return (matches!(saved, Node::Pane { pane } if pane == old), false);
    };
    for (branch, sibling, before) in [(a, b, true), (b, a, false)] {
        let (found, inserted) = restore_slot(branch, old, new, current);
        if found {
            let inserted = inserted || insert_beside(current, sibling, *dir, *ratio, new, before);
            return (true, inserted);
        }
    }
    (false, false)
}

fn insert_beside(
    current: &mut Node,
    sibling: &Node,
    dir: Dir,
    ratio: f32,
    pane: &str,
    before: bool,
) -> bool {
    fn same_shape(a: &Node, b: &Node) -> bool {
        match (a, b) {
            (Node::Pane { pane: a }, Node::Pane { pane: b }) => a == b,
            (
                Node::Split {
                    dir: ad,
                    a: aa,
                    b: ab,
                    ..
                },
                Node::Split {
                    dir: bd,
                    a: ba,
                    b: bb,
                    ..
                },
            ) => ad == bd && same_shape(aa, ba) && same_shape(ab, bb),
            _ => false,
        }
    }
    fn insert(
        current: &mut Node,
        anchor: &Node,
        dir: Dir,
        ratio: f32,
        pane: &str,
        before: bool,
    ) -> bool {
        if same_shape(current, anchor) {
            let new = Node::Pane {
                pane: pane.to_owned(),
            };
            let existing = std::mem::replace(current, new.clone());
            let (a, b) = if before {
                (new, existing)
            } else {
                (existing, new)
            };
            *current = split(dir, ratio, a, b);
            return true;
        }
        match current {
            Node::Pane { .. } => false,
            Node::Split { a, b, .. } => {
                insert(a, anchor, dir, ratio, pane, before)
                    || insert(b, anchor, dir, ratio, pane, before)
            }
        }
    }
    if insert(current, sibling, dir, ratio, pane, before) {
        return true;
    }
    let mut leaves = Vec::new();
    sibling.panes(&mut leaves);
    leaves.into_iter().any(|leaf| {
        insert(
            current,
            &Node::Pane { pane: leaf },
            dir,
            ratio,
            pane,
            before,
        )
    })
}

fn valid_tree(node: &Node, depth: usize) -> bool {
    match node {
        Node::Pane { .. } => depth <= crate::layout::MAX_SPLIT_DEPTH,
        Node::Split { ratio, a, b, .. } => {
            *ratio > 0.0
                && *ratio < 1.0
                && depth < crate::layout::MAX_SPLIT_DEPTH
                && valid_tree(a, depth + 1)
                && valid_tree(b, depth + 1)
        }
    }
}

fn bad_tree() -> ErrorBody {
    err(
        "conflict",
        "The saved split cannot fit the current layout. Close or move a pane and try again.",
    )
}
