//! Focus ownership for plugin panes. A plugin pane program is opened beside or after a pane a
//! person may be typing in; opening it must not move their focus or switch their tab. The pane
//! that was focused and the tab that was active are noted before the open and put back after it,
//! but only where the open itself was the last thing to change them (a person who moved focus in
//! the meantime keeps what they chose). The plugin pane stays open and focusable on request; keys
//! typed into it go to its own session, never to the pane that opened it.

use serde_json::json;

use crate::runtime::Runtime;

/// What a person was looking at in the opener's workspace and tab before a plugin pane opened.
pub(crate) struct Mark {
    workspace: String,
    tab: String,
    focus: Option<String>,
    active_tab: Option<String>,
}

pub(crate) fn mark(rt: &Runtime, opener: &str) -> Option<Mark> {
    let m = rt.model.locked();
    m.workspaces.iter().find_map(|w| {
        w.tabs.iter().find_map(|t| {
            let mut ids = vec![];
            if let Some(root) = &t.root {
                root.panes(&mut ids);
            }
            ids.iter().any(|i| i == opener).then(|| Mark {
                workspace: w.id.clone(),
                tab: t.id.clone(),
                focus: t.focus.clone(),
                active_tab: w.tabs.get(w.active_tab).map(|a| a.id.clone()),
            })
        })
    })
}

/// Puts the focus and the active tab back after the plugin opened `new_pane` (and `new_tab` for a
/// tab placement). Returns whether anything moved.
pub(crate) fn restore(rt: &Runtime, mark: &Mark, new_pane: &str, new_tab: Option<&str>) -> bool {
    let changed = {
        let mut m = rt.model.locked();
        let mut changed = false;
        if let Some(w) = m.workspaces.iter_mut().find(|w| w.id == mark.workspace) {
            if let Some(t) = w.tabs.iter_mut().find(|t| t.id == mark.tab)
                && t.focus.as_deref() == Some(new_pane)
                && let Some(prior) = mark.focus.clone()
            {
                t.focus = Some(prior.clone());
                // The open recorded the prior focus as history; it is current again.
                t.focus_history.retain(|p| p != &prior);
                changed = true;
            }
            if let (Some(new_tab), Some(back)) = (new_tab, &mark.active_tab)
                && w.tabs.get(w.active_tab).is_some_and(|t| t.id == new_tab)
                && let Some(i) = w.tabs.iter().position(|t| &t.id == back)
            {
                w.active_tab = i;
                changed = true;
            }
        }
        changed
    };
    if changed {
        rt.save_layout();
        rt.emit("layout.changed", json!({"action": "plugin.pane"}));
    }
    changed
}
