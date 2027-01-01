//! The text zoom: the terminal's font size (`term.font_size`, changed by the zoom keys) also grows
//! everything drawn in points, so rows, headers, menus, cards and their hit areas grow with the
//! terminal. The interface never goes under its normal size: its text is already at the type
//! scale's floor (`tokens::INFO_MIN`).

use super::App;

/// The font size at which the interface has its normal size (the default `term.font_size`).
pub(super) const BASE_FONT: f32 = 14.0;
/// The most the interface grows, so a very large font still leaves a usable window.
pub(super) const MOST_ZOOM: f32 = 2.0;

/// The zoom for a terminal font size.
pub(super) fn zoom_for(font_size: f32) -> f32 {
    (font_size / BASE_FONT).clamp(1.0, MOST_ZOOM)
}

impl App {
    pub(super) fn ui_zoom(&self) -> f32 {
        zoom_for(self.font_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_follows_a_larger_terminal_font_and_never_shrinks() {
        assert_eq!(zoom_for(14.0), 1.0);
        assert_eq!(zoom_for(12.0), 1.0);
        assert_eq!(zoom_for(6.0), 1.0);
        assert!((zoom_for(20.0) - 20.0 / 14.0).abs() < 1e-6);
        assert_eq!(zoom_for(72.0), MOST_ZOOM);
    }
}
