//! The on-demand, names-only namespace listing for one Kubernetes context.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    MAX_NAME,
    jobs::{LIST_REQUEST_TIMEOUT, list_output},
    namespace_ok,
};
use crate::runtime::{CallResult, Runtime, err, params};

const MAX_NAMESPACES: usize = 300;
// Each DNS label is at most 63 bytes plus quotes and a separator. The context may need JSON
// escaping. Leave room for the field names and reply envelope in the control frame.
const _: () = assert!(
    MAX_NAMESPACES * (63 + 3) + MAX_NAME * 6 + 128 < seyal_protocol::limits::CONTROL_FRAME_BYTES
);

pub(super) fn argv(tool: &str, context: &str) -> [String; 8] {
    [
        tool,
        "--context",
        context,
        "get",
        "namespaces",
        "-o",
        "json",
        LIST_REQUEST_TIMEOUT,
    ]
    .map(String::from)
}

#[derive(Deserialize)]
struct List {
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    metadata: Metadata,
}

#[derive(Deserialize)]
struct Metadata {
    name: String,
}

impl Runtime {
    pub(super) fn kube_namespaces(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            #[serde(rename = "context")]
            _context: String,
        }
        let _: Args = params(p.clone())?;
        let (ctx, _, _, paths) = self.kube_scope(&p)?;
        let tool = self.kubectl_tool();
        let argv = argv(&tool, &ctx.name);
        let ran = list_output(&tool, &argv[1..], &paths)?;
        if ran.timed_out {
            return Err(err(
                "timeout",
                format!("{tool} get namespaces did not finish in time"),
            ));
        }
        if !ran.complete {
            return Err(err(
                "too_large",
                format!("{tool} get namespaces said too much"),
            ));
        }
        if ran.code != Some(0) {
            let text = String::from_utf8_lossy(&ran.stderr);
            if text.lines().any(|line| {
                line.trim_start()
                    .starts_with("Error from server (Forbidden):")
            }) {
                return Err(err(
                    "namespaces_forbidden",
                    "Not allowed to list namespaces.",
                ));
            }
            let first = text
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            let first = crate::platform::clip(first.trim(), 300);
            return Err(err(
                "remote_failed",
                format!("{tool} could not list namespaces: {first}"),
            ));
        }
        let list: List = serde_json::from_slice(&ran.stdout).map_err(|_| {
            err(
                "invalid_state",
                format!("{tool} get namespaces gave an answer Seyal does not understand"),
            )
        })?;
        let total = list.items.len();
        let namespaces: Vec<_> = list
            .items
            .into_iter()
            .map(|item| item.metadata.name)
            .filter(|name| namespace_ok(name))
            .take(MAX_NAMESPACES)
            .collect();
        Ok(json!({
            "context": ctx.name,
            "namespaces": namespaces,
            "omitted": total - namespaces.len(),
        }))
    }
}
