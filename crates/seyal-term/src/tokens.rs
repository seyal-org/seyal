//! Design tokens shared by every chrome surface (`docs/design/design-system.md` §2–§3): the
//! elevation tiers and the raised fill. Colours per finish live in `appearance`.

use super::gpu::{UiColor, UiShadow, UiShape};

/// How far a surface sits above the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Elevation {
    /// Pane cards: a hairline-soft shadow just under the card.
    Card,
    /// The selection lens, capsules and buttons.
    Raised,
    /// Menus, popovers, toasts and sheets.
    Floating,
}

const fn black(alpha: u8) -> UiColor {
    [0, 0, 0, alpha]
}

const fn shadow(alpha: u8, y: f32, blur: f32) -> UiShadow {
    UiShadow {
        color: black(alpha),
        offset: [0.0, y],
        blur,
        spread: 0.0,
    }
}

/// The two drop shadows of a tier. Blur is the Gaussian sigma in logical points (half of the CSS
/// blur radius the design specifies). Dark finishes need deeper shadows to read at all.
pub(crate) fn elevation(tier: Elevation, dark: bool) -> [UiShadow; 2] {
    match (tier, dark) {
        (Elevation::Card, false) => [shadow(10, 1.0, 1.5), UiShadow::default()],
        (Elevation::Card, true) => [shadow(90, 2.0, 5.0), UiShadow::default()],
        (Elevation::Raised, false) => [shadow(18, 1.0, 1.0), shadow(13, 3.0, 5.0)],
        (Elevation::Raised, true) => [shadow(115, 2.0, 6.0), UiShadow::default()],
        (Elevation::Floating, false) => [shadow(41, 12.0, 20.0), shadow(15, 2.0, 3.0)],
        (Elevation::Floating, true) => [shadow(153, 16.0, 24.0), shadow(60, 2.0, 4.0)],
    }
}

/// A raised surface (lens, capsule, button): its fill, gradient end and inner top highlight. On
/// light finishes it is flat white; on dark ones a subtle top-lit gradient with a faint highlight.
pub(crate) fn raised(dark: bool) -> (UiColor, Option<UiColor>, UiColor) {
    if dark {
        (
            [0x34, 0x35, 0x3b, 255],
            Some([0x2b, 0x2c, 0x31, 255]),
            [255, 255, 255, 18],
        )
    } else {
        ([255, 255, 255, 255], None, [0; 4])
    }
}

/// The raised capsule shape (the selection lens) at `rect`.
pub(crate) fn raised_shape(rect: super::gpu::UiRect, radius: f32, dark: bool) -> UiShape {
    let (fill, fill_end, highlight) = raised(dark);
    UiShape {
        rect,
        fill,
        fill_end,
        highlight,
        border: [0; 4],
        border_width: Some(0.0),
        radii: [radius; 4],
        shadows: elevation(Elevation::Raised, dark),
        ..UiShape::default()
    }
}

/// The row hover wash: a faint darkening on light finishes, a faint lightening on dark ones.
pub(crate) fn hover(dark: bool) -> UiColor {
    if dark {
        [255, 255, 255, 12]
    } else {
        [0, 0, 0, 10]
    }
}

/// The tray that holds title-bar tab capsules: a little stronger than a hover wash.
pub(crate) fn tray(dark: bool) -> UiColor {
    if dark {
        [255, 255, 255, 15]
    } else {
        [0, 0, 0, 14]
    }
}

/// True when a fill reads as dark, for surfaces drawn without the finish at hand.
pub(crate) fn is_dark(fill: UiColor) -> bool {
    u16::from(fill[0]) + u16::from(fill[1]) + u16::from(fill[2]) <= 400
}

/// The selection lens and sidebar row radius in logical points.
pub(crate) const RADIUS_LENS: f32 = 11.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tier_casts_a_visible_downward_shadow() {
        for dark in [false, true] {
            for tier in [Elevation::Card, Elevation::Raised, Elevation::Floating] {
                let [a, _] = elevation(tier, dark);
                assert!(
                    a.color[3] > 0 && a.offset[1] > 0.0 && a.blur > 0.0,
                    "{tier:?}"
                );
            }
        }
    }

    #[test]
    fn higher_tiers_cast_longer_shadows() {
        for dark in [false, true] {
            let reach = |t| {
                elevation(t, dark)
                    .iter()
                    .map(|s| s.offset[1] + s.blur)
                    .fold(0.0, f32::max)
            };
            assert!(reach(Elevation::Card) < reach(Elevation::Raised));
            assert!(reach(Elevation::Raised) < reach(Elevation::Floating));
        }
    }

    #[test]
    fn dark_detection_matches_the_chrome_rule() {
        assert!(is_dark([0x17, 0x18, 0x1b, 255]));
        assert!(!is_dark([0xf1, 0xf1, 0xf4, 255]));
    }
}
