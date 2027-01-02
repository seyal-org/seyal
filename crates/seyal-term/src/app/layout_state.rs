use super::*;
use serde_json::json;

impl App {
    pub(super) fn call(&self, n: &str, p: Value) -> Value {
        reply_value(n, self.rt.call(n, p))
    }
    pub(super) fn setup_layout(&mut self) {
        self.warm_param_cache();
        let result = self.take_bootstrap();
        if self.proxy.is_some()
            && matches!(&result, layout_boot::Bootstrap::Ready { created: None })
        {
            self.begin_whats_new();
        }
        if (self.proxy.is_some() || first_steps_snapshot())
            && matches!(&result, layout_boot::Bootstrap::Ready { created: Some(_) })
        {
            self.begin_first_steps();
        }
        self.apply_bootstrap(result);
        self.refresh_hosts();
        #[cfg(target_os = "macos")]
        if self.proxy.is_some() {
            self.launch_action("edit.history".into(), json!({}));
        }
    }
    pub(super) fn apply_bootstrap(&mut self, result: layout_boot::Bootstrap) {
        match result {
            layout_boot::Bootstrap::Unreadable(reason) => {
                // Stays on the banner line (a toast would be gone in two seconds, before the
                // first frame) and names what to do.
                self.layout_notice = Some(format!(
                    "Could not read the layout ({reason}) · restart Seyal; if it persists, move layout.json aside in the state directory"
                ));
                return;
            }
            layout_boot::Bootstrap::CreateFailed(reason) => {
                self.layout_notice =
                    Some(format!("Could not create the first workspace ({reason})"));
                return;
            }
            layout_boot::Bootstrap::Slow => {
                // The layout is unknown, not bad: no advice to discard it. The refresh below
                // reads whatever the service has by now, and a good read clears this.
                self.layout_notice =
                    Some("The Seyal service is slow to start · waiting for it".into());
            }
            layout_boot::Bootstrap::Ready { created } => {
                self.layout_notice = None;
                if let Some(workspace) = created {
                    self.workspace = workspace;
                }
            }
        }
        self.refresh_layout();
    }
    pub(super) fn clear_layout(&mut self, layout: Value) {
        self.views.clear();
        self.focused.clear();
        self.tab.clear();
        self.workspace = layout["model"]["active_workspace"]
            .as_u64()
            .and_then(|i| layout["model"]["workspaces"].get(i as usize))
            .and_then(|workspace| workspace["id"].as_str())
            .unwrap_or_default()
            .to_owned();
        self.last_layout = layout;
        self.refresh_navigator();
        self.refresh_panels();
        self.transition = None;
        self.pane_sizes.clear();
        self.generation.clear();
        self.force_dirty = true;
    }
    pub(super) fn refresh_layout(&mut self) {
        let layout = self.call("layout.get", json!({}));
        self.apply_layout(layout);
    }

    pub(super) fn request_layout(&mut self) {
        if self.layout_pending || self.input_transition.pending {
            self.layout_dirty = true;
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            self.refresh_layout();
            return;
        };
        self.layout_pending = true;
        self.layout_dirty = false;
        let rt = self.rt.clone();
        let serial = self.layout_serial;
        std::thread::spawn(move || {
            let layout = rt.call_background("layout.get", json!({})).ok();
            let _ = proxy.send_event(UserEvent::LayoutReady(serial, layout));
        });
    }

    pub(super) fn apply_layout(&mut self, l: Value) {
        self.layout_picker_check_source(&l);
        self.layout_serial = self.layout_serial.wrapping_add(1);
        let old: HashMap<_, _> = self
            .views
            .iter()
            .map(|v| (v.pane.clone(), v.rect))
            .collect();
        let Some(workspaces) = l["model"]["workspaces"].as_array() else {
            return;
        };
        // A layout that reads clears the "could not read" and "slow service" notices.
        self.layout_notice = None;
        if workspaces.is_empty() {
            self.clear_layout(l);
            return;
        }
        let wi = l["model"]["active_workspace"].as_u64().unwrap_or(0) as usize;
        let Some(w) = workspaces.get(wi.min(workspaces.len() - 1)) else {
            return;
        };
        let Some(tabs) = w["tabs"].as_array() else {
            return;
        };
        if tabs.is_empty() {
            self.clear_layout(l);
            return;
        }
        let ti = w["active_tab"].as_u64().unwrap_or(0) as usize;
        let t = &tabs[ti.min(tabs.len() - 1)];
        // The tabs of the window stand among Core's: read where they stood before this layout.
        let tabs_before = self.core_tab_ids();
        let previous_workspace = std::mem::replace(
            &mut self.workspace,
            w["id"].as_str().unwrap_or("").to_owned(),
        );
        if !previous_workspace.is_empty() && previous_workspace != self.workspace {
            let old_index = workspaces
                .iter()
                .position(|ws| ws["id"] == previous_workspace.as_str());
            // Tabs travel the way the workspaces are ordered; a closed workspace slides left.
            let direction = old_index.map_or(1.0, |old| if old > wi { -1.0 } else { 1.0 });
            self.ws_slide = self.motion_allowed().then(|| (Instant::now(), direction));
        }
        let previous_focus = self.focused.clone();
        let previous_tab =
            std::mem::replace(&mut self.tab, t["id"].as_str().unwrap_or("").to_owned());
        // A tab or workspace Core shows that this window did not ask for (a hidden tab that
        // ended, an agent's new tab, another window) leaves the window tab in front: it makes way
        // only for navigation this window started (`window_tabs::navigates`).
        let same_workspace = previous_workspace == self.workspace;
        self.focused = t["focus"].as_str().unwrap_or("").to_owned();
        if previous_tab != self.tab || previous_focus != self.focused {
            self.clear_run_detail_for_context_change();
        }
        let mut vs = vec![];
        let floating = t["floating"]["pane"].as_str().map(str::to_owned);
        self.tab_pane_count = tree_pane_count(&t["root"]);
        if let Some(rs) = l["rects"][&self.tab].as_array() {
            for r in rs {
                let id = r["pane"].as_str().unwrap_or("");
                let a = &r["rect"];
                if let Some(p) = l["model"]["panes"]
                    .as_array()
                    .and_then(|panes| panes.iter().find(|p| p["id"] == id))
                {
                    vs.push(PaneView {
                        pane: id.to_owned(),
                        session: p["session"].as_str().unwrap_or("").to_owned(),
                        rect: [
                            a[0].as_f64().unwrap_or(0.) as f32,
                            a[1].as_f64().unwrap_or(0.) as f32,
                            a[2].as_f64().unwrap_or(1.) as f32,
                            a[3].as_f64().unwrap_or(1.) as f32,
                        ],
                        floating: floating.as_deref() == Some(id) && t["zoomed"].is_null(),
                    });
                }
            }
        }
        self.views = vs;
        self.last_layout = l;
        self.window_tabs_follow(&tabs_before, same_workspace);
        self.refresh_navigator();
        self.force_dirty = true;
        self.refresh_panels();
        // An entering tile has no previous bounds. Show the settled layout immediately
        // so it never overlaps a neighboring tile that is still shrinking.
        let same_panes = old.len() == self.views.len()
            && self.views.iter().all(|view| old.contains_key(&view.pane));
        if !same_panes {
            self.transition = None;
            // Switching to another tab: its cards rise into place (never under reduced motion).
            self.tab_swap =
                (!previous_tab.is_empty() && previous_tab != self.tab && self.motion_allowed())
                    .then(Instant::now);
            if self.tab_swap.is_some() {
                self.transition = self.tab_swap.map(|started| (started, HashMap::new()));
            } else if !previous_tab.is_empty()
                && previous_tab == self.tab
                && self.motion_allowed()
                && old
                    .keys()
                    .all(|id| self.views.iter().any(|v| v.pane == *id))
            {
                // Panes appeared in the tab being looked at: they grow in (the design's `born`).
                let now = Instant::now();
                let born: Vec<String> = self
                    .views
                    .iter()
                    .filter(|v| !old.contains_key(&v.pane))
                    .map(|v| v.pane.clone())
                    .collect();
                self.born = Some((now, born));
                self.transition = Some((now, HashMap::new()));
            }
        } else if self.motion_allowed()
            && self.resize_drag.is_none()
            && self.float_drag.is_none()
            && self
                .views
                .iter()
                .any(|v| old.get(&v.pane).is_some_and(|r| *r != v.rect))
        {
            self.transition = Some((Instant::now(), old));
        }
    }
    pub(super) fn apply_events(&mut self, events: Value) {
        let Some(items) = events.as_array() else {
            return;
        };
        let mut layout_changed = false;
        let mut agent_projection_changed = false;
        let mut reap_after = false;
        let mut clipboard_written = false;
        let mut program_refused = false;
        for e in items {
            #[cfg(target_os = "macos")]
            match e["kind"].as_str() {
                Some("edit.history") => {
                    macos_menu::update_edit_labels(self.rt.restarts(), &e["data"]);
                    self.force_dirty = true;
                }
                Some(backend::GAP_KIND) => self.launch_action("edit.history".into(), json!({})),
                _ => {}
            }
            if e["kind"] == "closed.storage_warning"
                && let Some(message) = e["data"]["message"].as_str()
            {
                self.failed("Recently Closed storage", message);
            }
            if e["kind"] == "closed.cleared" {
                self.recently_closed_cleared();
            }
            let replayed = e["replayed"] == true;
            match e["kind"].as_str().filter(|_| !replayed) {
                Some("clipboard.written") => clipboard_written = true,
                Some("agent.access_denied") => {
                    if let Some(reason) = e["data"]["reason"].as_str() {
                        self.agent_access_denied(reason);
                    }
                }
                // A program's OSC 52 request the policy refused (an agent's own write gets
                // its error from the call).
                Some("clipboard.denied") => {
                    program_refused |= e["data"]["session"].as_str().is_some();
                }
                _ => {}
            }
            self.event_seq = self.event_seq.max(e["seq"].as_u64().unwrap_or(0));
            if e["kind"] == backend::GAP_KIND {
                self.alert_focus = None;
                // Events were missed (the window stalled, or the service dropped them): reload
                // everything events would have told it.
                self.settings();
                self.settings_reload();
                self.reload_user_bindings();
                self.refresh_agent_status();
                let live_run_id: Option<String> = self
                    .panels
                    .run_evidence
                    .as_ref()
                    .map(|run| run.run_id.clone());
                if let Some(run_id) = live_run_id {
                    self.run_updated_event(&run_id);
                }
                layout_changed = true;
            }
            let has_projection = e["kind"] == "agent.state" && e["data"].get("state_id").is_some();
            agent_projection_changed |= has_projection;
            if (e["kind"] == "run.updated" || has_projection)
                && let Some(run_id) = e["data"]["run_id"].as_str()
            {
                self.run_updated_event(run_id);
            }
            if matches!(
                e["kind"].as_str(),
                Some("settings.changed" | "theme.preview" | "theme.reverted")
            ) {
                self.settings();
                // Palette, CLI, MCP and the config file can change a value while the sheet is open.
                self.settings_reload();
            }
            self.cx_event(e);
            if e["kind"] == "host.transfer" {
                self.transfer_event(e);
            }
            // A wrong shell.program is a config issue too, and it can be set while the window is open.
            if e["kind"] == "config.reloaded"
                || (e["kind"] == "settings.changed" && e["data"]["key"] == "shell.program")
            {
                self.config_note();
            }
            // A pack switched, or a change held for approval was raised or answered: an open
            // Settings window shows Core's answer, not what it last read.
            if e["kind"]
                .as_str()
                .is_some_and(|k| k == "pack.changed" || k.starts_with("request."))
                && self.settings_open()
            {
                self.settings_reload_from_events();
            }
            #[cfg(target_os = "macos")]
            self.apply_power_event(e);
            if e["kind"] == "keys.changed" {
                self.reload_user_bindings();
            }
            if e["kind"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("host."))
            {
                self.refresh_hosts();
            }
            if e["kind"] == "alert.new" && e["desktop_attempted"] != true {
                if e["replayed"] != true {
                    self.request_alert_attention(&e["data"]);
                }
                self.on_alert(&e["data"]);
            }
            if e["kind"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("agent."))
            {
                self.refresh_agent_status();
            }
            // A shell that exited closed its pane inside the service: tidy up as for a close
            // made here (empty tab, last tab closes the window).
            // Only for a session that had a pane here: any other session ending (a headless
            // run, an undo expiring) leaves the layout alone.
            if e["kind"] == "session.closed"
                && let Some(session) = e["data"]["session"].as_str()
            {
                self.recently_closed_session_ended(session);
                reap_after |= self.layout_has_session(session);
            }
            if e["kind"] == "session.bell" {
                self.bell_until = Some(Instant::now() + Duration::from_millis(900));
                if let Some(window) = &self.window {
                    window.set_title(&format!("● {}", seyal_client::channel::WINDOW_TITLE));
                }
            }
            if e["kind"].as_str().is_some_and(|k| {
                k.starts_with("layout.")
                    || k.starts_with("pane.")
                    || k.starts_with("tab.")
                    || k.starts_with("workspace.")
            }) {
                layout_changed = true;
            }
        }
        if clipboard_written || program_refused {
            self.clipboard_events(clipboard_written, program_refused);
        }
        if reap_after {
            // Once for the whole batch: it reads the layout from the service.
            self.reap_empty_tabs();
        }
        if layout_changed {
            self.request_layout();
        } else if agent_projection_changed {
            self.refresh_panels();
        }
    }

    /// Whether a pane of the layout this window last read runs `session`.
    fn layout_has_session(&self, session: &str) -> bool {
        self.last_layout["model"]["panes"]
            .as_array()
            .is_some_and(|panes| panes.iter().any(|p| p["session"] == session))
    }
}

/// Capture runs ask for the first-open panel by name so that other captures of a fresh state stay as they were.
fn first_steps_snapshot() -> bool {
    std::env::var_os("SEYAL_SNAPSHOT_FIRST_STEPS").is_some()
}
