//! The Plugins domain's runtime state, one owner: the active plugin table and the host that
//! runs plugin hooks and keeps their gates, logs and links. `Runtime::px` holds it; the core
//! scripting state (`runtime/scripting.rs`) no longer carries any plugin data.

use std::{path::PathBuf, sync::Arc, sync::Mutex};

use super::{Plugins, directory::PluginHost};

pub struct State {
    /// Staged and active plugins (the `plugin.*` actions).
    pub(crate) table: Mutex<Plugins>,
    /// Hook gates, logs, links and the on-disk plugin root (`ext/plugins/` under the data dir).
    pub(crate) host: Arc<PluginHost>,
}

impl State {
    pub fn new(dir: Option<PathBuf>) -> State {
        State {
            table: Mutex::new(Plugins::default()),
            host: Arc::new(PluginHost::new(dir)),
        }
    }

    /// Clears poison on this module's locks; names the ones that had it.
    pub(crate) fn repair(&self) -> Vec<&'static str> {
        let mut out = vec![];
        crate::unpoison!(out, "plugins" => self.table);
        out
    }
}
