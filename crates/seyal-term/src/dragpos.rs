//! Where the pointer is while files are dragged over the window. The operating system sends no
//! pointer events during such a drag (and the drag events carry no position), so the pointer is
//! asked for directly where the platform can say.

use winit::window::Window;

/// The pointer in the window's own physical pixels, or `None` when the platform cannot say.
pub(crate) fn pointer_in_window(window: &Window) -> Option<(f64, f64)> {
    #[cfg(target_os = "macos")]
    {
        let mouse = macos_mouse_location()?;
        let inner = window.inner_position().ok()?;
        Some(to_window(
            mouse,
            (f64::from(inner.x), f64::from(inner.y)),
            window.scale_factor(),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}

/// The pointer in screen points with the origin at the top left of the primary screen.
#[cfg(target_os = "macos")]
fn macos_mouse_location() -> Option<(f64, f64)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    let mtm = MainThreadMarker::new()?;
    let primary_height = NSScreen::screens(mtm).firstObject()?.frame().size.height;
    let at = NSEvent::mouseLocation();
    Some((at.x, primary_height - at.y))
}

/// Screen points (top-left origin) to physical pixels inside a window whose content starts at
/// `inner` physical screen pixels.
#[cfg(any(target_os = "macos", test))]
fn to_window(mouse: (f64, f64), inner: (f64, f64), scale: f64) -> (f64, f64) {
    (mouse.0 * scale - inner.0, mouse.1 * scale - inner.1)
}

#[cfg(test)]
mod tests {
    use super::to_window;

    #[test]
    fn screen_points_become_window_pixels() {
        // A window whose content starts at (100, 80) physical pixels on a 2x display; the
        // pointer is at (150, 120) points, which is (200, 160) pixels inside the window.
        assert_eq!(
            to_window((150.0, 120.0), (100.0, 80.0), 2.0),
            (200.0, 160.0)
        );
        // Left of and above the window the position is negative: over no pane.
        assert!(to_window((10.0, 10.0), (100.0, 80.0), 1.0).0 < 0.0);
    }
}
