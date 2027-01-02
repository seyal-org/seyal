use super::*;

impl App {
    /// The window gained or lost the keyboard.
    pub(in crate::app) fn window_focus_changed(&mut self, focused: bool) {
        self.window_focused = focused;
        self.settle_agent_list();
        self.force_dirty |= !self.panels.activity.agents.is_empty();
        self.hints_modifiers_changed();
        if focused {
            // X11 leaves the urgency hint set until the client clears it.
            if let Some(window) = &self.window {
                window.request_user_attention(None);
            }
            self.panels.seen_pane = None;
            self.mark_focused_seen();
            self.take_over_sizing();
        } else {
            self.close_layout_picker();
            self.end_sidebar_drag(false);
            self.end_right_drag(false);
            self.review_drag_cancel();
            self.composer_release();
            self.form_release();
        }
        self.publish_window_state();
        self.cursor_visible = true;
        self.last_cursor_blink = Instant::now();
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

// Reports this window's focus and GPU to the service (moved out of app.rs unchanged).
impl App {
    /// Whether the cursor blinks now. The pane cursor blinks when the focused pane's cursor
    /// does (the setting, or what its program asked for with DECSCUSR); the preview in Settings
    /// blinks with the setting. Both stand still for reduced motion and in an unfocused or
    /// hidden window, and nothing is scheduled while neither is showing.
    pub(in crate::app) fn cursor_should_blink(&self) -> bool {
        let blink_wanted = match self.overlay {
            Overlay::None => self
                .screen
                .as_ref()
                .is_some_and(|screen| screen.cursor.is_some() && screen.cursor_blink),
            Overlay::Settings => self.settings_cursor_preview_blinks(),
            _ => false,
        };
        blink_wanted && self.motion_allowed() && self.window_focused && !self.window_occluded
    }

    pub(in crate::app) fn publish_window_state(&mut self) {
        // Every sync passes here: Settings returns after a card or form it stepped aside for.
        self.settings_return_check();
        #[cfg(feature = "embedded")]
        self.report_window_state();
    }
    #[cfg(feature = "embedded")]
    fn report_window_state(&mut self) {
        let state = windows::WindowState {
            focused: self.window_focused,
            session: self
                .views
                .iter()
                .filter(|_| !self.window_tab_front())
                .find(|view| view.pane == self.focused)
                .map(|view| view.session.clone()),
            gpu: self
                .gpu
                .as_ref()
                .map(|g| diagnostics::gpu_json(&g.adapter_info, g.hardware_adapter)),
            theme: Some(self.theme_report()),
        };
        if let Some(link) = &mut self.link
            && link.last != state
        {
            link.reporter.set(state.clone());
            link.last = state;
        }
    }
}

/// Screen-reader text for an `agent.*` runtime event. The agent name and
/// state travel in the event's `data` payload.
pub(super) fn agent_announcement(event: &serde_json::Value) -> String {
    let data = &event["data"];
    match event["kind"].as_str() {
        Some("agent.mail") => {
            let who = data["to"].as_str().filter(|name| !name.is_empty());
            return who.map_or_else(
                || "New agent mail arrived.".to_owned(),
                |who| format!("New agent mail for {who}."),
            );
        }
        Some("agent.mail_ack") => {
            let who = data["agent"].as_str().filter(|name| !name.is_empty());
            return who.map_or_else(
                || "Agent mail was acknowledged.".to_owned(),
                |who| format!("Mail acknowledged for {who}."),
            );
        }
        _ => {}
    }
    let who = data["agent"].as_str().filter(|n| !n.is_empty());
    match (who, data["state"].as_str()) {
        (Some(who), Some(state)) => format!("Agent {who} is now {state}."),
        (Some(who), None) => format!("Agent {who} changed."),
        _ => "An agent changed state.".to_owned(),
    }
}

#[cfg(feature = "embedded")]
pub(super) fn registration_status(
    outcomes: &[(String, seyal_core::integrations::Outcome)],
) -> (bool, String) {
    use seyal_core::integrations::Outcome;

    let mut failures = Vec::new();
    let mut registered = Vec::new();
    for (agent, outcome) in outcomes {
        match outcome {
            Outcome::Failed(error) => {
                eprintln!("Seyal integration registration for {agent} failed: {error}");
                failures.push(format!("{agent}: {error}"));
            }
            Outcome::Registered => registered.push(agent.as_str()),
            _ => {}
        }
    }
    let status = if !failures.is_empty() {
        failures.join("; ").chars().take(1000).collect()
    } else if !registered.is_empty() {
        format!("Connected {} to Seyal", registered.join(", "))
    } else {
        "No installed agent needed connecting".to_owned()
    };
    (!registered.is_empty(), status)
}

/// One read for the restored strips and the resume offer: the sessions' continuity, and, only
/// when a program is waiting to be resumed, the counts and the resume records.
pub(super) fn restore_poll(rt: &Backend) -> Option<Value> {
    let sessions = rt.call_background("session.list", json!({})).ok()?;
    let waiting = sessions
        .as_array()
        .is_some_and(|l| l.iter().any(|s| s["continuity"] == "agent_unavailable"));
    let card_enabled = waiting
        && rt
            .call_background("settings.get", json!({"key": "core.restore_card"}))
            .map_or(true, |v| v["value"] != false);
    let (summary, records) = if waiting {
        (
            rt.call_background("restore.summary", json!({}))
                .unwrap_or_default(),
            rt.call_background("resume.list", json!({}))
                .unwrap_or_default(),
        )
    } else {
        (Value::Null, Value::Null)
    };
    Some(
        json!({"sessions": sessions, "summary": summary, "records": records, "card_enabled": card_enabled}),
    )
}
