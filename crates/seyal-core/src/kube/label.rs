//! `kube.label_context`: the environment label of a Kubernetes context, set once from the
//! window (or by an agent that holds the `approve` scope) for every pane.
//!
//! A label lists its contexts in the `[environments.<label>] contexts` array of the person's
//! config file (`remote/environments.rs`). This writes that array, keeping the file's comments
//! and order (`userconfig_edit`), so the label is in force for panes already open and survives a
//! restart. A context is on one label at most: naming another label moves it.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    remote::environments as env,
    runtime::{CallResult, Runtime, err, params},
};

use super::MAX_NAME;

impl Runtime {
    pub(super) fn kube_label_context(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Label {
            context: String,
            environment: Option<String>,
        }
        let a: Label = params(p)?;
        if a.context.is_empty() || a.context.len() > MAX_NAME || a.context.contains('\0') {
            return Err(err(
                "invalid_params",
                "context must name a context, at most 253 bytes",
            ));
        }
        let labels = self.labels();
        if let Some(name) = &a.environment
            && !labels.iter().any(|l| l.name == *name)
        {
            return Err(err("not_found", format!("no environment label {name}")));
        }
        let mut changed = Vec::new();
        for label in &labels {
            let had = label.contexts.contains(&a.context);
            let wants = a.environment.as_deref() == Some(label.name.as_str());
            if had == wants {
                continue;
            }
            let mut list: Vec<String> = label
                .contexts
                .iter()
                .filter(|c| **c != a.context)
                .cloned()
                .collect();
            if wants {
                if list.len() >= env::MAX_MEMBERS {
                    return Err(err(
                        "too_large",
                        format!(
                            "the label {} already lists {} contexts",
                            label.name,
                            list.len()
                        ),
                    ));
                }
                list.push(a.context.clone());
            }
            changed.push((label.name.clone(), list));
        }
        for (name, list) in &changed {
            let array: toml_edit::Array = list.iter().map(String::as_str).collect();
            self.edit_toml(
                &format!("{}.{name}", crate::userconfig::ENVIRONMENTS),
                &[("contexts", Some(toml_edit::value(array)))],
            )?;
        }
        if !changed.is_empty() {
            self.emit(
                "config.reloaded",
                json!({"source": "kube.label_context", "changed": [], "issues": 0}),
            );
        }
        let environment = env::for_context(&self.labels(), &a.context);
        Ok(json!({"context": a.context,
            "environment": environment.map(|name| self.label_view(&name)),
            "changed": !changed.is_empty()}))
    }
}
