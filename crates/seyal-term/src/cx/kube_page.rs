//! The Kubernetes page of the Connections view. A stub: it shows its title only.

use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey};

use super::view::Page;
use super::{App, UiRect, UiScene, pages};

/// `context` is the one `connections.show` named.
pub(super) fn draw(
    app: &App,
    scene: &mut UiScene,
    _page: Page,
    area: UiRect,
    _context: Option<&str>,
) {
    pages::title(app, scene, "Kubernetes", area);
}

pub(super) fn key(_app: &mut App, _page: Page, _key: &WinitKey) -> bool {
    false
}

pub(super) fn click(_app: &mut App, _page: Page, _point: [f32; 2]) -> bool {
    false
}

pub(super) fn wheel(_app: &mut App, _page: Page, _delta: MouseScrollDelta) -> bool {
    false
}

pub(super) fn accessible(_app: &App, _page: Page) -> Vec<(u64, String, bool)> {
    vec![(0, "Kubernetes, heading".to_owned(), false)]
}

#[allow(dead_code, reason = "called by the panel")]
pub(super) fn host_tab(app: &App, scene: &mut UiScene, _host_id: &str, tab: &str, area: UiRect) {
    pages::title(app, scene, tab, area);
}
