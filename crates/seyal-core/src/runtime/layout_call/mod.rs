//! Layout actions on the workspace/tab/pane model. Each action runs in one of four groups; a
//! mutating one then settles topology, saves the model and emits `<kind>.changed`.

use super::*;

mod args;
mod geometry;
mod modes;
pub(super) mod move_action;
mod pane_edit;
mod pane_focus;
mod reopen_guard;
mod ws_tab;

use args::*;

/// What a group did with an action.
pub(super) enum Flow {
    /// A mutation: settle topology, persist and announce.
    Settled(Value),
    /// A read, or an early answer: return as is.
    Plain(Value),
}

fn answer(v: Value) -> Result<Flow, ErrorBody> {
    Ok(Flow::Plain(v))
}

fn placement_reply(
    mut out: Value,
    placement: Option<crate::agents::lifecycle::PlacementResult>,
) -> Value {
    if let Some(mut placement) = placement {
        if let Some(pane) = out["pane"].as_str() {
            placement.set_pane(pane);
        }
        out["placement"] = json!(placement);
    }
    out
}

pub(super) fn le(e: LayoutError) -> ErrorBody {
    e.into_error()
}

pub(super) fn is_geometry_edit(method: &str) -> bool {
    geometry::GEOMETRY_ACTIONS.contains(&method)
}

pub(crate) fn handles(method: &str) -> bool {
    is_geometry_edit(method)
        || matches!(
            method,
            "pane.new"
                | "layout.get"
                | "pane.cycle"
                | "tab.select"
                | "tab.history"
                | "pane.focus_previous"
                | "pane.detach"
                | "pane.attach"
                | "pane.focus_directional"
                | "tab.rename"
                | "tab.navigate"
                | "tab.reorder"
                | "workspace.collapse"
                | "workspace.slot"
                | "workspace.activate_slot"
                | "pane.title"
                | "pane.objective.get"
                | "pane.objective.set"
                | "pane.objective.clear"
                | "pane.multifocus"
                | "layout.template.export"
                | "layout.scheme.set"
                | "layout.columns.scroll"
                | "pane.split_preselect"
                | "layout.rects"
                | "pane.close_others"
                | "pane.split_auto"
                | "pane.broadcast_text"
                | "layout.template.save"
                | "layout.template.list"
                | "layout.template.delete"
                | "workspace.create"
                | "workspace.activate"
                | "tab.activate"
                | "workspace.close"
                | "tab.create"
                | "tab.close_others"
                | "tab.close"
                | "pane.restore"
                | "pane.split"
                | "pane.close"
                | "pane.terminate"
                | "pane.reopen"
                | "pane.focus"
                | "pane.zoom"
        )
}

impl Runtime {
    fn layout_json(m: &Model) -> Value {
        let tabs: Vec<_> = m
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter())
            .map(|t| (t.id.clone(), m.tab_rects(&t.id).unwrap_or_default()))
            .collect();
        let model = m.public_layout();
        json!({"model": model, "rects": tabs.into_iter().map(|(t, r)| (t, r.into_iter().map(|(p, r)| json!({"pane": p, "rect": r})).collect::<Vec<_>>())).collect::<std::collections::BTreeMap<_, _>>()})
    }

    pub(super) fn layout_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        if method == "pane.new" {
            return self.pane_new(p);
        }
        let shape_before = self.model.locked().shapes();
        let before = self.layout_before(method);
        let exact = method == "layout.move";
        let flow = if exact {
            self.move_layout(p)?
        } else if is_geometry_edit(method) {
            self.apply_geometry(method, p)?
        } else {
            self.layout_route(method, p)?
        };
        let out = match flow {
            Flow::Plain(v) => return Ok(v),
            Flow::Settled(v) => v,
        };
        if matches!(method, "tab.create" | "workspace.activate_slot") {
            let opened = if method == "tab.create" {
                &out
            } else {
                &out["shell"]
            };
            if let (Some(tab), Some(session)) = (opened["tab"].as_str(), opened["session"].as_str())
            {
                self.seed_placement_grid(tab, session);
            }
        }
        if method != "layout.rects" {
            if method != "tab.history" {
                self.model.locked().remember_active_tab();
            }
            // A change of topology equalizes (per layout.autobalance) and ends a zoom; a drag
            // resize or anything that leaves the shape alone keeps the ratios as they are.
            if !exact {
                let default = self.autobalance();
                self.model.locked().settle_topology(&shape_before, default);
            }
            self.save_layout();
            if self.layout_changed(&before) {
                let kind = method.split_once('.').map_or(method, |(kind, _)| kind);
                self.emit(&format!("{kind}.changed"), json!({"action": method}));
            }
        }
        Ok(out)
    }

    fn apply_geometry(&self, method: &str, p: Value) -> Result<Flow, ErrorBody> {
        let inputs = self.geometry_inputs(method, &p);
        if !crate::agents::lifecycle::tool_placement() {
            let out = self.geometry_edit(&mut self.model.locked(), method, p, inputs)?;
            return Ok(Flow::Settled(out));
        }
        let original = self.model.locked().clone();
        let mut edited = original.clone();
        let mut out = self.geometry_edit(&mut edited, method, p, inputs)?;
        let mut settled = edited.clone();
        settled.settle_topology(&original.shapes(), self.autobalance());
        let placement = self.placement_guard(&original, &settled, Default::default());
        if let Some(placement) = placement {
            if placement.refused() {
                return answer(json!({"placement": placement}));
            }
            if out.is_null() {
                out = json!({});
            }
            out["placement"] = json!(placement);
        }
        self.publish_layout_candidate(&original, edited)?;
        Ok(Flow::Settled(out))
    }

    fn publish_layout_candidate(&self, original: &Model, edited: Model) -> Result<(), ErrorBody> {
        let mut current = self.model.locked();
        if *current != *original {
            return Err(err(
                "conflict",
                "layout changed during the edit; re-read it and retry",
            ));
        }
        *current = edited;
        Ok(())
    }

    /// Model edits that would otherwise reach a process or the undo queue are previewed
    /// before the side effect. The preview shares the same size policy as geometry edits.
    fn preview_layout_edit(
        &self,
        grid: Option<(u16, u16)>,
        edit: impl FnOnce(&mut Model) -> Result<Option<String>, ErrorBody>,
    ) -> Result<Option<crate::agents::lifecycle::PlacementResult>, ErrorBody> {
        if !crate::agents::lifecycle::tool_placement() {
            return Ok(None);
        }
        let original = self.model.locked().clone();
        let mut candidate = original.clone();
        // Temporary IDs must never extend the durable reservation.
        candidate.limit_ids(std::sync::Arc::new(Ok));
        let pane = edit(&mut candidate)?;
        candidate.settle_topology(&original.shapes(), self.autobalance());
        Ok(self.placement_guard(
            &original,
            &candidate,
            crate::agents::lifecycle::PlacementProbe {
                pane: pane.as_deref(),
                grid,
            },
        ))
    }

    pub(crate) fn preview_pane_placement(
        &self,
        grid: Option<(u16, u16)>,
        edit: impl FnOnce(&mut Model, &str) -> Result<String, ErrorBody>,
    ) -> Result<Option<crate::agents::lifecycle::PlacementResult>, ErrorBody> {
        self.preview_layout_edit(grid, |model| edit(model, "").map(Some))
    }

    fn preview_pane_removal(
        &self,
        pane: &str,
        check_owner: bool,
    ) -> Result<Option<crate::agents::lifecycle::PlacementResult>, ErrorBody> {
        self.preview_layout_edit(None, |model| {
            let record = model
                .panes
                .iter()
                .find(|record| record.id == pane)
                .ok_or_else(|| err("not_found", format!("no pane {pane}")))?;
            if check_owner {
                self.check_owned_pane(record)?;
            }
            model.close_pane(pane).map_err(le)?;
            Ok(None)
        })
    }

    pub(crate) fn preview_first_workspace_pane(
        &self,
    ) -> Result<Option<crate::agents::lifecycle::PlacementResult>, ErrorBody> {
        self.preview_pane_placement(None, |model, session| {
            let workspace = model.create_workspace("main").map_err(le)?;
            model
                .create_tab_with_default(&workspace, None, "tab", session)
                .map(|(_, pane)| pane)
                .map_err(le)
        })
    }

    /// The layout before `method`, for [`Self::layout_changed`]. A copy of the whole model, so it is
    /// taken of a `repeatable` action only: one that changed nothing was sent again, and is not
    /// announced or counted as an edit. What the others do is not all in the model.
    pub(crate) fn layout_before(&self, method: &str) -> Option<Model> {
        let policy = crate::policy::of_name(method)?;
        (policy.idempotency == crate::policy::Idempotency::Repeatable)
            .then(|| self.model.locked().clone())
    }

    /// Whether an action left the layout other than `before`; true when that was not kept.
    pub(crate) fn layout_changed(&self, before: &Option<Model>) -> bool {
        before.as_ref().is_none_or(|b| *self.model.locked() != *b)
    }

    fn layout_route(self: &Arc<Self>, method: &str, p: Value) -> Result<Flow, ErrorBody> {
        match method {
            "layout.get"
            | "layout.template.export"
            | "layout.scheme.set"
            | "layout.columns.scroll"
            | "layout.rects"
            | "layout.template.save"
            | "layout.template.list"
            | "layout.template.delete" => self.modes_arms(method, p),
            "pane.cycle"
            | "pane.focus_previous"
            | "pane.detach"
            | "pane.attach"
            | "pane.focus_directional"
            | "pane.title"
            | "pane.objective.get"
            | "pane.objective.set"
            | "pane.objective.clear"
            | "pane.multifocus"
            | "pane.focus"
            | "pane.zoom" => self.pane_focus_arms(method, p),
            "tab.select"
            | "tab.history"
            | "tab.rename"
            | "tab.navigate"
            | "tab.reorder"
            | "workspace.collapse"
            | "workspace.slot"
            | "workspace.activate_slot"
            | "workspace.create"
            | "workspace.activate"
            | "tab.activate"
            | "workspace.close"
            | "tab.create"
            | "tab.close_others"
            | "tab.close" => self.ws_tab_arms(method, p),
            "pane.split_preselect"
            | "pane.close_others"
            | "pane.split_auto"
            | "pane.broadcast_text"
            | "pane.restore"
            | "pane.split"
            | "pane.close"
            | "pane.terminate"
            | "pane.reopen" => self.pane_edit_arms(method, p),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    #[test]
    fn every_layout_action_declares_how_it_reaches_the_placement_guard() {
        // Geometry routes through apply_geometry. Launch/reopen/removal paths check a
        // candidate before their side effect. pane.new delegates to a checked launch.
        let preflight = [
            "pane.new",
            "pane.split",
            "pane.split_auto",
            "pane.attach",
            "pane.reopen",
            "pane.detach",
            "pane.close",
            "pane.terminate",
            "tab.create",
            "workspace.activate_slot",
        ];
        let no_geometry = [
            "layout.get",
            "layout.rects",
            "layout.columns.scroll",
            "layout.scheme.set",
            "layout.template.delete",
            "layout.template.export",
            "layout.template.list",
            "layout.template.save",
            "pane.broadcast_text",
            "pane.capture",
            "pane.close_others",
            "pane.cycle",
            "pane.focus",
            "pane.focus_directional",
            "pane.focus_previous",
            "pane.icon",
            "pane.multi_copy",
            "pane.multi_search",
            "pane.report",
            "pane.snapshot_at",
            "pane.subagent",
            "pane.timeline",
            "pane.timeline_clear",
            "tab.broadcast",
            "pane.multifocus",
            "pane.neighbors",
            "pane.objective.clear",
            "pane.objective.get",
            "pane.objective.set",
            "pane.restore",
            "pane.reveal",
            "pane.split_preselect",
            "pane.split_preview",
            "pane.title",
            "pane.titles",
            "pane.zoom",
            "pane.zoom_toggle",
            "sidebar.rows",
            "tab.activate",
            "tab.autobalance",
            "tab.close",
            "tab.close_others",
            "tab.get",
            "tab.history",
            "tab.list",
            "tab.navigate",
            "tab.rename",
            "tab.reorder",
            "tab.select",
            "workspace.activate",
            "workspace.close",
            "workspace.collapse",
            "workspace.create",
            "workspace.defaults",
            "workspace.get",
            "workspace.list",
            "workspace.rename",
            "workspace.slot",
        ];
        let layout_action = |method: &str| {
            method.split_once('.').is_some_and(|(family, _)| {
                matches!(family, "layout" | "pane" | "tab" | "workspace")
            }) || method == "sidebar.rows"
        };
        for action in crate::runtime::ACTIONS
            .iter()
            .filter(|action| layout_action(action.name))
        {
            let method = action.name;
            let routes = [
                is_geometry_edit(method),
                preflight.contains(&method),
                no_geometry.contains(&method),
            ];
            assert_eq!(
                routes.into_iter().filter(|r| *r).count(),
                1,
                "{method}: list exactly one placement route; check any new or smaller pane"
            );
        }
        for method in preflight.into_iter().chain(no_geometry) {
            assert!(
                crate::runtime::ACTIONS
                    .iter()
                    .any(|action| action.name == method),
                "stale layout action {method}"
            );
        }
    }
}
