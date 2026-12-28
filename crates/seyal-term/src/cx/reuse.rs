//! Opening an unsaved host goes to the pane that already runs `ssh` that way. Only Core says
//! which panes those are: this window never matches them by name.

use serde_json::{Value, json};
use seyal_protocol::ErrorBody;

use crate::app::backend::CallResult;

/// What `remote.open_typed` did.
pub(super) enum Opened {
    /// Nothing was opened: these panes run it already.
    Existing(Vec<String>),
    New(Value),
}

/// `remote.open_typed` through `call`. With `reuse` (a Return, never a chord that asks for a new
/// pane) Core is asked for the panes that run it; a service that does not know the parameter
/// refuses it, and is then asked as before.
pub(super) fn open_typed(
    mut params: Value,
    reuse: bool,
    mut call: impl FnMut(Value) -> CallResult,
) -> Result<Opened, ErrorBody> {
    let value = if reuse {
        params["reuse"] = json!(true);
        match call(params.clone()) {
            Err(e)
                if e.code == "invalid_params"
                    && e.message
                        .starts_with(r#"remote.open_typed has no parameter "reuse";"#) =>
            {
                params.as_object_mut().map(|all| all.remove("reuse"));
                call(params)?
            }
            answered => answered?,
        }
    } else {
        call(params)?
    };
    let existing: Vec<String> = value["existing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    Ok(if existing.is_empty() {
        Opened::New(value)
    } else {
        Opened::Existing(existing)
    })
}
