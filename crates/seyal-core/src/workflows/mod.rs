//! Standalone workflow domain; stage two connects this to the action registry.
//! Dispatch is one step per executor-owned child process. An existing pane cannot acquire
//! secret bindings through PTY input; it must refuse that handoff. There is no joined-step
//! wrapper: without authenticated shell reports an ambiguous result is Unknown for its attempt.
mod fill;
mod import;
mod lexer;
mod model;
mod run;
mod store;
mod trust;
mod yaml;

#[cfg(test)]
mod tests;
