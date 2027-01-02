use super::*;
use winit::event::{MouseScrollDelta, TouchPhase};

impl App {
    pub(super) fn logical_pointer(&self) -> Point {
        [
            self.pointer.0 as f32 / self.scale,
            self.pointer.1 as f32 / self.scale,
        ]
    }
    pub(super) fn pane_pointer(&self, view: &PaneView, pane: &PaneGeometry, point: Point) -> Point {
        if self.transition.is_none() {
            return point;
        }
        let [x, y, sx, sy, _] = self.pane_transform(view, pane);
        let remaining = 1.0 - self.pane_progress(Instant::now());
        [
            (point[0] - x * remaining / self.scale) / (1.0 + (sx - 1.0) * remaining),
            (point[1] - y * remaining / self.scale) / (1.0 + (sy - 1.0) * remaining),
        ]
    }
    pub(super) fn pane_at(&self, pointer: Point) -> Option<(&PaneView, PaneGeometry, Point)> {
        if self.window_tab_front() {
            return None;
        }
        let geometry = self.geometry();
        self.views.iter().rev().find_map(|view| {
            let pane = geometry.view(view);
            let point = self.pane_pointer(view, &pane, pointer);
            contains(pane.card, point).then_some((view, pane, point))
        })
    }
    pub(super) fn pointer_cell_for_session(&self, session: &str) -> Option<(u16, u16)> {
        let view = self.views.iter().find(|view| view.session == session)?;
        let geometry = self.geometry();
        let pane = geometry.view(view);
        Some(geometry.terminal_cell(
            &pane,
            self.pane_pointer(view, &pane, self.logical_pointer()),
        ))
    }
    pub(super) fn header_control_at(&self, pointer: Point) -> Option<(&str, Rect, PaneControl)> {
        if self.overlay != Overlay::None || self.cx_open() {
            return None;
        }
        let (view, pane, point) = self.pane_at(pointer)?;
        let pop_out = self.pop_out_state(&view.pane).is_some();
        chrome::header_buttons(pane.header, pop_out).find_map(|(rect, control)| {
            contains(rect, point).then_some((view.pane.as_str(), rect, control))
        })
    }
    pub(super) fn move_pointer(&mut self, position: (f64, f64)) {
        let old = self.logical_pointer();
        self.pointer = position;
        self.agent_list_pointer_moved();
        if self.overlay == Overlay::ChooseLayout {
            return;
        }
        let new = self.logical_pointer();
        if old != new {
            self.hints_pointer_moved();
        }
        if old == new || self.overlay == Overlay::Settings {
            // The sheet decides itself whether a frame is needed (`settings_hover_moved`).
            return;
        }
        if self.overlay == Overlay::WorkspaceMenu {
            self.workspace_menu_hover();
        }
        let geometry = self.geometry();
        let drag_strip = chrome::window_drag_strip(self, geometry);
        let over_toolbar = |point: Point| {
            contains(drag_strip, point)
                || geometry.left_panel.is_some_and(|left| {
                    !self.panels.tabs_titlebar
                        && !self.panels.rail_shown()
                        && point[0] >= left[0]
                        && point[0] < left[0] + left[2]
                        && point[1] >= 0.0
                        && point[1] < left[1]
                })
        };
        let toolbar_changed = if over_toolbar(old) || over_toolbar(new) {
            let toolbar = Toolbar::new(self, geometry.viewport[2]);
            toolbar.hit(old) != toolbar.hit(new)
        } else {
            false
        };
        self.force_dirty |= toolbar_changed
            || self.header_control_at(old) != self.header_control_at(new)
            || self.header_handle_at(old) != self.header_handle_at(new)
            || self.panel_contains(old)
            || self.panel_contains(new)
            || self.overlay == Overlay::WorkspaceMenu;
    }
    /// The pane whose header handle (its leading tile) is under `point`: the part of a header
    /// that says "grab here to move this pane". The whole header starts the same drag.
    pub(super) fn header_handle_at(&self, point: Point) -> Option<String> {
        if self.overlay != Overlay::None || self.cx_open() {
            return None;
        }
        let (view, geometry, local) = self.pane_at(point)?;
        chrome::header_handle(geometry.header)
            .filter(|rect| contains(*rect, local))
            .map(|_| view.pane.clone())
    }
    pub(super) fn divider_at_pointer(&self) -> Option<DividerHit> {
        if self.overlay != Overlay::None || self.cx_open() {
            return None;
        }
        let pointer = self.logical_pointer();
        if self.header_control_at(pointer).is_some() {
            return None;
        }
        if let Some((_, old)) = &self.transition {
            let progress = self.pane_progress(Instant::now());
            let mut visible = self.views.clone();
            for view in &mut visible {
                if let Some(previous) = old.get(&view.pane) {
                    for (current, from) in view.rect.iter_mut().zip(previous) {
                        *current = *from + (*current - *from) * progress;
                    }
                }
            }
            self.geometry().divider_at(&visible, pointer)
        } else {
            self.geometry().divider_at(&self.views, pointer)
        }
    }
    pub(super) fn begin_divider_drag(&mut self) -> bool {
        let Some(hit) = self.divider_at_pointer() else {
            return false;
        };
        let now = Instant::now();
        if self.last_divider_click.as_ref().is_some_and(|(pane, at)| {
            pane == &hit.pane && now.saturating_duration_since(*at) <= Duration::from_millis(450)
        }) {
            self.last_divider_click = None;
            self.action("pane.balance", json!({"tab":self.tab}));
            self.sync();
            return true;
        }
        self.last_divider_click = Some((hit.pane.clone(), now));
        let point = self.logical_pointer();
        let origin = point[usize::from(hit.axis == DividerAxis::Horizontal)];
        self.resize_preview = Some((hit.axis, hit.position));
        self.resize_drag = Some(DividerDrag { hit, origin });
        self.force_dirty = true;
        self.sync();
        true
    }
    /// Middle-click on a tab closes it, after the usual confirmation.
    pub(super) fn middle_press(&mut self) {
        if self.overlay != Overlay::None || self.cx_layer_open() {
            return;
        }
        let width = self.geometry().viewport[2];
        let id = match Toolbar::new(self, width).hit(self.logical_pointer()) {
            Some(Tool::Tab(id) | Tool::TabClose(id)) => id.clone(),
            _ => return,
        };
        self.confirm_action("tab.close", "tab", &id);
        self.sync();
    }
    pub(super) fn activate_toolbar_at_pointer(&mut self) -> bool {
        self.panels.agent_keyboard = None;
        if self.overlay == Overlay::Bell {
            let width = self.geometry().viewport[2];
            let on_toolbar = Toolbar::new(self, width)
                .hit(self.logical_pointer())
                .is_some();
            if self.bell_click(on_toolbar) {
                return true;
            }
        }
        if self.panel_click_at_pointer() {
            return true;
        }
        let point = self.logical_pointer();
        let [_, _, width, height] = self.geometry().viewport;
        if self.overlay == Overlay::Workspaces {
            let dropdown = super::workspaces::Dropdown::new(self, width, height);
            if let Some(target) = dropdown.hit(point) {
                self.run_workspace_target(target);
                self.sync();
                return true;
            }
            if !contains(dropdown.panel, point)
                && !Toolbar::new(self, width)
                    .workspace_button()
                    .is_some_and(|r| contains(r, point))
            {
                self.set_overlay(Overlay::None);
                self.sync();
                return true;
            }
        }
        if self.overlay == Overlay::Sessions {
            let (progress, opening) = self.popover_progress(Instant::now());
            let opacity = if opening { progress } else { 1.0 - progress };
            let popup_point = [point[0], point[1] + POPOVER_TRAVEL * (1.0 - opacity)];
            if let Some(hit) = session_switcher_hits(self, width, height)
                .into_iter()
                .find(|hit| contains(hit.rect, popup_point))
            {
                match hit.target {
                    SessionTarget::Session(id) => self.activate_tab(&id),
                    SessionTarget::NewSession => self.new_tab(),
                }
                self.sync();
                return true;
            }
            // A click anywhere else closes the dropdown (the "⋯" button toggles it below).
            let panel = super::popover::overflow::layout(self, width, height).panel;
            if !contains(panel, popup_point)
                && !Toolbar::new(self, width)
                    .sessions_button()
                    .is_some_and(|r| contains(r, point))
            {
                self.set_overlay(Overlay::None);
                self.sync();
                return true;
            }
        }
        if self.overlay == Overlay::None && self.press_empty_workspace(point) {
            self.sync();
            return true;
        }
        let toolbar = Toolbar::new(self, width);
        let Some(tool) = toolbar.hit(point) else {
            return false;
        };
        match tool {
            Tool::Workspaces => {
                let target = accessibility::NavigationTarget::Workspace(self.workspace.clone());
                if self.double_clicked_name(&target) {
                    // The first press opened the dropdown; the second edits the name.
                    self.set_overlay(Overlay::None);
                    self.start_inline_rename(&target);
                    return true;
                }
                self.toggle_workspaces()
            }
            Tool::Sessions => {
                self.query.clear();
                self.selected = 0;
                self.overflow_first = 0;
                self.set_overlay(if self.overlay == Overlay::Sessions {
                    Overlay::None
                } else {
                    Overlay::Sessions
                });
            }
            Tool::Sidebar => self.toggle_panel("sidebar"),
            Tool::Panel => self.toggle_panel("right"),
            Tool::Attention if self.overlay == Overlay::Bell => self.set_overlay(Overlay::None),
            Tool::Attention => self.show_notifications(),
            Tool::NewTab => self.new_tab(),
            // The same palette the menu's Command Palette item and its shortcut open.
            Tool::Jump => self.open_palette_list(""),
            // Tooltip targets of the rail: never in the bar, so never hit there.
            Tool::RailEmpty | Tool::HostChip => return false,
            Tool::TabClose(id) => self.confirm_action("tab.close", "tab", id),
            Tool::Tab(id) => {
                let target = accessibility::NavigationTarget::Tab(id.clone());
                // A window tab has a fixed name and no tab to come back to.
                let window = window_tabs::is_window_id(id);
                if !window && self.double_clicked_name(&target) {
                    self.start_inline_rename(&target);
                    return true;
                }
                let from = (!window && self.tab != *id).then(|| self.tab.clone());
                self.activate_tab(id);
                self.tab_drag = Some(TabDrag {
                    from,
                    tab: id.clone(),
                    start: point,
                    moved: false,
                    to: None,
                });
            }
        }
        self.sync();
        true
    }
    pub(super) fn activate_pane_control(&mut self, pane: &str, control: PaneControl) {
        self.pick_pane(pane);
        match control {
            PaneControl::SplitRight => {
                self.action("pane.split", json!({"pane":pane,"dir":"right"}))
            }
            PaneControl::SplitDown => self.action("pane.split", json!({"pane":pane,"dir":"down"})),
            PaneControl::Zoom => self.action("pane.zoom_toggle", json!({"pane":pane})),
            PaneControl::PopOut => self.action("pane.float_toggle", json!({"pane":pane})),
            PaneControl::Close => self.request_pane_close(pane),
        }
        self.sync();
    }
    pub(super) fn update_divider_drag(&mut self) {
        let Some(drag) = &self.resize_drag else {
            return;
        };
        let axis = drag.hit.axis;
        let dimension = usize::from(axis == DividerAxis::Horizontal);
        let delta = self.logical_pointer()[dimension] - drag.origin;
        let step = if dimension == 0 {
            self.cell.0
        } else {
            self.cell.1
        } / self.scale;
        let available = drag.hit.available_cells.max(16);
        let percent = (drag.hit.percent as f32 + delta * 100.0 / (step * f32::from(available)))
            .round()
            .clamp(8.0, 92.0) as u8;
        let params = json!({"pane":drag.hit.pane,"percent":percent,"available_cells":available,"min_cells":8});
        if let Err(error) = self.rt.call("pane.resize_percent", params) {
            self.failed("Couldn\u{2019}t resize", error.message);
        } else {
            self.refresh_layout();
        }
        let guide = self
            .divider_at_pointer()
            .filter(|hit| hit.axis == axis)
            .map_or(self.logical_pointer()[dimension], |hit| hit.position);
        self.resize_preview = Some((axis, guide));
        self.force_dirty = true;
        self.sync();
    }
    pub(super) fn end_divider_drag(&mut self) {
        self.resize_drag = None;
        self.resize_preview = None;
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
        self.force_dirty = true;
        self.sync();
    }
    /// The floating card under the pointer and what a press there would grab.
    pub(super) fn float_grab_at_pointer(&self) -> Option<(String, FloatGrab)> {
        if self.overlay != Overlay::None || self.header_control_at(self.logical_pointer()).is_some()
        {
            return None;
        }
        let view = self.views.iter().find(|view| view.floating)?;
        let pane = self.geometry().view(view);
        let point = self.pane_pointer(view, &pane, self.logical_pointer());
        float_grab(pane.card, pane.header, point).map(|grab| (view.pane.clone(), grab))
    }
    pub(super) fn begin_float_drag(&mut self) -> bool {
        let Some((pane, grab)) = self.float_grab_at_pointer() else {
            return false;
        };
        let Some(view) = self.views.iter().find(|view| view.pane == pane) else {
            return false;
        };
        let start = self.geometry().float_rect(view.rect);
        let now = Instant::now();
        if grab == FloatGrab::Move {
            if self
                .last_header_click
                .as_ref()
                .is_some_and(|(previous, at)| {
                    previous == &pane
                        && now.saturating_duration_since(*at) <= Duration::from_millis(450)
                })
            {
                self.last_header_click = None;
                self.activate_pane_control(&pane, PaneControl::Zoom);
                return true;
            }
            self.last_header_click = Some((pane.clone(), now));
        }
        if self.focused != pane {
            self.terminal_input("pane.focus", json!({"pane":pane}));
            self.layout_serial = self.layout_serial.wrapping_add(1);
            self.focused = pane.clone();
        }
        if let Some(window) = &self.window {
            window.set_cursor(grab.cursor(true));
        }
        self.float_drag = Some(FloatDrag {
            pane,
            grab,
            origin: self.logical_pointer(),
            start,
            moved: false,
        });
        self.force_dirty = true;
        self.sync();
        true
    }
    /// Moves or resizes the floating card with the pointer: each step is one `pane.float_rect`,
    /// so Core keeps the rectangle (and clamps it) and the terminal follows the new cell grid.
    pub(super) fn update_float_drag(&mut self) {
        let point = self.logical_pointer();
        let geometry = self.geometry();
        let [_, _, gw, gh] = geometry.workspace;
        let Some(drag) = self.float_drag.as_mut() else {
            return;
        };
        let delta = [point[0] - drag.origin[0], point[1] - drag.origin[1]];
        if !drag.moved && delta[0].abs() + delta[1].abs() < 3.0 {
            return;
        }
        drag.moved = true;
        let min = [
            scene::FLOAT_MIN_SIZE[0] / gw.max(1.0),
            scene::FLOAT_MIN_SIZE[1] / gh.max(1.0),
        ];
        let rect = float_dragged(drag.grab, drag.start, delta, [gw, gh], min);
        let pane = drag.pane.clone();
        if let Err(error) = self
            .rt
            .call("pane.float_rect", json!({"pane":pane,"rect":rect}))
        {
            // Said once: the card is gone or docked (another client, a close), so the drag ends
            // here rather than failing again on every move until the button comes up.
            self.failed("Couldn\u{2019}t move the pane", error.message);
            self.end_float_drag();
            self.refresh_layout();
            return;
        }
        self.refresh_layout();
        self.force_dirty = true;
        self.sync();
    }
    pub(super) fn end_float_drag(&mut self) {
        self.float_drag = None;
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
        self.force_dirty = true;
        self.sync();
    }
    pub(super) fn begin_pane_drag_at_pointer(&mut self) -> bool {
        let pointer = self.logical_pointer();
        let Some((view, geometry, point)) = self.pane_at(pointer) else {
            return false;
        };
        if !contains(geometry.header, point) {
            return false;
        }
        let pane = view.pane.clone();
        if self.chip_menu_click(&pane, (point[0], point[1]))
            || self.place_menu_click(&pane, (point[0], point[1]))
        {
            return true;
        }
        if let Some(hit) = self.pager_hit(&pane, geometry.header, point) {
            self.last_header_click = None;
            self.page_agent(hit);
            return true;
        }
        let pop_out = self.pop_out_state(&pane).is_some();
        if let Some((_, control)) = chrome::header_buttons(geometry.header, pop_out)
            .find(|(rect, _)| contains(*rect, point))
        {
            self.last_header_click = None;
            self.activate_pane_control(&pane, control);
            return true;
        }
        let now = Instant::now();
        if self
            .last_header_click
            .as_ref()
            .is_some_and(|(previous, at)| {
                previous == &pane
                    && now.saturating_duration_since(*at) <= Duration::from_millis(450)
            })
        {
            self.last_header_click = None;
            self.activate_pane_control(&pane, PaneControl::Zoom);
            return true;
        }
        self.last_header_click = Some((pane.clone(), now));
        self.pane_drag = Some(pane);
        self.pane_drag_start = Some(pointer);
        self.pane_drag_moved = false;
        self.drop_preview = None;
        true
    }
    pub(super) fn update_pane_drag_at_pointer(&mut self) {
        let Some(source) = self.pane_drag.as_ref() else {
            return;
        };
        let point = self.logical_pointer();
        self.pane_drag_moved |= self
            .pane_drag_start
            .is_some_and(|start| (start[0] - point[0]).abs() + (start[1] - point[1]).abs() >= 5.0);
        if !self.pane_drag_moved {
            return;
        }
        if let Some(window) = &self.window {
            // A closed hand for as long as the pane is carried.
            window.set_cursor(winit::window::CursorIcon::Grabbing);
        }
        let geometry = self.geometry();
        self.drop_preview = if contains(chrome::window_drag_strip(self, geometry), point) {
            self.pane_drop_over_tabs(point).or_else(|| {
                match Toolbar::new(self, geometry.viewport[2]).hit(point) {
                    // The empty part of the title bar and the new-tab button.
                    None | Some(Tool::NewTab) => Some((String::new(), "newtab".into())),
                    _ => None,
                }
            })
        } else {
            self.pane_at(point)
                .filter(|(target, _, _)| target.pane != *source)
                .map(|(target, bounds, point)| {
                    let [left, top, width, height] = bounds.card;
                    let edge = drop_edge((point[0] - left) / width, (point[1] - top) / height);
                    (target.pane.clone(), edge.to_owned())
                })
                .or_else(|| self.pane_drop_over_tabs(point))
        };
        self.force_dirty = true;
    }
    pub(super) fn finish_pane_drag_at_pointer(&mut self) {
        let Some(source) = self.pane_drag.take() else {
            return;
        };
        let from_content = std::mem::take(&mut self.content_drag);
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
        if !self.pane_drag_moved {
            self.pane_drag_start = None;
            self.drop_preview = None;
            self.action("pane.focus", json!({"pane":source}));
            if from_content && let Some(link) = self.pending_link.take() {
                self.activate_link_click(link);
            }
            self.pending_link = None;
            self.sync();
            return;
        }
        self.pending_link = None;
        self.pane_drag_start = None;
        self.pane_drag_moved = false;
        // A completed drag is never a click. Keeping the first press around
        // makes the next quick drag look like a header double-click.
        self.last_header_click = None;
        if let Some((target, edge)) = self.drop_preview.take() {
            if edge == "newtab" {
                self.drop_pane_in_new_tab(&source);
            } else if edge == "tab" || edge == "gap" {
                if edge == "gap" || target != self.tab {
                    self.drop_pane_on_tabs(&source, &target, &edge);
                }
            } else if edge == "center" {
                let _ = self.rt.call("pane.swap", json!({"a":source,"b":target}));
            } else {
                self.drop_pane_beside(&source, &target, &edge);
            }
        }
        let _ = self.rt.call("pane.focus", json!({"pane":source}));
        self.focused = source;
        self.refresh_layout();
        self.force_dirty = true;
        self.sync();
    }
    /// Modifiers a program that asked for the mouse sees with a mouse event.
    pub(super) fn mouse_mods(&self) -> Value {
        json!({"shift":self.modifiers.shift_key(),"ctrl":self.modifiers.control_key(),
            "alt":self.modifiers.alt_key(),"logo":self.modifiers.super_key()})
    }
}

/// Points inside a floating card's edge that resize it, and how far a corner reaches along
/// each edge.
const FLOAT_EDGE: f32 = 6.0;
const FLOAT_CORNER: f32 = 16.0;
/// How far outside the card an edge still grabs, so the 1 pt border is easy to hit.
const FLOAT_OUTSIDE: f32 = 3.0;

/// What a press on a floating card takes hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FloatGrab {
    /// The header: the card follows the pointer.
    Move,
    /// An edge or a corner: the sides named move with the pointer.
    Resize {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}

impl FloatGrab {
    /// The pointer shape that tells what a press would do; `held` is while the grab is held.
    pub(super) fn cursor(self, held: bool) -> winit::window::CursorIcon {
        use winit::window::CursorIcon as C;
        match self {
            Self::Move if held => C::Grabbing,
            Self::Move => C::Default,
            Self::Resize {
                left,
                right,
                top,
                bottom,
            } => match (left, right, top, bottom) {
                (true, _, true, _) | (_, true, _, true) => C::NwseResize,
                (_, true, true, _) | (true, _, _, true) => C::NeswResize,
                (true, ..) | (_, true, ..) => C::EwResize,
                _ => C::NsResize,
            },
        }
    }
}

/// What a pointer at `point` takes hold of on a floating card: an edge or corner resizes, the
/// rest of the header moves, anything else (the terminal) is not a grab.
pub(super) fn float_grab(card: Rect, header: Rect, point: Point) -> Option<FloatGrab> {
    let [x, y, w, h] = card;
    let grown = [
        x - FLOAT_OUTSIDE,
        y - FLOAT_OUTSIDE,
        w + 2.0 * FLOAT_OUTSIDE,
        h + 2.0 * FLOAT_OUTSIDE,
    ];
    if !contains(grown, point) {
        return None;
    }
    let (dl, dr) = (point[0] - x, x + w - point[0]);
    let (dt, db) = (point[1] - y, y + h - point[1]);
    let on_row = dt < FLOAT_EDGE || db < FLOAT_EDGE;
    let on_column = dl < FLOAT_EDGE || dr < FLOAT_EDGE;
    let left = dl < FLOAT_EDGE || (dl < FLOAT_CORNER && on_row);
    let right = dr < FLOAT_EDGE || (dr < FLOAT_CORNER && on_row);
    let top = dt < FLOAT_EDGE || (dt < FLOAT_CORNER && on_column);
    let bottom = db < FLOAT_EDGE || (db < FLOAT_CORNER && on_column);
    if left || right || top || bottom {
        return Some(FloatGrab::Resize {
            left,
            right,
            top,
            bottom,
        });
    }
    contains(header, point).then_some(FloatGrab::Move)
}

/// The card's new fractions of the pane grid for a grab moved by `delta` points. `grid` is the
/// pane grid in points and `min` the least card size in fractions of it; the card stays inside.
pub(super) fn float_dragged(
    grab: FloatGrab,
    start: [f32; 4],
    delta: Point,
    grid: [f32; 2],
    min: [f32; 2],
) -> [f32; 4] {
    let [x, y, w, h] = start;
    let (dx, dy) = (delta[0] / grid[0].max(1.0), delta[1] / grid[1].max(1.0));
    match grab {
        FloatGrab::Move => [
            (x + dx).clamp(0.0, 1.0 - w),
            (y + dy).clamp(0.0, 1.0 - h),
            w,
            h,
        ],
        FloatGrab::Resize {
            left,
            right,
            top,
            bottom,
        } => {
            let axis = |lo: bool, hi: bool, at: f32, len: f32, d: f32, least: f32| {
                let least = least.min(1.0);
                if lo {
                    let edge = (at + d).clamp(0.0, (at + len - least).max(0.0));
                    (edge, at + len - edge)
                } else if hi {
                    (at, (len + d).clamp(least, 1.0 - at))
                } else {
                    (at, len)
                }
            };
            let (nx, nw) = axis(left, right, x, w, dx, min[0]);
            let (ny, nh) = axis(top, bottom, y, h, dy, min[1]);
            [nx, ny, nw, nh]
        }
    }
}

pub(super) fn selection_unit(clicks: u8) -> &'static str {
    match clicks {
        2 => "Word",
        3 => "Line",
        _ => "Cell",
    }
}
pub(super) fn should_focus_follows_pointer(
    enabled: bool,
    overlay: Overlay,
    selecting: bool,
    dragging: bool,
) -> bool {
    enabled && overlay == Overlay::None && !selecting && !dragging
}
pub(super) fn drop_edge(x: f32, y: f32) -> &'static str {
    if (0.25..=0.75).contains(&x) && (0.25..=0.75).contains(&y) {
        return "center";
    }
    let distances = [
        (x, "left"),
        (1.0 - x, "right"),
        (y, "top"),
        (1.0 - y, "bottom"),
    ];
    distances
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or("center", |(_, edge)| edge)
}

impl App {
    pub(super) fn left_press(&mut self) {
        self.page_input();
        self.left_press_on_drawn_rows();
        // The click ran on the rows that are drawn; now it ends the pointer's hold on them.
        self.panels.end_pointer_hold();
        self.settle_agent_list();
    }

    fn left_press_on_drawn_rows(&mut self) {
        if self.overlay == Overlay::ChooseLayout {
            let [x, y] = self.logical_pointer();
            let (progress, opening) = self.popover_progress(Instant::now());
            if opening {
                self.layout_picker_click([x, y + POPOVER_TRAVEL * (1.0 - progress)]);
            }
            return self.sync();
        }
        // A release that never came: that drag is over.
        self.review_drag_cancel();
        self.composer_release();
        if self.composer_press() {
            return;
        }
        let covered_pane = (self.page_front() && self.overlay == Overlay::None)
            && self.pane_at(self.logical_pointer()).is_some();
        if self.cx_press() || covered_pane {
            return;
        }
        if self.toast_click()
            || self.strip_click()
            || self.restore_notice_click()
            || self.first_steps_click()
            || self.away_click()
        {
            return;
        }
        if self.renaming_sidebar_item() {
            self.workspace_rename_click();
            return;
        }
        if self.settings_open() {
            self.settings_click();
            return;
        }
        if self.overlay == Overlay::WorkspaceMenu {
            self.workspace_menu_click();
            return;
        }
        if self.overlay == Overlay::Confirm {
            self.confirm_click();
            return;
        }
        if self.overlay == Overlay::Quit {
            self.quit_click();
            return;
        }
        if self.overlay == Overlay::Paste {
            self.paste_click();
            return;
        }
        if self.popup_click() {
            return;
        }
        if self.overlay == Overlay::Attention && self.attention_click() {
            return;
        }
        // Nothing under the card takes a press on it.
        if self.on_request_card(self.logical_pointer()) {
            return;
        }
        if self.overlay == Overlay::Palette
            && (self.form.is_some() || self.pending_action.is_none())
        {
            let [_, _, width, height] = self.geometry().viewport;
            let [x, y] = self.logical_pointer();
            let (progress, opening) = self.popover_progress(Instant::now());
            if opening
                && self.palette_click(width, height, [x, y + POPOVER_TRAVEL * (1.0 - progress)])
            {
                return;
            }
        }
        if self.waiting_press()
            || self.command_press()
            || self.begin_agents_drag()
            || self.begin_sidebar_drag()
            || self.begin_right_drag()
            || self.activate_toolbar_at_pointer()
        {
            return;
        }
        if self.overlay != Overlay::None {
            return;
        }
        let point = self.logical_pointer();
        if contains(chrome::window_drag_strip(self, self.geometry()), point) {
            if let Some(window) = &self.window {
                let _ = window.drag_window();
            }
            return;
        }
        if self.begin_float_drag()
            || self.begin_divider_drag()
            || self.begin_pane_drag_at_pointer()
            || self.recovery_press()
        {
            return;
        }
        self.click_to_move = None;
        if let Some((v, pane, point)) = self
            .pane_at(point)
            .map(|(view, pane, point)| (view.clone(), pane, point))
        {
            if self.input_transition.pending {
                self.focus_tab(self.tab.clone(), Some(v.pane));
                return;
            }
            self.terminal_input("pane.focus", json!({"pane":v.pane}));
            self.layout_serial = self.layout_serial.wrapping_add(1);
            self.focused = v.pane.clone();
            self.force_dirty = true;
            if !contains(pane.content, point) {
                self.sync();
                return;
            }
            let (cx, cy) = self.geometry().terminal_cell(&pane, point);
            let mouse_mode = self
                .rt
                .screen(&v.session)
                .is_some_and(|(screen, _)| screen.mouse);
            if commands::mouse_goes_to_program(mouse_mode, self.modifiers.shift_key()) {
                let event = json!({"action":"Press","button":"Left","x":cx,"y":cy,"mods":self.mouse_mods()});
                self.terminal_input("session.mouse", json!({"session":v.session,"event":event}));
                self.mouse_drag = Some((v.session, CoreMouseButton::Left));
            } else {
                if self.modifiers.shift_key() && !mouse_mode {
                    let _ = self.rt.call(
                        "session.select",
                        json!({"session":v.session,"select":{"Extend":{"x":cx,"y":cy}}}),
                    );
                    self.selection_to_finish = Some(v.session.clone());
                    self.selecting = Some(v.session);
                } else {
                    let clicks = self
                        .last_mouse_click
                        .as_ref()
                        .filter(|(session, x, y, at, _)| {
                            session == &v.session
                                && *x == cx
                                && *y == cy
                                && at.elapsed() <= Duration::from_millis(500)
                        })
                        .map_or(1, |(_, _, _, _, count)| count % 3 + 1);
                    self.last_mouse_click =
                        Some((v.session.clone(), cx, cy, Instant::now(), clicks));
                    let unit = selection_unit(clicks);
                    let _ = self.rt.call(
                        "session.select",
                        json!({"session":v.session,"select":{"Start":{"x":cx,"y":cy,"unit":unit}}}),
                    );
                    self.click_to_move = (clicks == 1).then(|| (v.session.clone(), cx, cy));
                    self.selection_to_finish = Some(v.session.clone());
                    self.selecting = (clicks == 1).then_some(v.session);
                }
            }
        }
    }
}

impl App {
    pub(super) fn cursor_moved(&mut self, position: winit::dpi::PhysicalPosition<f64>) {
        self.move_pointer((position.x, position.y));
        if self.overlay == Overlay::ChooseLayout {
            return;
        }
        self.hover_selects_row();
        self.command_hover_moved();
        self.waiting_hover_moved();
        // A drag over diff lines, or in a form's text, has the pointer until the button comes up.
        if self.panels.review.drag.is_some() {
            return self.review_drag_moved();
        }
        if self.form_drag() || self.composer_drag() {
            return;
        }
        if self.output_front() && self.output_dragging() {
            return self.output_view_hover();
        }
        // A drag that began on the tabs, the sidebar or a panel goes on over the page too.
        let dragging = self.tab_drag.is_some()
            || self.sidebar_drag.is_some()
            || self.right_drag.is_some()
            || self.panels.agents_drag.is_some();
        if self.cx_takes_pointer() && !dragging {
            return self.cx_hover();
        }
        if self.overlay == Overlay::Confirm {
            self.confirm_hover();
        }
        if self.overlay == Overlay::Settings {
            // Only a change of the control under the pointer needs a new frame.
            self.settings_hover_moved();
            return;
        }
        if self.overlay == Overlay::Quit {
            self.quit_hover();
        }
        if self.strip.is_some() {
            self.strip_hover();
        }
        if self.panels.agents_drag.is_some() {
            self.update_agents_drag();
            return;
        }
        if self.sidebar_drag.is_some() {
            self.update_sidebar_drag();
            return;
        }
        if self.right_drag.is_some() {
            self.update_right_drag();
            return;
        }
        if self.tab_drag.is_some() {
            self.update_tab_drag();
        } else if self.resize_drag.is_some() {
            self.update_divider_drag();
        } else if self.float_drag.is_some() {
            self.update_float_drag();
        } else if self.pane_drag.is_some() {
            self.update_pane_drag_at_pointer();
        } else if self.hover_link.is_some() || self.link_modifier_held() {
            self.update_hover_link();
        } else if let Some(window) = &self.window {
            let axis = if self.sidebar_resize_at_pointer() || self.right_resize_at_pointer() {
                Some(DividerAxis::Vertical)
            } else {
                self.divider_at_pointer().map(|hit| hit.axis)
            };
            let icon = match axis {
                Some(DividerAxis::Vertical) => winit::window::CursorIcon::ColResize,
                Some(DividerAxis::Horizontal) => winit::window::CursorIcon::RowResize,
                None if self.over_form_text(self.logical_pointer()) => {
                    winit::window::CursorIcon::Text
                }
                None if self.over_composer_text(self.logical_pointer()) => {
                    winit::window::CursorIcon::Text
                }
                None => self.float_grab_at_pointer().map_or_else(
                    || {
                        // An open hand over the header's handle: grab it to move the pane.
                        if self.header_handle_at(self.logical_pointer()).is_some() {
                            winit::window::CursorIcon::Grab
                        } else {
                            winit::window::CursorIcon::Default
                        }
                    },
                    |(_, grab)| grab.cursor(false),
                ),
            };
            window.set_cursor(icon);
        }
        if should_focus_follows_pointer(
            self.focus_follows_pointer,
            self.overlay,
            self.selecting.is_some(),
            self.mouse_drag.is_some()
                || self.pane_drag.is_some()
                || self.resize_drag.is_some()
                || self.float_drag.is_some(),
        ) && let Some((view, _, _)) = self.pane_at(self.logical_pointer())
            && view.pane != self.focused
        {
            let pane = view.pane.clone();
            if self.input_transition.pending {
                return;
            }
            self.terminal_input("pane.focus", json!({"pane":pane}));
            self.layout_serial = self.layout_serial.wrapping_add(1);
            self.focused = pane;
            self.force_dirty = true;
        }
        if let Some(session) = &self.selecting {
            let cell = self.pointer_cell_for_session(session);
            // A click is not a drag: until the pointer leaves the cell it was pressed in, nothing is
            // selected, so the one or two pixels a finger or trackpad moves cannot paint that cell.
            let pressed_here = self
                .click_to_move
                .as_ref()
                .is_some_and(|(held, x, y)| held == session && cell == Some((*x, *y)));
            if let Some((x, y)) = cell
                && !pressed_here
            {
                // A drag neither moves the shell cursor nor counts toward a multi-click.
                self.click_to_move = None;
                self.last_mouse_click = None;
                let _ = self.rt.call(
                    "session.select",
                    json!({"session":session,"select":{"Extend":{"x":x,"y":y}}}),
                );
                self.force_dirty = true;
            }
        } else if let Some((session, button)) = &self.mouse_drag
            && let Some((x, y)) = self.pointer_cell_for_session(session)
        {
            self.terminal_input("session.mouse", json!({"session":session,"event":{"action":"Motion","button":button,"x":x,"y":y,"mods":self.mouse_mods()}}));
        }
    }
}

#[path = "mouse/wheel.rs"]
mod wheel;
pub(super) use wheel::{WheelDestination, WheelRemainder};

impl App {
    /// A wheel delta as logical points of content movement toward the end of the content. A
    /// trackpad's pixels are physical; a notched wheel's line is `line` points.
    pub(super) fn wheel_points(&self, delta: MouseScrollDelta, line: f32) -> f32 {
        let points = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * line,
            MouseScrollDelta::PixelDelta(p) => (-p.y / f64::from(self.scale)) as f32,
        };
        if points.is_finite() { points } else { 0.0 }
    }

    pub(super) fn wheel(&mut self, delta: MouseScrollDelta) {
        self.wheel_phased(delta, TouchPhase::Moved);
    }

    /// The wheel over a long list of the open form moves that list's window by whole rows (a
    /// trackpad's pixel deltas add up until they are worth one).
    fn form_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        const ROW: f32 = 30.0;
        if self.overlay != Overlay::Palette || self.form.is_none() {
            return false;
        }
        let [_, _, width, height] = self.geometry().viewport;
        // A long multiline text scrolls by its own lines, a list by its rows.
        let by_line = self.wheel_points(delta, 20.0);
        if self.form_text_wheel(by_line) {
            return true;
        }
        let by = self.wheel_points(delta, ROW);
        if let Some(form) = self.form.as_mut()
            && crate::app::cx::forward_form::wheel(form, width, height, by)
        {
            self.force_dirty = true;
            return true;
        }
        let point = self.logical_pointer();
        let Some((at, first, shown)) =
            super::popover::form_wheel_target(self, width, height, point)
        else {
            return false;
        };
        let travel = self.wheel_points(delta, ROW);
        let Some(form) = self.form.as_mut() else {
            return true;
        };
        form.wheel += travel;
        let steps = (form.wheel / ROW).trunc();
        if steps != 0.0 {
            form.wheel -= steps * ROW;
            let field = &mut form.fields[at];
            let total = field.options().len();
            let first = super::kit::wheel_window(first, total, shown, steps as isize);
            field.window.set(first);
            field.browsing = true;
            // Enter runs the form with what is chosen: that stays an option that shows.
            let chosen = match field.repository_at() {
                Some(at) => Some(at),
                None => (!field.unset && !field.options().is_empty()).then_some(field.index),
            };
            let next = chosen.and_then(|chosen| {
                let window = first..(first + shown).min(total);
                let enabled = |i: &usize| !field.options()[*i].disabled;
                (!window.contains(&chosen))
                    .then(|| window.filter(enabled).min_by_key(|i| i.abs_diff(chosen)))
                    .flatten()
            });
            if let Some(next) = next {
                // A picker that must be chosen goes back to unchosen: scrolling chooses
                // nothing. One that may be left out would then act on a default instead.
                if matches!(field.control, super::form::Control::Pick(_)) && !field.optional {
                    field.unset = true;
                } else {
                    form.select(at, next);
                }
            }
            self.force_dirty = true;
        }
        true
    }

    pub(super) fn wheel_phased(&mut self, delta: MouseScrollDelta, phase: TouchPhase) {
        self.page_input();
        if self.overlay == Overlay::ChooseLayout {
            self.wheel_remainder = WheelRemainder::default();
            self.layout_picker_wheel(delta);
            return self.sync();
        }
        self.wheel_scroll(delta, phase);
        // Lines scrolled under a held drag: the range follows the pointer.
        self.review_drag_moved();
    }

    fn wheel_scroll(&mut self, delta: MouseScrollDelta, phase: TouchPhase) {
        if self.form_wheel(delta) || self.composer_wheel(delta) {
            self.wheel_remainder = WheelRemainder::default();
            return;
        }
        if self.settings_open() {
            // The sheet scrolls by pixels: the system's own delta (already natural-scrolling,
            // speed and momentum) moves the content as far as the fingers moved.
            self.wheel_remainder = WheelRemainder::default();
            let dy = self.wheel_points(delta, self.cell.1 / self.scale);
            if dy != 0.0 {
                self.settings_wheel(dy);
            }
            return;
        }
        // Modal overlays own the wheel before any title-bar, CX or pane hit testing. Clear
        // terminal fractions as well, so closing a modal cannot complete an old gesture.
        if matches!(
            self.overlay,
            Overlay::Palette | Overlay::Quit | Overlay::Bell
        ) {
            self.wheel_remainder = WheelRemainder::default();
            if self.overlay == Overlay::Palette {
                self.cx_wheel(delta);
            } else if self.overlay == Overlay::Bell {
                // The inbox scrolls by whole entries. Outside its list, the modal still
                // consumes the event rather than passing it through to the terminal.
                let rows = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() * y.abs().ceil(),
                    MouseScrollDelta::PixelDelta(p) => {
                        -(p.y / f64::from(self.scale) / 50.0).round() as f32
                    }
                };
                if rows != 0.0 {
                    self.bell_wheel(rows as isize);
                }
            }
            return;
        }
        let point = self.logical_pointer();
        if self.cx_wheel(delta) || self.scroll_title_tabs(delta) || self.scroll_overflow(delta) {
            return;
        }
        let geometry = self.geometry();
        if self.overlay == Overlay::Attention && self.card_contains(point) {
            self.wheel_remainder = WheelRemainder::default();
            let dy = self.wheel_points(delta, 20.0);
            if dy != 0.0 {
                self.scroll_card(dy);
            }
            return;
        }
        if self.overlay == Overlay::Confirm
            && let Some(layout) = self.confirm_layout()
            && contains(layout.review_body, point)
            && let Some(review) = self
                .confirm
                .as_mut()
                .and_then(|card| card.rich.as_mut())
                .and_then(|rich| rich.review.as_mut())
        {
            self.wheel_remainder = WheelRemainder::default();
            let delta = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y.round() as isize,
                MouseScrollDelta::PixelDelta(p) => {
                    -(p.y / f64::from(self.scale) / 19.0).round() as isize
                }
            };
            let total = review.lines((layout.review_body[2] - 24.0).max(0.0)).len();
            let max = total.saturating_sub(layout.review_visible_lines.max(1));
            review.scroll = review.scroll.saturating_add_signed(delta).min(max);
            self.force_dirty = true;
            self.sync();
            return;
        }
        let (target, (x, y)) = if geometry
            .left_panel
            .is_some_and(|rect| contains(rect, point))
        {
            (WheelDestination::Sidebar, (0, 0))
        } else if geometry
            .right_panel
            .is_some_and(|rect| contains(rect, point))
        {
            (WheelDestination::RightPanel, (0, 0))
        } else if let Some((view, pane, point)) = self.pane_at(point) {
            (
                WheelDestination::Terminal(view.session.clone()),
                geometry.terminal_cell(&pane, point),
            )
        } else if let Some(session) = self.active_session() {
            (WheelDestination::Terminal(session.to_owned()), (0, 0))
        } else {
            self.wheel_remainder = WheelRemainder::default();
            return;
        };
        // A terminal steps by its cell height; a panel list by the height of the row under the
        // pointer, so the list follows the fingers as far as the terminal would.
        let unit = match target {
            WheelDestination::Sidebar | WheelDestination::RightPanel => {
                self.panel_wheel_unit() * self.scale
            }
            _ => self.cell.1,
        };
        let lines = self
            .wheel_remainder
            .accumulate(&target, self.modifiers, delta, phase, unit);
        if lines == 0 {
            return;
        }
        if let WheelDestination::Terminal(session) = target {
            self.terminal_input(
                "session.wheel",
                json!({"session":session,"lines":lines,"x":x,"y":y,"mods":self.mouse_mods()}),
            );
        } else {
            self.panel_wheel(lines);
        }
    }
}

impl App {
    /// Hovering a row of a list that has a selection lens (the palette, the workspace dropdown,
    /// the tab overflow) moves the selection there, so the lens follows the pointer.
    pub(super) fn hover_selects_row(&mut self) {
        let [_, _, width, height] = self.geometry().viewport;
        let point = self.logical_pointer();
        let picked = match self.overlay {
            Overlay::Sessions => super::popover::overflow::row_at(self, width, height, point),
            Overlay::Workspaces => super::workspaces::row_at(self, width, height, point),
            Overlay::Palette if self.form.is_none() && self.pending_action.is_none() => {
                match super::popover::palette_hit(self, width, height, point) {
                    Some(super::popover::PaletteHit::Row(index)) => Some(index),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(index) = picked
            && index != self.selected
        {
            self.selected = index;
            self.pick_preview();
            self.list_is_mine();
            self.force_dirty = true;
            self.sync();
        }
    }

    /// A wheel over the tab-overflow list moves it by whole rows; true when the pointer was over
    /// the dropdown (the scroll is not for anything else).
    pub(super) fn scroll_overflow(&mut self, delta: MouseScrollDelta) -> bool {
        if self.overlay != Overlay::Sessions {
            return false;
        }
        let [_, _, width, height] = self.geometry().viewport;
        let layout = super::popover::overflow::layout(self, width, height);
        if !contains(layout.panel, self.logical_pointer()) {
            return false;
        }
        let row = super::kit::ROW_TWO_LINE;
        let travel = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * row,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / self.scale,
        };
        let total = layout.tabs.len();
        if !travel.is_finite() || total <= layout.capacity {
            return true;
        }
        self.overflow_wheel += travel;
        let steps = (self.overflow_wheel / row).trunc();
        if steps != 0.0 {
            self.overflow_wheel -= steps * row;
            let first =
                super::kit::wheel_window(layout.first, total, layout.capacity, steps as isize);
            if first != layout.first {
                self.overflow_first = first;
                // The selection stays among the rows shown.
                self.selected = self.selected.clamp(first, first + layout.capacity - 1);
                self.list_is_mine();
                self.force_dirty = true;
                self.sync();
            }
        }
        true
    }

    /// A wheel or trackpad scroll over the title-bar tabs slides the strip sideways; true when
    /// the pointer was over the strip (the scroll is not for anything else). A trackpad moves
    /// it under the fingers; a wheel step glides.
    pub(super) fn scroll_title_tabs(&mut self, delta: MouseScrollDelta) -> bool {
        if self.overlay != Overlay::None || !super::chrome::tabs_in_titlebar(self) {
            return false;
        }
        let point = self.logical_pointer();
        let width = self.geometry().viewport[2];
        let toolbar = super::chrome::Toolbar::new(self, width);
        if !toolbar.tray().is_some_and(|tray| contains(tray, point)) {
            return false;
        }
        let Some(strip) = toolbar.strip() else {
            return true;
        };
        let max = strip.max_offset();
        // Either axis scrolls the strip: the larger one counts.
        const PER_LINE: f32 = 48.0;
        let (travel, smooth) = match delta {
            MouseScrollDelta::LineDelta(x, y) => {
                (-(if x.abs() > y.abs() { x } else { y }) * PER_LINE, false)
            }
            MouseScrollDelta::PixelDelta(p) => {
                let (x, y) = (p.x as f32, p.y as f32);
                (-(if x.abs() > y.abs() { x } else { y }) / self.scale, true)
            }
        };
        if !travel.is_finite() || max <= 0.0 {
            return true;
        }
        let now = Instant::now();
        if smooth {
            let at = (strip.offset + travel).clamp(0.0, max);
            self.tab_strip.jump_to(at, now);
        } else {
            let at = (self.tab_strip.target() + travel).clamp(0.0, max);
            let motion = self.motion_allowed();
            self.tab_strip.go_to(at, now, motion);
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    pub(super) fn left_release(&mut self) {
        if self.overlay == Overlay::ChooseLayout {
            return;
        }
        self.form_release();
        self.output_view_release();
        if self.settings_open() {
            self.settings_release();
            return;
        }
        if self.review_drag_release() {
            return;
        }
        self.composer_release();
        if self.panels.agents_drag.is_some() {
            self.end_agents_drag();
            return;
        }
        if self.sidebar_drag.is_some() {
            self.end_sidebar_drag(true);
            return;
        }
        if self.right_drag.is_some() {
            self.end_right_drag(true);
            return;
        }
        if self.tab_drag.is_some() {
            self.finish_tab_drag();
            return;
        }
        if self.resize_drag.is_some() {
            self.end_divider_drag();
            return;
        }
        if self.float_drag.is_some() {
            self.end_float_drag();
            return;
        }
        self.selecting = None;
        // The selection is done: Core copies it when copy-on-release is on (the text then reaches
        // the system clipboard through `clipboard.written`).
        if let Some(session) = self.selection_to_finish.take() {
            let _ = self
                .rt
                .call("session.select_end", json!({"session":session}));
        }
        // A click released where it was pressed (no drag) moves the shell's cursor; Core
        // decides whether that cell is on the command line.
        if let Some((session, x, y)) = self.click_to_move.take()
            && self.pointer_cell_for_session(&session) == Some((x, y))
        {
            self.terminal_input(
                "session.click_cursor",
                json!({"session":session,"x":x,"y":y}),
            );
        }
        if self.pane_drag.is_some() {
            self.finish_pane_drag_at_pointer();
            return;
        }
        if let Some((session, button)) = self.mouse_drag.take()
            && let Some((x, y)) = self.pointer_cell_for_session(&session)
        {
            self.terminal_input("session.mouse", json!({"session":session,"event":{"action":"Release","button":button,"x":x,"y":y,"mods":self.mouse_mods()}}));
        }
    }
}
