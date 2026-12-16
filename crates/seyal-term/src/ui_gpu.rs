use bytemuck::{Pod, Zeroable};
use cosmic_text::{
    Attrs, Buffer, Cursor, Ellipsize, EllipsizeHeightLimit, Family, Metrics, Shaping, Weight, Wrap,
};

use super::{AtlasError, AtlasGlyph, CellFit, GlyphAtlas, IDENTITY_TRANSFORM, srgb_to_linear};

pub(crate) type UiColor = [u8; 4];
/// Logical pixel coordinates in x, y, width, height order.
pub(crate) type UiRect = [f32; 4];

#[derive(Clone, Default, PartialEq)]
pub(crate) struct UiShape {
    pub rect: UiRect,
    pub fill: UiColor,
    pub border: UiColor,
    /// Stroke in logical points, with a one-point default.
    pub border_width: Option<f32>,
    /// Logical corner radii in top-left, top-right, bottom-right, bottom-left order.
    pub radii: [f32; 4],
    /// Shadow blur in logical pixels. Zero disables the shadow.
    pub shadow: f32,
    /// Time-driven modulation done on the GPU from the frame clock, so an idle scene costs no
    /// rebuild: a light sweeping along the shape, or a slow pulse of its alpha.
    pub motion: Motion,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Motion {
    #[default]
    None,
    Sweep,
    Pulse,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct UiText {
    pub rect: UiRect,
    pub text: String,
    pub color: UiColor,
    pub size: f32,
    pub weight: bool,
    pub align_right: bool,
    pub align_center: bool,
    pub caret: bool,
    pub caret_index: Option<usize>,
    /// Approval text: the renderer must not cut it. When the face is wider than the layout
    /// assumed, the frame is reported (`UiRenderer::approval_clipped`) and the request is not
    /// answerable from it.
    pub must_fit: bool,
    /// Elide the middle when the text is too wide, so a distinguishing suffix stays visible.
    pub ellipsize_middle: bool,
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
    pub(crate) fn shape(&mut self, shape: UiShape) {
        self.push(Primitive::Shape(shape));
    }

    pub(crate) fn text(&mut self, text: UiText) {
        self.push(Primitive::Text(text));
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

pub(super) fn system_ui_family(db: &fontdb::Database) -> Option<String> {
    [
        ".AppleSystemUIFont",
        "SF Pro Text",
        "Helvetica Neue",
        "Segoe UI",
        "Inter",
        db.family_name(&fontdb::Family::SansSerif),
        "DejaVu Sans",
        "Liberation Sans",
    ]
    .into_iter()
    .find_map(|name| {
        db.faces()
            .flat_map(|face| &face.families)
            .find(|(family, _)| family.eq_ignore_ascii_case(name))
            .map(|(family, _)| family.clone())
    })
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    rect: UiRect,
    fill: [f32; 4],
    border: [f32; 4],
    radii_or_uv: [f32; 4],
    pane_transform: [f32; 4],
    // Border thickness, shadow sigma, popover travel (physical pixels).
    style: [f32; 3],
    // 0: rounded rect, 1: coverage glyph, 2: color glyph, 3: solid caret, 4: rounded rect with a
    // sweeping light, 5: rounded rect with a pulsing alpha.
    kind: u32,
    layer: u32,
}

impl Instance {
    fn shape(shape: &UiShape, rect: UiRect, scale: f32) -> Self {
        let radius_limit = rect[2].min(rect[3]) * 0.5;
        Self {
            rect,
            fill: linear_color(shape.fill),
            border: linear_color(shape.border),
            radii_or_uv: shape.radii.map(|r| (r * scale).max(0.0).min(radius_limit)),
            style: [
                shape.border_width.unwrap_or(1.0) * scale,
                (shape.shadow * scale).max(0.0),
                0.0,
            ],
            kind: match shape.motion {
                Motion::None => 0,
                Motion::Sweep => 4,
                Motion::Pulse => 5,
            },
            ..Self::zeroed()
        }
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
                    let rect = shape.rect.map(|v| v * scale);
                    if valid_rect(rect) {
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
        let normalized;
        let line = if text.text.chars().any(char::is_control) {
            normalized = text
                .text
                .chars()
                .take(2048)
                .map(|ch| if ch.is_control() { ' ' } else { ch })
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
        let attrs = Attrs::new()
            .family(self.family.map_or(Family::SansSerif, Family::Name))
            .cache_key_flags(cosmic_text::CacheKeyFlags::DISABLE_HINTING)
            .weight(if text.weight {
                Weight::SEMIBOLD
            } else {
                Weight::NORMAL
            });
        let mut buffer = Buffer::new(self.fonts, Metrics::new(size, size * 1.2));
        buffer.set_wrap(Wrap::None);
        if text.caret_index.is_some() {
            buffer.set_size(None, None);
        } else {
            let limit = EllipsizeHeightLimit::Lines(1);
            buffer.set_ellipsize(if text.ellipsize_middle {
                Ellipsize::Middle(limit)
            } else {
                Ellipsize::End(limit)
            });
            buffer.set_size(Some(width), None);
        }
        // Explicit left alignment gives every run the same physical origin,
        // including right-to-left text. Right alignment uses measured width.
        buffer.set_text(
            line,
            &attrs,
            Shaping::Advanced,
            Some(cosmic_text::Align::Left),
        );
        buffer.shape_until_scroll(self.fonts, false);
        if text.must_fit {
            // The same text shaped without the ellipsis: wider than the room means the renderer
            // cut it (any excess is cut, so no tolerance beyond rounding).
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
            let natural = probe
                .layout_runs()
                .map(|r| r.line_w)
                .fold(0.0_f32, f32::max);
            if natural > width + 0.01 {
                self.must_fit_clipped = true;
            }
        }
        let mut caret_x = clip[0];
        if let Some(run) = buffer.layout_runs().next() {
            let caret = run
                .cursor_position(&Cursor::new(
                    run.line_i,
                    text.caret_index.unwrap_or(line.len()).min(line.len()),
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
                let ch = line.chars().nth(glyph.start).unwrap_or('\0');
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
                if let Some(instance) = Instance::glyph(rect, atlas, text_clip, color) {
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

pub(super) struct UiRenderer {
    pipeline: wgpu::RenderPipeline,
    family: Option<String>,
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
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x3, 6 => Uint32, 7 => Uint32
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
            family,
            underlay: SceneBuffer::default(),
            foreground: SceneBuffer::default(),
        }
    }

    pub(super) fn set_underlay(&mut self, scene: &UiScene, scale: f32) {
        self.underlay.set(scene, scale);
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
struct View { size: vec4<f32>, timeline: vec4<f32> };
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
    @location(5) style: vec3<f32>,
    @location(6) kind: u32,
    @location(7) layer: u32,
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
        pixel.y -= i.style.z * (1.0 - overlay_opacity);
    }
    var o: Out;
    o.position = vec4<f32>(pixel / view.size.xy * vec2<f32>(2, -2) + vec2<f32>(-1, 1), 0, 1);
    o.local = select(mix(i.radii_or_uv.xy, i.radii_or_uv.zw, quad[index]), local, rounded);
    o.half_size = half_size;
    o.fill = i.fill;
    o.border = i.border;
    o.radii = i.radii_or_uv;
    o.style = i.style.xy;
    o.kind = i.kind;
    o.clock = view.timeline.w;
    o.opacity = select(1.0, overlay_opacity, i.layer != 0u);
    return o;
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
        let border_alpha = i.border.a * border_weight;
        let fill_alpha = i.fill.a * (coverage - border_alpha);
        var shadow_alpha = 0.0;
        if i.style.y > 0.0 && d > 0.0 {
            let distance = d / i.style.y;
            shadow_alpha = 0.32 * smoothstep(0.0, fringe, d)
                * exp(-0.5 * distance * distance) * (1.0 - smoothstep(2.5, 3.0, distance));
        }
        return vec4<f32>(
            i.fill.rgb * fill_alpha + i.border.rgb * border_alpha,
            fill_alpha + border_alpha + shadow_alpha * (1.0 - fill_alpha - border_alpha)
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
        alpha *= textureSampleLevel(coverage_atlas, atlas_sampler, i.local, 0.0).r;
    }
    return vec4<f32>(i.fill.rgb * alpha, alpha);
}
"#;

/// The widest printable ASCII glyph of `family`, in em, as `draw_text` would shape it: at the
/// detail size (normal) and the title size (semibold). The approval layout reserves this much
/// per character (`approval::advance`); `(em, glyph, size, semibold)`.
pub(super) fn widest_ascii_em(
    fonts: &mut cosmic_text::FontSystem,
    family: Option<&str>,
) -> (f32, char, f32, bool) {
    let mut widest: (f32, char, f32, bool) = (0.0, ' ', 0.0, false);
    for (size, semibold) in [(13.0_f32, false), (15.0, true)] {
        for c in ' '..='~' {
            let attrs = Attrs::new()
                // The family exactly as `Raster::text` draws it, alias included.
                .family(family.map_or(Family::SansSerif, Family::Name))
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
