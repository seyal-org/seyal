//! The workflows list: what this Mac and the project keep, found by name or by command, and run
//! in a pane of their own. Every step is a typed `workflow.*` action; this window decides nothing
//! a workflow may do. It is built in stages (`docs`: P32): this one is the list, its row menu and
//! the run of a workflow that asks nothing.

use super::*;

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
