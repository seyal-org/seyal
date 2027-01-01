//! Layout actions: layout get/rects, schemes, master/stack, columns and templates.

use super::*;

impl Runtime {
    pub(super) fn modes_arms(self: &Arc<Self>, method: &str, p: Value) -> Result<Flow, ErrorBody> {
        let out = match method {
            "layout.get" => {
                let mut layout = Self::layout_json(&self.model.locked());
                if let Some(workspaces) = layout["model"]["workspaces"].as_array_mut() {
                    self.apply_workspace_color_view(workspaces);
                }
                return answer(layout);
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
                json!({"template":self.model.locked().template_cycle(&a.tab, n).map_err(le)?})
            }
            "layout.template.export" => {
                let a: Named = params(p)?;
                return answer(self.model.locked().template_export(&a.name).map_err(le)?);
            }
            "layout.scheme.set" => {
                let a: Scheme = params(p)?;
                let scheme = match a.scheme.as_str() {
                    "alternating" => InsertScheme::Alternating,
                    "spiral" => InsertScheme::Spiral,
                    "longest_side" => InsertScheme::LongestSide,
                    "aspect_sensitive" => InsertScheme::AspectSensitive,
                    _ => return Err(err("invalid_params", "unknown insertion scheme")),
                };
                self.model
                    .locked()
                    .set_insert_scheme(&a.tab, scheme)
                    .map_err(le)?;
                Value::Null
            }
            "layout.master_stack" => {
                let a: TabMaster = params(p)?;
                // Read before the model is locked: `settings` comes before `model` in the lock order.
                let default_min = self
                    .settings
                    .locked()
                    .get("mux.minimum_pane_cells")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(8) as u16;
                let lead = self.lead_pane(&a.tab);
                let mut model = self.model.locked();
                let top = match (a.cols, a.rows) {
                    (Some(c), Some(r)) => {
                        let min = a.min_cells.unwrap_or(default_min);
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
                    .set_master_stack_in(&a.tab, a.ratio, top, lead.as_deref())
                    .map_err(le)?;
                json!({"orientation": if top {"top"} else {"left"}})
            }
            "layout.columns" => {
                let a: TabWidth = params(p)?;
                self.model
                    .locked()
                    .set_columns(&a.tab, a.width)
                    .map_err(le)?;
                Value::Null
            }
            "layout.columns.scroll" => {
                let a: TabScroll = params(p)?;
                json!({"offset":self.model.locked().scroll_columns(&a.tab,a.offset).map_err(le)?})
            }
            "layout.rects" => {
                let a: Grid = params(p)?;
                let m = self.model.locked();
                json!(
                    m.tab_rects_for_grid(&a.tab, a.cols, a.rows)
                        .map_err(le)?
                        .into_iter()
                        .map(|(pane, rect)| json!({"pane":pane,"rect":rect}))
                        .collect::<Vec<_>>()
                )
            }
            "layout.template.save" => {
                let a: SaveTemplate = params(p)?;
                let mut model = self.model.locked();
                if a.create_if_absent == Some(true) && model.templates.contains_key(&a.name) {
                    return Err(err(
                        "conflict",
                        format!("layout template “{}” already exists", a.name),
                    ));
                }
                model.template_save(&a.name, &a.tab).map_err(le)?;
                Value::Null
            }
            "layout.template.list" => {
                return answer(json!(
                    self.model.locked().templates.keys().collect::<Vec<_>>()
                ));
            }
            "layout.template.load" => {
                let a: NamedTab = params(p)?;
                self.model
                    .locked()
                    .template_load(&a.name, &a.tab)
                    .map_err(le)?;
                Value::Null
            }
            "layout.template.delete" => {
                let a: Named = params(p)?;
                self.model.locked().template_delete(&a.name).map_err(le)?;
                Value::Null
            }
            other => return Err(err("unknown_method", format!("no action {other}"))),
        };
        Ok(Flow::Settled(out))
    }
}
