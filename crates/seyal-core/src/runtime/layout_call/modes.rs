//! Layout actions: layout get/rects, schemes, master/stack, columns and templates.

use super::*;

#[derive(Deserialize)]
struct DeleteTemplate {
    name: String,
    lease: Option<String>,
}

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
            "layout.template.delete" => {
                let a: DeleteTemplate = params(p)?;
                self.delete_layout_template(&a.name, a.lease.as_deref())?;
                Value::Null
            }
            other => return Err(err("unknown_method", format!("no action {other}"))),
        };
        Ok(Flow::Settled(out))
    }
}
