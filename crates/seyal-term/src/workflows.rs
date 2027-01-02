//! The workflows list: what this Mac and the project keep, found by name or by command, and run
//! in a pane of their own. Every step is a typed `workflow.*` action; this window decides nothing
//! a workflow may do. It is built in stages (`PLAN.md`: P32): the list with its row menu, then the
//! card that asks for values and shows the exact commands; what a run shows and saving follow.

use super::*;

#[path = "workflows/ask.rs"]
mod ask;
#[path = "workflows/ask_draw.rs"]
mod ask_draw;
#[path = "workflows/ask_input.rs"]
mod ask_input;
#[cfg(test)]
#[path = "workflows/ask_tests.rs"]
mod ask_tests;
#[path = "workflows/lines.rs"]
mod lines;
#[path = "workflows/list.rs"]
mod list;
#[path = "workflows/list_draw.rs"]
mod list_draw;
#[path = "workflows/list_input.rs"]
mod list_input;
#[cfg(test)]
#[path = "workflows/list_tests.rs"]
mod list_tests;
#[path = "workflows/model.rs"]
mod model;
#[path = "workflows/row_menu.rs"]
mod row_menu;
#[path = "workflows/run_card.rs"]
mod run_card;
#[cfg(test)]
#[path = "workflows/run_card_tests.rs"]
mod run_card_tests;
#[path = "workflows/save.rs"]
mod save;
#[path = "workflows/save_draw.rs"]
mod save_draw;
#[path = "workflows/save_input.rs"]
mod save_input;
#[cfg(test)]
#[path = "workflows/save_tests.rs"]
mod save_tests;

pub(super) use list::State;

/// The palette's worker asks for the workflows that fit what is typed, beside the commands.
pub(super) fn palette_read(
    worker: &mut dispatch::ServiceWorker,
    query: &str,
    project: Option<&str>,
) -> Value {
    if query.is_empty() {
        return Value::Null;
    }
    let mut params = json!({"query": query, "limit": 6});
    if let Some(project) = project {
        params["project"] = json!(project);
    }
    worker.call("workflow.list", params).unwrap_or(Value::Null)
}

/// Palette rows for what `palette_read` found: a workflow is a row of its own kind, run by the
/// list it comes from.
pub(super) fn palette_rows(reply: &Value) -> Vec<Value> {
    reply["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(model::Item::read)
        .map(|item| {
            json!({
                "kind": "workflow",
                "key": format!("workflow:{}:{}", item.project.as_deref().unwrap_or(""), item.id),
                "title": item.name, "name": item.name, "group": "Workflows", "section": "Workflows",
                "description": item.summary(), "icon": "run", "available": true,
                "workflow": item.selector(),
            })
        })
        .collect()
}

impl App {
    /// A workflow chosen in the palette: the list opens on it and acts as Return does there.
    pub(in crate::app) fn open_workflow_row(&mut self, row: &Value) {
        let id = row["workflow"]["id"].as_str().unwrap_or("").to_owned();
        let project = row["workflow"]["project"].as_str().map(str::to_owned);
        self.set_overlay(Overlay::None);
        self.open_workflows_with(None, Some((id, project)));
    }
}
