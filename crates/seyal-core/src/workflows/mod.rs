//! Saved workflows, their action contract, and Core-owned execution.
//! Steps run in individual children. Only child exit evidence can complete a step; a lost
//! child leaves an Unknown attempt. Secret bindings never go to an existing pane.
pub(crate) mod actions;
mod child;
mod execute;
mod fill;
mod import;
mod lexer;
mod library;
mod model;
mod pane_run;
mod records;
mod run;
mod save_approval;
mod target;
mod trust;
mod yaml;

#[cfg(test)]
mod pane_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_actions;
#[cfg(test)]
#[path = "p27_tests.rs"]
mod tests_p27;
