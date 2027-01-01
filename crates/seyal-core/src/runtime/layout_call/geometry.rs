//! Model-only edits that can put panes in a smaller rectangle.

use super::*;

pub(in crate::runtime) const GEOMETRY_ACTIONS: &[&str] = &[
    "pane.resize",
    "pane.balance",
    "pane.swap",
    "pane.retile",
    "pane.move",
    "pane.rotate_split",
    "pane.resize_percent",
    "pane.resize_cells",
    "pane.reorder",
    "layout.template.cycle",
    "layout.master_stack",
    "layout.columns",
    "layout.template.load",
    "tab.move",
    "tab.set_gap",
    "pane.break_out",
    "pane.nudge",
    "pane.float",
    "pane.dock",
    "pane.float_rect",
    "pane.float_toggle",
    "pane.resize_edge",
    "layout.columns.cycle",
    "layout.move",
];

pub(super) struct GeometryInputs {
    minimum_cells: u16,
    lead: Option<String>,
    column_presets: Vec<f32>,
}

impl Runtime {
    pub(super) fn geometry_inputs(&self, method: &str, p: &Value) -> GeometryInputs {
        let minimum_cells = if matches!(
            method,
            "pane.resize_cells"
                | "pane.resize_percent"
                | "pane.resize_edge"
                | "layout.master_stack"
        ) {
            self.setting_u64("mux.minimum_pane_cells", 8) as u16
        } else {
            8
        };
        let lead = if method == "layout.master_stack" {
            p["tab"].as_str().and_then(|tab| self.lead_pane(tab))
        } else {
            None
        };
        let column_presets = if method == "layout.columns.cycle" {
            self.setting_str("mux.column_presets")
                .split(',')
                .filter_map(|preset| preset.trim().parse::<f32>().ok())
                .filter(|width| (0.2..=1.0).contains(width))
                .collect()
        } else {
            Vec::new()
        };
        GeometryInputs {
            minimum_cells,
            lead,
            column_presets,
        }
    }

    pub(super) fn geometry_edit(
        &self,
        model: &mut Model,
        method: &str,
        p: Value,
        inputs: GeometryInputs,
    ) -> CallResult {
        let out = match method {
            "pane.resize" => {
                let a: PaneRatio = params(p)?;
                model.resize(&a.pane, a.ratio).map_err(le)?;
                Value::Null
            }
            "pane.balance" => {
                let a: TabOnly = params(p)?;
                model.balance(&a.tab).map_err(le)?;
                Value::Null
            }
            "pane.swap" => {
                let a: Swap = params(p)?;
                model.swap_panes(&a.a, &a.b).map_err(le)?;
                Value::Null
            }
            "pane.retile" => {
                let a: PaneRetile = params(p)?;
                model.retile_pane(&a.pane, &a.target, &a.edge).map_err(le)?;
                Value::Null
            }
            "pane.move" => {
                let a: PaneTab = params(p)?;
                model.move_pane(&a.pane, &a.tab).map_err(le)?;
                Value::Null
            }
            "pane.rotate_split" => {
                let a: P = params(p)?;
                model.rotate_split(&a.pane).map_err(le)?;
                Value::Null
            }
            "pane.resize_percent" => {
                let a: PercentResize = params(p)?;
                let min = a.min_cells.unwrap_or(inputs.minimum_cells);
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
                let ratio = model
                    .resize_percent(&a.pane, percent, a.available_cells, min)
                    .map_err(le)?;
                // The size asked for, and the size got when the minimum cells held it back.
                let cells = (ratio * a.available_cells as f32).round() as u16;
                json!({"ratio":ratio,"requested_percent":percent,"actual_percent":(ratio*100.).round(),
                    "cells":cells,"constrained":(ratio*100.).round() as i32 != percent as i32})
            }
            "pane.resize_cells" => {
                let a: CellResize = params(p)?;
                let min = a.min_cells.unwrap_or(inputs.minimum_cells);
                let ratio = model
                    .resize_cells(&a.pane, a.cells, a.available_cells, min)
                    .map_err(le)?;
                json!({"ratio":ratio})
            }
            "pane.reorder" => {
                let a: PaneIndex = params(p)?;
                model.reorder_pane(&a.pane, a.index).map_err(le)?;
                Value::Null
            }
            "layout.template.cycle" => {
                #[derive(Deserialize)]
                struct A {
                    tab: String,
                    direction: String,
                }
                let a: A = params(p)?;
                let n = match a.direction.as_str() {
                    "next" => 1,
                    "previous" => -1,
                    _ => {
                        return Err(err("invalid_params", "direction must be next or previous"));
                    }
                };
                json!({"template":model.template_cycle(&a.tab, n).map_err(le)?})
            }
            "layout.master_stack" => {
                let a: TabMaster = params(p)?;
                let top = match (a.cols, a.rows) {
                    (Some(c), Some(r)) => {
                        let min = a.min_cells.unwrap_or(inputs.minimum_cells);
                        let tab = model.tab_ref(&a.tab).map_err(le)?;
                        let on = tab.layout_mode == crate::layout::LayoutMode::MasterStack;
                        let toggling_off = on && (tab.master_ratio - a.ratio).abs() < f32::EPSILON;
                        // An existing master-stack keeps its orientation; turning it off needs
                        // no fit check, turning it on or changing the ratio does.
                        let existing_top = matches!(
                            &tab.root,
                            Some(crate::layout::Node::Split {
                                dir: crate::layout::Dir::Down,
                                ..
                            })
                        );
                        let orientation = if on {
                            if existing_top { "top" } else { "left" }
                        } else {
                            a.orientation.as_deref().unwrap_or("auto")
                        };
                        if toggling_off {
                            false
                        } else {
                            model
                                .master_stack_fit(&a.tab, a.ratio, (c, r), min, orientation)
                                .map_err(le)?
                        }
                    }
                    (None, None) => false,
                    _ => {
                        return Err(err("invalid_params", "give both cols and rows, or neither"));
                    }
                };
                model
                    .set_master_stack_in(&a.tab, a.ratio, top, inputs.lead.as_deref())
                    .map_err(le)?;
                json!({"orientation": if top {"top"} else {"left"}})
            }
            "layout.columns" => {
                let a: TabWidth = params(p)?;
                model.set_columns(&a.tab, a.width).map_err(le)?;
                Value::Null
            }
            "layout.template.load" => {
                let a: NamedTab = params(p)?;
                model.template_load(&a.name, &a.tab).map_err(le)?;
                Value::Null
            }
            "tab.move" => {
                let a: TabWorkspace = params(p)?;
                model.move_tab(&a.tab, &a.workspace).map_err(le)?;
                Value::Null
            }
            "tab.reorder" => {
                let a: TabIndex = params(p)?;
                model.reorder_tab(&a.tab, a.index).map_err(le)?;
                Value::Null
            }
            "tab.set_gap" => {
                let a: Gap = params(p)?;
                model.set_gap_cells(&a.tab, a.gap_cells).map_err(le)?;
                Value::Null
            }
            _ => {
                return self.layout_ext_geometry(
                    model,
                    method,
                    p,
                    inputs.minimum_cells,
                    inputs.column_presets,
                );
            }
        };
        Ok(out)
    }
}
