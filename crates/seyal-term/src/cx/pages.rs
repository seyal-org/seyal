//! The pages of the Connections view that are not a list of hosts. A stub: each shows its title
//! only. Kubernetes is `kube_page.rs`'s.

use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey};

use super::view::Page;
use super::{App, UiRect, UiScene, kube_page};
use crate::app::gpu::UiText;

/// The title of a page, at the top of its area.
pub(super) fn title(app: &App, scene: &mut UiScene, text: &str, [x, y, w, _]: UiRect) {
    scene.text(UiText {
        rect: [x + 16.0, y + 14.0, (w - 32.0).max(0.0), 20.0],
        text: text.to_owned(),
        color: app.chrome_colors().text,
        size: 15.0,
        weight: true,
        ..UiText::default()
    });
}

fn name(page: &Page) -> &'static str {
    match page {
        Page::Kubernetes => "Kubernetes",
        Page::Forwards => "Forwards",
        Page::Keys => "SSH Keys",
        Page::Activity => "Activity",
        Page::Agents => "Agent Access",
        _ => "",
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, page: Page, area: UiRect) {
    if page == Page::Kubernetes {
        let context = app
            .cx
            .request
            .as_ref()
            .and_then(|show| show.group.as_deref());
        kube_page::draw(app, scene, page, area, context);
    } else {
        title(app, scene, name(&page), area);
    }
}

pub(super) fn key(app: &mut App, page: Page, key: &WinitKey) -> bool {
    page == Page::Kubernetes && kube_page::key(app, page, key)
}

pub(super) fn click(app: &mut App, page: Page, point: [f32; 2]) -> bool {
    page == Page::Kubernetes && kube_page::click(app, page, point)
}

pub(super) fn wheel(app: &mut App, page: Page, delta: MouseScrollDelta) -> bool {
    page == Page::Kubernetes && kube_page::wheel(app, page, delta)
}

/// What a screen reader is told of the page: `(id offset kept by the view, words, selected)`.
pub(super) fn accessible(app: &App, page: Page) -> Vec<(u64, String, bool)> {
    if page == Page::Kubernetes {
        kube_page::accessible(app, page)
    } else {
        vec![(0, format!("{}, heading", name(&page)), false)]
    }
}

/// A tab of the host panel that lists what a page does, for one host.
#[allow(dead_code, reason = "called by the panel")]
pub(super) fn host_tab(app: &App, scene: &mut UiScene, _host_id: &str, tab: &str, area: UiRect) {
    title(app, scene, tab, area);
}
