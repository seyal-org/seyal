use super::*;

impl App {
    pub(in crate::app) fn sidebar_resize_at_pointer(&self) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let geometry = self.geometry();
        let Some([x, _, width, _]) = geometry.left_panel else {
            return false;
        };
        let [px, py] = self.logical_pointer();
        py >= geometry.workspace[1]
            && py < geometry.viewport[3]
            && (px - x - width).abs() <= SIDEBAR_RESIZE_TARGET
    }

    pub(in crate::app) fn begin_sidebar_drag(&mut self) -> bool {
        if !self.sidebar_resize_at_pointer() {
            return false;
        }
        let now = Instant::now();
        if self
            .last_sidebar_edge_click
            .take()
            .is_some_and(|at| now.saturating_duration_since(at) <= Duration::from_millis(450))
        {
            self.reset_sidebar_width();
            return true;
        }
        self.last_sidebar_edge_click = Some(now);
        let width = self.panel_plan().left;
        self.sidebar_drag = Some(SidebarDrag {
            origin: self.logical_pointer()[0],
            start_width: width,
            preview_width: width,
            from_rail: self.panels.rail,
            moved: false,
        });
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::ColResize);
        }
        true
    }

    /// Double click on the edge: the default width, expanding the rail if that is what is shown.
    fn reset_sidebar_width(&mut self) {
        let before = self.panel_plan();
        if self.panels.rail {
            self.set_sidebar_state("expanded");
        }
        self.save_sidebar_cells(SIDEBAR_DEFAULT_CELLS as u32);
        self.panels_resized(before);
        self.sync();
    }

    /// Full sidebar and compact rail, one after the other; a hidden sidebar comes back in full.
    pub(in crate::app) fn compact_sidebar(&mut self) {
        let full = self.panels.sidebar_on && !self.panels.rail;
        self.set_panel("compact", full, false);
    }

    pub(in crate::app) fn set_sidebar_state(&mut self, value: &str) {
        let params = appearance_setting_params(
            "ui.sidebar",
            json!(value),
            self.saves_portable_preferences("settings.set"),
        );
        match self.rt.call("settings.set", params) {
            Ok(_) => {
                self.read_panel_settings();
            }
            Err(error) => self.failed("Couldn\u{2019}t save the setting", error.message),
        }
    }

    fn save_sidebar_cells(&mut self, cells: u32) {
        let params = appearance_setting_params(
            "ui.sidebar_width",
            json!(cells),
            self.saves_portable_preferences("settings.set"),
        );
        match self.rt.call("settings.set", params) {
            Ok(_) => self.panels.sidebar_width = sidebar_width(cells as f32),
            Err(error) => self.failed("Couldn\u{2019}t save the sidebar width", error.message),
        }
    }

    pub(in crate::app) fn update_sidebar_drag(&mut self) {
        let before = self.panel_plan();
        let pointer = self.logical_pointer()[0];
        let Some(drag) = &mut self.sidebar_drag else {
            return;
        };
        drag.moved |= pointer != drag.origin;
        let wanted = (drag.start_width + pointer - drag.origin)
            .clamp(RAIL_WIDTH, sidebar_width(SIDEBAR_MAX_CELLS));
        // Below the snap width the sidebar shows what it will become: the rail.
        drag.preview_width = if wanted < RAIL_SNAP {
            RAIL_WIDTH
        } else {
            wanted
        };
        if self.panels_resized(before) {
            self.sync();
        }
    }

    pub(in crate::app) fn end_sidebar_drag(&mut self, save: bool) {
        let before = self.panel_plan();
        let Some(drag) = self.sidebar_drag.take() else {
            return;
        };
        if drag.moved {
            // A drag is not the first click of a double click.
            self.last_sidebar_edge_click = None;
        }
        let to_rail = before.left <= RAIL_WIDTH;
        if save && before.left > 0.0 {
            if to_rail && !drag.from_rail {
                self.set_sidebar_state("collapsed");
            } else if !to_rail {
                let cells = (before.left / SIDEBAR_CELL_WIDTH)
                    .round()
                    .clamp(SIDEBAR_MIN_CELLS, SIDEBAR_MAX_CELLS) as u32;
                if drag.from_rail {
                    self.set_sidebar_state("expanded");
                }
                if before.left != drag.start_width {
                    self.save_sidebar_cells(cells);
                }
            }
        }
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
        self.panels_resized(before);
        self.sync();
    }

}
