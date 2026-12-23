//! Resizing the right panel by dragging its left edge. The width is the Core setting
//! `ui.right_panel_width`, in points; a double click on the edge returns to the default.

use super::super::{App, Overlay};
use super::appearance_setting_params;
use serde_json::json;
use std::time::{Duration, Instant};

/// The width a double click on the edge returns to (matches the setting's default).
pub(in crate::app) const RIGHT_DEFAULT_WIDTH: f32 = 310.0;
pub(in crate::app) const RIGHT_MIN_WIDTH: f32 = 240.0;
pub(in crate::app) const RIGHT_MAX_WIDTH: f32 = 640.0;
const RIGHT_RESIZE_TARGET: f32 = 4.0;

pub(in crate::app) struct RightDrag {
    origin: f32,
    start_width: f32,
    moved: bool,
}

/// The width the panel takes in a window `window_width` wide for a wanted `width`: never more
/// than half the window, never less than the minimum.
pub(in crate::app) fn right_width(width: f32, window_width: f32) -> f32 {
    width
        .clamp(RIGHT_MIN_WIDTH, RIGHT_MAX_WIDTH)
        .min((window_width * 0.5).max(RIGHT_MIN_WIDTH))
}

impl App {
    pub(in crate::app) fn right_resize_at_pointer(&self) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let geometry = self.geometry();
        let Some([x, y, _, h]) = geometry.right_panel else {
            return false;
        };
        let [px, py] = self.logical_pointer();
        py >= y && py < y + h && (px - x).abs() <= RIGHT_RESIZE_TARGET
    }

    pub(in crate::app) fn begin_right_drag(&mut self) -> bool {
        if !self.right_resize_at_pointer() {
            return false;
        }
        let now = Instant::now();
        if self
            .last_right_edge_click
            .take()
            .is_some_and(|at| now.saturating_duration_since(at) <= Duration::from_millis(450))
        {
            self.save_right_width(RIGHT_DEFAULT_WIDTH);
            return true;
        }
        self.last_right_edge_click = Some(now);
        self.right_drag = Some(RightDrag {
            origin: self.logical_pointer()[0],
            start_width: self.panels.right_width,
            moved: false,
        });
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::ColResize);
        }
        true
    }

    pub(in crate::app) fn update_right_drag(&mut self) {
        let before = self.panel_plan();
        let pointer = self.logical_pointer()[0];
        let Some(drag) = &mut self.right_drag else {
            return;
        };
        drag.moved |= pointer != drag.origin;
        // Dragging left widens the panel.
        let wanted = drag.start_width + drag.origin - pointer;
        self.panels.right_width = wanted.clamp(RIGHT_MIN_WIDTH, RIGHT_MAX_WIDTH);
        if self.panels_resized(before) {
            self.sync();
        }
    }

    pub(in crate::app) fn end_right_drag(&mut self, save: bool) {
        let Some(drag) = self.right_drag.take() else {
            return;
        };
        if drag.moved {
            self.last_right_edge_click = None;
            if save {
                self.save_right_width(self.panels.right_width);
            } else {
                let before = self.panel_plan();
                self.panels.right_width = drag.start_width;
                self.panels_resized(before);
            }
        }
    }

    fn save_right_width(&mut self, width: f32) {
        let before = self.panel_plan();
        let width = width.round().clamp(RIGHT_MIN_WIDTH, RIGHT_MAX_WIDTH);
        let params = appearance_setting_params(
            "ui.right_panel_width",
            json!(width as u32),
            self.saves_portable_preferences("settings.set"),
        );
        match self.rt.call("settings.set", params) {
            Ok(_) => self.panels.right_width = width,
            Err(error) => self.failed("Couldn\u{2019}t save the panel width", error.message),
        }
        self.panels_resized(before);
        self.sync();
    }
}
