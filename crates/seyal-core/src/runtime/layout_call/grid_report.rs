//! `layout.report_grid`: the window says how many cells a tab really has.
//!
//! The placement guard used to infer this from PTY resizes. A window that knows the real grid
//! reports it once, when it changes. Only the person's window may: a tool that could lower or
//! raise it would move the size limits it is held to.

use super::*;

pub(in crate::runtime) const ACTION: &str = "layout.report_grid";
pub(in crate::runtime) const SPEC: ActionSpec = ActionSpec {
    name: ACTION,
    description: "The person's window reports the grid of a tab (columns and rows of the whole tab area), which the placement guard then uses. Refused for a tool",
    scope: "control",
    params: "{tab:string,columns:int,rows:int}",
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    tab: String,
    columns: u16,
    rows: u16,
}

impl Runtime {
    pub(in crate::runtime) fn report_grid(&self, p: Value) -> CallResult {
        let a: Report = params(p)?;
        if !crate::access::acts_for_person(&crate::access::current()) {
            return Err(err("denied", "only the person's window reports a grid"));
        }
        if a.columns == 0 || a.rows == 0 || a.columns > 1024 || a.rows > 1024 {
            return Err(err("invalid_params", "columns and rows are 1 to 1024"));
        }
        if self.model.locked().tab_ref(&a.tab).is_err() {
            return Err(err("not_found", "The tab is no longer open"));
        }
        self.store_reported_grid(&a.tab, (a.columns, a.rows));
        Ok(json!({"tab": a.tab, "columns": a.columns, "rows": a.rows}))
    }
}
