//! Questions for actions that have no card of their own: the registry-derived card (a centred
//! dialog, or the pane's strip when the action targets a pane), typed confirmation, the
//! worktree that has uncommitted changes, and the palette's "Quit and end all shells".

use super::*;
use pane_close::{Focus, Strip};

#[cfg(test)]
#[path = "confirm_flow_tests.rs"]
mod tests;

impl App {
    /// Remembers a `worktree.remove` without force, to retry it once a dirty checkout is confirmed.
    pub(super) fn note_worktree_remove(&mut self, name: &str, params: &Value) {
        if name == "worktree.remove" && params["force"] != true {
            self.worktree_retry = Some(params.clone());
        }
    }

    /// Runs an action on this thread (no event loop): a refusal is read, not dropped.
    pub(super) fn call_in_place(&mut self, name: &str, params: Value, asked: &Value) {
        let result = if name == pick::recently_closed::REOPEN_LAST {
            pick::recently_closed::reopen_last(|method, params| self.rt.call(method, params))
        } else {
            self.rt.call(name, params)
        };
        let mut reply =
            result.unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}));
        cx::requests::attach(&mut reply, asked);
        #[cfg(test)]
        if let Some(code) = reply["error"]["code"].as_str() {
            super::app_commands::REFUSED
                .with(|log| log.borrow_mut().push((name.to_owned(), code.to_owned())));
        }
        if self.cx_answered(name, &reply) || self.worktree_form_complete(name, &reply) {
            return;
        }
        if name == "worktree.remove" {
            self.worktree_removed(&reply);
        }
        if matches!(name, "tab.broadcast" | "pane.multifocus") {
            if !self.ask_protected_broadcast(name, &reply) {
                self.note_action_result(name, &reply);
            }
            self.refresh_layout();
        }
        if matches!(
            name,
            "edit.history"
                | "edit.undo"
                | "edit.redo"
                | pick::recently_closed::REOPEN
                | pick::recently_closed::REOPEN_LAST
                | "layout.template.delete"
                | "host.remove"
        ) || (name == "theme.apply" && reply.get("error").is_some())
        {
            self.note_action_result(name, &reply);
        }
        self.settings_action_done(name, &reply);
        self.task_answered(name, &reply);
        if matches!(name, "agent.start" | "agent.start_preset") && reply.get("error").is_none() {
            self.after_action(name, &reply);
        }
    }

    /// This action's typed schema (parameters and declared types) with the registry's
    /// description; the plain list entry is the fallback.
    pub(super) fn action_entry(&mut self, name: &str) -> Option<Value> {
        // Asked on demand: a card opens rarely, and the window keeps no copy of the list.
        let listed = self
            .rt
            .call("actions.list", json!({"presentation": true}))
            .map(|v| {
                v.as_array()
                    .or(v["actions"].as_array())
                    .cloned()
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let list_entry = confirm_generic::entry(&listed, name).cloned();
        self.rt
            .call("api.schema", json!({"action": name}))
            .ok()
            .and_then(|v| v["methods"].get(0).cloned())
            .map(|mut m| {
                if m["description"].is_null()
                    && let Some(d) = list_entry.as_ref().map(|e| e["description"].clone())
                {
                    m["description"] = d;
                }
                // What confirming does is the catalogue's sentence for the action.
                if let Some(c) = list_entry
                    .as_ref()
                    .map(|e| e["presentation"]["consequence"].clone())
                    .filter(Value::is_string)
                {
                    m["consequence"] = c;
                }
                m
            })
            .or(list_entry)
    }

    /// `confirm` here is a value only the person has (the digest a preview showed): the
    /// remaining parameters are asked first, then that value, in the palette's own form.
    fn ask_for_value(&mut self, name: &str, params: &Value, entry: Option<&Value>) {
        // The typed schema lists every parameter, whatever the palette's own list shows.
        let mut fields: Vec<ParamField> = entry
            .and_then(|e| e["inputs"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|input| {
                Some(ParamField {
                    name: input["name"].as_str()?.to_owned(),
                    optional: input["required"] == false,
                    hint: input["type"]
                        .as_str()
                        .filter(|t| *t != "any")
                        .map(str::to_owned),
                })
            })
            .collect();
        if let Some(at) = fields.iter().position(|f| f.name == "confirm") {
            let mut confirm = fields.remove(at);
            confirm.hint = Some("the digest the preview showed".to_owned());
            fields.push(confirm);
        }
        self.set_overlay(Overlay::Palette);
        self.param_values = params.as_object().cloned().unwrap_or_default();
        self.param_index = fields
            .iter()
            .position(|f| !f.optional && !self.param_values.contains_key(&f.name))
            .unwrap_or(0);
        self.param_fields = fields;
        self.pending_action = Some(name.to_owned());
        self.clear_overlay_query();
        self.force_dirty = true;
    }

    /// Core asked before typing reaches protected panes (CONN-004): `tab.broadcast` turning on,
    /// or `pane.multifocus` adding a pane. The card names each protected pane and its label;
    /// accepting repeats the call Core returned with `confirm: true`. Returns whether it asked.
    pub(super) fn ask_protected_broadcast(&mut self, action: &str, reply: &Value) -> bool {
        let ordinary = action == "tab.broadcast"
            && (reply["first_use"] == true || reply["selection_changed"] == true);
        let panes = reply["protected_panes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if reply["needs_confirm"] != true
            || !reply["params"].is_object()
            || (!ordinary && panes.is_empty())
        {
            return false;
        }
        let rows: Vec<(String, String)> = panes
            .iter()
            .map(|row| {
                let pane = row["pane"].as_str().unwrap_or_default();
                let label = super::environment_tag::parse(&row["environment"])
                    .map_or_else(|| "protected".to_owned(), |tag| tag.words());
                // The pane by the host it runs on, else the name its header shows.
                let meta = self.panels.pane_metadata(pane);
                let mut name = meta
                    .map(|m| m.title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| self.pane_title(pane));
                if let Some(place) = self.pane_location(meta).filter(|p| !p.historical) {
                    name = place.label;
                }
                (format!("{name} \u{b7} {label}"), String::new())
            })
            .collect();
        let n = rows.len();
        let title = if n == 0 {
            "Type in all panes?"
        } else {
            "Send typing to protected panes?"
        };
        let lead = if n == 0 {
            "Everything you type will go to every pane in this tab.".to_owned()
        } else if n == 1 {
            "Everything you type will also go to this protected pane.".to_owned()
        } else {
            format!("Everything you type will also go to these {n} protected panes.")
        };
        self.pending_action = None;
        self.param_fields.clear();
        self.param_values.clear();
        let subject = if action == "tab.broadcast" {
            self.last_layout["model"]["workspaces"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|workspace| {
                    workspace["tabs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                })
                .find(|(_, tab)| tab["id"] == reply["params"]["tab"])
                .map_or_else(
                    || {
                        reply["params"]["tab"]
                            .as_str()
                            .map_or_else(String::new, text_safe::clean)
                    },
                    |(index, tab)| super::tab_jump::title_of(self, tab, index),
                )
        } else {
            String::new()
        };
        let lead = if subject.is_empty() {
            lead
        } else {
            format!("{lead} Tab: {subject}")
        };
        let announcement = format!("{title} {lead}");
        self.confirm = Some(confirm::Confirm {
            title: title.to_owned(),
            subject,
            detail: lead.clone(),
            agents: None,
            action: action.to_owned(),
            params: reply["params"].clone(),
            label: "Broadcast".to_owned(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: Some(Value::Bool(true)),
            rich: Some(confirm::Rich {
                lead,
                rows,
                note: Some("Broadcast stays on until you turn it off.".to_owned()),
                typed: None,
                review: None,
            }),
        });
        self.announce(announcement);
        self.set_overlay(Overlay::Confirm);
        self.force_dirty = true;
        true
    }

    /// The question for an action the registry says needs confirmation.
    pub(super) fn open_generic_confirm(&mut self, name: &str, params: Value) {
        self.open_generic_confirm_as(name, params, None);
    }

    /// Opens a generic question, optionally submitting it through a different action. Only the
    /// unreadable running-state quit fallbacks use the alternate completion action.
    pub(super) fn open_generic_confirm_as(
        &mut self,
        name: &str,
        params: Value,
        accepted_action: Option<&str>,
    ) {
        self.pending_action = None;
        self.param_fields.clear();
        self.param_values.clear();
        let entry = self.action_entry(name);
        if confirm_generic::kind(entry.as_ref()) == confirm_generic::Kind::Value {
            self.ask_for_value(name, &params, entry.as_ref());
            return;
        }
        let mut card = confirm_generic::generic(name, &params, entry.as_ref());
        // An unreadable running-state fallback uses the window action so its completion closes a
        // remote window after stopping. Ordinary Core actions keep their own action and params.
        if let Some(action) = accepted_action {
            card.action = action.to_owned();
            card.confirm_value = Some(json!(true));
        }
        if let Some((action, words)) = self.row_item_words.take()
            && action == name
        {
            card.title = format!("{words}?");
            card.label = words;
        }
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
            review: None,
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
            dont_ask: false,
            irreversible: false,
            focus: Focus::Keep,
            params: card.accepted_params(),
            action: card.action.clone(),
            toast: None,
            program: None,
            hint: None,
            keep_text: None,
            opened: Instant::now(),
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
        let Some(running) = self.read_running() else {
            // The explicit request to stop all shells still needs a conscious confirmation when
            // the service cannot report what will be lost. Never interpret a failed read as idle.
            self.open_generic_confirm_as("core.stop", json!({}), Some("app.quit_all"));
            return;
        };
        if running["items"].as_array().is_none_or(Vec::is_empty) {
            self.launch_action("app.quit_all".into(), json!({"confirm": true}));
            return;
        }
        self.refresh_layout();
        let requests = self
            .rt
            .call("attention.list", json!({}))
            .unwrap_or_default();
        let mut dialog = self.describe_quit(quit::Verb::Quit, &running, &requests);
        dialog.focus = quit::Focus::Stop;
        self.quit = Some(dialog);
        if self.overlay == Overlay::Quit {
            self.overlay = Overlay::None;
        }
        self.set_overlay(Overlay::Quit);
        self.force_dirty = true;
    }
}
