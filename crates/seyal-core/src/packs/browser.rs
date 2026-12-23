//! The Browser pack: the reference migration onto hooks. Nothing is allocated until the first
//! browser action; with the pack on, the actions behave as they did before packs existed.

use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};

use super::hooks::PackHooks;
use crate::{
    browser::Browsers,
    runtime::{CallResult, Runtime},
    sync::LockExt,
};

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

    fn call(&self, rt: &Arc<Runtime>, action: &str, params: Value) -> CallResult {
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

    fn shutdown(&self) {
        if let Some(b) = self.state.get() {
            for (_, x) in std::mem::take(&mut *b.open.locked()) {
                x.close();
            }
        }
    }
}
