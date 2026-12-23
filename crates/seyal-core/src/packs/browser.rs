//! The Browser pack: the reference migration onto hooks. Nothing is allocated until the first
//! browser action; with the pack on, the actions behave as they did before packs existed.

use std::sync::OnceLock;

use super::ctx::PackRunCtx;
use serde_json::{Value, json};

use super::hooks::PackHooks;
use crate::{browser::Browsers, runtime::CallResult, sync::LockExt};

#[derive(Default)]
pub(crate) struct BrowserPack {
    state: OnceLock<Browsers>,
}

impl BrowserPack {
    fn browsers(&self) -> &Browsers {
        self.state.get_or_init(Browsers::default)
    }
}

impl PackHooks for BrowserPack {
    fn id(&self) -> &'static str {
        "browser"
    }

    fn handles(&self, action: &str) -> bool {
        crate::browser::handles(action)
    }

    fn call(&self, ctx: &PackRunCtx, action: &str, params: Value) -> CallResult {
        let rt = ctx.as_runtime_arc();
        rt.browser_call(self.browsers(), action, params)
    }

    fn live_objects(&self) -> Vec<Value> {
        // Not started: nothing to report, and nothing allocated by asking.
        let Some(b) = self.state.get() else {
            return Vec::new();
        };
        b.open
            .locked()
            .values()
            .map(|x| json!({"kind": "browser", "id": x.id}))
            .collect()
    }

    fn tick_interval(&self) -> Option<std::time::Duration> {
        Some(std::time::Duration::from_secs(2))
    }

    /// Closes browsers that died or whose pane closed (BRW-02, BRW-07).
    fn tick(&self, ctx: &PackRunCtx) {
        if let Some(b) = self.state.get() {
            ctx.as_runtime().browser_reap(b);
        }
    }

    fn shutdown(&self) {
        if let Some(b) = self.state.get() {
            for (_, x) in std::mem::take(&mut *b.open.locked()) {
                x.close();
            }
        }
    }
}
