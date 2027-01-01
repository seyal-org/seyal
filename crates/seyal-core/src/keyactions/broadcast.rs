use super::*;
use crate::layout::LayoutError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Broadcast {
    tab: Option<String>,
    on: Option<bool>,
    /// Asked and answered: a broadcast that reaches a protected pane (CONN-004).
    #[serde(default)]
    confirm: bool,
    review: Option<Review>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    panes: Vec<(String, String)>,
    protected: Vec<Value>,
}

fn state_error(error: LayoutError) -> ErrorBody {
    match error {
        LayoutError::Invalid(message) => err("invalid_state", message),
        error => error.into_error(),
    }
}

impl Runtime {
    pub(super) fn tab_broadcast(self: &Arc<Self>, payload: Value) -> CallResult {
        let a: Broadcast = params(payload)?;
        let (tab, panes) = {
            let mut model = self.model.locked();
            let (tab, panes) = model
                .tab_broadcast_preview(a.tab.as_deref(), a.on)
                .map_err(state_error)?;
            if panes.is_empty() {
                let (tab, on) = model
                    .set_tab_broadcast(Some(&tab), a.on)
                    .map_err(state_error)?;
                drop(model);
                return Ok(self.broadcast_changed(&tab, on));
            }
            (tab, panes)
        };

        let caller = crate::access::current();
        let sessions: Vec<_> = panes.iter().map(|(_, session)| session.clone()).collect();
        self.refuse_protected_sessions(&caller, "tab.broadcast", &sessions)?;
        let first_use = {
            let settings = self.settings.locked();
            crate::runtime::refuse_if_handed_off(&settings.store.frozen)?;
            !settings.consent.broadcast_accepted
        };
        let protected = self.protected_panes(&panes);
        let changed = a
            .review
            .as_ref()
            .is_some_and(|review| review.panes != panes || review.protected != protected);
        if first_use || !protected.is_empty() || changed {
            let direct_person = crate::access::acts_for_person(&caller)
                && caller.grant().is_none()
                && !self.automated_edit_call();
            if a.confirm && !direct_person {
                return Err(err(
                    "forbidden",
                    "Only a person can confirm Type in All Panes",
                ));
            }
            if !a.confirm || changed {
                let retry = json!({"tab": tab, "on": true,
                    "review": {"panes":panes,"protected":protected}});
                let mut question = if protected.is_empty() {
                    json!({
                        "needs_confirm": true,
                        "reasons": [],
                        "protected_panes": [],
                        "params": retry,
                        "next": "repeat with confirm:true to turn on typing in all panes"
                    })
                } else {
                    Self::protected_broadcast_question(protected, retry)
                };
                if changed {
                    question["selection_changed"] = json!(true);
                }
                if first_use {
                    question["first_use"] = json!(true);
                    if let Some(reasons) = question["reasons"].as_array_mut() {
                        reasons.push(json!("first_use"));
                    }
                }
                return Ok(question);
            }
        }

        {
            let mut model = self.model.locked();
            let (_, current) = model
                .tab_broadcast_preview(Some(&tab), a.on)
                .map_err(state_error)?;
            if current.is_empty() && a.on.is_none() {
                let (_, on) = model
                    .set_tab_broadcast(Some(&tab), None)
                    .map_err(state_error)?;
                drop(model);
                return Ok(self.broadcast_changed(&tab, on));
            }
            if current != panes {
                return Err(err(
                    "invalid_state",
                    "The panes changed. Try Type in All Panes again.",
                ));
            }
            model
                .set_tab_broadcast(Some(&tab), Some(true))
                .map_err(state_error)?;
        }
        let mut reply = self.broadcast_changed(&tab, true);
        if first_use {
            let seq = {
                let mut settings = self.settings.locked();
                if settings.consent.broadcast_accepted {
                    0
                } else {
                    settings.consent.broadcast_accepted = true;
                    settings.save()
                }
            };
            let acknowledged = self.acknowledge_settings(seq).is_ok();
            let settings = self.settings.locked();
            if settings.file.is_some()
                && (!acknowledged
                    || settings.store.frozen.is_some()
                    || settings.store.write_error.is_some())
            {
                reply["remembered"] = json!(false);
            }
        }
        Ok(reply)
    }

    fn broadcast_changed(&self, tab: &str, on: bool) -> Value {
        self.save_layout();
        self.emit("tab.changed", json!({"action": "tab.broadcast"}));
        json!({"tab": tab, "broadcast": on})
    }
}
