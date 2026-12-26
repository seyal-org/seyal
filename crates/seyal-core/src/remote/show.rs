//! `connections.show`: asks the person's own window to show Quick Connect or the Connections
//! view. It changes nothing stored and contacts nothing.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::profile::MAX_GROUP_CHARS;
use crate::runtime::{CallResult, Runtime, err};

const MAX_TEXT: usize = 256;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum View {
    Quick,
    Manage,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Page {
    Hosts,
    Favorites,
    Recent,
    Open,
    Kubernetes,
    Forwards,
    Keys,
    Activity,
    Agents,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Tab {
    Details,
    Forwards,
    Activity,
    Agents,
}

/// What the window is asked to show; only what was given is in the event.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Show {
    view: View,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<Page>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tab: Option<Tab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_host: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

/// Text for a field of the window: bounded, without control or direction characters.
fn cleaned(
    value: Option<String>,
    max: usize,
    name: &str,
) -> Result<Option<String>, crate::proto::ErrorBody> {
    value
        .map(|v| {
            if v.chars().count() > max {
                return Err(err(
                    "invalid_params",
                    format!("{name} is at most {max} characters"),
                ));
            }
            Ok(crate::activity::plain(&v, max))
        })
        .transpose()
}

impl Runtime {
    pub(super) fn connections_show(&self, p: Value) -> CallResult {
        // Authority comes before anything is looked at.
        if !super::open_typed::the_person_asks() {
            return Err(err(
                "denied",
                "only you can open Connections on your screen",
            ));
        }
        let mut a: Show = crate::runtime::params(p)?;
        if a.tab.is_some() && a.host_id.is_none() {
            return Err(err("invalid_params", "tab needs host_id"));
        }
        if let Some(id) = &a.host_id {
            self.host(id)?;
        }
        a.group = cleaned(a.group, MAX_GROUP_CHARS, "group")?;
        a.text = cleaned(a.text, MAX_TEXT, "text")?;
        // Events reach every reader: a pasted command line goes out with its credentials masked.
        a.text = a
            .text
            .map(|t| super::ssh_text::masked(t.split_whitespace()));
        let shown = serde_json::to_value(&a).map_err(|e| err("internal", e.to_string()))?;
        self.emit("connections.show", shown);
        Ok(json!({"shown": true}))
    }
}
