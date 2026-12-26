//! The menu of a pane header's host chip. A stub: until it is filled, no press opens it and it
//! is never open. While it is open `App::cx_open` is true, so keys, presses, wheel, paste and
//! drops come here and reach no pane.

use winit::keyboard::Key as WinitKey;

use super::{App, UiScene, panels};

#[derive(Default)]
pub(in crate::app) struct State {}

impl App {
    /// A press on `pane`'s header, before its buttons; `point` is in the pane's coordinates.
    /// `App::pane_location_rect` is where the chip is.
    pub(in crate::app) fn chip_menu_click(&mut self, _pane: &str, _point: (f32, f32)) -> bool {
        false
    }

    pub(in crate::app) fn chip_menu_accessible(&self) -> Option<panels::AccessiblePanel> {
        None
    }

    pub(in crate::app) fn chip_menu_accessible_click(&mut self, _node: accesskit::NodeId) {}

    pub(in crate::app) fn chip_menu_open(&self) -> bool {
        false
    }

    pub(in crate::app) fn chip_menu_close(&mut self) {}

    pub(in crate::app) fn chip_menu_key(&mut self, _key: &WinitKey) {}

    pub(in crate::app) fn chip_menu_pick(&mut self, _point: (f32, f32)) -> bool {
        false
    }

    pub(in crate::app) fn chip_menu_hover(&mut self) {}

    pub(in crate::app) fn chip_menu_draw(&self, _scene: &mut UiScene, _width: f32, _height: f32) {}
}
