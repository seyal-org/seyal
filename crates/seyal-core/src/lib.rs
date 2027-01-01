//! seyal-core: headless execution runtime. No GUI or GPU dependencies.

// A panic in the runtime takes a session, or the daemon, with it: library code returns errors, and
// locks recover from poisoning (`sync::LockExt`). Tests may unwrap.
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

/// Clears the poison on each listed mutex that has it and pushes its name to `$out`. A lock is
/// poisoned when a thread panicked while holding it; the panic was contained, so the lock is made
/// usable again and the repair is reported (state that operation touched may be inconsistent).
#[macro_export]
macro_rules! unpoison {
    ($out:ident, $($name:literal => $m:expr),+ $(,)?) => {
        $( if $m.is_poisoned() { $m.clear_poison(); $out.push($name); } )+
    };
}

/// Declares modules that exist only with the `runtime` feature (see Cargo.toml).
macro_rules! runtime_modules {
    ($($vis:vis mod $name:ident;)*) => { $( #[cfg(feature = "runtime")] $vis mod $name; )* };
}

// Re-exports of the contract and client crates: always built, so existing paths keep working.
pub mod client;
pub mod engine;
pub mod lru;
pub mod proto;
pub mod screen_client;
pub mod socket;
pub mod sync;
// Lets `tests/common` name this crate the way the integration tests do, when unit tests include it.
#[cfg(test)]
extern crate self as seyal_core;
/// Private roots and exact-path cleanup for unit tests (the same code as `tests/common`).
#[cfg(all(test, feature = "runtime"))]
#[path = "../tests/common/mod.rs"]
mod test_support;

// Runtime: the in-process execution engine.
runtime_modules! {
    pub mod access;
    mod access_notice;
    mod activity;
    pub mod agent;
    mod agent_wait;
    pub mod agent_cli;
    pub mod agents;
    mod agents_api;
    pub mod api_schema;
    pub mod approvals;
    mod approval_review;
    pub mod browser;
    pub mod bulk;
    pub mod childenv;
    pub(crate) mod managed_service;
    pub mod completion;
    pub mod ctl_cfg;
    pub mod daemon;
    pub mod embedded;
    pub mod events;
    mod grant_work;
    pub mod gitsafe;
    pub mod hooks;
    pub mod integrations;
    pub mod job_spool;
    pub mod jobs;
    mod keyactions;
    mod kube;
    mod running;
    mod runs_io;
    pub mod layout;
    pub mod limits;
    mod layout_api;
    pub mod mcp;
    mod mcp_tools;
    mod consent;
    pub mod device_policy;
    mod pane_env;
    mod pane_route;
    mod pane_peer;
    mod pane_new;
    mod agent_path;
    mod cli_link;
    mod orch_skill;
    mod orch_view;
    mod pane_spawn;
    pub mod packs;
    pub mod paging;
    pub mod policy;
    mod power;
    pub mod statelock;
    mod policy_retry;
    mod policy_table;
    mod panel_api;
    pub mod lockrank;
    pub mod platform;
    pub mod plugins;
    pub mod persistence;
    pub mod peer;
    pub mod pool;
    pub mod presentation;
    pub mod private;
    pub mod profiles;
    pub mod pty;
    mod pty_input;
    pub mod redact;
    pub mod remote;
    pub mod requests;
    pub mod roots;
    pub mod runtime;
    pub mod schema;
    pub mod screen_sync;
    pub mod server;
    pub mod security;
    pub mod service;
    pub mod session;
    pub mod settings;
    pub(crate) mod settings_meta;
    pub mod seyalctl;
    pub mod shell_integ;
    pub mod standalone;
    pub mod store_schema;
    pub(crate) mod store_writer;
    pub mod system_theme;
    pub mod termnav;
    mod timeline;
    pub mod terminal;
    pub mod themes;
    pub mod untargeted;
    pub(crate) mod untracked;
    pub(crate) mod usage;
    pub mod userconfig;
    mod userconfig_edit;
    pub mod vcs;
    mod vcs_api;
    mod worktree_repos;
    pub mod work;
    pub mod workspace;
    mod workspace_names;
    mod work_api;
    pub mod work_cli;
    mod work_review;
}
#[cfg(feature = "runtime")]
#[allow(
    dead_code,
    reason = "stage-one workflow domain is wired to actions in stage two"
)]
pub(crate) mod workflows;
