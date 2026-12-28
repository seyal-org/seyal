//! Layout actions on the workspace/tab/pane model. Each action runs in one of four groups; a
//! mutating one then settles topology, saves the model and emits `<kind>.changed`.

use super::*;

mod args;
mod modes;
mod pane_edit;
mod pane_focus;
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

pub(super) fn le(e: LayoutError) -> ErrorBody {
    e.into_error()
}

pub(crate) fn handles(method: &str) -> bool {
    matches!(
        method,
        "layout.get"
            | "pane.cycle"
            | "tab.select"
            | "tab.history"
            | "pane.focus_previous"
            | "layout.template.cycle"
            | "pane.detach"
            | "pane.attach"
            | "pane.focus_directional"
            | "pane.resize"
            | "pane.balance"
            | "pane.swap"
            | "pane.retile"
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
            | "pane.move"
            | "tab.move"
            | "layout.template.export"
            | "layout.scheme.set"
            | "pane.rotate_split"
            | "layout.master_stack"
            | "layout.columns"
            | "layout.columns.scroll"
            | "pane.split_preselect"
            | "tab.set_gap"
            | "pane.resize_percent"
            | "pane.resize_cells"
            | "pane.reorder"
            | "layout.rects"
            | "pane.close_others"
            | "pane.split_auto"
            | "pane.broadcast_text"
            | "layout.template.save"
            | "layout.template.list"
            | "layout.template.load"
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
        let mut model = serde_json::to_value(m).unwrap_or(Value::Null);
        // Objectives are private per-pane text. Callers must name one pane through the targeted
        // pane.objective.get action; broad topology reads never carry the retained text.
        if let Some(panes) = model["panes"].as_array_mut() {
            for pane in panes {
                if let Some(object) = pane.as_object_mut() {
                    object.remove("objective");
                }
            }
        }
        json!({"model": model, "rects": tabs.into_iter().map(|(t, r)| (t, r.into_iter().map(|(p, r)| json!({"pane": p, "rect": r})).collect::<Vec<_>>())).collect::<std::collections::BTreeMap<_, _>>()})
    }

    pub(super) fn layout_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        let shape_before = self.model.locked().shapes();
        let before = self.layout_before(method);
        let out = match self.layout_route(method, p)? {
            Flow::Plain(v) => return Ok(v),
            Flow::Settled(v) => v,
        };
        if method != "layout.rects" {
            if method != "tab.history" {
                self.model.locked().remember_active_tab();
            }
            // A change of topology equalizes (per layout.autobalance) and ends a zoom; a drag
            // resize or anything that leaves the shape alone keeps the ratios as they are.
            let default = self
                .settings
                .locked()
                .get("layout.autobalance")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            self.model.locked().settle_topology(&shape_before, default);
            self.save_layout();
            if self.layout_changed(&before) {
                let kind = method.split_once('.').map_or(method, |(kind, _)| kind);
                self.emit(&format!("{kind}.changed"), json!({"action": method}));
            }
        }
        Ok(out)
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
            | "layout.template.cycle"
            | "layout.template.export"
            | "layout.scheme.set"
            | "layout.master_stack"
            | "layout.columns"
            | "layout.columns.scroll"
            | "layout.rects"
            | "layout.template.save"
            | "layout.template.list"
            | "layout.template.load"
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
            | "tab.move"
            | "tab.set_gap"
            | "workspace.create"
            | "workspace.activate"
            | "tab.activate"
            | "workspace.close"
            | "tab.create"
            | "tab.close_others"
            | "tab.close" => self.ws_tab_arms(method, p),
            "pane.resize"
            | "pane.balance"
            | "pane.swap"
            | "pane.retile"
            | "pane.move"
            | "pane.rotate_split"
            | "pane.split_preselect"
            | "pane.resize_percent"
            | "pane.resize_cells"
            | "pane.reorder"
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
