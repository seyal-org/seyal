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

pub(super) use list::State;
