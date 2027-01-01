//! The layout chooser lease contains only a source snapshot. Previews return geometry
//! to the requester and never publish a topology, change a PTY grid, or emit an event.

use super::*;
use crate::{access::Caller, layout::Tab};
use serde::Serialize;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

mod arrange;
mod lease;
mod new_tab;
use arrange::{Arrangement, Preset, pane_ids};
use lease::Lease;
pub(in crate::runtime) use lease::Leases;

const MIN_COLUMNS: u16 = 50;
const MAX_REPLY: usize = 48 * 1024;

pub(in crate::runtime) const ACTION: &str = "layout.choose";
pub(in crate::runtime) const SPEC: ActionSpec = ActionSpec {
    name: ACTION,
    description: "List layout choices and open a short-lived preview lease; preview, cancel, apply, save, or rename a saved layout. Preview geometry belongs to the requester; in-place apply moves surplus live panes into their own tabs.",
    scope: "control",
    params: "{operation:string,tab?:string,columns?:int,padding_columns?:int,lease?:string,preset?:string,saved?:string,name?:string,new_tab?:bool}",
};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Open {
        tab: String,
        columns: Option<u16>,
        padding_columns: Option<u16>,
    },
    Preview {
        lease: String,
        preset: Option<Preset>,
        saved: Option<String>,
    },
    Cancel {
        lease: String,
    },
    Apply {
        lease: String,
        preset: Option<Preset>,
        saved: Option<String>,
        #[serde(default)]
        new_tab: bool,
    },
    Save {
        tab: String,
        name: String,
    },
    RenameSaved {
        lease: String,
        saved: String,
        name: String,
    },
}

pub(in crate::runtime) fn mutates(params: &Value) -> bool {
    matches!(
        params["operation"].as_str(),
        Some("apply" | "save" | "rename_saved")
    )
}

#[derive(Clone, Copy)]
struct Width {
    columns: u16,
    padding: u16,
}

fn workspace_of<'a>(model: &'a Model, tab: &str) -> Option<&'a str> {
    model
        .workspaces
        .iter()
        .find(|w| w.tabs.iter().any(|t| t.id == tab))
        .map(|w| w.id.as_str())
}

fn tab_mut<'a>(model: &'a mut Model, tab: &str) -> Result<&'a mut Tab, ErrorBody> {
    model
        .workspaces
        .iter_mut()
        .flat_map(|w| &mut w.tabs)
        .find(|t| t.id == tab)
        .ok_or_else(|| err("not_found", "The tab is no longer open"))
}

fn bounded(value: Value) -> CallResult {
    if serde_json::to_vec(&value).is_ok_and(|out| out.len() <= MAX_REPLY) {
        Ok(value)
    } else {
        Err(err(
            "too_large",
            "Too many panes or saved layouts to show in this chooser",
        ))
    }
}

impl Lease {
    fn arrangement(
        &self,
        model: &Model,
        preset: Option<Preset>,
        saved: Option<&str>,
    ) -> Result<Arrangement, ErrorBody> {
        let panes = pane_ids(self.tab.root.as_ref());
        match (preset, saved) {
            (Some(preset), None) => {
                Ok(preset.make(panes, self.lead.as_deref(), self.tab.focus.as_deref()))
            }
            (None, Some(name)) => {
                self.check_template(model, name)?;
                let template = model
                    .saved_template(name)
                    .ok_or_else(|| err("not_found", "The saved layout is no longer available"))?;
                Arrangement::saved(&template, panes)
            }
            _ => Err(err("invalid_params", "Choose one preset or saved layout")),
        }
    }

    fn fresh_arrangement(
        &self,
        model: &Model,
        preset: Option<Preset>,
        saved: Option<&str>,
    ) -> Result<Arrangement, ErrorBody> {
        match (preset, saved) {
            (Some(preset), None) => Ok(preset.fresh(pane_ids(self.tab.root.as_ref()).len())),
            (None, Some(name)) => {
                self.check_template(model, name)?;
                let template = model
                    .saved_template(name)
                    .ok_or_else(|| err("not_found", "The saved layout is no longer available"))?;
                let ids = (0..pane_ids(template.root.as_ref()).len())
                    .map(|i| format!("@{i}"))
                    .collect();
                Arrangement::saved(&template, ids)
            }
            _ => Err(err("invalid_params", "Choose one preset or saved layout")),
        }
    }

    fn project(
        &self,
        model: &mut Model,
        arrangement: &Arrangement,
    ) -> Result<Projection, ErrorBody> {
        arrangement.install(tab_mut(model, &self.tab.id)?);
        let rects = model.tab_rects(&self.tab.id).map_err(le)?;
        let minimum_rect = rects
            .iter()
            .map(|(_, rect)| *rect)
            .filter(|rect| rect[0] >= 0.0 && rect[0] + rect[2] <= 1.0 + f32::EPSILON)
            .min_by(|a, b| a[2].total_cmp(&b[2]));
        let fitting = model
            .tab_rects_for_grid(&self.tab.id, self.width.columns.max(1), 24)
            .unwrap_or_else(|_| rects.clone());
        let columns = fitting
            .into_iter()
            .map(|(_, rect)| {
                ((f32::from(self.width.columns) * rect[2] + 0.001).floor() as u16)
                    .saturating_sub(self.width.padding)
            })
            .min()
            .unwrap_or(0);
        Ok(Projection {
            rects: rects
                .into_iter()
                .map(|(pane, rect)| PaneRect { pane, rect })
                .collect(),
            columns,
            minimum_rect,
            narrow: columns < MIN_COLUMNS,
            focus: model.tab_ref(&self.tab.id).map_err(le)?.focus.clone(),
            overflow: arrangement.overflow.len(),
            scrolling: arrangement.column_width.is_some(),
        })
    }
}

#[derive(Serialize)]
struct PaneRect {
    pane: String,
    rect: [f32; 4],
}

#[derive(Serialize)]
struct Projection {
    rects: Vec<PaneRect>,
    columns: u16,
    minimum_rect: Option<[f32; 4]>,
    narrow: bool,
    focus: Option<String>,
    overflow: usize,
    scrolling: bool,
}

fn check_name(model: &Model, name: &str) -> Result<(), ErrorBody> {
    if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(err(
            "invalid_params",
            "Enter a saved layout name of 1 to 128 bytes without control characters",
        ));
    }
    if model.templates.contains_key(name) {
        return Err(err("conflict", "A saved layout already has that name"));
    }
    Ok(())
}

impl Runtime {
    pub(in crate::runtime) fn preflight_new_layout_tab(
        &self,
        params: &Value,
    ) -> Result<bool, ErrorBody> {
        if params["operation"] != "apply" || params["new_tab"] != true {
            return Ok(false);
        }
        let mut args = params.clone();
        if let Some(revision) = args
            .as_object_mut()
            .and_then(|fields| fields.remove("expected_revision"))
            && revision
                .as_u64()
                .is_some_and(|rev| rev != self.layout_revision())
        {
            return Err(err(
                "conflict",
                "Reopen Choose a Layout to see the changes to the workspace.",
            ));
        }
        let Request::Apply {
            lease,
            preset,
            saved,
            ..
        } = super::params(args)?
        else {
            return Ok(false);
        };
        self.authorize_new_layout_tab()?;
        let lease = self.layout_choices.get(&lease)?;
        let model = self.check_layout_choice(&lease)?;
        lease.fresh_arrangement(&model, preset, saved.as_deref())?;
        Ok(true)
    }

    pub(in crate::runtime) fn layout_choose(&self, p: Value) -> CallResult {
        match params(p)? {
            Request::Open {
                tab,
                columns,
                padding_columns,
            } => self.open_layout_chooser(
                &tab,
                Width {
                    columns: columns.unwrap_or(80),
                    padding: padding_columns.unwrap_or(0),
                },
            ),
            Request::Cancel { lease } => {
                self.layout_choices.get(&lease)?;
                self.layout_choices.remove(&lease);
                Ok(json!({"cancelled":true}))
            }
            Request::Preview {
                lease,
                preset,
                saved,
            } => {
                let snapshot = self.layout_choices.get(&lease)?;
                let mut model = self.check_layout_choice(&snapshot)?;
                let arrangement = snapshot.arrangement(&model, preset, saved.as_deref())?;
                let projection = snapshot.project(&mut model, &arrangement)?;
                let reply = bounded(json!(projection))?;
                self.layout_choices.renew(&lease)?;
                Ok(reply)
            }
            Request::Apply {
                lease,
                preset,
                saved,
                new_tab,
            } => {
                let mut snapshot = self.layout_choices.get(&lease)?;
                // Undo goes back to the arrangement the person saw, before any agent is shown.
                let mut undo_base = None;
                if preset == Some(Preset::LeadAndAllAgents) && !new_tab {
                    undo_base = Some(self.check_layout_choice(&snapshot)?);
                    snapshot = self.show_the_whole_request(snapshot)?;
                }
                let reply = self.apply_layout_choice(
                    &snapshot,
                    preset,
                    saved.as_deref(),
                    new_tab,
                    undo_base.as_ref(),
                )?;
                if reply["tab"].is_string() {
                    self.layout_choices.remove(&lease);
                }
                Ok(reply)
            }
            Request::Save { tab, name } => {
                let mut model = self.model.locked();
                check_name(&model, &name)?;
                if model.tab_ref(&tab).map_err(le)?.root.is_none() {
                    return Err(err("layout_unavailable", "This tab has no panes to save"));
                }
                model.template_save(&name, &tab).map_err(le)?;
                drop(model);
                self.emit("layout.changed", json!({"action": ACTION}));
                Ok(json!({"saved":name}))
            }
            Request::RenameSaved { lease, saved, name } => {
                let snapshot = self.layout_choices.get(&lease)?;
                let mut model = self.model.locked();
                snapshot.check_template(&model, &saved)?;
                check_name(&model, &name)?;
                let template = model
                    .saved_template(&saved)
                    .ok_or_else(|| err("not_found", "The saved layout is no longer available"))?;
                model.template_delete(&saved).map_err(le)?;
                model.put_template(name.clone(), template);
                drop(model);
                self.emit("layout.changed", json!({"action": ACTION}));
                Ok(json!({"saved":name}))
            }
        }
    }

    pub(super) fn delete_layout_template(
        &self,
        name: &str,
        lease: Option<&str>,
    ) -> Result<(), ErrorBody> {
        let snapshot = lease.map(|key| self.layout_choices.get(key)).transpose()?;
        let mut model = self.model.locked();
        if let Some(snapshot) = snapshot {
            snapshot.check_template(&model, name)?;
        }
        model.template_delete(name).map_err(le)
    }

    fn open_layout_chooser(&self, tab_id: &str, width: Width) -> CallResult {
        let (lease, model) = {
            let agents = self.agents.locked();
            let model = self.model.locked();
            (
                Lease::capture(&model, &agents, tab_id, width)?,
                model.clone(),
            )
        };
        let panes = pane_ids(lease.tab.root.as_ref());
        let mut projected = model.clone();
        let presets = Preset::ALL
            .into_iter()
            .map(|preset| {
                let arrangement =
                    preset.make(panes.clone(), lease.lead.as_deref(), lease.tab.focus.as_deref());
                let projection = lease.project(&mut projected, &arrangement)?;
                Ok(
                    json!({"id":preset,"picture":preset.thumbnail(),"columns":projection.columns,
                "narrow":projection.narrow,"minimum_rect":projection.minimum_rect,"overflow":projection.overflow}),
                )
            })
            .collect::<Result<Vec<_>, ErrorBody>>()?;
        let saved = model
            .templates
            .keys()
            .filter_map(|name| {
                let template = model.saved_template(name)?;
                let fit = Arrangement::saved(&template, panes.clone())
                    .and_then(|arrangement| lease.project(&mut projected, &arrangement));
                Some(match fit {
                    Ok(projection) => {
                        json!({"name":name,"columns":projection.columns,"narrow":projection.narrow,"minimum_rect":projection.minimum_rect})
                    }
                    Err(error) => json!({"name":name,"unavailable":error.message}),
                })
            })
            .collect::<Vec<_>>();
        let bindings: std::collections::BTreeMap<_, _> = lease
            .bindings
            .iter()
            .map(|(pane, session)| (pane, session))
            .collect();
        let mut reply = bounded(json!({
            "presets":presets,"saved":saved,"pane_count":panes.len(),"bindings":bindings,
        }))?;
        reply["lease"] = json!(self.layout_choices.open(lease)?);
        Ok(reply)
    }

    /// "Lead and all agents" gives every agent of the lead's request a column, the agents that
    /// run without a pane included: the person asked to see them all (`agent.show all:true`).
    /// The lease is taken again from the tab as it is then.
    fn show_the_whole_request(&self, lease: Lease) -> Result<Lease, ErrorBody> {
        if !crate::access::acts_for_person(&crate::access::current()) {
            return Ok(lease);
        }
        self.check_layout_choice(&lease)?;
        let worker = {
            let agents = self.agents.locked();
            let root = lease
                .lead
                .as_ref()
                .and_then(|lead| lease.bindings.iter().find(|(pane, _)| pane == lead))
                .and_then(|(_, session)| agents.values().find(|a| a.session == *session))
                .map(|lead| lead.run.root.clone());
            let model = self.model.locked();
            // One without a pane: the action does nothing for an agent that is already shown.
            root.and_then(|root| {
                agents
                    .values()
                    .filter(|a| a.run.root == root && a.run.id != root)
                    .filter(|a| !model.panes.iter().any(|p| p.session == a.session))
                    .map(|a| a.name.clone())
                    .min()
            })
        };
        let Some(worker) = worker else {
            return Ok(lease);
        };
        self.show_agent(json!({"agent": worker, "all": true}))?;
        let agents = self.agents.locked();
        let model = self.model.locked();
        Lease::capture(&model, &agents, &lease.tab.id, lease.width)
    }

    fn apply_layout_choice(
        &self,
        lease: &Lease,
        preset: Option<Preset>,
        saved: Option<&str>,
        new_tab: bool,
        undo_base: Option<&Model>,
    ) -> CallResult {
        let original = self.check_layout_choice(lease)?;
        if new_tab {
            let arrangement = lease.fresh_arrangement(&original, preset, saved)?;
            return self.open_layout_as_tab(lease, &arrangement, saved);
        }
        let arrangement = lease.arrangement(&original, preset, saved)?;
        let mut next = original.clone();
        let mut overflow_tabs = Vec::new();
        for pane in &arrangement.overflow {
            let tab = next.empty_move_tab(&lease.workspace, None).map_err(le)?;
            next.move_pane(pane, &tab).map_err(le)?;
            overflow_tabs.push(tab);
        }
        arrangement.install(tab_mut(&mut next, &lease.tab.id)?);
        let placement =
            self.placement_guard(&original, &next, Some(PlacementTarget::Tab(&lease.tab.id)));
        if let Some(refusal) = placement.as_ref().filter(|result| result.refused()) {
            return Ok(json!({"placement":refusal}));
        }
        let changed = next != original;
        {
            let agents = self.agents.locked();
            let mut current = self.model.locked();
            lease.check(&current, &agents)?;
            if let Some(name) = saved {
                lease.check_template(&current, name)?;
            }
            if changed {
                if *current != original {
                    return Err(err(
                        "conflict",
                        "Reopen Choose a Layout to see the changes to the workspace.",
                    ));
                }
                *current = next.clone();
            }
        }
        if changed {
            self.record_chosen_layout(
                &lease.workspace,
                &lease.tab.id,
                &overflow_tabs,
                undo_base.unwrap_or(&original),
                &next,
            );
            self.emit("layout.changed", json!({"action": ACTION}));
        }
        Ok(placement_reply(
            json!({"tab":lease.tab.id,"overflow_tabs":overflow_tabs}),
            placement,
        ))
    }
}
