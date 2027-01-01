//! The layout chooser lease contains only a source snapshot. Previews return geometry
//! to the requester and never publish a topology, change a PTY grid, or emit an event.

use super::*;
use crate::{
    access::Caller,
    layout::{LayoutMode, Node, Tab},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

mod arrange;
mod new_tab;
use arrange::{Arrangement, Preset, pane_ids};

const LEASE_IDLE: Duration = Duration::from_secs(120);
const MAX_LEASES: usize = 32;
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

#[derive(Clone)]
struct Lease {
    owner: Caller,
    tab: Tab,
    workspace: String,
    width: Width,
    lead: Option<String>,
    saved_preview: Option<(String, Option<Node>)>,
    expires: Instant,
}

#[derive(Clone, Copy)]
struct Width {
    columns: u16,
    padding: u16,
}

#[derive(Default)]
pub(in crate::runtime) struct Leases(Mutex<HashMap<String, Lease>>);

impl Leases {
    fn take(&self, key: &str, remove: bool) -> Result<Lease, ErrorBody> {
        let now = Instant::now();
        let mut leases = self.0.locked();
        leases.retain(|_, lease| lease.expires > now);
        let owner = crate::access::current();
        if remove
            && leases.get(key).is_some_and(|lease| lease.owner == owner)
            && let Some(lease) = leases.remove(key)
        {
            return Ok(lease);
        }
        let lease = leases
            .get_mut(key)
            .filter(|lease| lease.owner == owner)
            .ok_or_else(|| {
                err(
                    "layout_preview_expired",
                    "The layout preview expired. Open Choose a Layout again.",
                )
            })?;
        lease.expires = now + LEASE_IDLE;
        Ok(lease.clone())
    }

    fn remember_saved(&self, key: &str, preview: Option<(String, Option<Node>)>) {
        if let Some(lease) = self.0.locked().get_mut(key)
            && lease.owner == crate::access::current()
        {
            lease.saved_preview = preview;
        }
    }

    fn open(&self, mut lease: Lease) -> Result<String, ErrorBody> {
        let key = crate::private::random_hex(16)
            .map_err(|_| err("unavailable", "Could not open a layout preview"))?;
        let now = Instant::now();
        let mut leases = self.0.locked();
        leases.retain(|_, lease| lease.expires > now);
        if leases.len() >= MAX_LEASES {
            return Err(err(
                "busy",
                "Too many layout previews are open. Close one and try again.",
            ));
        }
        lease.expires = now + LEASE_IDLE;
        leases.insert(key.clone(), lease);
        Ok(key)
    }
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
    fn check(&self, model: &Model) -> Result<(), ErrorBody> {
        if workspace_of(model, &self.tab.id) != Some(&self.workspace)
            || !model
                .tab_ref(&self.tab.id)
                .is_ok_and(|tab| tab == &self.tab)
        {
            return Err(err(
                "conflict",
                "This tab changed. Open Choose a Layout again.",
            ));
        }
        Ok(())
    }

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
                let tree = model
                    .templates
                    .get(name)
                    .ok_or_else(|| err("not_found", "The saved layout is no longer available"))?;
                Arrangement::saved(tree, panes)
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
                let tree = model
                    .templates
                    .get(name)
                    .ok_or_else(|| err("not_found", "The saved layout is no longer available"))?;
                let ids = (0..pane_ids(tree.as_ref()).len())
                    .map(|i| format!("@{i}"))
                    .collect();
                Arrangement::saved(tree, ids)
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
            scrolling: arrangement.scroll,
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
                self.layout_choices.take(&lease, true)?;
                Ok(json!({"cancelled":true}))
            }
            Request::Preview {
                lease,
                preset,
                saved,
            } => {
                let key = lease;
                let lease = self.layout_choices.take(&key, false)?;
                let mut model = self.model.locked().clone();
                lease.check(&model)?;
                let arrangement = lease.arrangement(&model, preset, saved.as_deref())?;
                let preview = saved
                    .and_then(|name| model.templates.get(&name).cloned().map(|tree| (name, tree)));
                let projection = lease.project(&mut model, &arrangement)?;
                self.layout_choices.remember_saved(&key, preview);
                bounded(json!(projection))
            }
            Request::Apply {
                lease,
                preset,
                saved,
                new_tab,
            } => {
                let lease = self.layout_choices.take(&lease, true)?;
                self.apply_layout_choice(&lease, preset, saved.as_deref(), new_tab)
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
            Request::RenameSaved { saved, name } => {
                let mut model = self.model.locked();
                check_name(&model, &name)?;
                let tree =
                    model.templates.get(&saved).cloned().ok_or_else(|| {
                        err("not_found", "The saved layout is no longer available")
                    })?;
                model.template_delete(&saved).map_err(le)?;
                model.templates.insert(name.clone(), tree);
                drop(model);
                self.emit("layout.changed", json!({"action": ACTION}));
                Ok(json!({"saved":name}))
            }
        }
    }

    fn open_layout_chooser(&self, tab_id: &str, width: Width) -> CallResult {
        let lead = self.lead_pane(tab_id);
        let model = self.model.locked().clone();
        let tab = model.tab_ref(tab_id).map_err(le)?.clone();
        let panes = pane_ids(tab.root.as_ref());
        if panes.is_empty() {
            return Err(err("layout_unavailable", "This tab has no panes yet"));
        }
        let workspace = workspace_of(&model, tab_id)
            .ok_or_else(|| err("not_found", "The tab is no longer open"))?
            .into();
        let lease = Lease {
            owner: crate::access::current(),
            tab,
            workspace,
            width,
            lead: lead.clone(),
            saved_preview: None,
            expires: Instant::now(),
        };
        let mut projected = model.clone();
        let presets = Preset::ALL
            .into_iter()
            .map(|preset| {
                let arrangement =
                    preset.make(panes.clone(), lead.as_deref(), lease.tab.focus.as_deref());
                let projection = lease.project(&mut projected, &arrangement)?;
                Ok(
                    json!({"id":preset,"picture":preset.thumbnail(),"columns":projection.columns,
                "narrow":projection.narrow,"minimum_rect":projection.minimum_rect,"overflow":projection.overflow}),
                )
            })
            .collect::<Result<Vec<_>, ErrorBody>>()?;
        let saved = model
            .templates
            .iter()
            .map(|(name, tree)| {
                let fit = Arrangement::saved(tree, panes.clone())
                    .and_then(|arrangement| lease.project(&mut projected, &arrangement));
                match fit {
                    Ok(projection) => {
                        json!({"name":name,"columns":projection.columns,"narrow":projection.narrow,"minimum_rect":projection.minimum_rect})
                    }
                    Err(error) => json!({"name":name,"unavailable":error.message}),
                }
            })
            .collect::<Vec<_>>();
        let mut reply = bounded(json!({"presets":presets,"saved":saved,"pane_count":panes.len()}))?;
        reply["lease"] = json!(self.layout_choices.open(lease)?);
        Ok(reply)
    }

    fn apply_layout_choice(
        &self,
        lease: &Lease,
        preset: Option<Preset>,
        saved: Option<&str>,
        new_tab: bool,
    ) -> CallResult {
        let original = self.model.locked().clone();
        lease.check(&original)?;
        if let Some((name, tree)) = &lease.saved_preview
            && saved == Some(name)
            && original.templates.get(name) != Some(tree)
        {
            return Err(err(
                "conflict",
                "The saved layout changed after it was previewed",
            ));
        }
        if new_tab {
            let arrangement = lease.fresh_arrangement(&original, preset, saved)?;
            return self.open_layout_as_tab(lease, &arrangement);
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
        if next != original {
            self.publish_layout_candidate(&original, next.clone())?;
            self.record_chosen_layout(&original, &next);
            self.emit("layout.changed", json!({"action": ACTION}));
        }
        Ok(placement_reply(
            json!({"tab":lease.tab.id,"overflow_tabs":overflow_tabs}),
            placement,
        ))
    }
}
