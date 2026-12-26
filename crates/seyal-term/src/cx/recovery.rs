//! The card under a pane whose saved-host ssh has ended. A stub: until it is filled it draws
//! nothing and takes nothing.

use serde_json::Value;
use winit::keyboard::Key as WinitKey;

use super::{App, UiRect, UiScene, panels};

#[derive(Default)]
pub(in crate::app) struct State {}

impl App {
    /// Called once per visible pane, over its text; `body` is the pane's content rectangle.
    pub(in crate::app) fn recovery_draw(&self, _scene: &mut UiScene, _pane: &str, _body: UiRect) {}

    /// A press in `pane`'s body, before a selection starts; `point` is in the pane's coordinates.
    pub(in crate::app) fn recovery_click(&mut self, _pane: &str, _point: (f32, f32)) -> bool {
        false
    }

    /// A key on the focused pane when its row has `ended` and its program has exited.
    pub(in crate::app) fn recovery_key(&mut self, _key: &WinitKey) -> bool {
        false
    }

    pub(in crate::app) fn recovery_accessible(&self) -> Option<panels::AccessiblePanel> {
        None
    }

    pub(in crate::app) fn recovery_accessible_click(&mut self, _node: accesskit::NodeId) -> bool {
        false
    }

    pub(in crate::app) fn recovery_answered(&mut self, _name: &str, _value: &Value) -> bool {
        false
    }
}
