//! The Plugins domain's runtime state, one owner: the active plugin table and the host that
//! runs plugin hooks and keeps their gates, logs and links. `Runtime::px` holds it; the core
//! scripting state (`runtime/scripting.rs`) no longer carries any plugin data.

use std::{path::PathBuf, sync::Arc, sync::Mutex};

use crate::sync::LockExt;

use super::{Plugins, directory::PluginHost};

pub(crate) struct State {
    /// Staged and active plugins (the `plugin.*` actions).
    pub(crate) table: Mutex<Plugins>,
    /// Hook gates, logs, links and the on-disk plugin root (`ext/plugins/` under the data dir).
    pub(crate) host: Arc<PluginHost>,
}

/// The scope a plugin action needs: what its manifest declares, never below `task`. An action runs
/// the plugin's own program with the person's privileges, which is more than reading or typing
/// (UIX-05).
pub(crate) fn effective_scope(declared: &str) -> String {
    match declared {
        "read" | "input" => "task".into(),
        other => other.into(),
    }
}

impl State {
    pub(crate) fn new(dir: Option<PathBuf>) -> State {
        State {
            table: Mutex::new(Plugins::default()),
            host: Arc::new(PluginHost::new(dir)),
        }
    }

    /// Scope of a plugin action, if `method` names an active plugin's action.
    pub(crate) fn action_scope(&self, method: &str) -> Option<String> {
        let (n, a) = super::directory::split(method)?;
        let pl = self.table.locked();
        pl.items
            .iter()
            .find(|s| s.active && s.manifest.name == n)?
            .manifest
            .actions
            .iter()
            .find(|x| x.name == a)
            .map(|x| effective_scope(&x.scope))
    }

    /// Clears poison on this module's locks; names the ones that had it.
    pub(crate) fn repair(&self) -> Vec<&'static str> {
        let mut out = vec![];
        crate::unpoison!(out, "plugins" => self.table);
        out
    }
}

#[cfg(test)]
mod scope_tests {
    #[test]
    fn a_plugin_action_needs_at_least_task() {
        // UIX-05: a read or input manifest scope still runs a program, so it needs task.
        assert_eq!(super::effective_scope("read"), "task");
        assert_eq!(super::effective_scope("input"), "task");
        assert_eq!(super::effective_scope("control"), "control");
    }
}
