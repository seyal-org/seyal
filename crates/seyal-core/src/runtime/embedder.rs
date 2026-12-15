//! Actions owned by the application embedding a runtime.

use crate::sync::LockExt;
use std::{collections::BTreeMap, sync::Arc};

use serde_json::Value;

use crate::{
    access,
    proto::ErrorBody,
    runtime::{ACTIONS, ActionSpec, CallResult, Runtime, err},
};

#[derive(Clone)]
pub(crate) struct ExtensionAction {
    pub(crate) spec: ActionSpec,
    pub(crate) handler: Arc<dyn Fn(Value) -> CallResult + Send + Sync>,
}

pub(crate) type ExtensionActions = BTreeMap<&'static str, ExtensionAction>;

impl Runtime {
    /// Registers an application-owned action for this runtime's lifetime. Untargeted actions
    /// require the declared scope and are denied to callers with target restrictions.
    /// Handlers own parameter validation and may run concurrently or call back into Core.
    pub fn register_untargeted_action(
        &self,
        spec: ActionSpec,
        handler: impl Fn(Value) -> CallResult + Send + Sync + 'static,
    ) -> Result<(), ErrorBody> {
        if !access::ALL_SCOPES.contains(&spec.scope) {
            return Err(err(
                "invalid_params",
                format!("unknown scope {}", spec.scope),
            ));
        }
        if !spec.name.contains('.')
            || !spec.name.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            })
        {
            return Err(err("invalid_params", "expected a dotted action name"));
        }
        let tool = crate::api_schema::tool_name(spec.name);
        if tool.starts_with("seyal_plugin_")
            || access::is_classified(spec.name)
            || crate::api_schema::action_name(&tool).is_some()
        {
            return Err(err(
                "conflict",
                format!("reserved action name {}", spec.name),
            ));
        }

        let mut actions = self.extension_actions.locked();
        if actions
            .keys()
            .any(|name| crate::api_schema::tool_name(name) == tool)
        {
            return Err(err(
                "conflict",
                format!("action name already in use: {}", spec.name),
            ));
        }
        actions.insert(
            spec.name,
            ExtensionAction {
                spec,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }

    pub(crate) fn action_specs(&self) -> Vec<ActionSpec> {
        let actions = self.extension_actions.locked();
        ACTIONS
            .iter()
            .copied()
            .chain(actions.values().map(|a| a.spec))
            .collect()
    }

    pub(crate) fn extension_action(&self, name: &str) -> Option<ExtensionAction> {
        self.extension_actions.locked().get(name).cloned()
    }
}
