//! Questions for actions that have no card of their own: the registry-derived card (a centred
//! dialog, or the pane's strip when the action targets a pane), typed confirmation, the
//! worktree that has uncommitted changes, and the palette's "Quit and end all shells".

use super::*;
use pane_close::{Focus, Strip};

impl App {
    /// The question for an action the registry says needs confirmation.
    pub(super) fn open_generic_confirm(&mut self, name: &str, params: Value) {
        self.pending_action = None;
        self.param_fields.clear();
        self.param_values.clear();
        // The typed schema of this action (its parameters and their declared types), with the
        // registry's description; the list entry is the fallback.
        let list_entry = confirm_generic::entry(&self.actions, name).cloned();
        let entry = self
            .rt
            .call("api.schema", json!({"action": name}))
            .ok()
            .and_then(|v| v["methods"].get(0).cloned())
            .map(|mut m| {
                if m["description"].is_null()
                    && let Some(d) = list_entry.as_ref().map(|e| e["description"].clone())
                {
                    m["description"] = d;
                }
                m
            })
            .or(list_entry);
        let card = confirm_generic::generic(name, &params, entry.as_ref());
        let typed = card.rich.as_ref().is_some_and(|r| r.typed.is_some());
        if !typed
            && let Some(pane) = params["pane"].as_str().map(str::to_owned)
            && self.views.iter().any(|v| v.pane == pane)
        {
            // The question is about a pane: ask there, not in the middle of the window.
            let strip = self.generic_strip(&pane, &card);
            self.set_overlay(Overlay::None);
            self.strip = Some(strip);
            self.force_dirty = true;
            return;
        }
        self.confirm = Some(card);
        self.set_overlay(Overlay::Confirm);
        self.force_dirty = true;
    }

    fn generic_strip(&self, pane: &str, card: &confirm::Confirm) -> Strip {
        let rich = card.rich.clone().unwrap_or(confirm::Rich {
            lead: card.detail.clone(),
            rows: vec![],
            note: None,
            typed: None,
        });
        // The pane is shown by the name its header has, never by its id.
        let cwd = self
            .panels
            .pane_metadata(pane)
            .and_then(|m| m.cwd.as_deref());
        let name = pane_close::pane_name(cwd, None);
        let rows = rich
            .rows
            .into_iter()
            .map(|(label, value)| {
                if label == "Pane" && value == pane {
                    (label, name.clone())
                } else {
                    (label, value)
                }
            })
            .collect();
        Strip {
            pane: pane.to_owned(),
            title: card.title.clone(),
            lead: rich.lead,
            rows,
            request: None,
            close_label: card.label.clone(),
            can_skip: false,
            irreversible: false,
            focus: Focus::Keep,
            params: card.accepted_params(),
            action: card.action.clone(),
            toast: None,
        }
    }

    /// A `worktree.remove` came back. When Core refused because the checkout has changes that
    /// are committed nowhere, ask by typing the worktree's name; accepting removes it with force.
    pub(super) fn worktree_removed(&mut self, value: &Value) {
        let Some(params) = self.worktree_retry.take() else {
            return;
        };
        let message = value["error"]["message"].as_str().unwrap_or("");
        if let Some(changes) = confirm_generic::dirty_files(message) {
            self.confirm = Some(confirm_generic::remove_worktree(&params, &changes));
            self.set_overlay(Overlay::Confirm);
            self.force_dirty = true;
        }
    }

    /// "Quit and end all shells" from the palette: the same dialog as Cmd+Q when something
    /// running would be lost, with Stop focused because ending everything is what was asked for;
    /// with only idle shells it just ends them.
    pub(super) fn request_end_all(&mut self) {
        let running = self
            .rt
            .call("session.running", json!({}))
            .unwrap_or_default();
        if running["items"].as_array().is_none_or(Vec::is_empty) {
            self.launch_action("app.quit_all".into(), json!({"confirm": true}));
            return;
        }
        self.refresh_layout();
        let requests = self
            .rt
            .call("attention.list", json!({}))
            .unwrap_or_default();
        let mut dialog = quit::describe(quit::Verb::Quit, &running, &self.last_layout, &requests);
        dialog.focus = quit::Focus::Stop;
        self.quit = Some(dialog);
        if self.overlay == Overlay::Quit {
            self.overlay = Overlay::None;
        }
        self.set_overlay(Overlay::Quit);
        self.force_dirty = true;
    }

    /// Cmd+V in the typed field: a line of text from the clipboard.
    pub(super) fn confirm_paste_text(&mut self) {
        if let Ok(mut clipboard) = arboard::Clipboard::new()
            && let Ok(text) = clipboard.get_text()
            && let Some(card) = self.confirm.as_mut()
        {
            card.type_text(text.lines().next().unwrap_or(""));
            self.force_dirty = true;
        }
    }
}
