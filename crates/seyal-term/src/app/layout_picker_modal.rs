//! The chooser owns gestures and keeps their repeats from crossing back into the terminal.

use super::*;
use winit::keyboard::PhysicalKey;

#[derive(Default)]
pub(super) struct HeldKeys(HashSet<PhysicalKey>);

impl HeldKeys {
    pub(super) fn hold(&mut self, key: PhysicalKey) {
        self.0.insert(key);
    }

    pub(super) fn consumes(
        &mut self,
        key: PhysicalKey,
        state: ElementState,
        repeat: bool,
        taking_keys: bool,
    ) -> bool {
        if state == ElementState::Released {
            return self.0.remove(&key);
        }
        if taking_keys {
            self.hold(key);
            return false;
        }
        if repeat {
            return self.0.contains(&key);
        }
        // A release can happen while the window is unfocused. A new press starts a new gesture.
        self.0.remove(&key);
        false
    }
}

impl App {
    pub(super) fn end_layout_picker_gestures(&mut self) {
        self.review_drag_cancel();
        self.composer_release();
        self.form_release();
        self.end_sidebar_drag(false);
        self.end_right_drag(false);
        if let Some((_, height)) = self.panels.agents_drag.take() {
            self.panels.agents_height = height;
        }
        if self.resize_drag.take().is_some() {
            self.last_divider_click = None;
        }
        self.resize_preview = None;
        self.float_drag = None;
        self.tab_drag = None;
        if self.pane_drag.take().is_some() {
            self.last_header_click = None;
        }
        self.pane_drag_start = None;
        self.pane_drag_moved = false;
        self.content_drag = false;
        self.drop_preview = None;
        self.pending_link = None;
        self.clear_hover_link();
        self.selecting = None;
        self.selection_to_finish = None;
        self.click_to_move = None;
        self.last_mouse_click = None;

        // A program that saw the press gets its matching release before the chooser takes over.
        if let Some((session, button)) = self.mouse_drag.take()
            && let Some((x, y)) = self.pointer_cell_for_session(&session)
        {
            self.terminal_input("session.mouse", json!({
                "session": session,
                "event": {"action":"Release","button":button,"x":x,"y":y,"mods":self.mouse_mods()}
            }));
        }
        self.drops = Default::default();
        self.wheel_remainder = Default::default();
        super::kit::set_press(None);
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn layout_picker_held_keys_stop_at_keep_until_physical_release() {
        let mut keys = HeldKeys::default();
        let enter = PhysicalKey::Code(KeyCode::Enter);
        let arrow = PhysicalKey::Code(KeyCode::ArrowRight);
        let pressed = ElementState::Pressed;
        let released = ElementState::Released;
        assert!(!keys.consumes(enter, pressed, false, true));
        assert!(!keys.consumes(arrow, pressed, true, true));
        // The barrier buffers only input intended for the destination.
        assert!(keys.consumes(enter, pressed, true, false));
        assert!(keys.consumes(arrow, pressed, true, false));
        assert!(!keys.consumes(PhysicalKey::Code(KeyCode::KeyA), pressed, false, false));
        assert!(keys.consumes(enter, released, false, false));
        assert!(!keys.consumes(enter, pressed, false, false));
        assert!(!keys.consumes(arrow, pressed, false, false));
        assert!(!keys.consumes(arrow, pressed, true, false));
    }

    #[cfg(feature = "embedded")]
    #[test]
    fn layout_picker_ends_active_drags_and_shields_pointer_and_file_drop() {
        let mut app = App::with_runtime(None, Runtime::new());
        app.viewport_size = (1280, 720);
        app.cell = (9.0, 18.0);
        let workspace = app
            .rt
            .call("workspace.create", json!({"name":"test"}))
            .unwrap();
        let command = r#"seq 1 120; echo ready-to-read; IFS= read -r line; printf 'received<%s>\n' "$line"; exec sleep 30"#;
        let tab = app
            .rt
            .call(
                "tab.create",
                json!({
                    "workspace": workspace["workspace"],
                    "argv": ["/bin/sh","-c",command]
                }),
            )
            .unwrap();
        app.rt
            .call(
                "pane.split",
                json!({
                    "pane": tab["pane"], "dir": "right",
                    "argv": ["/bin/sh","-c",command]
                }),
            )
            .unwrap();
        app.refresh_layout();
        ui_tests::render_until(&mut app, "ready-to-read");
        let left = app
            .views
            .iter()
            .min_by(|a, b| a.rect[0].total_cmp(&b.rect[0]))
            .unwrap();
        let [x, y, w, h] = app.geometry().workspace;
        let point = |x: f32, y: f32| winit::dpi::PhysicalPosition::new(f64::from(x), f64::from(y));
        let divider = x + (left.rect[0] + left.rect[2]) * w;
        app.cursor_moved(point(divider, y + h * 0.5));
        assert!(app.begin_divider_drag());
        app.cursor_moved(point(x + w * 0.7, y + h * 0.5));
        assert!(app.resize_preview.is_some());
        app.move_pointer((f64::from(x + w * 0.25), f64::from(y + h * 0.5)));
        app.drop_hover();
        assert!(app.drops.highlight.is_some());
        app.mouse_drag = Some((app.views[0].session.clone(), CoreMouseButton::Left));

        app.run_command(keys::Command::ChooseLayout);

        assert!(app.mouse_drag.is_none());
        assert!(app.resize_drag.is_none());
        assert!(app.resize_preview.is_none());
        assert!(app.drops.highlight.is_none());

        let tree = app.accessible_tree(&mut AccessibilityIds::default(), &[], &app.geometry());
        let focus = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        assert!(
            focus
                .1
                .label()
                .is_some_and(|label| label.starts_with("Lead and one agent"))
        );

        let before = app.rt.call("layout.get", json!({})).unwrap();
        app.cursor_moved(point(x + w * 0.3, y + h * 0.5));
        let session = app
            .pane_at(app.logical_pointer())
            .unwrap()
            .0
            .session
            .clone();
        let scroll = app.rt.screen(&session).unwrap().0.scroll;
        assert!(scroll.history > 0);
        app.left_release();
        app.wheel(winit::event::MouseScrollDelta::LineDelta(0.0, 10.0));
        assert_eq!(app.rt.screen(&session).unwrap().0.scroll, scroll);
        app.drop_hover();
        app.dropped_file(std::path::Path::new("/tmp/covered-terminal"));
        assert!(app.drops.highlight.is_none());
        assert_eq!(app.rt.call("layout.get", json!({})).unwrap(), before);

        app.close_layout_picker();
        app.rt
            .call(
                "session.send_text",
                json!({"session":session,"text":"sentinel\r"}),
            )
            .unwrap();
        ui_tests::render_until(&mut app, "received<sentinel>");
    }
}
