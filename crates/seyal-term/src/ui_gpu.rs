use bytemuck::{Pod, Zeroable};
use cosmic_text::{
    Attrs, Buffer, Cursor, Ellipsize, EllipsizeHeightLimit, Family, Metrics, Shaping, Weight, Wrap,
};

use super::ui_optical::OpticalSizes;
use super::{AtlasError, AtlasGlyph, CellFit, GlyphAtlas, IDENTITY_TRANSFORM, srgb_to_linear};

pub(crate) type UiColor = [u8; 4];
/// Logical pixel coordinates in x, y, width, height order.
pub(crate) type UiRect = [f32; 4];

/// Which selection lens a shape is, so the app can glide it from where it was drawn last frame
/// (`App::glide_lenses`); layout itself always snaps.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum LensKind {
    #[default]
    None,
    /// The raised lens behind the active title-bar tab.
    Tabs,
    /// The raised lens behind the selected segment of a segmented control.
    Segment,
    /// The accent lens under the selected menu, palette or dropdown row.
    Menu,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct UiShape {
    /// Set on a selection lens; see [`LensKind`].
    pub lens: LensKind,
    pub rect: UiRect,
    pub fill: UiColor,
    pub border: UiColor,
    /// Stroke in logical points, with a one-point default.
    pub border_width: Option<f32>,
    /// Logical corner radii in top-left, top-right, bottom-right, bottom-left order.
    pub radii: [f32; 4],
    /// Shadow blur in logical pixels. Zero disables the shadow.
    pub shadow: f32,
    /// Bottom colour of a top-to-bottom linear gradient; `None` fills with `fill` alone.
    pub fill_end: Option<UiColor>,
    /// A one-point inner light along the top edge (raised surfaces). Transparent draws none.
    pub highlight: UiColor,
    /// Up to two drop shadows drawn under the shape (elevation). A zero colour alpha draws none.
    pub shadows: [UiShadow; 2],
    /// Time-driven modulation done on the GPU from the frame clock, so an idle scene costs no
    /// rebuild: a light sweeping along the shape, or a slow pulse of its alpha.
    pub motion: Motion,
    /// A radial gradient (a lit sphere) in place of the fill, with an inset shade along the
    /// bottom edge. Only for circles (radii of half the size).
    pub radial: Option<Radial>,
    /// Round the rectangle's edges to whole device pixels, so a thin bar (an icon stroke) is
    /// never split across a partly covered pixel column or row.
    pub snap: bool,
    /// A straight stroke with round caps, drawn as one instance (a diagonal icon stroke). The
    /// rectangle must cover the segment grown by half its width and a pixel of fringe; use
    /// [`UiShape::stroke`].
    pub segment: Option<Segment>,
}

/// A stroke from `a` to `b` in logical points, `width` wide.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Segment {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub width: f32,
}

impl UiShape {
    /// A round-capped stroke from `a` to `b`, `width` points wide, in `color`.
    pub(crate) fn stroke(a: [f32; 2], b: [f32; 2], width: f32, color: UiColor) -> Self {
        let pad = width * 0.5 + 1.0;
        let (x0, x1) = (a[0].min(b[0]) - pad, a[0].max(b[0]) + pad);
        let (y0, y1) = (a[1].min(b[1]) - pad, a[1].max(b[1]) + pad);
        Self {
            rect: [x0, y0, x1 - x0, y1 - y0],
            fill: color,
            segment: Some(Segment { a, b, width }),
            ..Self::default()
        }
    }
}

/// A radial gradient: the centre as an offset from the shape's centre in diameters (negative
/// is up and left), and four colour stops evaluated in the fragment shader at fixed radii of
/// 0, 8, 26, 62 and 100 percent of the distance to the farthest corner (stops 0 and 1 share the
/// first, flat, 8 percent).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Radial {
    pub center: [f32; 2],
    pub stops: [UiColor; 4],
}

/// A drop shadow in logical points: a Gaussian blur of the shape grown by `spread`, moved by
/// `offset`.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) struct UiShadow {
    pub color: UiColor,
    pub offset: [f32; 2],
    pub blur: f32,
    pub spread: f32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Motion {
    #[default]
    None,
    Sweep,
    Pulse,
}

/// How far a caret at the start of a text pushes what follows it, in points: the caret's width
/// plus its gap (see `Raster::text`).
pub(crate) const CARET_ADVANCE: f32 = 3.0;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct UiText {
    pub rect: UiRect,
    pub text: String,
    pub color: UiColor,
    pub size: f32,
    /// Semibold. Takes precedence over `medium`.
    pub weight: bool,
    /// Medium (500), the weight between regular and semibold.
    pub medium: bool,
    pub align_right: bool,
    pub align_center: bool,
    /// Draw in the terminal's font (code, diffs) instead of the interface face.
    pub mono: bool,
    pub caret: bool,
    pub caret_index: Option<usize>,
    /// Approval text: the renderer must not cut it. When the face is wider than the layout
    /// assumed, the frame is reported (`UiRenderer::approval_clipped`) and the request is not
    /// answerable from it.
    pub must_fit: bool,
    /// Elide the middle when the text is too wide, so a distinguishing suffix stays visible.
    pub ellipsize_middle: bool,
    /// Elide the start when the text is too wide, so the end (a path's leaf) stays visible.
    pub ellipsize_start: bool,
    /// Draw only the part of each glyph inside this rectangle (a scrolling area's edge). The
    /// layout still uses `rect`, so clipping never moves or rewraps the text.
    pub clip: Option<UiRect>,
}

#[derive(Clone, Copy, Default, PartialEq)]
#[repr(u32)]
pub(crate) enum UiLayer {
    #[default]
    Static,
    Overlay,
    Popover,
}

#[derive(Clone, PartialEq)]
enum Primitive {
    Shape(UiShape),
    Text(UiText),
}

#[derive(Clone, PartialEq)]
struct Command {
    primitive: Primitive,
    layer: UiLayer,
    pane_transform: [f32; 4],
}

/// Which point of a popover the open and close motion scales from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    TopLeft,
    BottomLeft,
    Center,
}

/// Commands taken out of a scene to be drawn again.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Fragment(Vec<Command>);

impl Fragment {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct UiScene {
    commands: Vec<Command>,
    layer: UiLayer,
    pane_transform: [f32; 4],
}

impl Default for UiScene {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            layer: UiLayer::Static,
            pane_transform: IDENTITY_TRANSFORM,
        }
    }
}

impl UiScene {
    /// How many commands the scene holds, to bound a range for [`UiScene::fade_from`].
    pub(crate) fn len(&self) -> usize {
        self.commands.len()
    }

    /// Scale the opacity of the commands from `start` on by `alpha` (0 to 1): content that
    /// fades in over a surface already drawn. Layer and transform are untouched.
    pub(crate) fn fade_from(&mut self, start: usize, alpha: f32) {
        self.fade_range(start, usize::MAX, alpha);
    }

    /// [`UiScene::fade_from`] for the commands `start..end` only.
    pub(crate) fn fade_range(&mut self, start: usize, end: usize, alpha: f32) {
        let fade = |color: &mut UiColor| color[3] = (f32::from(color[3]) * alpha).round() as u8;
        let take = end.saturating_sub(start);
        for command in self.commands.iter_mut().skip(start).take(take) {
            match &mut command.primitive {
                Primitive::Shape(shape) => {
                    fade(&mut shape.fill);
                    fade(&mut shape.border);
                    fade(&mut shape.highlight);
                    if let Some(end) = &mut shape.fill_end {
                        fade(end);
                    }
                    for shadow in &mut shape.shadows {
                        fade(&mut shadow.color);
                    }
                    if let Some(radial) = &mut shape.radial {
                        radial.stops.iter_mut().for_each(fade);
                    }
                }
                Primitive::Text(text) => fade(&mut text.color),
            }
        }
    }

    /// A copy of the commands `start..end`, to draw again later (a fading ghost).
    pub(crate) fn fragment(&self, start: usize, end: usize) -> Fragment {
        Fragment(
            self.commands
                .iter()
                .skip(start)
                .take(end.saturating_sub(start))
                .cloned()
                .collect(),
        )
    }

    /// Puts a fragment's commands in at `at`, after the commands before it.
    pub(crate) fn insert_fragment(&mut self, at: usize, fragment: Fragment) {
        let at = at.min(self.commands.len());
        self.commands.splice(at..at, fragment.0);
    }

    /// Cut the commands from `start` on to `area`: text keeps only the part of its glyphs inside
    /// it, and a shape reaching past it is narrowed to it. For a panel whose width is easing,
    /// whose content must never show outside it.
    pub(crate) fn clip_from(&mut self, start: usize, area: UiRect) {
        let right = area[0] + area[2];
        for command in self.commands.iter_mut().skip(start) {
            match &mut command.primitive {
                Primitive::Shape(shape) => {
                    shape.rect[2] = shape.rect[2].min(right - shape.rect[0]).max(0.0);
                    if shape.rect[0] < area[0] {
                        shape.rect[2] = (shape.rect[2] - (area[0] - shape.rect[0])).max(0.0);
                        shape.rect[0] = area[0];
                    }
                }
                Primitive::Text(text) => {
                    let mut clip = text.clip.unwrap_or(text.rect);
                    let x2 = (clip[0] + clip[2]).min(right);
                    clip[0] = clip[0].max(area[0]);
                    clip[2] = (x2 - clip[0]).max(0.0);
                    text.clip = Some(clip);
                }
            }
        }
    }

    /// Move and scale the commands from `start` on: a scale about `origin` and then a shift of
    /// `dy` points down. This is the entry motion of a toast or a dialog (translate and scale on
    /// the spring); only rects, radii, shadows and strokes change, never the type size, so no
    /// glyph is rasterised at a new size while it plays.
    pub(crate) fn transform_from(&mut self, start: usize, origin: [f32; 2], dy: f32, scale: f32) {
        let place = |p: [f32; 2]| {
            [
                origin[0] + (p[0] - origin[0]) * scale,
                origin[1] + (p[1] - origin[1]) * scale + dy,
            ]
        };
        let rect = |r: UiRect| {
            let [x, y] = place([r[0], r[1]]);
            [x, y, r[2] * scale, r[3] * scale]
        };
        for command in self.commands.iter_mut().skip(start) {
            match &mut command.primitive {
                Primitive::Shape(shape) => {
                    shape.rect = rect(shape.rect);
                    shape.radii.iter_mut().for_each(|r| *r *= scale);
                    for shadow in &mut shape.shadows {
                        shadow.offset = [shadow.offset[0] * scale, shadow.offset[1] * scale];
                        shadow.blur *= scale;
                        shadow.spread *= scale;
                    }
                    if let Some(segment) = &mut shape.segment {
                        segment.a = place(segment.a);
                        segment.b = place(segment.b);
                        segment.width *= scale;
                    }
                    if let Some(width) = &mut shape.border_width {
                        *width *= scale;
                    }
                }
                Primitive::Text(text) => {
                    text.rect = rect(text.rect);
                    text.clip = text.clip.map(rect);
                }
            }
        }
    }

    /// Move every command from `start` on by `dx` points to the right.
    pub(crate) fn transform_from_x(&mut self, start: usize, dx: f32) {
        self.shift_range(start, usize::MAX, dx);
    }

    /// [`UiScene::transform_from_x`] for the commands `start..end` only.
    pub(crate) fn shift_range(&mut self, start: usize, end: usize, dx: f32) {
        let take = end.saturating_sub(start);
        for command in self.commands.iter_mut().skip(start).take(take) {
            match &mut command.primitive {
                Primitive::Shape(shape) => {
                    shape.rect[0] += dx;
                    if let Some(segment) = &mut shape.segment {
                        segment.a[0] += dx;
                        segment.b[0] += dx;
                    }
                }
                Primitive::Text(text) => {
                    text.rect[0] += dx;
                    if let Some(clip) = &mut text.clip {
                        clip[0] += dx;
                    }
                }
            }
        }
    }

    /// Replace the rect of every selection lens with what `f` returns for its kind and rect.
    /// Only the rect changes, so the lens keeps its place in the draw order.
    pub(crate) fn map_lenses(&mut self, mut f: impl FnMut(LensKind, UiRect) -> UiRect) {
        for command in &mut self.commands {
            if let Primitive::Shape(shape) = &mut command.primitive
                && shape.lens != LensKind::None
            {
                shape.rect = f(shape.lens, shape.rect);
            }
        }
    }

    /// Where the popover layer's surface scales from while it opens or closes: its top-left
    /// corner (a popover, `popin`), its bottom-left (one that hangs up from its control), or its
    /// centre (a dialog or the palette, `drop`). The union of its shapes, ignoring any that cover most of `viewport` (a scrim).
    pub(crate) fn popover_origin(&self, viewport: [f32; 2], anchor: Anchor) -> Option<[f32; 2]> {
        let mut origin: Option<[f32; 2]> = None;
        let mut far: Option<[f32; 2]> = None;
        for command in &self.commands {
            let Primitive::Shape(shape) = &command.primitive else {
                continue;
            };
            if command.layer != UiLayer::Popover
                || shape.rect[2] > viewport[0] * 0.9
                || shape.rect[3] > viewport[1] * 0.9
            {
                continue;
            }
            let [x, y] = [shape.rect[0], shape.rect[1]];
            origin = Some(origin.map_or([x, y], |o| [o[0].min(x), o[1].min(y)]));
            let [x2, y2] = [x + shape.rect[2], y + shape.rect[3]];
            far = Some(far.map_or([x2, y2], |o| [o[0].max(x2), o[1].max(y2)]));
        }
        match (origin, far, anchor) {
            (Some(o), Some(f), Anchor::Center) => Some([(o[0] + f[0]) * 0.5, (o[1] + f[1]) * 0.5]),
            (Some(o), Some(f), Anchor::BottomLeft) => Some([o[0], f[1]]),
            _ => origin,
        }
    }

    pub(crate) fn shape(&mut self, shape: UiShape) {
        self.push(Primitive::Shape(shape));
    }

    pub(crate) fn text(&mut self, text: UiText) {
        self.push(Primitive::Text(text));
    }

    /// An empty text field's content: the caret at the start of `text.rect` (when `text.caret`)
    /// and `hint` after it in `hint_color`, so the hint never reads as typed text. The hint is
    /// drawn without a caret; every other property comes from `text`.
    pub(crate) fn caret_and_hint(&mut self, text: UiText, hint: &str, hint_color: UiColor) {
        let shift = CARET_ADVANCE.min(text.rect[2]);
        if text.caret {
            self.text(UiText {
                text: String::new(),
                ..text.clone()
            });
        }
        self.text(UiText {
            rect: [
                text.rect[0] + shift,
                text.rect[1],
                text.rect[2] - shift,
                text.rect[3],
            ],
            text: hint.to_owned(),
            color: hint_color,
            caret: false,
            caret_index: None,
            ..text
        });
    }

    pub(crate) fn set_layer(&mut self, layer: UiLayer) {
        self.layer = layer;
    }

    /// Fade subsequent commands with the popover timeline.
    pub(crate) fn start_overlay(&mut self) {
        self.set_layer(UiLayer::Overlay);
    }

    /// Slide and fade subsequent commands with the popover timeline.
    pub(crate) fn start_popover(&mut self) {
        self.set_layer(UiLayer::Popover);
    }

    /// Animate subsequent commands from this physical start transform using
    /// pane progress. Set [0, 0, 1, 1] to restore the identity.
    pub(crate) fn set_pane_transform(&mut self, transform: [f32; 4]) {
        self.pane_transform = transform;
    }

    /// The text commands drawn so far, for tests.
    #[cfg(test)]
    pub fn texts(&self) -> Vec<&UiText> {
        self.commands
            .iter()
            .filter_map(|c| match &c.primitive {
                Primitive::Text(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// The shape commands drawn so far, for tests.
    #[cfg(test)]
    pub fn shapes(&self) -> Vec<&UiShape> {
        self.commands
            .iter()
            .filter_map(|c| match &c.primitive {
                Primitive::Shape(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    fn push(&mut self, primitive: Primitive) {
        self.commands.push(Command {
            primitive,
            layer: self.layer,
            pane_transform: self.pane_transform,
        });
    }
}

/// The default interface face candidates, first installed wins: the platform UI faces, then
/// common sans-serif faces. The setting `ui.font` puts the user's own list before these.
const DEFAULT_UI_FAMILIES: &[&str] = &[
    ".AppleSystemUIFont",
    "SF Pro Text",
    // The system's variable face; drawn at the optical size of each text (`ui_optical`).
    "System Font",
    "Helvetica Neue",
    "Segoe UI",
    "Inter",
];

/// The first installed family of `wanted` (a comma-separated list; `system` or empty means the
/// platform default list), then of the defaults, then the platform sans-serif.
pub(super) fn ui_family(db: &fontdb::Database, wanted: &str) -> Option<String> {
    let installed = |name: &str| {
        db.faces()
            .flat_map(|face| &face.families)
            .find(|(family, _)| family.eq_ignore_ascii_case(name))
            .map(|(family, _)| family.clone())
    };
    wanted
        .split(',')
        .map(|name| name.trim().trim_matches('"'))
        .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("system"))
        .chain(DEFAULT_UI_FAMILIES.iter().copied())
        .chain([
            db.family_name(&fontdb::Family::SansSerif),
            "DejaVu Sans",
            "Liberation Sans",
        ])
        .find_map(installed)
}

pub(super) fn system_ui_family(db: &fontdb::Database) -> Option<String> {
    ui_family(db, "system")
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    rect: UiRect,
    fill: [f32; 4],
    border: [f32; 4],
    radii_or_uv: [f32; 4],
    pane_transform: [f32; 4],
    // Gradient bottom colour (equal to `fill` when flat) and the inner top highlight.
    fill_end: [f32; 4],
    highlight: [f32; 4],
    // Border thickness, shadow sigma, popover travel, highlight width (physical pixels).
    style: [f32; 4],
    // 0: rounded rect, 1: coverage glyph, 2: color glyph, 3: solid caret, 4: rounded rect with a
    // sweeping light, 5: rounded rect with a pulsing alpha, 6: drop shadow.
    kind: u32,
    layer: u32,
}

impl Instance {
    fn shape(shape: &UiShape, rect: UiRect, scale: f32) -> Self {
        let radius_limit = rect[2].min(rect[3]) * 0.5;
        let fill = linear_color(shape.fill);
        Self {
            rect,
            fill,
            border: linear_color(shape.border),
            radii_or_uv: shape.radii.map(|r| (r * scale).max(0.0).min(radius_limit)),
            fill_end: shape.fill_end.map_or(fill, linear_color),
            highlight: linear_color(shape.highlight),
            style: [
                shape.border_width.unwrap_or(1.0) * scale,
                (shape.shadow * scale).max(0.0),
                0.0,
                scale,
            ],
            kind: match shape.motion {
                _ if shape.radial.is_some() => 7,
                _ if shape.segment.is_some() => 8,
                Motion::None => 0,
                Motion::Sweep => 4,
                Motion::Pulse => 5,
            },
            ..Self::zeroed()
        }
        .with_radial(shape.radial, scale)
        .with_segment(shape.segment, scale)
    }

    /// A stroke's end points ride in the corner radii, relative to the rectangle's centre, and
    /// its width in the first style value (all physical pixels).
    fn with_segment(mut self, segment: Option<Segment>, scale: f32) -> Self {
        if let Some(segment) = segment {
            let cx = self.rect[0] + self.rect[2] * 0.5;
            let cy = self.rect[1] + self.rect[3] * 0.5;
            self.radii_or_uv = [
                segment.a[0] * scale - cx,
                segment.a[1] * scale - cy,
                segment.b[0] * scale - cx,
                segment.b[1] * scale - cy,
            ];
            self.style = [segment.width * scale, 0.0, 0.0, scale];
        }
        self
    }

    /// A sphere's gradient stops ride in the fill, gradient end, highlight and border colours,
    /// and its centre offset in the first two style values.
    fn with_radial(mut self, radial: Option<Radial>, scale: f32) -> Self {
        if let Some(radial) = radial {
            let [a, b, c, d] = radial.stops.map(linear_color);
            self.fill = a;
            self.fill_end = b;
            self.highlight = c;
            self.border = d;
            self.style = [radial.center[0], radial.center[1], 0.0, scale];
        }
        self
    }

    /// The drop shadow of a shape whose physical rect is `rect`, or `None` when it draws nothing.
    fn drop_shadow(shadow: &UiShadow, shape: &UiShape, rect: UiRect, scale: f32) -> Option<Self> {
        let finite = [
            shadow.blur,
            shadow.spread,
            shadow.offset[0],
            shadow.offset[1],
        ]
        .iter()
        .all(|v| v.is_finite());
        if shadow.color[3] == 0 || !finite {
            return None;
        }
        let spread = shadow.spread * scale;
        let grown = [
            rect[0] + shadow.offset[0] * scale - spread,
            rect[1] + shadow.offset[1] * scale - spread,
            rect[2] + 2.0 * spread,
            rect[3] + 2.0 * spread,
        ];
        if !valid_rect(grown) {
            return None;
        }
        let limit = grown[2].min(grown[3]) * 0.5;
        Some(Self {
            rect: grown,
            fill: linear_color(shadow.color),
            radii_or_uv: shape
                .radii
                .map(|r| (r * scale + spread).max(0.0).min(limit)),
            style: [0.0, (shadow.blur * scale).max(0.0), 0.0, 0.0],
            kind: 6,
            ..Self::zeroed()
        })
    }

    fn glyph(rect: UiRect, glyph: AtlasGlyph, clip: UiRect, color: [f32; 4]) -> Option<Self> {
        let clipped = intersect(rect, clip)?;
        let [u0, v0, u1, v1] = glyph.uv;
        let u = |x| u0 + (u1 - u0) * (x - rect[0]) / rect[2];
        let v = |y| v0 + (v1 - v0) * (y - rect[1]) / rect[3];
        Some(Self {
            rect: clipped,
            fill: color,
            radii_or_uv: [
                u(clipped[0]),
                v(clipped[1]),
                u(clipped[0] + clipped[2]),
                v(clipped[1] + clipped[3]),
            ],
            kind: if glyph.color { 2 } else { 1 },
            ..Self::zeroed()
        })
    }
}

/// `rect` with every edge rounded to a whole pixel and at least one pixel across.
fn snap_to_pixels([x, y, w, h]: UiRect) -> UiRect {
    let (x0, y0) = (x.round(), y.round());
    let x1 = (x + w).round().max(x0 + 1.0);
    let y1 = (y + h).round().max(y0 + 1.0);
    [x0, y0, x1 - x0, y1 - y0]
}

fn intersect(a: UiRect, b: UiRect) -> Option<UiRect> {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    (right > x && bottom > y).then_some([x, y, right - x, bottom - y])
}

fn linear_color([r, g, b, a]: UiColor) -> [f32; 4] {
    [
        srgb_to_linear(r),
        srgb_to_linear(g),
        srgb_to_linear(b),
        f32::from(a) / 255.0,
    ]
}

#[derive(Default)]
struct SceneBuffer {
    scene: UiScene,
    scale: f32,
    generation: Option<u64>,
    buffer: Option<wgpu::Buffer>,
    len: u32,
    /// Some `must_fit` text of this scene did not fit its rectangle.
    clipped: bool,
}

impl SceneBuffer {
    fn set(&mut self, scene: &UiScene, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if self.scale != scale || self.scene.commands != scene.commands {
            self.scene.clone_from(scene);
            self.scale = scale;
            self.generation = None;
        }
    }

    fn prepare(&mut self, device: &wgpu::Device, raster: &mut Raster<'_>) -> Result<bool, String> {
        if self.generation == Some(raster.atlas.generation) {
            return Ok(true);
        }
        let mut instances = Vec::new();
        raster.must_fit_clipped = false;
        let scale = self.scale;
        let max_instances = (device.limits().max_buffer_size / size_of::<Instance>() as u64)
            .min(u64::from(u32::MAX));
        for command in &self.scene.commands {
            let first = instances.len();
            match &command.primitive {
                Primitive::Shape(shape) => {
                    let mut rect = shape.rect.map(|v| v * scale);
                    if shape.snap {
                        rect = snap_to_pixels(rect);
                    }
                    if valid_rect(rect) {
                        instances.extend(
                            shape
                                .shadows
                                .iter()
                                .filter_map(|s| Instance::drop_shadow(s, shape, rect, scale)),
                        );
                        instances.push(Instance::shape(shape, rect, scale));
                    }
                }
                Primitive::Text(text) => {
                    if !raster.text(text, scale, &mut instances) {
                        return Ok(false);
                    }
                }
            }
            for instance in &mut instances[first..] {
                instance.pane_transform = command.pane_transform;
                instance.layer = command.layer as u32;
                instance.style[2] = super::POPOVER_TRAVEL * scale;
            }
            if instances.len() as u64 > max_instances {
                return Err("pixel UI scene exceeds the GPU instance buffer limit".into());
            }
        }
        let data = bytemuck::cast_slice(&instances);
        if !data.is_empty() {
            let required = data.len() as u64;
            let buffer = self
                .buffer
                .get_or_insert_with(|| instance_buffer(device, required));
            if buffer.size() < required {
                *buffer = instance_buffer(device, required);
            }
            raster.queue.write_buffer(buffer, 0, data);
        }
        self.len = instances.len() as u32;
        self.clipped = raster.must_fit_clipped;
        self.generation = Some(raster.atlas.generation);
        Ok(true)
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        if let Some(buffer) = self.buffer.as_ref().filter(|_| self.len > 0) {
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..6, 0..self.len);
        }
    }
}

fn ui_weight(text: &UiText) -> Weight {
    if text.weight {
        Weight::SEMIBOLD
    } else if text.medium {
        Weight::MEDIUM
    } else {
        Weight::NORMAL
    }
}

fn valid_rect(rect: UiRect) -> bool {
    rect.iter().all(|v| v.is_finite()) && rect[2] > 0.0 && rect[3] > 0.0
}

fn instance_buffer(device: &wgpu::Device, required: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pixel UI instances"),
        size: required
            .next_power_of_two()
            .min(device.limits().max_buffer_size),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

struct Raster<'a> {
    queue: &'a wgpu::Queue,
    atlas: &'a mut GlyphAtlas,
    fonts: &'a mut cosmic_text::FontSystem,
    swash: &'a mut cosmic_text::SwashCache,
    family: Option<&'a str>,
    /// The terminal font for `UiText::mono` (None: the generic monospace face).
    mono_family: Option<&'a str>,
    optical: &'a mut OpticalSizes,
    shapes: &'a mut ShapeCache,
    retry_atlas: bool,
    reported_error: bool,
    must_fit_clipped: bool,
}

impl Raster<'_> {
    /// False requests a shared atlas rebuild before uploading any stale UVs.
    fn text(&mut self, text: &UiText, scale: f32, out: &mut Vec<Instance>) -> bool {
        let clip = text.rect.map(|v| v * scale);
        let size = text.size * scale;
        if !valid_rect(clip)
            || !(0.0 < size && size < GlyphAtlas::SIZE as f32)
            || text.color[3] == 0
        {
            return true;
        }

        let color = linear_color(text.color);
        let caret_width = scale.min(clip[2]);
        let caret_gap = 2.0 * scale;
        let reserve = if text.caret {
            caret_width + caret_gap
        } else {
            0.0
        };
        let width = (clip[2] - reserve).max(0.0);
        let text_clip = [clip[0], clip[1], width, clip[3]];
        let extra_clip = text.clip.map(|c| c.map(|v| v * scale));
        let normalized;
        // The one place every drawn string passes: controls, bidi and format characters never
        // reach the shaper, whoever supplied the text (see `text_safe`).
        let line = if super::super::text_safe::needs_clean(&text.text) {
            normalized = super::super::text_safe::clean(&text.text)
                .chars()
                .take(2048)
                .collect::<String>();
            normalized.as_str()
        } else {
            let end = text
                .text
                .char_indices()
                .nth(2048)
                .map_or(text.text.len(), |(index, _)| index);
            &text.text[..end]
        };
        // A variable face is drawn at the optical size of this text (its logical point size).
        let (optical_family, optical_size) = if self.family.is_some() && !text.mono {
            self.optical.resolve(self.fonts, text.size)
        } else {
            (None, 0)
        };
        let attrs = Attrs::new()
            .family(match (&optical_family, self.family) {
                _ if text.mono => self.mono_family.map_or(Family::Monospace, Family::Name),
                (Some(name), _) => Family::Name(name),
                (None, Some(name)) => Family::Name(name),
                (None, None) => Family::SansSerif,
            })
            .cache_key_flags(cosmic_text::CacheKeyFlags::DISABLE_HINTING)
            .weight(ui_weight(text));
        let caret_text = text.caret_index.is_some();
        // A caret position counts bytes of the text as given; removed characters shift it.
        let caret_at = text.caret_index.map(|at| {
            let at = at.min(text.text.len());
            let mut at = at;
            while !text.text.is_char_boundary(at) {
                at -= 1;
            }
            super::super::text_safe::clean(&text.text[..at]).len()
        });
        let key = ShapeKey {
            text: line.to_owned(),
            size_bits: size.to_bits(),
            width_bits: width.to_bits(),
            weight: ui_weight(text).0,
            optical_size,
            mono: text.mono,
            ellipsize_middle: text.ellipsize_middle,
            ellipsize_start: text.ellipsize_start,
        };
        // Shaping depends only on the key (the face is fixed per renderer), so a rebuild with
        // unchanged text reuses it. Caret text changes on every keystroke and long lines are
        // unbounded in size; both are shaped fresh.
        let mut uncached;
        let entry = if caret_text || line.len() > ShapeCache::MAX_LINE {
            uncached = ShapedText {
                buffer: shape_line(self.fonts, &attrs, size, width, &key, caret_text),
                natural: None,
            };
            &mut uncached
        } else {
            self.shapes.entry(key.clone(), || ShapedText {
                buffer: shape_line(self.fonts, &attrs, size, width, &key, false),
                natural: None,
            })
        };
        if text.must_fit {
            // The same text shaped without the ellipsis: wider than the room means the renderer
            // cut it (any excess is cut, so no tolerance beyond rounding).
            let natural = *entry.natural.get_or_insert_with(|| {
                let mut probe = Buffer::new(self.fonts, Metrics::new(size, size * 1.2));
                probe.set_wrap(Wrap::None);
                probe.set_size(Some(1.0e6), None);
                probe.set_text(
                    line,
                    &attrs,
                    Shaping::Advanced,
                    Some(cosmic_text::Align::Left),
                );
                probe.shape_until_scroll(self.fonts, false);
                probe
                    .layout_runs()
                    .map(|r| r.line_w)
                    .fold(0.0_f32, f32::max)
            });
            if natural > width + 0.01 {
                self.must_fit_clipped = true;
            }
        }
        let buffer = &entry.buffer;
        let mut caret_x = clip[0];
        if let Some(run) = buffer.layout_runs().next() {
            let caret = run
                .cursor_position(&Cursor::new(
                    run.line_i,
                    caret_at.unwrap_or(line.len()).min(line.len()),
                ))
                .unwrap_or(run.line_w);
            let origin_x = clip[0]
                + if text.caret_index.is_some() {
                    -(caret - width * 0.8).clamp(0.0, (run.line_w - width).max(0.0))
                } else if text.align_right {
                    (width - run.line_w).max(0.0)
                } else if text.align_center {
                    ((width - run.line_w) * 0.5).max(0.0)
                } else {
                    0.0
                };
            let origin_y = clip[1] + (clip[3] - run.line_height) * 0.5 - run.line_top + run.line_y;
            for glyph in run.glyphs {
                let physical = glyph.physical((origin_x, origin_y), 1.0);
                let ch = char_at_byte(line, glyph.start);
                let font_size_pt = f32::from_bits(physical.cache_key.font_size_bits);
                let cell_width = (font_size_pt * 0.6).ceil() as i32;
                let cell_height = (font_size_pt * 1.2).ceil() as i32;
                let atlas = match self.atlas.rasterize(
                    self.queue,
                    self.fonts,
                    self.swash,
                    physical.cache_key,
                    ch,
                    CellFit {
                        size: (cell_width, cell_height),
                        exact: false,
                    },
                ) {
                    Ok(atlas) => atlas,
                    Err(AtlasError::Full) if self.retry_atlas => return false,
                    Err(error) => {
                        if !self.reported_error {
                            eprintln!("pixel UI glyph atlas: {error}");
                            self.reported_error = true;
                        }
                        continue;
                    }
                };
                let rect = [
                    (physical.x + atlas.left) as f32,
                    (physical.y - atlas.top) as f32,
                    atlas.width as f32,
                    atlas.height as f32,
                ];
                let Some(glyph_clip) = (match extra_clip {
                    Some(extra) => intersect(text_clip, extra),
                    None => Some(text_clip),
                }) else {
                    continue;
                };
                if let Some(instance) = Instance::glyph(rect, atlas, glyph_clip, color) {
                    out.push(instance);
                }
            }
            caret_x = origin_x + caret;
        }
        if text.caret {
            let height = size.min(clip[3]);
            let x = (caret_x + caret_gap).min(clip[0] + clip[2] - caret_width);
            let rect = [x, clip[1] + (clip[3] - height) * 0.5, caret_width, height];
            if let Some(rect) = intersect(rect, clip) {
                out.push(Instance {
                    rect,
                    fill: color,
                    kind: 3,
                    ..Instance::zeroed()
                });
            }
        }
        true
    }
}

/// Everything that changes how a UI string shapes and lays out. The face is fixed per
/// `UiRenderer` (which owns the cache) and scale only enters through `size_bits`/`width_bits`.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    size_bits: u32,
    width_bits: u32,
    weight: u16,
    /// The optical size of a variable face (0: none), which scale and point size both feed.
    optical_size: u32,
    mono: bool,
    ellipsize_middle: bool,
    ellipsize_start: bool,
}

struct ShapedText {
    buffer: Buffer,
    /// Width of the text shaped without ellipsis, measured on first `must_fit` use.
    natural: Option<f32>,
}

/// Bounded cache of shaped UI text; cleared when full.
#[derive(Default)]
struct ShapeCache {
    entries: std::collections::HashMap<ShapeKey, ShapedText>,
}

impl ShapeCache {
    const CAPACITY: usize = 1024;
    /// Longer lines (an agent's long command in an approval, say) are shaped fresh: with the
    /// entry cap alone, many long untrusted strings could hold a lot of memory.
    const MAX_LINE: usize = 256;

    fn entry(&mut self, key: ShapeKey, shape: impl FnOnce() -> ShapedText) -> &mut ShapedText {
        if !self.entries.contains_key(&key) && self.entries.len() >= Self::CAPACITY {
            self.entries.clear();
        }
        self.entries.entry(key).or_insert_with(shape)
    }
}

fn shape_line(
    fonts: &mut cosmic_text::FontSystem,
    attrs: &Attrs,
    size: f32,
    width: f32,
    key: &ShapeKey,
    caret_text: bool,
) -> Buffer {
    let mut buffer = Buffer::new(fonts, Metrics::new(size, size * 1.2));
    buffer.set_wrap(Wrap::None);
    if caret_text {
        buffer.set_size(None, None);
    } else {
        let limit = EllipsizeHeightLimit::Lines(1);
        buffer.set_ellipsize(if key.ellipsize_middle {
            Ellipsize::Middle(limit)
        } else if key.ellipsize_start {
            Ellipsize::Start(limit)
        } else {
            Ellipsize::End(limit)
        });
        buffer.set_size(Some(width), None);
    }
    // Explicit left alignment gives every run the same physical origin, including
    // right-to-left text. Right alignment uses measured width.
    buffer.set_text(
        &key.text,
        attrs,
        Shaping::Advanced,
        Some(cosmic_text::Align::Left),
    );
    buffer.shape_until_scroll(fonts, false);
    buffer
}

/// The char starting at byte offset `start` (glyph starts are byte offsets), '\0' if none.
fn char_at_byte(line: &str, start: usize) -> char {
    line.get(start..)
        .and_then(|rest| rest.chars().next())
        .unwrap_or('\0')
}

pub(super) struct UiRenderer {
    pipeline: wgpu::RenderPipeline,
    family: Option<String>,
    /// The terminal font, for `UiText::mono`.
    mono_family: Option<String>,
    optical: OpticalSizes,
    shapes: ShapeCache,
    underlay: SceneBuffer,
    foreground: SceneBuffer,
}

impl UiRenderer {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        layout: &wgpu::PipelineLayout,
        family: Option<String>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pixel UI shader"),
            source: wgpu::ShaderSource::Wgsl(
                format!("{}{SHADER}", super::shader::TEXT_COVERAGE_WGSL).into(),
            ),
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Uint32,
            9 => Uint32
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("instanced pixel UI"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            optical: OpticalSizes::new(family.as_deref().unwrap_or_default()),
            family,
            mono_family: None,
            shapes: ShapeCache::default(),
            underlay: SceneBuffer::default(),
            foreground: SceneBuffer::default(),
        }
    }

    pub(super) fn set_underlay(&mut self, scene: &UiScene, scale: f32) {
        self.underlay.set(scene, scale);
    }

    pub(super) fn family_name(&self) -> Option<&str> {
        self.family.as_deref()
    }

    /// Draws with `family` from now on; text already shaped is shaped again.
    pub(super) fn set_family(&mut self, family: Option<String>) {
        if self.family != family {
            self.optical = OpticalSizes::new(family.as_deref().unwrap_or_default());
            self.family = family;
            self.shapes = ShapeCache::default();
            self.underlay.generation = None;
            self.foreground.generation = None;
        }
    }

    /// Draws `UiText::mono` text with `family` from now on (None: the generic monospace face).
    pub(super) fn set_mono_family(&mut self, family: Option<String>) {
        if self.mono_family != family {
            self.mono_family = family;
            self.shapes = ShapeCache::default();
            self.underlay.generation = None;
            self.foreground.generation = None;
        }
    }

    /// The UI face being drawn with (None: the system sans-serif alias).
    #[cfg(test)]
    pub(super) fn family(&self) -> Option<&str> {
        self.family.as_deref()
    }

    /// Whether the last prepared frame had `must_fit` (approval) text that did not fit.
    pub(super) fn approval_clipped(&self) -> bool {
        self.underlay.clipped || self.foreground.clipped
    }

    pub(super) fn set_foreground(&mut self, scene: &UiScene, scale: f32) {
        self.foreground.set(scene, scale);
    }

    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas: &mut GlyphAtlas,
        fonts: &mut cosmic_text::FontSystem,
        swash: &mut cosmic_text::SwashCache,
        retry_atlas: bool,
    ) -> Result<bool, String> {
        let mut raster = Raster {
            queue,
            atlas,
            fonts,
            swash,
            family: self.family.as_deref(),
            mono_family: self.mono_family.as_deref(),
            optical: &mut self.optical,
            shapes: &mut self.shapes,
            retry_atlas,
            reported_error: false,
            must_fit_clipped: false,
        };
        for scene in [&mut self.underlay, &mut self.foreground] {
            if !scene.prepare(device, &mut raster)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn draw_underlay(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.underlay.draw(pass, &self.pipeline);
    }

    pub(super) fn draw_foreground(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.foreground.draw(pass, &self.pipeline);
    }
}

const SHADER: &str = r#"
struct View { size: vec4<f32>, timeline: vec4<f32>, popover: vec4<f32>, backdrop: vec4<f32> };
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var coverage_atlas: texture_2d<f32>;
@group(1) @binding(1) var color_atlas: texture_2d<f32>;
@group(1) @binding(2) var atlas_sampler: sampler;

struct In {
    @location(0) rect: vec4<f32>,
    @location(1) fill: vec4<f32>,
    @location(2) border: vec4<f32>,
    @location(3) radii_or_uv: vec4<f32>,
    @location(4) pane_transform: vec4<f32>,
    @location(5) fill_end: vec4<f32>,
    @location(6) highlight: vec4<f32>,
    @location(7) style: vec4<f32>,
    @location(8) kind: u32,
    @location(9) layer: u32,
};

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) half_size: vec2<f32>,
    @location(2) @interpolate(flat) fill: vec4<f32>,
    @location(3) @interpolate(flat) border: vec4<f32>,
    @location(4) @interpolate(flat) radii: vec4<f32>,
    @location(5) @interpolate(flat) style: vec2<f32>,
    @location(6) @interpolate(flat) kind: u32,
    @location(7) @interpolate(flat) opacity: f32,
    @location(8) @interpolate(flat) clock: f32,
    @location(9) @interpolate(flat) fill_end: vec4<f32>,
    @location(10) @interpolate(flat) highlight: vec4<f32>,
    @location(11) @interpolate(flat) highlight_width: f32,
    @location(12) @interpolate(flat) layer: u32,
};

@vertex fn vs_main(i: In, @builtin(vertex_index) index: u32) -> Out {
    let quad = array<vec2<f32>, 6>(
        vec2<f32>(0, 0), vec2<f32>(1, 0), vec2<f32>(1, 1),
        vec2<f32>(0, 0), vec2<f32>(1, 1), vec2<f32>(0, 1)
    );
    let half_size = i.rect.zw * 0.5;
    let rounded = i.kind == 0u || i.kind >= 4u;
    let pad = select(0.0, max(1.0, 3.0 * i.style.y), rounded);
    let local = (quad[index] * 2.0 - 1.0) * (half_size + pad);
    let transform = mix(i.pane_transform, vec4<f32>(0, 0, 1, 1), view.timeline.x);
    var pixel = (i.rect.xy + half_size + local) * transform.zw + transform.xy;
    let overlay_opacity = select(1.0 - view.timeline.y, view.timeline.y, view.timeline.z > 0.5);
    if i.layer == 2u {
        // popover.z is the unclamped spring progress of an opening surface (it may overshoot
        // 1), popover.w is 1 for a dialog or the palette (`drop`) and 0 for a popover (`popin`).
        let drop_mode = view.popover.w > 0.5;
        var grow = mix(0.97, 1.0, overlay_opacity);
        if view.timeline.z > 0.5 {
            // popin: translateY -4 and scale .95 from the top-left; drop: translateY -10 and
            // scale .97 from the centre. Both ride the spring, which may overshoot.
            let travel = select(i.style.z, i.style.z * 2.5, drop_mode);
            pixel.y -= travel * (1.0 - view.popover.z);
            grow = mix(select(0.95, 0.97, drop_mode), 1.0, view.popover.z);
        }
        // Leaving is a plain fade to .97, with no slide. A settled surface is not transformed at
        // all (multiplying by 1.0 around an origin still rounds), so its text stays on whole
        // pixels exactly as the window's own does.
        if grow != 1.0 {
            pixel = view.popover.xy + (pixel - view.popover.xy) * grow;
        }
    }
    var o: Out;
    o.position = vec4<f32>(pixel / view.size.xy * vec2<f32>(2, -2) + vec2<f32>(-1, 1), 0, 1);
    o.local = select(mix(i.radii_or_uv.xy, i.radii_or_uv.zw, quad[index]), local, rounded);
    o.half_size = half_size;
    o.fill = i.fill;
    o.border = i.border;
    o.radii = i.radii_or_uv;
    o.style = i.style.xy;
    o.fill_end = i.fill_end;
    o.highlight = i.highlight;
    o.highlight_width = i.style.w;
    o.kind = i.kind;
    o.layer = i.layer;
    o.clock = view.timeline.w;
    // Static content entering with the tab swap fades in with the swap progress (see the cell
    // shader's `swap_fade`); every other frame it is opaque.
    let moving = any(i.pane_transform != vec4<f32>(0, 0, 1, 1));
    let swap_fade = select(1.0, clamp(view.timeline.x, 0.0, 1.0), view.size.z > 0.5 && moving);
    o.opacity = select(swap_fade, overlay_opacity, i.layer != 0u);
    return o;
}

fn encode_srgb(c: f32) -> f32 {
    return select(1.055 * pow(c, 1.0 / 2.4) - 0.055, c * 12.92, c <= 0.0031308);
}

fn decode_srgb(c: f32) -> f32 {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

// The alpha that makes a linear-light blend of `rgb` over a surface of luminance `back` land
// where a blend of the encoded values would (what the design mockup, composited in sRGB, shows).
// Opaque and clear fills are unchanged.
fn srgb_alpha(rgb: vec3<f32>, a: f32, back: f32) -> f32 {
    let src = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let gap = src - back;
    if a >= 0.999 || a <= 0.0 || abs(gap) < 0.002 {
        return a;
    }
    let want = decode_srgb(mix(encode_srgb(back), encode_srgb(src), a));
    return clamp((want - back) / gap, 0.0, 1.0);
}

fn rounded_distance(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let left = select(radii.x, radii.w, p.y > 0.0);
    let right = select(radii.y, radii.z, p.y > 0.0);
    let radius = select(left, right, p.x > 0.0);
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment fn fs_main(i: Out) -> @location(0) vec4<f32> {
    let pixel_step = fwidth(i.local);
    if i.kind == 6u {
        // Gaussian-blurred rounded rect: the normal CDF of the signed distance (erf ~ tanh).
        let d = rounded_distance(i.local, i.half_size, i.radii);
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let sigma = max(i.style.y, fringe * 0.5);
        let alpha = i.fill.a * 0.5 * (1.0 - tanh(0.85 * d / sigma));
        return vec4<f32>(i.fill.rgb * alpha, alpha) * i.opacity;
    }
    if i.kind == 8u {
        // A round-capped stroke: coverage from the distance to the segment. A thin dark stroke
        // blended in linear light looks too light, so it gets the text coverage lift.
        let a = i.radii.xy;
        let b = i.radii.zw;
        let ba = b - a;
        let h = clamp(dot(i.local - a, ba) / max(dot(ba, ba), 0.0001), 0.0, 1.0);
        let d = length(i.local - a - ba * h) - i.style.x * 0.5;
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let raw = clamp(0.5 - d / fringe, 0.0, 1.0);
        let lum = dot(i.fill.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let alpha = i.fill.a * text_coverage(raw, lum) * i.opacity;
        return vec4<f32>(i.fill.rgb * alpha, alpha);
    }
    if i.kind == 7u {
        // A lit sphere: a CSS-style radial gradient reaching the farthest corner, then an inset
        // shade hugging the bottom edge. Stops: fill, fill_end, highlight, border.
        let d = rounded_distance(i.local, i.half_size, i.radii);
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let coverage = clamp(0.5 - d / fringe, 0.0, 1.0);
        let c = i.style * 2.0 * i.half_size;
        let reach = length(abs(c) + i.half_size);
        let t = clamp(length(i.local - c) / reach, 0.0, 1.0);
        var col = i.fill.rgb;
        if t > 0.62 {
            col = mix(i.highlight.rgb, i.border.rgb, (t - 0.62) / 0.38);
        } else if t > 0.26 {
            col = mix(i.fill_end.rgb, i.highlight.rgb, (t - 0.26) / 0.36);
        } else if t > 0.08 {
            col = mix(i.fill.rgb, i.fill_end.rgb, (t - 0.08) / 0.18);
        }
        let inside = max(-d, 0.0);
        let band = 2.0 * i.highlight_width;
        let bottom = smoothstep(0.0, 1.0, i.local.y / i.half_size.y);
        let shade = 0.2 * (1.0 - smoothstep(0.0, band, inside)) * bottom;
        let alpha = coverage * i.opacity;
        return vec4<f32>(col * (1.0 - shade) * alpha, alpha);
    }
    if i.kind == 0u || i.kind >= 4u {
        var motion = 1.0;
        if i.kind == 4u {
            let x = i.local.x / (i.half_size.x * 2.0) + 0.5;
            let d = abs(x - fract(i.clock * 0.5));
            let wrapped = min(d, 1.0 - d);
            motion = 0.35 + 0.65 * exp(-wrapped * wrapped * 60.0);
        } else if i.kind == 5u {
            motion = 0.55 + 0.45 * (0.5 + 0.5 * sin(i.clock * 5.0265));
        }
        let d = rounded_distance(i.local, i.half_size, i.radii);
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let coverage = clamp(0.5 - d / fringe, 0.0, 1.0);
        let border_weight = coverage - clamp(0.5 - (d + i.style.x) / fringe, 0.0, 1.0);
        let back = select(view.backdrop.x, view.backdrop.y, i.layer != 0u);
        let border_alpha = srgb_alpha(i.border.rgb, i.border.a, back) * border_weight;
        let t = clamp(i.local.y / (i.half_size.y * 2.0) + 0.5, 0.0, 1.0);
        let fill = mix(i.fill, i.fill_end, t);
        let fill_alpha = srgb_alpha(fill.rgb, fill.a, back) * (coverage - border_alpha);
        // The inner top light: a band one highlight-width inside the edge, fading down the sides.
        let band = clamp(0.5 - (d + i.highlight_width) / fringe, 0.0, 1.0);
        let top = smoothstep(0.0, i.half_size.y, -i.local.y);
        let light = srgb_alpha(i.highlight.rgb, i.highlight.a, back) * (coverage - band) * top;
        var shadow_alpha = 0.0;
        if i.style.y > 0.0 && d > 0.0 {
            let distance = d / i.style.y;
            shadow_alpha = 0.32 * smoothstep(0.0, fringe, d)
                * exp(-0.5 * distance * distance) * (1.0 - smoothstep(2.5, 3.0, distance));
        }
        let body = vec4<f32>(fill.rgb * fill_alpha, fill_alpha);
        let lit = vec4<f32>(i.highlight.rgb * max(light, 0.0), max(light, 0.0)) + body * (1.0 - max(light, 0.0));
        return vec4<f32>(
            lit.rgb + i.border.rgb * border_alpha,
            lit.a + border_alpha + shadow_alpha * (1.0 - lit.a - border_alpha)
        ) * i.opacity * motion;
    }
    if i.kind == 2u {
        let c = textureSampleLevel(color_atlas, atlas_sampler, i.local, 0.0);
        let rgb = select(pow((c.rgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)), c.rgb / 12.92, c.rgb <= vec3<f32>(0.04045));
        let alpha = c.a * i.fill.a * i.opacity;
        return vec4<f32>(rgb * alpha, alpha);
    }
    var alpha = i.fill.a * i.opacity;
    if i.kind == 1u {
        let raw = textureSampleLevel(coverage_atlas, atlas_sampler, i.local, 0.0).r;
        alpha *= text_coverage(raw, dot(i.fill.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)));
    }
    return vec4<f32>(i.fill.rgb * alpha, alpha);
}
"#;

/// The family name `Raster::text` shapes `family` with at `point_size`: its copy at that optical
/// size when it is a variable face.
fn drawn_family(
    fonts: &mut cosmic_text::FontSystem,
    optical: &mut OpticalSizes,
    family: Option<&str>,
    point_size: f32,
) -> Option<String> {
    let family = family?;
    Some(
        optical
            .resolve(fonts, point_size)
            .0
            .map_or_else(|| family.to_owned(), |name| name.to_string()),
    )
}

/// The widest printable ASCII glyph of `family`, in em, as `draw_text` would shape it: at the
/// detail size (normal) and the title size (semibold). The approval layout reserves this much
/// per character (`approval::advance`); `(em, glyph, size, semibold)`.
pub(super) fn widest_ascii_em(
    fonts: &mut cosmic_text::FontSystem,
    family: Option<&str>,
) -> (f32, char, f32, bool) {
    let mut widest: (f32, char, f32, bool) = (0.0, ' ', 0.0, false);
    let mut optical = OpticalSizes::new(family.unwrap_or_default());
    for (size, semibold) in [(13.0_f32, false), (15.0, true)] {
        let drawn = drawn_family(fonts, &mut optical, family, size);
        for c in ' '..='~' {
            let attrs = Attrs::new()
                // The family exactly as `Raster::text` draws it, alias and optical size included.
                .family(drawn.as_deref().map_or(Family::SansSerif, Family::Name))
                .cache_key_flags(cosmic_text::CacheKeyFlags::DISABLE_HINTING)
                .weight(if semibold {
                    Weight::SEMIBOLD
                } else {
                    Weight::NORMAL
                });
            let mut buffer = Buffer::new(fonts, Metrics::new(size, size * 1.2));
            buffer.set_wrap(Wrap::None);
            buffer.set_size(Some(10_000.0), None);
            buffer.set_text(
                &c.to_string(),
                &attrs,
                Shaping::Advanced,
                Some(cosmic_text::Align::Left),
            );
            buffer.shape_until_scroll(fonts, false);
            let w = buffer
                .layout_runs()
                .flat_map(|r| r.glyphs.iter().map(|g| g.w).collect::<Vec<_>>())
                .sum::<f32>();
            let em = w / size;
            if em > widest.0 {
                widest = (em, c, size, semibold);
            }
        }
    }
    widest
}

/// Each printable ASCII glyph's width in em in `family` (the larger of normal and semibold), in
/// the order of `' '..='~'`: what `approval::char_px` lays rows out with.
pub(super) fn ascii_em_table(
    fonts: &mut cosmic_text::FontSystem,
    family: Option<&str>,
) -> Vec<f32> {
    let mut optical = OpticalSizes::new(family.unwrap_or_default());
    let drawn: Vec<(f32, bool, Option<String>)> = [(13.0_f32, false), (15.0, true)]
        .into_iter()
        .map(|(size, semibold)| {
            (
                size,
                semibold,
                drawn_family(fonts, &mut optical, family, size),
            )
        })
        .collect();
    (' '..='~')
        .map(|c| {
            drawn
                .iter()
                .map(|(size, semibold, drawn)| (*size, *semibold, drawn))
                .map(|(size, semibold, drawn)| {
                    let attrs = Attrs::new()
                        .family(drawn.as_deref().map_or(Family::SansSerif, Family::Name))
                        .cache_key_flags(cosmic_text::CacheKeyFlags::DISABLE_HINTING)
                        .weight(if semibold {
                            Weight::SEMIBOLD
                        } else {
                            Weight::NORMAL
                        });
                    let mut buffer = Buffer::new(fonts, Metrics::new(size, size * 1.2));
                    buffer.set_wrap(Wrap::None);
                    buffer.set_size(Some(10_000.0), None);
                    buffer.set_text(
                        &c.to_string(),
                        &attrs,
                        Shaping::Advanced,
                        Some(cosmic_text::Align::Left),
                    );
                    buffer.shape_until_scroll(fonts, false);
                    let w: f32 = buffer
                        .layout_runs()
                        .flat_map(|r| r.glyphs.iter().map(|g| g.w).collect::<Vec<_>>())
                        .sum();
                    w / size
                })
                .fold(0.0, f32::max)
        })
        .collect()
}

#[cfg(test)]
mod advance_bound {
    use super::*;
    use crate::app::approval::ADVANCE_EM;
    use cosmic_text::FontSystem;

    /// The constant bound the approval layout starts from holds for the face the UI really uses
    /// (resolved as `system_ui_family` does). If a machine has a wider face the app measures it
    /// at start-up and widens the advance, so this is the check on the margin of the constant,
    /// not the only guard.
    #[test]
    fn no_printable_ascii_glyph_is_wider_than_the_layout_bound() {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let Some(family) = system_ui_family(&db) else {
            crate::test_support::skipped("no UI font face found on this machine");
            return;
        };
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
        let (em, c, size, semibold) = widest_ascii_em(&mut fonts, Some(&family));
        eprintln!("{family}: widest printable ASCII glyph {c:?} = {em:.3} em at {size} px");
        assert!(
            em <= ADVANCE_EM,
            "{family}: {c:?} is {em:.3} em (size {size}, semibold {semibold}), over the {ADVANCE_EM} em the approval layout assumes"
        );
    }
}

#[cfg(test)]
mod shape_cache {
    use super::*;
    use cosmic_text::FontSystem;

    fn fonts() -> Option<FontSystem> {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        if system_ui_family(&db).is_none() {
            crate::test_support::skipped("no UI font face found on this machine");
            return None;
        }
        Some(FontSystem::new_with_locale_and_db("en-US".to_owned(), db))
    }

    fn key(text: &str, size: f32, width: f32, semibold: bool, middle: bool) -> ShapeKey {
        ShapeKey {
            text: text.to_owned(),
            size_bits: size.to_bits(),
            width_bits: width.to_bits(),
            weight: if semibold {
                Weight::SEMIBOLD.0
            } else {
                Weight::NORMAL.0
            },
            optical_size: 0,
            mono: false,
            ellipsize_middle: middle,
            ellipsize_start: false,
        }
    }

    fn shape(fonts: &mut FontSystem, k: &ShapeKey) -> ShapedText {
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight(k.weight));
        let size = f32::from_bits(k.size_bits);
        let width = f32::from_bits(k.width_bits);
        ShapedText {
            buffer: shape_line(fonts, &attrs, size, width, k, false),
            natural: None,
        }
    }

    fn glyphs(shaped: &ShapedText) -> Vec<(usize, u32, u32)> {
        shaped
            .buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .map(|g| (g.start, g.x.to_bits(), g.w.to_bits()))
            .collect()
    }

    #[test]
    fn glyph_start_is_a_byte_offset() {
        let line = "aé漢b";
        assert_eq!(char_at_byte(line, 0), 'a');
        assert_eq!(char_at_byte(line, 1), 'é');
        assert_eq!(char_at_byte(line, 3), '漢');
        assert_eq!(char_at_byte(line, 6), 'b');
        // Inside a char, past the end, or empty: no char.
        assert_eq!(char_at_byte(line, 2), '\0');
        assert_eq!(char_at_byte(line, 7), '\0');
        assert_eq!(char_at_byte("", 0), '\0');
    }

    #[test]
    fn glyph_chars_match_their_cluster_for_non_ascii_text() {
        let Some(mut fonts) = fonts() else { return };
        let k = key("héllo wörld ✓", 14.0, 1000.0, false, false);
        let shaped = shape(&mut fonts, &k);
        for run in shaped.buffer.layout_runs() {
            for glyph in run.glyphs {
                let ch = char_at_byte(&k.text, glyph.start);
                assert_ne!(ch, '\0', "glyph at byte {}", glyph.start);
                assert_eq!(Some(ch), k.text[glyph.start..glyph.end].chars().next());
            }
        }
    }

    #[test]
    fn a_hit_returns_the_same_shaping_as_a_miss() {
        let Some(mut fonts) = fonts() else { return };
        let mut cache = ShapeCache::default();
        let k = key("Workspace · naïve", 13.0, 90.0, true, false);
        let miss = glyphs(cache.entry(k.clone(), || shape(&mut fonts, &k)));
        let hit = glyphs(cache.entry(k.clone(), || panic!("must not reshape on a hit")));
        assert_eq!(miss, hit);
        assert_eq!(miss, glyphs(&shape(&mut fonts, &k)));
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn keys_do_not_collide() {
        let Some(mut fonts) = fonts() else { return };
        let text = "a fairly long workspace title that needs eliding";
        let base = key(text, 13.0, 80.0, false, false);
        let variants = [
            key(text, 13.0, 120.0, false, false),
            key(text, 13.0, 80.0, false, true),
            key(text, 14.0, 80.0, false, false),
            key(text, 13.0, 80.0, true, false),
            key("another title", 13.0, 80.0, false, false),
        ];
        let mut cache = ShapeCache::default();
        let base_glyphs = glyphs(cache.entry(base.clone(), || shape(&mut fonts, &base)));
        for variant in &variants {
            let fresh = glyphs(&shape(&mut fonts, variant));
            let cached = glyphs(cache.entry(variant.clone(), || shape(&mut fonts, variant)));
            assert_eq!(cached, fresh);
            assert_ne!(cached, base_glyphs, "variant collided with the base key");
        }
        assert_eq!(cache.entries.len(), variants.len() + 1);
    }

    #[test]
    fn the_cache_stays_bounded() {
        let Some(mut fonts) = fonts() else { return };
        let mut cache = ShapeCache::default();
        for i in 0..(ShapeCache::CAPACITY * 2 + 3) {
            let k = key(&format!("row {i}"), 12.0, 200.0, false, false);
            cache.entry(k.clone(), || shape(&mut fonts, &k));
            assert!(cache.entries.len() <= ShapeCache::CAPACITY);
        }
    }
}

#[cfg(test)]
mod srgb_alpha_tests {
    use super::*;

    fn encode(c: f32) -> f32 {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    }

    /// The Rust twin of the shader's `srgb_alpha` (all values are linear luminance).
    fn srgb_alpha(src: f32, alpha: f32, back: f32) -> f32 {
        let gap = src - back;
        if alpha >= 0.999 || alpha <= 0.0 || gap.abs() < 0.002 {
            return alpha;
        }
        let want = srgb_to_linear_f(encode(back) + alpha * (encode(src) - encode(back)));
        ((want - back) / gap).clamp(0.0, 1.0)
    }

    fn srgb_to_linear_f(v: f32) -> f32 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    /// The channel value a linear-light blend with `alpha` of `src` over `back` encodes to.
    fn linear_blend_byte(src: u8, alpha: f32, back: u8) -> f32 {
        let (s, b) = (srgb_to_linear(src), srgb_to_linear(back));
        encode(b + alpha * (s - b)) * 255.0
    }

    #[test]
    fn a_white_wash_over_a_dark_popover_lands_where_an_srgb_blend_does() {
        // The mockup composites white at 7% over (38, 39, 44) in sRGB: 38 + 0.07 * 217 = 53.
        let back = srgb_to_linear(38);
        let alpha = srgb_alpha(1.0, 0.07, back);
        assert!(
            alpha < 0.07 / 2.0,
            "the linear alpha must be much lower: {alpha}"
        );
        let got = linear_blend_byte(255, alpha, 38);
        assert!((got - 53.2).abs() < 1.0, "{got}");
    }

    #[test]
    fn a_black_wash_over_a_light_surface_darkens_like_an_srgb_blend() {
        let back = srgb_to_linear(241);
        let alpha = srgb_alpha(0.0, 0.055, back);
        let want = 241.0 * (1.0 - 0.055);
        let got = linear_blend_byte(0, alpha, 241);
        assert!(alpha > 0.055, "{alpha}");
        assert!((got - want).abs() < 1.0, "{got} vs {want}");
    }

    #[test]
    fn opaque_clear_and_same_luminance_fills_are_left_alone() {
        assert_eq!(srgb_alpha(1.0, 1.0, 0.02), 1.0);
        assert_eq!(srgb_alpha(1.0, 0.0, 0.02), 0.0);
        assert_eq!(srgb_alpha(0.5, 0.3, 0.5), 0.3);
    }

    #[test]
    fn the_shader_carries_the_same_correction() {
        assert!(SHADER.contains("fn srgb_alpha("));
        assert!(SHADER.contains("srgb_alpha(fill.rgb, fill.a, back)"));
    }
}

#[cfg(test)]
mod caret_hint_tests {
    use super::*;

    #[test]
    fn the_caret_leads_an_empty_fields_hint() {
        let mut scene = UiScene::default();
        let text = UiText {
            rect: [10.0, 4.0, 200.0, 30.0],
            color: [255; 4],
            size: 13.0,
            caret: true,
            ..UiText::default()
        };
        scene.caret_and_hint(text, "A name", [90, 90, 90, 255]);
        let texts = scene.texts();
        assert_eq!(texts.len(), 2);
        let (caret, hint) = (texts[0], texts[1]);
        assert!(caret.caret && caret.text.is_empty());
        assert_eq!(
            caret.rect[0], 10.0,
            "the caret is at the start of the field"
        );
        assert!(!hint.caret && hint.text == "A name");
        assert_eq!(hint.color, [90, 90, 90, 255]);
        assert!(hint.rect[0] >= caret.rect[0] + CARET_ADVANCE);
        assert_eq!(hint.rect[0] + hint.rect[2], caret.rect[0] + caret.rect[2]);
    }

    #[test]
    fn an_unfocused_field_shows_the_hint_without_a_caret() {
        let mut scene = UiScene::default();
        let text = UiText {
            rect: [0.0, 0.0, 100.0, 20.0],
            color: [255; 4],
            size: 13.0,
            ..UiText::default()
        };
        scene.caret_and_hint(text, "hint", [1, 2, 3, 255]);
        let texts = scene.texts();
        assert_eq!(texts.len(), 1);
        assert!(!texts[0].caret);
    }
}
