//! The text zoom: the terminal's font size (`term.font_size`, changed by the zoom keys) also grows
//! everything drawn in points, so rows, headers, menus, cards and their hit areas grow with the
//! terminal. The interface never goes under its normal size: its text is already at the type
//! scale's floor (`tokens::INFO_MIN`).
//!
//! The interface has its normal size at the font size the setting had when this version first
//! ran (`ui.zoom_base_font`, recorded once), so a font someone chose earlier does not enlarge
//! the window by itself; only zooming from then on does.

use super::App;

/// The font size at which the interface has its normal size until a base is recorded.
pub(super) const BASE_FONT: f32 = 14.0;
/// The most the interface grows, so a very large font still leaves a usable window.
pub(super) const MOST_ZOOM: f32 = 2.0;

/// The zoom for a terminal font size.
pub(super) fn zoom_for(font_size: f32, base: f32) -> f32 {
    (font_size / base.max(1.0)).clamp(1.0, MOST_ZOOM)
}

impl App {
    pub(super) fn ui_zoom(&self) -> f32 {
        zoom_for(self.font_size, self.zoom_base)
    }

    /// The base font size: the recorded one, else (first run of this version) the size the font
    /// has now, which is recorded so it stays when the font is zoomed later.
    pub(super) fn zoom_base_for(&self, recorded: &serde_json::Value, font_size: f32) -> f32 {
        match recorded.as_u64().filter(|size| (6..=72).contains(size)) {
            Some(size) => size as f32,
            None => {
                let size = font_size.round().clamp(6.0, 72.0);
                // A failed write leaves the base unrecorded; it is recorded on the next read.
                let _ = self.rt.call(
                    "settings.set",
                    serde_json::json!({"key": "ui.zoom_base_font", "value": size as u64}),
                );
                size
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_follows_a_larger_terminal_font_and_never_shrinks() {
        assert_eq!(zoom_for(14.0, 14.0), 1.0);
        assert_eq!(zoom_for(12.0, 14.0), 1.0);
        assert_eq!(zoom_for(6.0, 14.0), 1.0);
        assert!((zoom_for(20.0, 14.0) - 20.0 / 14.0).abs() < 1e-6);
        assert_eq!(zoom_for(72.0, 14.0), MOST_ZOOM);
        // A base of 18: the chosen font is the normal size, zooming from there grows it.
        assert_eq!(zoom_for(18.0, 18.0), 1.0);
        assert!((zoom_for(24.0, 18.0) - 24.0 / 18.0).abs() < 1e-6);
    }

    /// A profile of release 1.0.0 that already chose font size 18 has no recorded base. (The
    /// reading is driven by hand: a whole `settings()` pass changes process-wide text state that
    /// other tests measure with.)
    #[test]
    fn an_upgrade_from_a_profile_with_font_size_18_keeps_the_interface_size_until_zoomed() {
        let mut app = App::with_runtime(None, crate::app::Runtime::new());
        app.call(
            "settings.set",
            serde_json::json!({"key": "term.font_size", "value": 18}),
        );
        let get = |app: &App| {
            app.call(
                "settings.get",
                serde_json::json!({"key": "ui.zoom_base_font"}),
            )["value"]
                .clone()
        };
        assert_eq!(get(&app), 0, "a 1.0.0 profile has no base");
        app.font_size = 18.0;
        app.zoom_base = app.zoom_base_for(&get(&app), app.font_size);
        assert_eq!(
            app.ui_zoom(),
            1.0,
            "the chosen font does not enlarge the window"
        );
        assert_eq!(get(&app), 18, "the size of the first run is recorded");
        // Zooming with the keys from now on changes both together; the base stays.
        app.font_size = 24.0;
        app.zoom_base = app.zoom_base_for(&get(&app), app.font_size);
        assert!((app.ui_zoom() - 24.0 / 18.0).abs() < 1e-6);
        assert_eq!(get(&app), 18);
    }
}
