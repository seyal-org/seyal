//! The shared component kit of the v3 design (`docs/design/design-system.md`): the draw and layout
//! functions every chrome surface builds from, so a menu row, a keycap or a button looks the same
//! wherever it appears. Values come from `tokens`; colours come from [`ChromeColors`], never from a
//! surface's own palette.
//!
//! Conventions:
//! - Every draw function takes the `scene`, a logical-point rect or anchor, what to show, its
//!   state, and the `ChromeColors` last.
//! - Text widths come from the measured glyph advances ([`text_width`]); labels carry an
//!   ellipsis, so an underestimate never overflows.
//! - Nothing here animates or asks for frames. Motion belongs to the caller and honours
//!   `motion_allowed()`; an idle kit surface draws zero frames.
//! - Lists are windowed in whole rows (no shape clip exists); see [`wheel_window`].
//!
//! Kit items: K1 [`popover_surface`], K2 [`menu_row`] and [`menu_rule`], K3 [`glyph_tile`], K4
//! [`keycap`] and [`hint_text`] with [`format_chord`], K5 [`pill_button`], K6 [`segmented`], K7
//! [`section_header`], K8 [`wheel_window`] and [`scroll_affordance`], K9 [`empty_state`], K10
//! [`toast_layout`] and [`toast`], K11 [`tooltip`].

use super::appearance::{ChromeColors, Status};
use super::chrome::{self, Icon};
use super::gpu::{UiColor, UiRect, UiScene, UiShadow, UiShape, UiText};
use super::process_tile::{self, TileKind};
use super::tokens::{self, Elevation};

/// True where shortcuts print as macOS glyphs.
pub(super) const MAC: bool = cfg!(target_os = "macos");

/// The width of `text` drawn at `size` in `weight`: the string shaped in the UI face exactly as the
/// renderer shapes it (`gpu::text_measure`, cached per size, weight and text), so a layout built
/// from it is the drawn width on every frame whatever was measured before. Only where no face is
/// installed (no GPU, as in headless tests) a proportional estimate stands in.
pub(super) fn text_width_w(text: &str, size: f32, weight: Weight) -> f32 {
    super::gpu::text_measure::width(text, size, weight.measured())
        .unwrap_or_else(|| super::gpu::text_measure::estimate(text, size))
        + FIT_SLACK
}

/// Added to every measured width: the renderer cuts text that is wider than its room by any
/// amount, and its room is scaled to device pixels, so a box exactly as wide as the text could
/// lose to rounding. Constant, so gaps built from widths stay equal row to row.
const FIT_SLACK: f32 = 0.5;

/// `text` cut at its end with an ellipsis so it is no wider than `width` at `size` in `weight`,
/// measured in the face it is drawn in; whole when it fits.
pub(super) fn fit_end(text: &str, size: f32, weight: Weight, width: f32) -> String {
    if text_width_w(text, size, weight) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().chain(&['\u{2026}']).collect();
        if text_width_w(&candidate, size, weight) <= width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().chain(&['\u{2026}']).collect()
}

/// The width of regular-weight `text` at `size`; see [`text_width_w`].
pub(super) fn text_width(text: &str, size: f32) -> f32 {
    text_width_w(text, size, Weight::Regular)
}

/// Wraps `text` (cleaned of characters that reorder or hide text) into at most `max_lines` rows no
/// wider than `width` at `size`, at spaces where it can. The last row ends in an ellipsis when
/// text is left over. Widths use the measured face bound of the approval cards.
pub(super) fn wrap_lines(text: &str, width: f32, size: f32, max_lines: usize) -> Vec<String> {
    let clean = super::text_safe::clean(text);
    let px = |c: char| super::approval::char_px(c, size);
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    let mut row_px = 0.0;
    for word in clean.split_whitespace() {
        let word_px: f32 = word.chars().map(px).sum();
        let gap = if row.is_empty() { 0.0 } else { px(' ') };
        if !row.is_empty() && row_px + gap + word_px > width {
            rows.push(std::mem::take(&mut row));
            row_px = 0.0;
        }
        if row.is_empty() && word_px > width {
            // A word wider than a row is split.
            for c in word.chars() {
                if row_px + px(c) > width && !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                    row_px = 0.0;
                }
                row.push(c);
                row_px += px(c);
            }
            continue;
        }
        if !row.is_empty() {
            row.push(' ');
            row_px += px(' ');
        }
        row.push_str(word);
        row_px += word_px;
    }
    if !row.is_empty() {
        rows.push(row);
    }
    if rows.len() > max_lines {
        rows.truncate(max_lines);
        if let Some(last) = rows.last_mut() {
            last.push('\u{2026}');
        }
    }
    rows
}

fn with_alpha(mut color: UiColor, alpha: u8) -> UiColor {
    color[3] = alpha;
    color
}

fn mix(a: UiColor, b: UiColor, t: f32) -> UiColor {
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8
    })
}

fn label(
    scene: &mut UiScene,
    rect: UiRect,
    text: &str,
    size: f32,
    color: UiColor,
    weight: Weight,
    align: Align,
) {
    if rect[2] > 0.0 && rect[3] > 0.0 && !text.is_empty() {
        scene.text(UiText {
            rect,
            text: super::text_safe::clean(text),
            color,
            size,
            weight: weight == Weight::Semibold,
            medium: weight == Weight::Medium,
            align_center: align == Align::Center,
            align_right: align == Align::Right,
            ..UiText::default()
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Weight {
    Regular,
    Medium,
    Semibold,
}

impl Weight {
    fn measured(self) -> super::gpu::text_measure::W {
        use super::gpu::text_measure::W;
        match self {
            Self::Regular => W::Regular,
            Self::Medium => W::Medium,
            Self::Semibold => W::Semibold,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

fn fill_shape(scene: &mut UiScene, rect: UiRect, radius: f32, fill: UiColor) {
    if rect[2] > 0.0 && rect[3] > 0.0 && fill[3] > 0 {
        scene.shape(UiShape {
            rect,
            fill,
            border_width: Some(0.0),
            radii: [radius.min(rect[2].min(rect[3]) * 0.5); 4],
            ..UiShape::default()
        });
    }
}

// ---------------------------------------------------------------------------------------------
// K1 popover surface
// ---------------------------------------------------------------------------------------------

/// The corner radius of a floating surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Radius {
    /// Popovers, menus and toasts: 16.
    Popover,
    /// The palette, dialogs and the settings sheet: 18.
    Dialog,
    /// A hover card: 14.
    HoverCard,
}

impl Radius {
    pub(super) fn points(self) -> f32 {
        match self {
            Radius::Popover => tokens::RADIUS_POPOVER,
            Radius::Dialog => tokens::RADIUS_DIALOG,
            Radius::HoverCard => tokens::RADIUS_HOVER_CARD,
        }
    }
}

/// The inner padding between a surface edge and its rows.
pub(super) const SURFACE_PADDING: f32 = 6.0;

/// The opaque fill of a floating surface in this finish.
pub(super) fn surface_fill(colors: ChromeColors) -> UiColor {
    tokens::popover_fill(colors.dark)
}

/// A floating surface: opaque fill, a 0.5 pt ring and the floating shadows.
pub(super) fn popover_surface(
    scene: &mut UiScene,
    rect: UiRect,
    radius: Radius,
    colors: ChromeColors,
) {
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        return;
    }
    scene.shape(UiShape {
        rect,
        fill: surface_fill(colors),
        border: tokens::popover_ring(colors.dark),
        border_width: Some(0.5),
        radii: [radius.points(); 4],
        shadows: tokens::elevation(Elevation::Floating, colors.dark),
        ..UiShape::default()
    });
}

// ---------------------------------------------------------------------------------------------
// K2 menu rows
// ---------------------------------------------------------------------------------------------

/// Row heights: menus, the palette, and two-line rows (overflow, hosts).
pub(super) const ROW_MENU: f32 = 34.0;
pub(super) const ROW_PALETTE: f32 = 40.0;
pub(super) const ROW_TWO_LINE: f32 = 46.0;

/// What leads a menu row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Leading<'a> {
    None,
    /// A 14 pt chrome icon in the secondary text colour.
    Icon(Icon),
    /// A 14 pt line glyph from the menu set (pen, folder, copy, trash, title bar).
    Glyph(super::menu_glyphs::Glyph),
    /// A glyph tile: 22 pt, or 24 pt on a two-line row.
    Tile(TileKind<'a>),
    /// A status dot, 8 pt: filled in the colour, or a hollow ring when `hollow` (nothing is up).
    Dot {
        color: UiColor,
        hollow: bool,
    },
    /// A check column, then a 16 pt workspace orb in the colour.
    Orb {
        color: UiColor,
        checked: bool,
    },
}

/// The content of a row.
#[derive(Clone, Copy)]
pub(super) struct RowSpec<'a> {
    pub title: &'a str,
    /// Shown inline after the title, 12 pt tertiary.
    pub subtitle: Option<&'a str>,
    /// A second line, 11 pt secondary. Makes the row two lines tall ([`ROW_TWO_LINE`]).
    pub detail: Option<&'a str>,
    /// A trailing hint (a chord already formatted by [`format_chord`], or a word), plain text.
    pub hint: Option<&'a str>,
    pub leading: Leading<'a>,
    /// A destructive row's lens is the danger colour.
    pub destructive: bool,
    /// A status chip before the hint (a tab that needs the person, a running program).
    pub status: Option<Status>,
    /// A check mark at the trailing edge: this is the current item.
    pub checked: bool,
    /// A count pip (items elsewhere that need the person), before the hint.
    pub badge: Option<usize>,
}

impl<'a> RowSpec<'a> {
    pub(super) fn new(title: &'a str) -> Self {
        Self {
            title,
            subtitle: None,
            detail: None,
            hint: None,
            leading: Leading::None,
            destructive: false,
            status: None,
            checked: false,
            badge: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowState {
    Normal,
    /// The lens is on this row (keyboard selection or pointer hover; hovering moves the lens).
    Selected,
    Disabled,
}

/// The colours a row drew its content in, so the caller can add content (a chip, a status) that
/// matches, notably on the lens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ink {
    pub title: UiColor,
    pub icon: UiColor,
    pub subtitle: UiColor,
    pub detail: UiColor,
    pub hint: UiColor,
}

/// The ink of a row in `state`.
fn row_ink(state: RowState, colors: ChromeColors) -> Ink {
    let (t2, t3) = (
        tokens::text_secondary(colors.dark),
        tokens::text_tertiary(colors.dark),
    );
    match state {
        RowState::Selected => Ink {
            title: tokens::ON_LENS,
            icon: tokens::ON_LENS_MUTED,
            subtitle: tokens::ON_LENS_MUTED,
            detail: tokens::ON_LENS_MUTED,
            hint: tokens::ON_LENS_MUTED,
        },
        RowState::Normal => Ink {
            title: colors.text,
            icon: t2,
            subtitle: t2,
            detail: t2,
            hint: t3,
        },
        RowState::Disabled => Ink {
            title: t3,
            icon: t3,
            subtitle: t3,
            detail: t3,
            hint: t3,
        },
    }
}

/// Draws one menu row in `rect` (already inset from the surface by [`SURFACE_PADDING`]).
pub(super) fn menu_row(
    scene: &mut UiScene,
    rect: UiRect,
    spec: &RowSpec<'_>,
    state: RowState,
    colors: ChromeColors,
) -> Ink {
    let mut ink = row_ink(state, colors);
    if spec.destructive && state == RowState::Normal {
        // A destructive row reads red before the lens reaches it.
        ink.title = colors.danger;
        ink.icon = colors.danger;
    }
    let [x, y, w, h] = rect;
    if state == RowState::Selected {
        let fill = if spec.destructive {
            colors.danger_fill
        } else {
            colors.accent
        };
        scene.shape(tokens::menu_lens_shape(rect, tokens::RADIUS_MENU_ROW, fill));
    }
    let two_line = spec.detail.is_some();
    let mut left = x + 12.0;
    let mid = y + h * 0.5;
    match spec.leading {
        Leading::None => {}
        Leading::Icon(icon) => {
            chrome::icon(scene, [left + 7.0, mid], icon, ink.icon);
            left += 14.0 + 10.0;
        }
        Leading::Glyph(glyph) => {
            super::menu_glyphs::draw(scene, [left + 7.0, mid], glyph, ink.icon);
            left += 14.0 + 10.0;
        }
        Leading::Orb { color, checked } => {
            if checked {
                check_mark(scene, [left + 7.0, mid], ink.icon);
            }
            left += 14.0 + 8.0;
            super::workspaces::orb(scene, [left + 8.0, mid], 16.0, color);
            left += 16.0 + 10.0;
        }
        Leading::Dot { color, hollow } => {
            let color = if state == RowState::Selected {
                tokens::ON_LENS
            } else {
                color
            };
            let dot = [left + 1.0, mid - 4.0, 8.0, 8.0];
            if hollow {
                scene.shape(UiShape {
                    rect: dot,
                    border: color,
                    border_width: Some(1.5),
                    radii: [4.0; 4],
                    ..UiShape::default()
                });
            } else {
                fill_shape(scene, dot, 4.0, color);
            }
            left += 10.0 + 12.0;
        }
        Leading::Tile(kind) => {
            let size = if two_line { 24.0 } else { 22.0 };
            glyph_tile(
                scene,
                [left, mid - size * 0.5],
                size,
                kind,
                None,
                surface_fill(colors),
                colors,
            );
            left += size + 10.0;
        }
    }
    let mut right = x + w - 12.0;
    if spec.checked {
        check_mark(scene, [right - 7.0, mid], ink.title);
        right -= 14.0 + 8.0;
    }
    if let Some(hint) = spec.hint {
        // The width is an estimate and the key glyphs come from another face: leave slack.
        let hint_w = (text_width(hint, 12.0) + 10.0).min(w * 0.4);
        hint_text(
            scene,
            [right - hint_w, y, hint_w, h],
            hint,
            state == RowState::Selected,
            colors,
        );
        right -= hint_w + 12.0;
    }
    // A count badge sits right after the title, not at the far edge: the room it takes comes off
    // the title's.
    let badge_w = spec
        .badge
        .map_or(0.0, |count| if count > 9 { 20.0 } else { 16.0 });
    if badge_w > 0.0 {
        right -= badge_w + 8.0;
    }
    if let Some(status) = spec.status {
        let chip_w = status_chip(
            scene,
            [x, y, right - x, h],
            status,
            state == RowState::Selected,
            colors,
        );
        if chip_w > 0.0 {
            right -= chip_w + 8.0;
        }
    }
    right -= 8.0;
    let avail = (right - left).max(0.0);
    // The estimate runs short for a medium face; labels carry an ellipsis, so lean generous.
    let title_w = (text_width_w(spec.title, 13.0, Weight::Medium) + 6.0).min(avail);
    let title_rect = if two_line {
        [left, y + 5.0, avail, 20.0]
    } else {
        // The width is an estimate: a title with nothing after it gets the room there is.
        [
            left,
            y,
            if spec.subtitle.is_some() {
                title_w.max(1.0).min(avail)
            } else {
                avail
            },
            h,
        ]
    };
    label(
        scene,
        title_rect,
        spec.title,
        13.0,
        ink.title,
        Weight::Medium,
        Align::Left,
    );
    if let Some(count) = spec.badge {
        let shown = (title_w - 6.0).clamp(0.0, avail);
        let at = left + shown + 8.0;
        super::workspaces::pip(
            scene,
            [at, if two_line { y + 15.0 } else { mid }],
            count,
            colors,
        );
    }
    if let (Some(detail), true) = (spec.detail, two_line) {
        label(
            scene,
            [left, y + 24.0, avail, 16.0],
            detail,
            11.0,
            ink.detail,
            Weight::Regular,
            Align::Left,
        );
    }
    if let (Some(sub), false) = (spec.subtitle, two_line) {
        let at = left + title_w + 8.0;
        label(
            scene,
            [at, y, (right - at).max(0.0), h],
            sub,
            12.0,
            ink.subtitle,
            Weight::Regular,
            Align::Left,
        );
    }
    ink
}

/// A status chip right-aligned in `rect` (what [`chrome::status_pill`] draws); on the accent lens
/// a white veil with white text, so the status colour never fights the lens. Returns the width
/// used, 0 when it does not fit.
pub(super) fn status_chip(
    scene: &mut UiScene,
    rect: UiRect,
    status: Status,
    on_lens: bool,
    colors: ChromeColors,
) -> f32 {
    if !on_lens {
        return chrome::status_pill(scene, rect, status, colors);
    }
    let width = chrome::status_pill_width(status);
    if width > rect[2] {
        return 0.0;
    }
    let chip = [
        rect[0] + rect[2] - width,
        rect[1] + (rect[3] - 18.0) * 0.5,
        width,
        18.0,
    ];
    fill_shape(scene, chip, 9.0, tokens::ON_ACCENT_CAP);
    fill_shape(
        scene,
        [chip[0] + 7.0, chip[1] + 6.0, 6.0, 6.0],
        3.0,
        tokens::ON_LENS,
    );
    label(
        scene,
        [chip[0] + 17.0, chip[1], width - 20.0, 18.0],
        &status.label(),
        10.5,
        tokens::ON_LENS,
        Weight::Semibold,
        Align::Left,
    );
    width
}

fn check_mark(scene: &mut UiScene, [cx, cy]: [f32; 2], color: UiColor) {
    scene.shape(UiShape::stroke(
        [cx - 4.5, cy + 0.2],
        [cx - 1.5, cy + 3.2],
        1.7,
        color,
    ));
    scene.shape(UiShape::stroke(
        [cx - 1.5, cy + 3.2],
        [cx + 4.5, cy - 3.5],
        1.7,
        color,
    ));
}

/// A separator between groups of rows: a 1 pt line inset 10 from `x` and `x + width`, with 6 pt
/// above and below. `y` is the top of the margin; returns the height used (13).
pub(super) fn menu_rule(
    scene: &mut UiScene,
    x: f32,
    y: f32,
    width: f32,
    colors: ChromeColors,
) -> f32 {
    fill_shape(
        scene,
        [x + 10.0, y + 6.0, (width - 20.0).max(0.0), 1.0],
        0.0,
        tokens::line(colors.dark),
    );
    RULE_HEIGHT
}

/// The height [`menu_rule`] takes: 6 + 1 + 6.
pub(super) const RULE_HEIGHT: f32 = 13.0;

/// The height of a filter field in a dropdown or the palette's list head.
pub(super) const FIELD_HEIGHT: f32 = 38.0;

/// A filter field: the field fill at radius 11, a search icon, and the typed text (or the
/// placeholder) with the caret. Shared by the workspace dropdown and the tab-overflow dropdown.
pub(super) fn filter_field(
    scene: &mut UiScene,
    rect: UiRect,
    query: &str,
    preedit: &str,
    placeholder: &str,
    colors: ChromeColors,
) {
    fill_shape(scene, rect, 11.0, tokens::field(colors.dark));
    let [x, y, w, h] = rect;
    chrome::icon(
        scene,
        [x + 18.0, y + h * 0.5],
        Icon::Search,
        tokens::text_tertiary(colors.dark),
    );
    let empty = query.is_empty() && preedit.is_empty();
    let field = UiText {
        rect: [x + 36.0, y, (w - 48.0).max(0.0), h],
        text: format!("{query}{preedit}"),
        color: colors.text,
        size: 13.5,
        caret: true,
        ..UiText::default()
    };
    if empty {
        // The caret waits at the start; the placeholder sits after it, dimmed.
        scene.caret_and_hint(field, placeholder, tokens::text_tertiary(colors.dark));
    } else {
        scene.text(field);
    }
}

// ---------------------------------------------------------------------------------------------
// K3 glyph tile
// ---------------------------------------------------------------------------------------------

/// A tile of any kind (see [`TileKind`]): gradient, gloss, drop shadow and glyph. `status` adds
/// the corner dot ringed in `surface`, the fill of whatever the tile sits on.
pub(super) fn glyph_tile(
    scene: &mut UiScene,
    at: [f32; 2],
    size: f32,
    kind: TileKind<'_>,
    status: Option<Status>,
    surface: UiColor,
    colors: ChromeColors,
) {
    process_tile::draw_kind(scene, at, size, kind, status, surface, colors);
}

// ---------------------------------------------------------------------------------------------
// K4 keycaps and chords
// ---------------------------------------------------------------------------------------------

/// What a keycap sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CapSurface {
    /// A plain surface: a faint tray fill, secondary text.
    Plain,
    /// A primary or destructive button.
    OnPrimary,
}

pub(super) const CAP_HEIGHT: f32 = 18.0;

/// The width of a cap showing `chord` (already formatted): the chord measured in the face it is
/// drawn in, padding 5 each side, at least square. A per-character estimate cut wide glyphs
/// (`^⇧W` showed as `^⇧…`).
pub(super) fn keycap_width(chord: &str) -> f32 {
    (10.0 + text_width_w(chord, CAP_TEXT, Weight::Regular)).max(CAP_HEIGHT)
}

/// The size of a keycap's chord text.
const CAP_TEXT: f32 = 11.0;

/// Draws one cap for the whole chord with its left edge at `left`, centred on `mid_y`. Returns the
/// width, so a caller can lay caps and labels out, or right-align with [`keycap_width`].
pub(super) fn keycap(
    scene: &mut UiScene,
    left: f32,
    mid_y: f32,
    chord: &str,
    surface: CapSurface,
    colors: ChromeColors,
) -> f32 {
    let width = keycap_width(chord);
    let rect = [left, mid_y - CAP_HEIGHT * 0.5, width, CAP_HEIGHT];
    let (fill, ink) = match surface {
        CapSurface::Plain => (tokens::tray(colors.dark), tokens::text_on_tray(colors.dark)),
        CapSurface::OnPrimary => (tokens::ON_ACCENT_CAP, tokens::ON_LENS),
    };
    fill_shape(scene, rect, tokens::RADIUS_KEYCAP, fill);
    label(
        scene,
        rect,
        chord,
        CAP_TEXT,
        ink,
        Weight::Regular,
        Align::Center,
    );
    width
}

/// A hold-for-shortcuts badge: a small dark pill with the chord in white, centred on `center` and
/// kept inside `bounds`. The same dark pill in light and dark, as it floats over any surface.
/// Returns the rect drawn.
pub(super) fn hint_badge(
    scene: &mut UiScene,
    center: [f32; 2],
    chord: &str,
    bounds: UiRect,
) -> UiRect {
    let w = (text_width_w(chord, 10.5, Weight::Semibold) + 12.0).max(HINT_BADGE_HEIGHT);
    let x = (center[0] - w * 0.5)
        .min(bounds[0] + bounds[2] - w)
        .max(bounds[0]);
    let y = (center[1] - HINT_BADGE_HEIGHT * 0.5)
        .min(bounds[1] + bounds[3] - HINT_BADGE_HEIGHT)
        .max(bounds[1]);
    let rect = [x, y, w, HINT_BADGE_HEIGHT];
    scene.shape(UiShape {
        rect,
        fill: tokens::HINT_BADGE_FILL,
        border_width: Some(0.0),
        radii: [tokens::RADIUS_HINT_BADGE; 4],
        shadows: [
            UiShadow {
                color: [0, 0, 0, 64],
                offset: [0.0, 2.0],
                blur: 3.0,
                spread: 0.0,
            },
            UiShadow::default(),
        ],
        ..UiShape::default()
    });
    label(
        scene,
        rect,
        chord,
        10.5,
        tokens::HINT_BADGE_INK,
        Weight::Semibold,
        Align::Center,
    );
    rect
}

pub(super) const HINT_BADGE_HEIGHT: f32 = 17.0;

/// A hint with no cap: plain 12 pt text, right-aligned in `rect`; tertiary, or muted white on the
/// lens.
fn hint_text(scene: &mut UiScene, rect: UiRect, text: &str, on_lens: bool, colors: ChromeColors) {
    let color = if on_lens {
        tokens::ON_LENS_MUTED
    } else {
        tokens::text_tertiary(colors.dark)
    };
    label(
        scene,
        rect,
        text,
        12.0,
        color,
        Weight::Regular,
        Align::Right,
    );
}

/// Joins chord labels (`["⇧", "⌘", "P"]`, `["Ctrl", "Shift", "P"]`, with `"then"` between steps)
/// into one string: glyphs run together in the platform order (⌃⌥⇧⌘) on macOS, "Ctrl+Shift+P"
/// elsewhere, steps separated by a space.
pub(super) fn join_labels(labels: &[String], mac: bool) -> String {
    fn rank(label: &str) -> u8 {
        match label {
            "\u{2303}" => 0,
            "\u{2325}" => 1,
            "\u{21e7}" => 2,
            "\u{2318}" => 3,
            _ => 4,
        }
    }
    labels
        .split(|l| l == "then")
        .map(|step| {
            if mac {
                let mut step: Vec<&str> = step.iter().map(String::as_str).collect();
                step.sort_by_key(|l| rank(l));
                step.concat()
            } else {
                step.join("+")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A chord as Core and the user's `[keys]` write it (`cmd+shift+t`, `ctrl+b c`) shaped for
/// display: "⇧⌘T" on macOS, "Ctrl+Shift+T" elsewhere. The one formatter for every surface.
pub(super) fn format_chord(chord: &str, mac: bool) -> String {
    join_labels(
        &super::palette_rows::chord_labels(&chord.to_lowercase(), mac),
        mac,
    )
}

// ---------------------------------------------------------------------------------------------
// K5 buttons
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ButtonKind {
    Primary,
    Secondary,
    Destructive,
    /// No fill, accent text: links such as "Change this in Settings".
    Plain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ButtonState {
    /// The pointer is over it.
    pub hot: bool,
    /// The button is held down.
    pub pressed: bool,
    /// It has keyboard focus: draws the accent ring.
    pub focused: bool,
    pub disabled: bool,
}

/// Button heights: in dialogs and toasts, and inside list rows.
pub(super) const BUTTON_HEIGHT: f32 = 30.0;
pub(super) const BUTTON_HEIGHT_SMALL: f32 = 26.0;

/// The width a button needs for `label` (and `chord`): padding 13 each side.
pub(super) fn button_width(label: &str, chord: Option<&str>, small: bool) -> f32 {
    let size = if small { 12.0 } else { 12.5 };
    let cap = chord.map_or(0.0, |c| 6.0 + keycap_width(c));
    26.0 + text_width_w(label, size, Weight::Medium) + cap
}

/// Draws a button filling `rect` (height [`BUTTON_HEIGHT`], or [`BUTTON_HEIGHT_SMALL`] in a row).
/// `chord` adds a cap after the label, formatted by [`format_chord`] by the caller. Returns the
/// rect actually drawn (smaller by 2% while pressed).
pub(super) fn pill_button(
    scene: &mut UiScene,
    rect: UiRect,
    text: &str,
    kind: ButtonKind,
    state: ButtonState,
    chord: Option<&str>,
    colors: ChromeColors,
) -> UiRect {
    let small = rect[3] <= BUTTON_HEIGHT_SMALL + 0.5;
    // Held down, the button draws at 96 % of its size about its centre (the design's `:active`).
    let pressed = state.pressed || press_inside(rect);
    let first = scene.len();
    let drawn = rect;
    let radius = tokens::RADIUS_BUTTON;
    let ink = match kind {
        ButtonKind::Primary | ButtonKind::Destructive => {
            let base = if kind == ButtonKind::Primary {
                colors.accent
            } else {
                colors.danger_fill
            };
            let (top, bottom) = tokens::on_fill(base);
            let glow = kind == ButtonKind::Primary;
            scene.shape(UiShape {
                rect: drawn,
                fill: top,
                fill_end: Some(bottom),
                highlight: [255, 255, 255, 102],
                border_width: Some(0.0),
                radii: [radius; 4],
                shadows: [
                    if glow {
                        UiShadow {
                            color: with_alpha(base, 102),
                            offset: [0.0, 1.0],
                            blur: 1.5,
                            spread: 0.0,
                        }
                    } else {
                        UiShadow::default()
                    },
                    UiShadow::default(),
                ],
                ..UiShape::default()
            });
            if state.hot {
                fill_shape(scene, drawn, radius, [0, 0, 0, 18]);
            }
            tokens::ON_LENS
        }
        ButtonKind::Secondary => {
            fill_shape(scene, drawn, radius, tokens::tray(colors.dark));
            if state.hot {
                fill_shape(scene, drawn, radius, tokens::hover(colors.dark));
            }
            colors.text
        }
        ButtonKind::Plain => {
            if state.hot {
                fill_shape(scene, drawn, radius, tokens::hover(colors.dark));
            }
            tokens::accent_ink(colors.accent, colors.dark)
        }
    };
    let ink = if state.disabled {
        tokens::text_tertiary(colors.dark)
    } else {
        ink
    };
    let size = if small { 12.0 } else { 12.5 };
    let text_w = text_width_w(text, size, Weight::Medium);
    let cap_w = chord.map_or(0.0, |c| 6.0 + keycap_width(c));
    let start = drawn[0] + (drawn[2] - (text_w + cap_w)).max(0.0) * 0.5;
    label(
        scene,
        // The width estimate is a little short of the face: leave the button's padding so the
        // label is never cut to an ellipsis.
        [
            start,
            drawn[1],
            (drawn[0] + drawn[2] - start - 4.0)
                .max(0.0)
                .max(text_w.min(drawn[2])),
            drawn[3],
        ],
        text,
        size,
        ink,
        Weight::Medium,
        Align::Left,
    );
    if let Some(chord) = chord {
        keycap(
            scene,
            start + text_w + 6.0,
            drawn[1] + drawn[3] * 0.5,
            chord,
            match kind {
                ButtonKind::Primary | ButtonKind::Destructive => CapSurface::OnPrimary,
                _ => CapSurface::Plain,
            },
            colors,
        );
    }
    if pressed {
        let centre = [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5];
        scene.transform_from(first, centre, 0.0, PRESS_SCALE);
    }
    if state.focused {
        focus_ring(scene, rect, colors);
    }
    drawn
}

/// The two shapes of the K6 switch: a pill track and a white knob. `at` is 0 when off, 1 when on
/// and between while it slides: the track goes from the tray groove to the accent, lit from above.
/// Returned as shapes so a caller that clips or fades its own drawing can place them itself.
pub(super) fn switch_shapes(rect: UiRect, at: f32, colors: ChromeColors) -> [UiShape; 2] {
    let at = at.clamp(0.0, 1.0);
    let off = mix(surface_fill(colors), colors.text, 0.16);
    let track = mix(off, colors.accent, at);
    let h = rect[3];
    let d = h - 4.0;
    [
        UiShape {
            rect,
            fill: mix(track, [255, 255, 255, 255], 0.16 * at),
            fill_end: Some(track),
            border: tokens::line(colors.dark),
            border_width: Some(0.5),
            radii: [h * 0.5; 4],
            ..UiShape::default()
        },
        UiShape {
            rect: [rect[0] + 2.0 + (rect[2] - h) * at, rect[1] + 2.0, d, d],
            fill: [255, 255, 255, 255],
            border_width: Some(0.0),
            radii: [d * 0.5; 4],
            shadows: [
                UiShadow {
                    color: [0, 0, 0, 64],
                    offset: [0.0, 1.0],
                    blur: 1.5,
                    spread: 0.0,
                },
                UiShadow::default(),
            ],
            ..UiShape::default()
        },
    ]
}

/// How far a pressed button shrinks.
const PRESS_SCALE: f32 = 0.96;

/// Where the primary pointer button went down, in logical points, while it is still down.
static PRESS: std::sync::Mutex<Option<[f32; 2]>> = std::sync::Mutex::new(None);

/// Records the pointer button going down at `point`, or coming up (`None`).
pub(super) fn set_press(point: Option<[f32; 2]>) {
    if let Ok(mut held) = PRESS.lock() {
        *held = point;
    }
}

fn press_inside(rect: UiRect) -> bool {
    PRESS.lock().is_ok_and(|held| {
        held.is_some_and(|p| {
            p[0] >= rect[0]
                && p[0] < rect[0] + rect[2]
                && p[1] >= rect[1]
                && p[1] < rect[1] + rect[3]
        })
    })
}

/// The keyboard focus ring: 2 pt in the accent, a 2 pt gap outside `rect`. Never black or blue.
pub(super) fn focus_ring(scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    scene.shape(UiShape {
        rect: [rect[0] - 4.0, rect[1] - 4.0, rect[2] + 8.0, rect[3] + 8.0],
        border: colors.accent,
        border_width: Some(2.0),
        radii: [tokens::RADIUS_BUTTON + 4.0; 4],
        ..UiShape::default()
    });
}

/// A softer keyboard focus ring for a row inside a panel: 1.5 pt at 75% accent, hugging the row.
/// Rows sit close together, so the button ring's 2 pt line and gap would crowd their neighbours.
pub(super) fn row_focus_ring(scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    let mut ink = colors.accent;
    ink[3] = 191;
    scene.shape(UiShape {
        rect: [rect[0] - 0.5, rect[1] - 0.5, rect[2] + 1.0, rect[3] + 1.0],
        border: ink,
        border_width: Some(1.5),
        radii: [tokens::RADIUS_LENS; 4],
        ..UiShape::default()
    });
}

// ---------------------------------------------------------------------------------------------
// K6 segmented control
// ---------------------------------------------------------------------------------------------

/// The tray metrics: the standard control, or the sidebar's larger one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SegSize {
    /// Padding 2, tray radius 9, item radius 7.
    Standard,
    /// Padding 3, tray radius 11, item radius 8, gap 2.
    Sidebar,
}

/// Draws the tray in `rect` with one item per label and the selected one raised. Returns the item
/// rects (for hit-testing). There is no slide animation.
pub(super) fn segmented(
    scene: &mut UiScene,
    rect: UiRect,
    labels: &[&str],
    selected: usize,
    size: SegSize,
    colors: ChromeColors,
) -> Vec<UiRect> {
    let (pad, tray_radius, radius, gap) = match size {
        SegSize::Standard => (2.0, 9.0, 7.0, 0.0),
        SegSize::Sidebar => (3.0, 11.0, 8.0, 2.0),
    };
    fill_shape(scene, rect, tray_radius, tokens::tray(colors.dark));
    let inner = [
        rect[0] + pad,
        rect[1] + pad,
        (rect[2] - 2.0 * pad).max(0.0),
        (rect[3] - 2.0 * pad).max(0.0),
    ];
    let n = labels.len().max(1) as f32;
    let mut x = inner[0];
    let mut items = Vec::with_capacity(labels.len());
    for (i, text) in labels.iter().enumerate() {
        let w = (inner[2] - gap * (n - 1.0)) / n;
        let item = [x, inner[1], w, inner[3]];
        x += w + gap;
        let on = i == selected;
        if on {
            scene.shape(UiShape {
                lens: super::gpu::LensKind::Segment,
                ..tokens::raised_shape(item, radius, colors.dark)
            });
        }
        label(
            scene,
            item,
            text,
            12.0,
            if on {
                colors.text
            } else {
                tokens::text_on_tray(colors.dark)
            },
            if on { Weight::Medium } else { Weight::Regular },
            Align::Center,
        );
        items.push(item);
    }
    items
}

// ---------------------------------------------------------------------------------------------
// K7 section headers
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HeaderStyle {
    /// A list group head (inbox): title, count, trailing hint. Padding 8 10 4.
    Group,
    /// A menu caption: small tertiary title with an optional 14 pt icon. Padding 7 12 4.
    Caption(Option<Icon>),
}

/// The heights [`section_header`] takes.
pub(super) const GROUP_HEIGHT: f32 = 26.0;
pub(super) const CAPTION_HEIGHT: f32 = 24.0;

/// Draws a header at the top of `rect` and returns the height it used.
pub(super) fn section_header(
    scene: &mut UiScene,
    rect: UiRect,
    title: &str,
    count: Option<usize>,
    trailing: Option<&str>,
    style: HeaderStyle,
    colors: ChromeColors,
) -> f32 {
    let [x, y, w, _] = rect;
    let (t2, t3) = (
        tokens::text_secondary(colors.dark),
        tokens::text_tertiary(colors.dark),
    );
    match style {
        HeaderStyle::Group => {
            let title_w = text_width_w(title, 11.5, Weight::Semibold);
            label(
                scene,
                [x + 10.0, y + 8.0, title_w.min((w - 20.0).max(0.0)), 14.0],
                title,
                11.5,
                t2,
                Weight::Semibold,
                Align::Left,
            );
            let mut after = x + 10.0 + title_w;
            if let Some(count) = count {
                let text = count.to_string();
                after += 8.0;
                label(
                    scene,
                    [
                        after,
                        y + 8.0,
                        text_width_w(&text, 11.5, Weight::Medium) + 4.0,
                        14.0,
                    ],
                    &text,
                    11.5,
                    t2,
                    Weight::Medium,
                    Align::Left,
                );
                after += text_width_w(&text, 11.5, Weight::Medium) + 4.0;
            }
            if let Some(trailing) = trailing {
                let at = (after + 12.0).min(x + w - 10.0);
                label(
                    scene,
                    [at, y + 8.0, (x + w - 10.0 - at).max(0.0), 14.0],
                    trailing,
                    11.5,
                    t2,
                    Weight::Medium,
                    Align::Right,
                );
            }
            GROUP_HEIGHT
        }
        HeaderStyle::Caption(icon) => {
            let mut left = x + 12.0;
            if let Some(icon) = icon {
                chrome::icon(scene, [left + 7.0, y + 7.0 + 6.5], icon, t3);
                left += 14.0 + 6.0;
            }
            label(
                scene,
                [left, y + 7.0, (x + w - 12.0 - left).max(0.0), 13.0],
                title,
                11.0,
                t2,
                Weight::Semibold,
                Align::Left,
            );
            CAPTION_HEIGHT
        }
    }
}

// ---------------------------------------------------------------------------------------------
// K8 scrolling lists
// ---------------------------------------------------------------------------------------------

/// `first` moved by `rows` whole rows (positive scrolls down), kept within the list.
pub(super) fn wheel_window(first: usize, total: usize, capacity: usize, rows: isize) -> usize {
    let last_first = total.saturating_sub(capacity);
    first.saturating_add_signed(rows).min(last_first)
}

/// `first`, moved only as far as needed for `selected` to be inside `capacity` rows.
pub(super) fn keep_in_view(first: usize, selected: usize, total: usize, capacity: usize) -> usize {
    let last_first = total.saturating_sub(capacity);
    let first = if selected < first {
        selected
    } else if capacity > 0 && selected >= first + capacity {
        selected + 1 - capacity
    } else {
        first
    };
    first.min(last_first)
}

/// The edge fade height and thumb metrics.
pub(super) const FADE_HEIGHT: f32 = 12.0;
pub(super) const THUMB_WIDTH: f32 = 3.0;
const THUMB_MIN: f32 = 24.0;

/// The scroll cues of a list that shows rows `first..first + count` of `total` in `viewport`: a
/// fade at the top when rows hide above, one at the bottom when rows hide below, and a thumb
/// whenever the list overflows. `surface` is the fill behind the list. Drawn after the rows. There
/// is no auto-hide timer, so an idle list costs no frames.
pub(super) fn scroll_affordance(
    scene: &mut UiScene,
    viewport: UiRect,
    first: usize,
    count: usize,
    total: usize,
    surface: UiColor,
    colors: ChromeColors,
) {
    let [x, y, w, h] = viewport;
    let clear = with_alpha(surface, 0);
    let opaque = with_alpha(surface, 255);
    let fade = FADE_HEIGHT.min(h * 0.5);
    let fade_shape = |rect: UiRect, top: bool| UiShape {
        rect,
        fill: if top { opaque } else { clear },
        fill_end: Some(if top { clear } else { opaque }),
        border_width: Some(0.0),
        ..UiShape::default()
    };
    if first > 0 {
        scene.shape(fade_shape([x, y, w, fade], true));
    }
    if first + count < total {
        scene.shape(fade_shape([x, y + h - fade, w, fade], false));
    }
    if total > count && count > 0 {
        let thumb_h = (h * count as f32 / total as f32).max(THUMB_MIN).min(h);
        let travel = h - thumb_h;
        let at = travel * first as f32 / (total - count) as f32;
        scene.shape(UiShape {
            rect: [x + w - 3.0 - THUMB_WIDTH, y + at, THUMB_WIDTH, thumb_h],
            fill: with_alpha(tokens::text_secondary(colors.dark), 90),
            border_width: Some(0.0),
            radii: [THUMB_WIDTH * 0.5; 4],
            ..UiShape::default()
        });
    }
}

// ---------------------------------------------------------------------------------------------
// K9 empty state
// ---------------------------------------------------------------------------------------------

/// The empty state's neutral tile size.
pub(super) const EMPTY_TILE: f32 = 30.0;

/// The wrapped detail lines of an empty state and the y of its tile, centred in `rect`.
fn empty_metrics(rect: UiRect, detail: &str, has_action: bool) -> (Vec<String>, f32) {
    let [_, y, w, h] = rect;
    let lines: Vec<String> = if detail.is_empty() {
        Vec::new()
    } else {
        wrap_lines(detail, (w - 32.0).max(40.0), 12.0, 2)
    };
    let button_h = if has_action {
        BUTTON_HEIGHT + 12.0
    } else {
        0.0
    };
    let content = EMPTY_TILE + 10.0 + 18.0 + lines.len() as f32 * 16.0 + button_h;
    (lines, y + ((h - content) * 0.5).max(0.0))
}

/// Where [`empty_state`] puts its button, for a caller that hit-tests it.
pub(super) fn empty_state_button(rect: UiRect, detail: &str, label: &str) -> UiRect {
    let (lines, top) = empty_metrics(rect, detail, true);
    let bw = button_width(label, None, false);
    let at = top + EMPTY_TILE + 10.0 + 18.0 + lines.len() as f32 * 16.0;
    [rect[0] + (rect[2] - bw) * 0.5, at + 12.0, bw, BUTTON_HEIGHT]
}

/// Draws a centred empty state in `rect`: a 30 pt tile, a 13 pt semibold title, up to two lines of
/// 12 pt detail and an optional Secondary button. Returns the button's rect when there is one.
pub(super) fn empty_state(
    scene: &mut UiScene,
    rect: UiRect,
    tile: TileKind<'_>,
    title: &str,
    detail: &str,
    action: Option<(&str, ButtonKind)>,
    colors: ChromeColors,
) -> Option<UiRect> {
    let [x, _, w, _] = rect;
    let (lines, mut top) = empty_metrics(rect, detail, action.is_some());
    glyph_tile(
        scene,
        [x + (w - EMPTY_TILE) * 0.5, top],
        EMPTY_TILE,
        tile,
        None,
        surface_fill(colors),
        colors,
    );
    top += EMPTY_TILE + 10.0;
    label(
        scene,
        [x, top, w, 18.0],
        title,
        13.0,
        colors.text,
        Weight::Semibold,
        Align::Center,
    );
    top += 18.0;
    for line in &lines {
        label(
            scene,
            [x + 16.0, top, w - 32.0, 16.0],
            line,
            12.0,
            tokens::text_secondary(colors.dark),
            Weight::Regular,
            Align::Center,
        );
        top += 16.0;
    }
    action.map(|(text, kind)| {
        let bw = button_width(text, None, false);
        let button = [x + (w - bw) * 0.5, top + 12.0, bw, BUTTON_HEIGHT];
        pill_button(
            scene,
            button,
            text,
            kind,
            ButtonState::default(),
            None,
            colors,
        );
        button
    })
}

// ---------------------------------------------------------------------------------------------
// K10 toast
// ---------------------------------------------------------------------------------------------

pub(super) const TOAST_WIDTH: f32 = 330.0;
pub(super) const TOAST_EDGE: f32 = 22.0;
const TOAST_PAD: f32 = 13.0;
const TOAST_GAP: f32 = 8.0;
const TOAST_TILE: f32 = 30.0;
const TOAST_CLOSE: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToastKind {
    /// An agent waits: Jump (Primary, with the chord) and Later.
    Attention,
    /// An agent finished (its turn or its run): Jump and Later, with the agent's tile and no
    /// waiting mark.
    Finished,
    /// An agent failed: Jump and Later, with the agent's tile and the failure mark.
    Failed,
    /// Information: Dismiss, and Details when there is detail.
    Info,
    /// A failure: like information, with the alert tile.
    Problem,
}

impl ToastKind {
    /// The toast is about an agent: it offers Jump and Later.
    pub(super) fn is_agent(self) -> bool {
        matches!(self, Self::Attention | Self::Finished | Self::Failed)
    }
}

/// What a toast says.
#[derive(Clone, Copy, Debug)]
pub(super) struct ToastSpec<'a> {
    pub kind: ToastKind,
    /// The program whose tile an attention toast carries (empty: the neutral tile).
    pub program: &'a str,
    pub title: &'a str,
    /// The body, usually from [`toast_body`].
    pub body: &'a str,
    /// An info toast has technical detail to disclose: it gets a Details button.
    pub has_details: bool,
    /// The jump chord shown on Jump, already formatted by [`format_chord`].
    pub jump_chord: Option<&'a str>,
}

/// Where the parts of one toast are.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ToastLayout {
    pub rect: UiRect,
    pub tile: UiRect,
    pub title: UiRect,
    pub body: Vec<(UiRect, String)>,
    pub close: UiRect,
    /// Jump, or Dismiss.
    pub first: UiRect,
    /// Later, or Details (only when present).
    pub second: Option<UiRect>,
}

/// The body of a toast: `workspace › tab · message`, leaving out what is empty.
pub(super) fn toast_body(workspace: &str, tab: &str, message: &str) -> String {
    let place = match (workspace.is_empty(), tab.is_empty()) {
        (false, false) => format!("{workspace} \u{203a} {tab}"),
        (false, true) => workspace.to_owned(),
        (true, false) => tab.to_owned(),
        (true, true) => String::new(),
    };
    match (place.is_empty(), message.is_empty()) {
        (false, false) => format!("{place} \u{b7} {message}"),
        (false, true) => place,
        (true, _) => message.to_owned(),
    }
}

/// Stacks toasts bottom-right of `workspace` (the pane area), 22 pt from its edges and
/// `bottom_clearance` higher still (so the stack can sit above the pane-close strip). `specs` run
/// oldest to newest and the newest is lowest. The result is in the same order as `specs`.
pub(super) fn toast_layout(
    workspace: UiRect,
    bottom_clearance: f32,
    specs: &[ToastSpec<'_>],
) -> Vec<ToastLayout> {
    let width = TOAST_WIDTH.min((workspace[2] - 2.0 * TOAST_EDGE).max(0.0));
    let x = workspace[0] + workspace[2] - TOAST_EDGE - width;
    let mut bottom = workspace[1] + workspace[3] - TOAST_EDGE - bottom_clearance;
    let text_x = x + TOAST_PAD + TOAST_TILE + 10.0;
    let text_w = (x + width - TOAST_PAD - TOAST_CLOSE - 6.0 - text_x).max(0.0);
    let mut out = Vec::with_capacity(specs.len());
    for spec in specs.iter().rev() {
        let lines = if spec.body.is_empty() {
            Vec::new()
        } else {
            wrap_lines(spec.body, text_w, 12.0, 4)
        };
        let height =
            TOAST_PAD + 18.0 + lines.len() as f32 * 17.0 + TOAST_GAP + BUTTON_HEIGHT + TOAST_PAD;
        let rect = [x, bottom - height, width, height];
        let buttons_y = rect[1] + height - TOAST_PAD - BUTTON_HEIGHT;
        let (first_label, second_label) = if spec.kind.is_agent() {
            ("Jump", Some("Later"))
        } else {
            ("Dismiss", spec.has_details.then_some("Details"))
        };
        let first_w = button_width(
            first_label,
            spec.jump_chord.filter(|_| spec.kind.is_agent()),
            false,
        );
        let first = [text_x, buttons_y, first_w, BUTTON_HEIGHT];
        let second = second_label.map(|l| {
            [
                first[0] + first[2] + 6.0,
                buttons_y,
                button_width(l, None, false),
                BUTTON_HEIGHT,
            ]
        });
        let body = lines
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                (
                    [
                        text_x,
                        rect[1] + TOAST_PAD + 18.0 + i as f32 * 17.0,
                        text_w,
                        17.0,
                    ],
                    line,
                )
            })
            .collect();
        out.push(ToastLayout {
            rect,
            tile: [x + TOAST_PAD, rect[1] + TOAST_PAD, TOAST_TILE, TOAST_TILE],
            title: [text_x, rect[1] + TOAST_PAD, text_w, 18.0],
            body,
            close: [
                x + width - TOAST_PAD - TOAST_CLOSE,
                rect[1] + TOAST_PAD - 2.0,
                TOAST_CLOSE,
                TOAST_CLOSE,
            ],
            first,
            second,
        });
        bottom = rect[1] - TOAST_GAP;
    }
    out.reverse();
    out
}

/// What the pointer or keyboard is on in a toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ToastHot {
    pub close: bool,
    pub first: ButtonState,
    pub second: ButtonState,
}

/// Draws one toast laid out by [`toast_layout`].
pub(super) fn toast(
    scene: &mut UiScene,
    spec: &ToastSpec<'_>,
    layout: &ToastLayout,
    hot: ToastHot,
    colors: ChromeColors,
) {
    popover_surface(scene, layout.rect, Radius::Popover, colors);
    let process = TileKind::Process(Some(spec.program).filter(|p| !p.is_empty()));
    let (kind, status) = match spec.kind {
        // The title already says it needs the person; the tile carries no status dot.
        ToastKind::Attention => (process, None),
        ToastKind::Finished => (process, None),
        ToastKind::Failed => (process, Some(Status::Failed)),
        ToastKind::Info => (TileKind::Notice, None),
        ToastKind::Problem => (TileKind::Problem, None),
    };
    glyph_tile(
        scene,
        [layout.tile[0], layout.tile[1]],
        layout.tile[2],
        kind,
        status,
        surface_fill(colors),
        colors,
    );
    label(
        scene,
        layout.title,
        spec.title,
        13.0,
        colors.text,
        Weight::Semibold,
        Align::Left,
    );
    for (rect, line) in &layout.body {
        label(
            scene,
            *rect,
            line,
            12.0,
            tokens::text_secondary(colors.dark),
            Weight::Regular,
            Align::Left,
        );
    }
    if hot.close {
        fill_shape(
            scene,
            layout.close,
            tokens::RADIUS_BUTTON,
            tokens::hover(colors.dark),
        );
    }
    chrome::icon(
        scene,
        [
            layout.close[0] + layout.close[2] * 0.5,
            layout.close[1] + layout.close[3] * 0.5,
        ],
        Icon::Close,
        tokens::text_tertiary(colors.dark),
    );
    let attention = spec.kind.is_agent();
    pill_button(
        scene,
        layout.first,
        if attention { "Jump" } else { "Dismiss" },
        if attention {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        },
        hot.first,
        spec.jump_chord.filter(|_| attention),
        colors,
    );
    if let Some(second) = layout.second {
        pill_button(
            scene,
            second,
            if attention { "Later" } else { "Details" },
            if attention {
                ButtonKind::Secondary
            } else {
                ButtonKind::Plain
            },
            hot.second,
            None,
            colors,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// K11 tooltip
// ---------------------------------------------------------------------------------------------

/// Draws a tooltip with its top-left at `anchor`, moved to stay inside `bounds`. `chord` (already
/// formatted) follows the text, dimmed. Returns the rect drawn.
pub(super) fn tooltip(
    scene: &mut UiScene,
    anchor: [f32; 2],
    text: &str,
    chord: Option<&str>,
    bounds: UiRect,
) -> UiRect {
    let text_w = text_width(text, 11.5);
    let chord_w = chord.map_or(0.0, |c| 8.0 + text_width(c, 11.5));
    let (w, h) = (text_w + chord_w + 18.0, 11.5 + 10.0 + 4.0);
    let x = anchor[0].min(bounds[0] + bounds[2] - w).max(bounds[0]);
    let y = anchor[1].min(bounds[1] + bounds[3] - h).max(bounds[1]);
    let rect = [x, y, w, h];
    scene.shape(UiShape {
        rect,
        fill: [30, 31, 36, 240],
        border_width: Some(0.0),
        radii: [8.0; 4],
        shadows: [
            UiShadow {
                color: [0, 0, 0, 64],
                offset: [0.0, 4.0],
                blur: 7.0,
                spread: 0.0,
            },
            UiShadow::default(),
        ],
        ..UiShape::default()
    });
    let ink = [0xf2, 0xf2, 0xf5, 255];
    label(
        scene,
        [x + 9.0, y, text_w + 2.0, h],
        text,
        11.5,
        ink,
        Weight::Regular,
        Align::Left,
    );
    if let Some(chord) = chord {
        label(
            scene,
            [x + 9.0 + text_w + 8.0, y, w - 18.0 - text_w - 8.0, h],
            chord,
            11.5,
            with_alpha(ink, 153),
            Weight::Regular,
            Align::Left,
        );
    }
    rect
}

#[cfg(test)]
#[path = "kit_tests.rs"]
mod tests;
