//! `pane.new`: the one-call way for an agent or script to open a pane in the user's live
//! workspace — "new pane running X, then type Y". Built only from existing actions.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

#[derive(Deserialize)]
struct New {
    /// Program and arguments; empty means the login shell.
    #[serde(default)]
    argv: Vec<String>,
    /// Typed into the new pane after it starts (a trailing newline runs it).
    text: Option<String>,
    title: Option<String>,
    /// Split direction relative to the focused pane: right (default) or down.
    dir: Option<String>,
    /// Open a new tab instead of splitting.
    #[serde(default)]
    tab: bool,
}

impl Runtime {
    pub(crate) fn pane_new(self: &Arc<Self>, p: Value) -> CallResult {
        let a: New = params(p)?;
        // Where the user is looking: the active workspace's active tab and its focused pane.
        let source = crate::pane_spawn::origin();
        let (workspace, focus) = if let Some(source) = source {
            // A hidden agent works from its lead's tab: a split beside the lead when that tab
            // has room, else a tab in the background.
            if let Some(home) = &source.home {
                let beside = home.can_split.then(|| home.lead_pane.clone()).flatten();
                (Some(home.workspace.clone()), beside)
            } else {
                let (workspace, _, _, _) = self
                    .tab_of_pane_id(&source.pane)
                    .ok_or_else(|| err("not_found", "the source pane is no longer attached"))?;
                (Some(workspace), Some(source.pane))
            }
        } else {
            let m = self.model.locked();
            let ws = m.workspaces.get(m.active_workspace);
            let focus = ws
                .and_then(|w| w.tabs.get(w.active_tab))
                .and_then(|t| t.focus.clone());
            (ws.map(|w| w.id.clone()), focus)
        };
        let workspace = match workspace {
            Some(w) => w,
            None => self.call("workspace.create", json!({"name": "main"}))?["workspace"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        };
        let hidden = crate::pane_spawn::origin().is_some_and(|o| o.home.is_some());
        let made = match (&focus, a.tab) {
            (Some(pane), false) => {
                let dir = match a.dir.as_deref() {
                    None | Some("right") => "right",
                    Some("down") => "down",
                    Some(_) => return Err(err("invalid_params", "dir must be right or down")),
                };
                let split = self.call(
                    "pane.split",
                    json!({"pane": pane, "dir": dir, "argv": a.argv}),
                );
                match split {
                    Ok(made) if !(hidden && crate::agents::lifecycle::placement_refused(&made)) => {
                        made
                    }
                    Err(e) if !hidden => return Err(e),
                    // A hidden agent never gets an error for want of a pane.
                    _ => self.call(
                        "tab.create",
                        json!({"workspace": workspace, "argv": a.argv}),
                    )?,
                }
            }
            _ => self.call(
                "tab.create",
                json!({"workspace": workspace, "argv": a.argv}),
            )?,
        };
        if crate::agents::lifecycle::placement_refused(&made) {
            return Ok(made);
        }
        let pane = made["pane"].as_str().unwrap_or_default().to_string();
        let session = made["session"].as_str().unwrap_or_default().to_string();
        if let Some(t) = &a.title {
            // A step of the authorized pane.new, on the pane it just made (a pane token may not
            // otherwise address a pane by title or focus): the creator's request implies both.
            crate::access::as_embedding(|| {
                self.call("pane.title", json!({"pane": pane, "title": t}))
            })?;
        }
        if let Some(text) = a.text {
            // Text over one message is typed as consecutive messages (after the pane exists, so
            // none of it can fail the creation).
            for part in seyal_protocol::limits::split_input(&text) {
                self.call(
                    "session.type_text",
                    json!({"session": session, "text": part}),
                )?;
            }
        }
        // A hidden agent works in the background: it never takes the focus.
        if !hidden {
            crate::access::as_embedding(|| self.call("pane.focus", json!({"pane": pane})))?;
        }
        // What was chosen and what was defaulted, so a caller never has to guess.
        let mut out = json!({"pane": pane, "session": session,
            "placed": if focus.is_some() && !a.tab { json!({"split": a.dir.as_deref().unwrap_or("right")}) } else { json!("tab") },
            "runs": if a.argv.is_empty() { json!("login shell") } else { json!(a.argv) },
            "focused": !hidden});
        if !made["placement"].is_null() {
            out["placement"] = made["placement"].clone();
        }
        Ok(out)
    }
}
