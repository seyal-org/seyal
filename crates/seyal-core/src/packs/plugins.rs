//! The Plugins pack. It owns the plugin table and host (`plugins::state::State`), allocated on
//! the first plugin action, event or health read: a runtime that never uses a plugin holds none.
//! With the pack on, every `plugin.*` action and hook behaves as before packs existed.
//!
//! Standing work at boot: plugins are staged and activated in memory only, so a restart begins
//! with no active plugin and the pack starts nothing. Approval pins and content hashes live with
//! the plugin directory on disk and are never touched by switching the pack.
//!
//! `market.*`, `skill.*`, `bridge.*`, `compat.*`, `block.*`, `view.*` and `plugin.pane` are served
//! by the families router; the pack switch still gates them (owner table).

use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use super::ctx::{PackCtx, PackRunCtx};
use serde_json::{Value, json};

use super::{hooks::PackHooks, store_files::PluginsData};
use crate::{
    access::Caller,
    plugins::{directory::split, state::State},
    proto::Event,
    runtime::{CallResult, Runtime, more_store::Pack},
};

/// The four actions served by `Runtime::plugin_call`; the rest of `plugin.*` is the directory
/// surface (`plugin_ext_call`) or a registered `plugin.<name>.<action>`.
const STAGING: [&str; 4] = [
    "plugin.stage",
    "plugin.activate",
    "plugin.list",
    "plugin.remove",
];

pub(crate) struct PluginsPack {
    dir: Option<PathBuf>,
    state: OnceLock<State>,
    /// `more/plugins.json`, the pinned market index. Opened at start with the other `more/` files.
    file: Arc<Pack<PluginsData>>,
}

impl PluginsPack {
    pub(crate) fn new(dir: Option<PathBuf>, file: Arc<Pack<PluginsData>>) -> Self {
        // The state is lazy, but an install cut short by a crash is settled at start as before.
        crate::plugins::directory::settle_interrupted_installs(dir.as_deref());
        PluginsPack {
            dir,
            state: OnceLock::new(),
            file,
        }
    }

    pub(crate) fn state(&self) -> &State {
        self.state.get_or_init(|| State::new(self.dir.clone()))
    }

    /// Names of locks that were poisoned, without allocating the state.
    pub(crate) fn poisoned(&self) -> bool {
        self.state.get().is_some_and(|s| s.table.is_poisoned())
    }
}

impl PackHooks for PluginsPack {
    fn id(&self) -> &'static str {
        "plugins"
    }

    fn handles(&self, action: &str) -> bool {
        STAGING.contains(&action)
            || crate::runtime::scripting::SPECS
                .iter()
                .any(|s| s.name == action && action.starts_with("plugin."))
            || split(action).is_some()
    }

    fn call(&self, ctx: &PackRunCtx, action: &str, params: Value) -> CallResult {
        let rt = ctx.as_runtime_arc();
        if STAGING.contains(&action) {
            rt.plugin_call(action, params)
        } else {
            rt.plugin_ext_call(action, params)
        }
    }

    fn on_event(&self, ctx: &PackCtx, event: &Event) {
        // Nothing active, nothing staged: no state to allocate for an event.
        if self.state.get().is_some() {
            crate::plugins::dispatch(ctx.as_runtime(), event);
        }
    }

    fn health(&self) -> Option<Value> {
        let s = self.state.get()?;
        let pl = s.table.try_lock().ok()?;
        Some(json!({
            "staged": pl.items.len(),
            "active": pl.items.iter().filter(|p| p.active).count(),
        }))
    }

    fn repair(&self) -> Vec<&'static str> {
        self.state.get().map(State::repair).unwrap_or_default()
    }

    /// Kills the plugin processes running now. The table and the pins stay: turning the pack on
    /// again finds the same plugins.
    fn shutdown(&self) {
        if let Some(s) = self.state.get() {
            s.host.stop_all();
        }
    }

    fn action_scope(&self, _caller: &Caller, action: &str) -> Option<String> {
        self.state.get()?.action_scope(action)
    }

    fn live_objects(&self) -> Vec<Value> {
        let Some(s) = self.state.get() else {
            return Vec::new();
        };
        (0..s.host.processes())
            .map(|_| json!({"kind": "plugin_process"}))
            .collect()
    }
}

impl Runtime {
    #[expect(
        clippy::expect_used,
        reason = "`builtin` registers the pack when the runtime is built"
    )]
    pub(crate) fn px_pack(&self) -> &PluginsPack {
        self.packs
            .typed::<PluginsPack>("plugins")
            .expect("the plugins pack is registered by builtin()")
    }

    /// Plugins' `more/` file, reached without allocating the pack's state.
    pub(crate) fn plugins_file(&self) -> &Pack<PluginsData> {
        &self.px_pack().file
    }

    /// The Plugins pack's state (table and host), allocated on first use.
    pub(crate) fn px(&self) -> &State {
        self.px_pack().state()
    }
}
