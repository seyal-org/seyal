//! The row menu (⌘K): what a highlighted row can do, read from the catalogue's `row` entries and
//! the registry, so a client lists the same items a script could run. Each item is one typed
//! action; the row's own identity fills the parameter that refers to its kind.

use serde_json::{Value, json};

use crate::{
    presentation::ROW_KINDS,
    runtime::{ACTIONS, CallResult, Runtime, err},
};

/// The parameter of `spec` that names a row of `kind` (`name` for a layout, `agent` for an agent).
pub(crate) fn subject_param(spec: &crate::runtime::ActionSpec, kind: &str) -> Option<String> {
    crate::schema::parse(spec.params)
        .into_iter()
        .find(|a| {
            a.choices.is_empty() && crate::schema::reference_kind(spec.name, &a.name) == Some(kind)
        })
        .map(|a| a.name)
}

impl Runtime {
    /// `actions.search {row: kind}`: the items of the menu of a row of `kind`, in menu order.
    /// Each result is the action's brief row plus `row`: the item's title, description, the
    /// parameter the row fills (`param`), the values the item decides (`preset`) and whether it
    /// destroys something (`destructive`, from the action's declared effect). `available` says
    /// whether it can run now for the asking caller; `context` supplies the other targets.
    pub(super) fn row_menu(
        &self,
        kind: &str,
        context: &serde_json::Map<String, Value>,
        scopes: Option<&[String]>,
        only_available: bool,
    ) -> CallResult {
        if !ROW_KINDS.contains(&kind) {
            return Err(err(
                "invalid_params",
                format!("row must be one of {ROW_KINDS:?}"),
            ));
        }
        let user = crate::presentation::user_overrides();
        let caller = crate::access::current();
        let mut items: Vec<(i64, usize, Value)> = Vec::new();
        for spec in ACTIONS.iter() {
            let shown = crate::presentation::resolve(spec, &user);
            let Some(param) = subject_param(spec, kind) else {
                continue;
            };
            for (at, entry) in shown.rows.iter().filter(|e| e.kind == kind).enumerate() {
                let why = self.listing_unavailable(&caller, spec, context, scopes, Some(&param));
                if only_available && why.is_some() {
                    continue;
                }
                let destroys = crate::policy::of(spec)
                    .is_some_and(|p| p.effect == crate::policy::Effect::Destroy);
                // The full row, so a client can build the form for what the row does not decide.
                let mut row = crate::schema::describe_with(spec, "core", &shown);
                row["available"] = json!(why.is_none());
                row["unavailable_reason"] = json!(why.as_ref().map(|w| w.1.clone()));
                row["unavailable_code"] = json!(why.as_ref().map(|w| w.0));
                row["row"] = json!({
                    "kind": kind, "title": entry.title, "description": entry.description,
                    "param": param, "preset": entry.preset, "destructive": destroys,
                });
                items.push((entry.rank, shown.order * 8 + at, row));
            }
        }
        items.sort_by_key(|(rank, at, _)| (*rank, *at));
        let results: Vec<Value> = items.into_iter().map(|i| i.2).collect();
        Ok(json!({"matches": results.len(), "results": results}))
    }
}
