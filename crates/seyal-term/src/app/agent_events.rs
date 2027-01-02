use super::*;
use serde_json::json;
use winit::window::UserAttentionType;

fn needs_window_attention(alert: &Value, focused: bool, mode: notices::Mode) -> bool {
    !focused
        && mode != notices::Mode::Off
        && alert["kind"] == "request"
        && matches!(alert["channel"].as_str(), Some("in_app" | "system"))
}

impl App {
    pub(super) fn refresh_agent_status(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            let read = |method| self.read_answer(method, json!({})).unwrap_or_default();
            let (handovers, agents) = (read("agent.handovers"), read("agent.list"));
            self.apply_agents(handovers, agents);
            return;
        };
        if self.agents_pending {
            self.agents_dirty = true;
            return;
        }
        self.agents_pending = true;
        let rt = self.rt.clone();
        std::thread::spawn(move || {
            let read = |method| {
                super::reread::answer_of(method, rt.call_background(method, json!({})))
                    .unwrap_or_default()
            };
            let (handovers, agents) = (read("agent.handovers"), read("agent.list"));
            let _ = proxy.send_event(UserEvent::AgentsReady(handovers, agents));
        });
    }

    /// Tells Core which tab this window is showing (nothing while it is not in front), so its
    /// alert policy stays quiet about what the person is looking at and marks it seen. Called
    /// when it may have changed; one call only when it did.
    pub(super) fn report_attention_focus(&mut self) {
        // A window tab in front shows no tab of Core's: nobody looks at the one behind it.
        let looking = (self.window_focused && !self.tab.is_empty() && !self.window_tab_front())
            .then(|| self.tab.clone());
        let generation = self.rt.link_generation();
        // Core forgets a window's focus with its connection, so a reopened one is told again.
        if self.alert_focus.as_ref() == Some(&(generation, looking.clone())) {
            return;
        }
        let mut params = json!({"client": service::alert_focus_client()});
        if let Some(tab) = &looking {
            params["tab"] = json!(tab);
        }
        #[cfg(test)]
        {
            self.focus_reports += 1;
        }
        // Not once per frame: an unanswered report is made again by the retry timer.
        let answered = self.read_answer("alert.focus", params).is_some();
        let current = self.rt.link_generation();
        // The connection can change before or just after the call. Repeat on that connection
        // rather than assuming the reply reached it.
        if answered && current == generation {
            self.reread_answered(super::reread::what::FOCUS);
        } else {
            self.reread_failed(super::reread::what::FOCUS);
        }
        self.alert_focus = Some((current, looking));
    }

    /// One alert from Core (`alert.new`): the one path agent news takes to a person. Core has
    /// already applied mute, sub-agent, focus and repeat rules and `notify.channel`; this window
    /// shows what is left. `in_app` raises a toast (`ui.toasts` decides which kinds show); with a
    /// service, the service sends system notifications, and only a window running its own
    /// runtime sends them here.
    pub(super) fn on_alert(&mut self, alert: &Value) {
        match alert["channel"].as_str() {
            Some("in_app") => self.toast_alert(alert),
            // Only an embedded runtime sends system notifications from the window; a
            // service-only build always has the service send them.
            #[cfg(feature = "embedded")]
            Some("system") if !self.rt.is_remote() => {
                let agent = self.call("agent.get", json!({"agent": alert["agent"]}));
                let workspace = agent["workspace"]
                    .as_str()
                    .and_then(|id| self.panels.workspace_names.get(id))
                    .cloned()
                    .unwrap_or_default();
                let words = self.call("settings.get", json!({"key": "notify.show_words"}))["value"]
                    != false;
                notify::show_alert(alert, &workspace, words);
            }
            _ => {}
        }
    }

    pub(super) fn request_alert_attention(&self, alert: &Value) {
        if needs_window_attention(alert, self.window_focused, self.toast_mode)
            && let Some(window) = &self.window
        {
            window.request_user_attention(Some(UserAttentionType::Informational));
        }
    }

    /// A toast for an alert about an agent. An approval request has its own card.
    fn toast_alert(&mut self, alert: &Value) {
        let (Some(name), true) = (alert["agent"].as_str(), alert["request"].is_null()) else {
            return;
        };
        let news = match alert["kind"].as_str() {
            Some("request") => notices::News::Request,
            Some("failed") => notices::News::Failed,
            Some("done" | "turn") => notices::News::Finished,
            _ => return,
        };
        let agent = self.call("agent.get", json!({"agent": name}));
        if news != notices::News::Request
            && self.outcome_hidden(agent["pane"].as_str().or(agent["held_pane"].as_str()))
        {
            // The person cleared or snoozed this pane's outcome and nothing new has happened.
            return;
        }
        let ws = agent["workspace"]
            .as_str()
            .and_then(|id| self.panels.workspace_names.get(id))
            .cloned()
            .unwrap_or_default();
        let reported = agent["reported_message"].as_str().filter(|m| !m.is_empty());
        let message = alert["reason"].as_str().map_or_else(
            || match news {
                notices::News::Request => reported
                    .map(str::to_owned)
                    .or_else(|| agent_ui::Wait::parse(&agent["wait"]).map(|w| w.headline()))
                    .unwrap_or_else(|| "Waiting for you".to_owned()),
                notices::News::Failed => {
                    reported.map_or_else(|| "Failed".to_owned(), |m| format!("Failed: {m}"))
                }
                notices::News::Finished if alert["kind"] == "turn" => {
                    "Finished its turn".to_owned()
                }
                notices::News::Finished => "Finished".to_owned(),
            },
            str::to_owned,
        );
        self.notices.push_attention(
            notices::Who {
                agent: name.to_owned(),
                // The tile its sidebar row shows (its pane's), else its kind.
                program: agent["pane"]
                    .as_str()
                    .and_then(|pane| self.panels.pane_tile(pane))
                    .or_else(|| agent["kind"].as_str())
                    .unwrap_or("")
                    .to_owned(),
                workspace: text_safe::clean(&ws),
                tab: text_safe::clean(agent["tab"]["name"].as_str().unwrap_or("")),
                news,
            },
            &text_safe::clean(&message),
            Instant::now(),
        );
        self.force_dirty = true;
    }

    /// Whether `pane`'s present outcome is cleared or snoozed. The cached row may predate the
    /// news, so a hidden row is checked against Core's present state: new evidence has a new
    /// key that nobody has hidden.
    pub(super) fn outcome_hidden(&self, pane: Option<&str>) -> bool {
        let Some(pane) = pane else {
            return false;
        };
        if self
            .panels
            .pane_metadata(pane)
            .is_none_or(|row| row.attention.hidden.is_none())
        {
            return false;
        }
        self.call("panel.state", json!({"processes": false}))["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["pane"] == pane && row["attention"]["hidden"].is_object())
    }

    /// Withdraws the toast of an agent that no longer waits.
    fn settle_waiting_toasts(&mut self, agents: &Value) {
        let waiting: Vec<String> = agents
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["state"] == "blocked")
            .filter_map(|a| a["agent"].as_str().map(str::to_owned))
            .collect();
        self.notices.settle_attention(&waiting);
    }

    /// `Null` stands for a read that did not answer. Keep that view and retry it.
    pub(super) fn apply_agents(&mut self, handovers: Value, agents: Value) {
        let handovers_unanswered = handovers.is_null();
        if !handovers_unanswered {
            self.handovers = handovers;
        }
        if agents.is_null() || handovers_unanswered {
            self.reread_failed(super::reread::what::AGENTS);
        } else {
            self.reread_answered(super::reread::what::AGENTS);
        }
        if agents.is_null() {
            return;
        }
        self.settle_waiting_toasts(&agents);
        self.agent_status.clear();
        self.panels.live.clear();
        self.panels.live_wait.clear();
        self.agents = agents;
        if self.proxy.is_some() {
            self.offer_agent_reports();
        }
        let current_agents = self.agents.clone();
        self.refresh_open_bell_mail(&current_agents);
        for agent in self.agents.as_array().into_iter().flatten() {
            if let Some(pane) = agent["pane"].as_str().or(agent["held_pane"].as_str()) {
                self.panels.live.insert(
                    pane.to_owned(),
                    agent["state"].as_str().unwrap_or("unknown").to_owned(),
                );
                if let Some(wait) = agent_ui::Wait::parse(&agent["wait"]) {
                    self.panels.live_wait.insert(pane.to_owned(), wait);
                }
                self.agent_status.insert(
                    pane.to_owned(),
                    (
                        agent["agent"].as_str().unwrap_or("agent").to_owned(),
                        agent["state"].as_str().unwrap_or("unknown").to_owned(),
                        agent["source"].as_str().unwrap_or("unknown").to_owned(),
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_input_alerts_request_attention_in_the_background() {
        let in_app = json!({"kind": "request", "channel": "in_app"});
        let system = json!({"kind": "request", "channel": "system", "request": "r1"});
        let mode = notices::Mode::Important;

        assert!(needs_window_attention(&in_app, false, mode));
        assert!(needs_window_attention(&system, false, mode));
        assert!(!needs_window_attention(&in_app, true, mode));
        assert!(!needs_window_attention(&in_app, false, notices::Mode::Off));
        for alert in [
            json!({"kind": "request", "channel": "off"}),
            json!({"kind": "done", "channel": "in_app"}),
            json!({"kind": "failed", "channel": "system"}),
        ] {
            assert!(!needs_window_attention(&alert, false, mode));
        }
    }
}
