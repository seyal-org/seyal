//! Design tokens shared by every chrome surface (`docs/design/design-system.md` §2–§3): the
//! elevation tiers and the raised fill. Colours per finish live in `appearance`.

use super::gpu::{LensKind, UiColor, UiShadow, UiShape};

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

/// The type scale. Text that informs is never smaller than [`INFO_MIN`]; a name is
/// [`NAME_SIZE`]. Key caps, count badges and decorative marks are the only things drawn smaller
/// (`type_scale_tests` lists them).
pub(crate) const INFO_MIN: f32 = 12.0;
pub(crate) const NAME_SIZE: f32 = 13.0;
/// The only sizes below [`INFO_MIN`]: a hold-for-shortcuts or count badge (10.5), the number in a
/// pip (10) and the hint pill on a toolbar button (8.5). Each is a few characters of ornament that
/// the row around it already says in full. Up to [`GLYPH_CHARS`] characters at any size are a
/// tile's letter or a glyph, never words.
#[cfg(test)]
pub(crate) const MARK_SIZES: [f32; 3] = [8.5, 10.0, 10.5];
/// The longest text a mark may hold.
#[cfg(test)]
pub(crate) const MARK_CHARS: usize = 8;
#[cfg(test)]
pub(crate) const GLYPH_CHARS: usize = 2;

/// Whether `text` at `size` breaks the type scale: under [`INFO_MIN`] and not a mark.
#[cfg(test)]
pub(crate) fn below_type_scale(text: &str, size: f32, process_mark: bool) -> bool {
    let chars = text.chars().count();
    if process_mark || size <= 0.0 || size >= INFO_MIN || chars <= GLYPH_CHARS {
        return false;
    }
    !(MARK_SIZES.contains(&size) && chars <= MARK_CHARS)
}

#[cfg(test)]
thread_local! {
    static SMALL_TEXT_OK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the type scale check off: for a renderer test that needs a tiny text.
#[cfg(test)]
pub(crate) fn with_small_text<T>(f: impl FnOnce() -> T) -> T {
    SMALL_TEXT_OK.with(|c| c.set(true));
    let out = f();
    SMALL_TEXT_OK.with(|c| c.set(false));
    out
}

/// True while [`with_small_text`] runs.
#[cfg(test)]
pub(crate) fn small_text_allowed() -> bool {
    SMALL_TEXT_OK.with(std::cell::Cell::get)
}

/// Text on the menu lens: white, with hints and icons at 94% white (the approved menu lens).
pub(crate) const ON_LENS: UiColor = [255, 255, 255, 255];
pub(crate) const ON_LENS_MUTED: UiColor = [255, 255, 255, 240];

/// `over` (with its alpha) composited on the opaque `under`.
pub(crate) fn composite(over: UiColor, under: UiColor) -> UiColor {
    let a = f32::from(over[3]) / 255.0;
    let mix = |o: u8, u: u8| (f32::from(o) * a + f32::from(u) * (1.0 - a)).round() as u8;
    [
        mix(over[0], under[0]),
        mix(over[1], under[1]),
        mix(over[2], under[2]),
        255,
    ]
}

/// WCAG contrast of an ink (blended over `bg` when translucent) on `bg`.
pub(crate) fn ink_contrast(ink: UiColor, bg: UiColor) -> f32 {
    super::appearance::contrast(composite(ink, bg), bg)
}

/// `ink` moved toward black (on light surfaces) or white (on dark ones) until it reads at `min`
/// against every one of `backgrounds`; unchanged when it already does. User-set colours pass
/// through here too, so a custom status colour never produces unreadable words.
pub(crate) fn readable(ink: UiColor, backgrounds: &[UiColor], min: f32) -> UiColor {
    let fails = |c: UiColor| backgrounds.iter().any(|bg| ink_contrast(c, *bg) < min);
    if !fails(ink) {
        return ink;
    }
    let dark_bg = backgrounds.iter().all(|bg| is_dark(*bg));
    let toward: u8 = if dark_bg { 255 } else { 0 };
    for step in 1..=100u16 {
        let t = f32::from(step) / 100.0;
        let mix = |v: u8| (f32::from(v) + (f32::from(toward) - f32::from(v)) * t).round() as u8;
        let c = [mix(ink[0]), mix(ink[1]), mix(ink[2]), 255];
        if !fails(c) {
            return c;
        }
    }
    [toward, toward, toward, 255]
}

/// The fill pair (top, bottom of the gradient) behind white text: `base`, darkened only as far as
/// needed so white, the 94 % white of a subtitle and the keycap plate all read at 4.5:1 on the
/// lightest point, so a light accent never washes the text out. A fill already dark enough keeps
/// its hue.
pub(crate) fn on_fill(base: UiColor) -> (UiColor, UiColor) {
    let ok = |c: UiColor| {
        ink_contrast(ON_LENS, c) >= 4.5
            && ink_contrast(ON_LENS_MUTED, c) >= 4.5
            && ink_contrast(ON_LENS, composite(ON_ACCENT_CAP, c)) >= 4.5
    };
    // Lower the lightness (keeping hue and saturation, so the blue stays a blue), step by step.
    let (h, sat, light) = to_hsl(base);
    let mut top = [base[0], base[1], base[2], 255];
    for step in 0..=100u16 {
        top = from_hsl(h, sat, light * (1.0 - f32::from(step) / 100.0));
        if ok(top) {
            break;
        }
    }
    let shade = |v: u8| (f32::from(v) * 0.94).round() as u8;
    (top, [shade(top[0]), shade(top[1]), shade(top[2]), 255])
}

fn to_hsl(c: UiColor) -> (f32, f32, f32) {
    let [r, g, b] = [c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> UiColor {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let q = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [q(r), q(g), q(b), 255]
}

/// Accent-coloured text (links, plain buttons): the accent, moved until it reads at 4.5:1 on the
/// finish's surfaces. The accent itself stays for fills and the focus ring.
pub(crate) fn accent_ink(accent: UiColor, dark: bool) -> UiColor {
    let pop = popover_fill(dark);
    let surfaces: [UiColor; 4] = [
        pop,
        composite(field(dark), pop),
        if dark {
            [0x33, 0x34, 0x37, 255]
        } else {
            [0xe4, 0xe4, 0xe7, 255]
        },
        if dark {
            [0x1d, 0x1e, 0x22, 255]
        } else {
            [0xf1, 0xf1, 0xf4, 255]
        },
    ];
    readable(accent, &surfaces, 4.5)
}

/// Text on a status-coloured fill (the needs-you count): white or near-black, whichever reads
/// better on `fill`.
pub(crate) fn ink_on(fill: UiColor) -> UiColor {
    const DARK: UiColor = [0x1c, 0x1c, 0x1f, 255];
    if ink_contrast(ON_LENS, fill) >= ink_contrast(DARK, fill) {
        ON_LENS
    } else {
        DARK
    }
}

/// Secondary text on a tray or capsule fill (a little darker than the page): the sidebar's ink.
pub(crate) fn text_on_tray(dark: bool) -> UiColor {
    if dark {
        text_secondary(true)
    } else {
        [0x5e, 0x5e, 0x66, 255]
    }
}

/// The menu lens: the accent-filled capsule under the selected or hovered menu row, with a faint
/// inset top highlight and a soft accent glow. Rows on it use [`ON_LENS`] and [`ON_LENS_MUTED`].
pub(crate) fn menu_lens_shape(rect: super::gpu::UiRect, radius: f32, accent: UiColor) -> UiShape {
    UiShape {
        lens: LensKind::Menu,
        rect,
        fill: on_fill(accent).0,
        highlight: [255, 255, 255, 77],
        border: [0; 4],
        border_width: Some(0.0),
        radii: [radius; 4],
        shadows: [
            UiShadow {
                color: [accent[0], accent[1], accent[2], 89],
                offset: [0.0, 2.0],
                blur: 4.0,
                spread: 0.0,
            },
            UiShadow::default(),
        ],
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

pub(crate) const FIELD_CARET_END_GAP: f32 = 2.0;

/// The trailing gap applies at a line's right edge. A logical end inside or to the left
/// of a bidirectional run has glyphs on its right.
pub(crate) fn field_caret_gap(x: f32, width: f32) -> f32 {
    if x >= width - 0.01 {
        FIELD_CARET_END_GAP
    } else {
        0.0
    }
}

/// The selected text in an input, over a solid field surface.
pub(crate) fn field_selection(accent: UiColor, dark: bool) -> UiColor {
    [accent[0], accent[1], accent[2], if dark { 144 } else { 92 }]
}

/// The wash over diff lines being selected: the accent, translucent, so the added and removed
/// washes under it still show.
pub(crate) fn line_select(accent: UiColor, dark: bool) -> UiColor {
    [accent[0], accent[1], accent[2], if dark { 56 } else { 44 }]
}

/// The sidebar row hover wash: the mockup's 4% black on light finishes and 4.5% white on dark
/// ones, drawn over the sidebar's own tint, which reads about 2.5 times stronger than
/// [`hover`] there.
pub(crate) fn row_hover(dark: bool) -> UiColor {
    if dark {
        [255, 255, 255, 26]
    } else {
        [0, 0, 0, 24]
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

/// The modal scrim: a light veil on light finishes, a darker one on dark ones. Fades in over 200 ms.
pub(crate) fn scrim(dark: bool) -> UiColor {
    if dark {
        [0, 0, 0, 82]
    } else {
        [10, 12, 20, 36]
    }
}

/// The 1 pt separator and hairline colour (menu rules, section dividers).
pub(crate) fn line(dark: bool) -> UiColor {
    if dark {
        [255, 255, 255, 18]
    } else {
        [0, 0, 0, 18]
    }
}

/// The fill of a text field sitting on a floating surface.
pub(crate) fn field(dark: bool) -> UiColor {
    if dark {
        [255, 255, 255, 18]
    } else {
        [0, 0, 0, 13]
    }
}

/// The opaque fill of a floating surface (menus, popovers, dialogs, toasts).
pub(crate) fn popover_fill(dark: bool) -> UiColor {
    if dark {
        [0x26, 0x27, 0x2c, 255]
    } else {
        [255, 255, 255, 255]
    }
}

/// The 0.5 pt ring around a floating surface.
pub(crate) fn popover_ring(dark: bool) -> UiColor {
    if dark {
        [255, 255, 255, 26]
    } else {
        [0, 0, 0, 26]
    }
}

/// Secondary text (the design's t2): subtitles, inactive labels, keycap text.
pub(crate) fn text_secondary(dark: bool) -> UiColor {
    if dark {
        [0xc8, 0xc9, 0xd0, 255]
    } else {
        [0x4e, 0x4e, 0x56, 255]
    }
}

/// Tertiary text (the design's t3): hints, counts, placeholders.
pub(crate) fn text_tertiary(dark: bool) -> UiColor {
    if dark {
        [0xae, 0xaf, 0xb7, 255]
    } else {
        [0x60, 0x60, 0x68, 255]
    }
}

/// The accent at 14% over `surface`, opaque: a selected row or an on toggle's wash.
pub(crate) fn accent_tint(surface: UiColor, accent: UiColor) -> UiColor {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * 0.14).round() as u8;
    [
        mix(surface[0], accent[0]),
        mix(surface[1], accent[1]),
        mix(surface[2], accent[2]),
        255,
    ]
}

/// The wash under a row that needs the person (the quit table, the inbox): the needs-you colour at
/// 5 %, light enough that secondary text on it keeps 4.5:1 in both finishes.
pub(crate) const NEEDS_ROW_ALPHA: u8 = 12;

/// A keycap or small chip drawn on the accent (menu lens, primary button): a faint dark veil, so
/// the white text on it only gains contrast whatever the finish blends it to.
pub(crate) const ON_ACCENT_CAP: UiColor = [0, 0, 0, 40];

/// The focus ring round the focused pane card: its width in points.
pub(crate) const FOCUS_RING_WIDTH: f32 = 1.5;

/// The accent's alpha in the focus ring: 75% on dark finishes, 85% on light ones, where 75%
/// falls below the 3:1 non-text contrast against the window surface (#527).
pub(crate) const fn focus_ring_alpha(dark: bool) -> u8 {
    if dark { 191 } else { 217 }
}

/// Corner radii in logical points.
pub(crate) const RADIUS_POPOVER: f32 = 16.0;
pub(crate) const RADIUS_DIALOG: f32 = 18.0;
pub(crate) const RADIUS_HOVER_CARD: f32 = 14.0;
pub(crate) const RADIUS_MENU_ROW: f32 = 10.0;
pub(crate) const RADIUS_BUTTON: f32 = 9.0;
pub(crate) const RADIUS_KEYCAP: f32 = 5.0;
pub(crate) const RADIUS_HINT_BADGE: f32 = 6.0;
/// The hold-for-shortcuts badge: near-black at 90 %, white text, in both appearances.
pub(crate) const HINT_BADGE_FILL: UiColor = [28, 28, 32, 230];
pub(crate) const HINT_BADGE_INK: UiColor = [255, 255, 255, 255];

/// An approval's risk ink: low is green, medium amber, high (and unrated) red.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RiskTone {
    Low,
    Medium,
    High,
}

pub(crate) fn risk_ink(tone: RiskTone, dark: bool) -> UiColor {
    match (tone, dark) {
        (RiskTone::Low, false) => [27, 125, 62, 255],
        (RiskTone::Low, true) => [110, 205, 140, 255],
        (RiskTone::Medium, false) => [160, 92, 16, 255],
        (RiskTone::Medium, true) => [240, 170, 80, 255],
        (RiskTone::High, false) => [190, 40, 52, 255],
        (RiskTone::High, true) => [240, 120, 128, 255],
    }
}

/// A diff line's wash: the success colour at 14 %, the failure colour at 12 %.
pub(crate) fn diff_wash(added: bool) -> UiColor {
    if added {
        [47, 161, 74, 36]
    } else {
        [217, 69, 59, 31]
    }
}

/// A diff line's ink.
pub(crate) fn diff_ink(added: bool, dark: bool) -> UiColor {
    match (added, dark) {
        (true, true) => [126, 214, 148, 255],
        (true, false) => [26, 110, 48, 255],
        (false, true) => [255, 140, 134, 255],
        (false, false) => [176, 36, 34, 255],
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
    fn the_menu_lens_is_accent_filled_with_a_glow_and_a_top_highlight() {
        let accent = [63, 106, 246, 255];
        let lens = menu_lens_shape([0.0, 0.0, 100.0, 34.0], 10.0, accent);
        assert_eq!(lens.fill, on_fill(accent).0);
        assert!(lens.highlight[3] > 0);
        assert_eq!(lens.shadows[0].color[..3], accent[..3]);
        assert!(lens.shadows[0].offset[1] > 0.0 && lens.shadows[0].blur > 0.0);
        assert!(ON_LENS_MUTED[3] < ON_LENS[3]);
    }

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
    fn the_accent_tint_is_a_14_percent_opaque_wash() {
        assert_eq!(
            accent_tint([0, 0, 0, 255], [100, 200, 50, 255]),
            [14, 28, 7, 255]
        );
        assert_eq!(accent_tint([9, 9, 9, 7], [9, 9, 9, 255]), [9, 9, 9, 255]);
    }

    #[test]
    fn dark_detection_matches_the_chrome_rule() {
        assert!(is_dark([0x17, 0x18, 0x1b, 255]));
        assert!(!is_dark([0xf1, 0xf1, 0xf4, 255]));
    }
}
