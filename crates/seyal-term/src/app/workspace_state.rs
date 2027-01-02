use super::*;
use serde_json::json;

impl App {
    pub(super) fn action(&mut self, n: &str, p: Value) {
        let _ = self.action_checked(n, p);
    }

    /// Runs an action and reports whether Core accepted it. Navigation cards use this to keep a
    /// pending request available when the exact target has moved or disappeared.
    pub(super) fn action_checked(&mut self, n: &str, p: Value) -> bool {
        // Going to an agent or a pane shows it: a window tab in front makes way.
        if matches!(
            n,
            "agent.focus"
                | "agent.show"
                | "pane.focus"
                | "pane.focus_directional"
                | "attention.jump"
        ) {
            self.leave_window_tab();
        }
        let succeeded = match self.rt.call(n, p) {
            Ok(v) => {
                self.result = None;
                self.after_action(n, &v);
                true
            }
            Err(e) => {
                // The window keeps running: the failure is logged and shown as a notice.
                eprintln!("seyal-term: action {n} failed: {}: {}", e.code, e.message);
                self.fail(n, &e.code, &e.message);
                false
            }
        };
        self.refresh_layout();
        self.force_dirty = true;
        if let Some(w) = &self.window {
            w.request_redraw();
        }
        succeeded
    }
    pub(super) fn geometry(&self) -> Geometry {
        chrome::window_geometry(
            self,
            Geometry::new(self.viewport_size, self.scale, self.cell)
                .with_appearance(self.appearance)
                .with_window_inset(self.window_inset())
                .with_panels(self.panel_plan()),
        )
    }

    /// The grid's side margin: only where the system rounds the window, and not in full screen.
    pub(super) fn window_inset(&self) -> f32 {
        let fullscreen = self
            .window
            .as_ref()
            .is_some_and(|w| w.fullscreen().is_some());
        if cfg!(target_os = "macos") && !fullscreen {
            self.appearance.metrics.window_inset
        } else {
            0.0
        }
    }

    pub(super) fn activate_tab(&mut self, id: &str) {
        self.release_review_keys();
        if self.activate_window_tab(id) {
            self.set_overlay(Overlay::None);
            return;
        }
        self.focus_tab(id.to_owned(), None);
        self.set_overlay(Overlay::None);
    }

    pub(super) fn new_tab(&mut self) {
        self.release_review_keys();
        let mut params = json!({"workspace":self.workspace});
        if self.snapshot_mode {
            params["argv"] = json!(["/bin/sh", "-i"]);
        }
        self.create_tab(params);
    }

    /// The pane popped out of the tiling in the shown tab, if any.
    pub(super) fn floating_pane(&self) -> Option<&str> {
        self.views
            .iter()
            .find(|view| view.floating)
            .map(|view| view.pane.as_str())
    }

    /// Whether a pane's header offers Pop Out: only when the tab holds another pane. `Some`
    /// carries whether the pane floats now (the control then reads Pop In).
    pub(super) fn pop_out_state(&self, pane: &str) -> Option<bool> {
        (self.tab_pane_count >= 2).then(|| self.floating_pane() == Some(pane))
    }

    pub(super) fn zoomed(&self, pane: &str) -> bool {
        active_workspace_tabs(&self.last_layout)
            .iter()
            .any(|tab| tab["zoomed"] == pane)
    }

    pub(super) fn toggle_zoom(&mut self) {
        self.action("pane.zoom_toggle", json!({"pane":self.focused}));
        self.sync();
    }
}
