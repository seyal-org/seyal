//! Workspace domain: the key map and key actions, multiplexer commands, config actions and views.

pub(crate) mod config;
pub(crate) mod config_calls;
pub(crate) mod keyimport;
pub(crate) mod keyimport_map;
pub(crate) mod keyimport_plan;
pub(crate) mod keymap;
mod keypreset_tmux;
pub(crate) mod keys;
pub(crate) mod mux;
pub(crate) mod row_menu;
pub(crate) mod scopes;
pub mod views;
