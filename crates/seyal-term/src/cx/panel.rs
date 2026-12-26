//! The panel of the selected host, beside the Connections view's list (over it in a narrow
//! window). A stub: until it is filled it draws nothing and takes nothing. `App::cx_selected_host`
//! says which host it is about, and `cx.request` carries `tab`, `new_host` and `text`.

use winit::keyboard::Key as WinitKey;

use super::{App, UiRect, UiScene};

/// Draws the panel into `rect`.
pub(super) fn draw(_app: &App, _scene: &mut UiScene, _rect: UiRect) {}

/// A key while the panel has the keyboard. False leaves it to the view.
pub(super) fn key(_app: &mut App, _key: &WinitKey) -> bool {
    false
}

/// A press inside the panel.
pub(super) fn click(_app: &mut App, _point: [f32; 2]) {}
