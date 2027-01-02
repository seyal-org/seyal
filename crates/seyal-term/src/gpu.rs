use std::collections::HashMap;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, Metrics, Shaping, Style,
    SwashCache, SwashContent, Weight, Wrap,
};
use seyal_protocol::screen::{BOLD, Cell, CursorStyle, FAINT, ITALIC, Rgb, SELECTED, Screen, WIDE};
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Image as SwashImage};
use swash::zeno::{Format, Vector};
use wgpu::util::DeviceExt;
use winit::window::Window;

#[path = "gpu/atlas.rs"]
mod atlas;
#[path = "gpu/frame.rs"]
mod frame;
#[path = "images_gpu.rs"]
mod images_gpu;
#[path = "gpu/instances.rs"]
mod instances;
#[cfg(test)]
#[path = "gpu/procedural_glyph_tests.rs"]
mod procedural_glyph_tests;
#[path = "gpu/procedural_glyphs.rs"]
mod procedural_glyphs;
#[path = "gpu/shader.rs"]
mod shader;
#[cfg(test)]
#[path = "gpu/tests.rs"]
mod tests;
#[path = "text_measure.rs"]
pub(in crate::app) mod text_measure;
#[path = "ui_gpu.rs"]
mod ui_gpu;
#[path = "ui_optical.rs"]
mod ui_optical;
#[path = "gpu/window.rs"]
mod window;
use self::atlas::*;
pub(crate) use self::frame::{FrameReadback, FrameTexture};
use self::instances::*;
use self::shader::*;
pub(crate) use self::window::WindowGpu;
/// The `popin` travel in points; a dialog or the palette (`drop`) travels two and a half times it.
pub(super) const POPOVER_TRAVEL: f32 = 4.0;
pub(crate) use images_gpu::{ImageDraw, ImageKey};
use images_gpu::{ImagePainter, TEXTURE_CACHE_BYTES};
use ui_gpu::UiRenderer;
pub(crate) use ui_gpu::{
    Anchor, Fragment, LensKind, Motion, Radial, UiColor, UiRect, UiScene, UiShadow, UiShape, UiText,
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CellInstance {
    rect: [f32; 4],
    background: [f32; 4],
    foreground: [f32; 4],
    uv: [f32; 4],
    flags: u32,
    transform: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewUniform {
    size: [f32; 4],
    timeline: [f32; 4],
    /// The popover surface's scale origin in device pixels (`.xy`), the unclamped spring progress
    /// of an opening one (`.z`) and 1 in `.w` for a dialog or the palette.
    popover: [f32; 4],
    /// Linear luminance of what translucent UI fills usually sit on: the window (`.x`) and a
    /// floating surface (`.y`). The UI shader uses it to composite fills as if blended in sRGB.
    backdrop: [f32; 4],
}

/// The window and floating-surface luminances (linear light) behind translucent UI fills, from
/// the terminal background that tells the finish apart.
fn ui_backdrop(background: Rgb) -> [f32; 4] {
    let luma = |[r, g, b, _]: UiColor| {
        0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
    };
    let dark = super::tokens::is_dark([background.0, background.1, background.2, 255]);
    let window = luma([background.0, background.1, background.2, 255]);
    [window, luma(super::tokens::popover_fill(dark)), 0.0, 0.0]
}

pub(crate) struct GpuPainter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    cells: wgpu::Buffer,
    cursor: wgpu::Buffer,
    glyphs: wgpu::Buffer,
    cell_capacity: usize,
    cell_instances: Vec<CellInstance>,
    glyph_instances: Vec<CellInstance>,
    font_system: FontSystem,
    swash_cache: SwashCache,
    glyph_atlas: GlyphAtlas,
    ui: UiRenderer,
    images: ImagePainter,
    /// Images wait while panes move (their text does too, and an image would lead it).
    images_visible: bool,
    cell_offsets: Vec<Option<[f32; 2]>>,
    cell_transforms: Vec<[f32; 4]>,
    cluster_cache: HashMap<ClusterKey, Vec<ClusterGlyph>>,
    cell_px: (f32, f32),
    font_size: f32,
    font_px: f32,
    resolved_family: String,
    font_style_italic: bool,
    ligatures: bool,
    line_height: f32,
    cols: u16,
    rows: u16,
    viewport: (f32, f32),
}

pub(super) struct FrameAnimation {
    pub cursor_transform: [f32; 5],
    pub pane_progress: f32,
    pub popover_progress: f32,
    pub popover_opening: bool,
    /// Content that moves with the pane transform fades in with `pane_progress` (tab swap).
    pub swap_fade: bool,
    /// Where the popover layer scales from, in device pixels.
    pub popover_origin: [f32; 2],
    /// The opening spring's progress before clamping (it overshoots a little), and whether the
    /// layer is a dialog or the palette (`drop`) rather than a popover (`popin`).
    pub popover_raw: f32,
    pub popover_drop: bool,
    /// Seconds on the looping frame clock that drives signal motion (zero when none runs).
    pub clock: f32,
}

/// A font name reduced to letters and digits, so "JetBrainsMono Nerd Font", "jetbrains mono nerd
/// font" and "JetBrains-Mono NF" compare alike.
fn norm(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The installed family that best matches a requested name: an exact (normalised) match, else a
/// patched variant of it (the same name plus "Nerd Font"/"NF"/"Mono"/"Propo"), else None.
fn installed_family(requested: &str, db: &fontdb::Database) -> Option<String> {
    let want = norm(requested);
    if want.is_empty() {
        return None;
    }
    let families: Vec<String> = db
        .faces()
        .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
        .collect();
    if let Some(f) = families.iter().find(|n| norm(n) == want) {
        return Some(f.clone());
    }
    // PostScript or full names ("JetBrainsMonoNF-Regular").
    if let Some(face) = db.faces().find(|f| norm(&f.post_script_name) == want) {
        return face.families.first().map(|(n, _)| n.clone());
    }
    const SUFFIXES: &[&str] = &[
        "nerdfont",
        "nerdfontmono",
        "nerdfontpropo",
        "nf",
        "nfm",
        "nfp",
    ];
    families
        .iter()
        .find(|n| {
            let k = norm(n);
            k.strip_prefix(&want)
                .is_some_and(|rest| SUFFIXES.contains(&rest))
        })
        .cloned()
}

fn split_list(s: &str) -> Vec<&str> {
    s.split(',')
        .map(|x| x.trim().trim_matches('"'))
        .filter(|x| !x.is_empty())
        .collect()
}

/// The family to render with: the first installed one of the user's list, then their fallbacks,
/// then the documented default chain (only used when they chose nothing that is installed).
fn choose_font_family(primary: &str, fallback: &str, db: &fontdb::Database) -> String {
    for name in split_list(primary)
        .into_iter()
        .filter(|n| *n != "monospace" && *n != "auto")
    {
        if let Some(f) = installed_family(name, db) {
            return f;
        }
    }
    for name in split_list(fallback)
        .into_iter()
        .filter(|n| *n != "monospace")
    {
        if let Some(f) = installed_family(name, db) {
            return f;
        }
    }
    for name in [
        "JetBrains Mono",
        "SF Mono",
        "Monaco",
        "Menlo",
        "Consolas",
        "DejaVu Sans Mono",
        "Liberation Mono",
    ] {
        if let Some(f) = installed_family(name, db) {
            return f;
        }
    }
    if let Some(f) = installed_family("Symbols Nerd Font Mono", db) {
        return f;
    }
    "monospace".to_owned()
}

fn terminal_family(name: &str) -> Family<'_> {
    if name.is_empty() || name == "monospace" {
        Family::Monospace
    } else {
        Family::Name(name)
    }
}

impl GpuPainter {
    const GLYPHS_PER_CELL: usize = 8;
    const MAX_CLUSTER_CACHE: usize = 8192;
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cell viewport"),
            contents: bytemuck::bytes_of(&ViewUniform {
                size: [1.0, 1.0, 0.0, 0.0],
                timeline: [1.0, 1.0, 1.0, 0.0],
                popover: [0.0; 4],
                backdrop: [0.0; 4],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cell viewport layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cell viewport"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let glyph_atlas = GlyphAtlas::new(&device);
        let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glyph atlas layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let atlas_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glyph atlas"),
            layout: &atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&glyph_atlas.coverage_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&glyph_atlas.color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&glyph_atlas.sampler),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("instanced cell shader"),
            source: wgpu::ShaderSource::Wgsl(cell_shader().into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cell pipeline layout"),
            bind_group_layouts: &[Some(&bind_layout), Some(&atlas_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Uint32, 5 => Float32x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("instanced terminal cells"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<CellInstance>() as u64,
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
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let instance_size = std::mem::size_of::<CellInstance>() as u64;
        let cells = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terminal cell instances"),
            size: instance_size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cursor = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terminal cursor instance"),
            size: instance_size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glyphs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terminal glyph instances"),
            size: instance_size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        remove_bitmap_only_faces(&mut db);
        let default_mono = [
            "JetBrains Mono",
            "SF Mono",
            "Monaco",
            "Menlo",
            "Consolas",
            "DejaVu Sans Mono",
            "Liberation Mono",
        ]
        .into_iter()
        .find(|family| {
            db.query(&fontdb::Query {
                families: &[Family::Name(family)],
                ..Default::default()
            })
            .is_some()
        })
        .map(str::to_owned)
        .or_else(|| {
            db.faces()
                .find(|face| face.monospaced)
                .and_then(|face| face.families.first())
                .map(|(name, _)| name.clone())
        });
        if let Some(family) = default_mono {
            db.set_monospace_family(family);
        }
        let ui_family = ui_gpu::system_ui_family(&db);
        let mut font_system = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
        // The approval layout reserves room per character from this (see approval.rs). Measured
        // with the family the UI draws with, the sans-serif alias when no face was found.
        super::approval::note_measured_em(
            ui_gpu::widest_ascii_em(&mut font_system, ui_family.as_deref()).0,
        );
        super::approval::note_glyph_ems(&ui_gpu::ascii_em_table(
            &mut font_system,
            ui_family.as_deref(),
        ));
        text_measure::install(font_system.db(), ui_family.as_deref());
        let ui = UiRenderer::new(&device, format, &pipeline_layout, ui_family);
        let images = ImagePainter::new(&device, format, &bind_layout, TEXTURE_CACHE_BYTES);
        Self {
            device,
            queue,
            format,
            pipeline,
            bind_group,
            atlas_bind_group,
            uniform,
            cells,
            cursor,
            glyphs,
            cell_capacity: 1,
            cell_instances: Vec::new(),
            glyph_instances: Vec::new(),
            font_system,
            swash_cache: SwashCache::new(),
            glyph_atlas,
            ui,
            images,
            images_visible: true,
            cell_offsets: Vec::new(),
            cell_transforms: Vec::new(),
            cluster_cache: HashMap::new(),
            cell_px: (1.0, 1.0),
            font_size: 13.0,
            font_px: 13.0,
            resolved_family: "monospace".into(),
            font_style_italic: false,
            ligatures: false,
            line_height: 1.0,
            cols: 0,
            rows: 0,
            viewport: (1.0, 1.0),
        }
    }

    pub(crate) fn device(&self) -> &wgpu::Device {
        &self.device
    }
    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }
    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Chooses the interface face from the `ui.font` setting (a comma-separated list, or
    /// `system`) and re-measures what the approval layout reserves per character.
    pub(crate) fn set_ui_font(&mut self, wanted: &str) {
        let family = ui_gpu::ui_family(self.font_system.db(), wanted);
        if family.as_deref() != self.ui.family_name() {
            super::approval::note_measured_em(
                ui_gpu::widest_ascii_em(&mut self.font_system, family.as_deref()).0,
            );
            super::approval::note_glyph_ems(&ui_gpu::ascii_em_table(
                &mut self.font_system,
                family.as_deref(),
            ));
            text_measure::install(self.font_system.db(), family.as_deref());
            self.ui.set_family(family);
        }
    }

    pub(crate) fn set_font_size(&mut self, points: f32) {
        self.font_size = points.clamp(6.0, 72.0);
    }
    pub(crate) fn set_font_options(
        &mut self,
        family: String,
        fallback: String,
        italic: bool,
        ligatures: bool,
        line_height: f32,
    ) {
        self.resolved_family = choose_font_family(&family, &fallback, self.font_system.db());
        self.ui.set_mono_family(
            (!self.resolved_family.is_empty() && self.resolved_family != "monospace")
                .then(|| self.resolved_family.clone()),
        );
        self.font_style_italic = italic;
        self.ligatures = ligatures;
        self.line_height = line_height.clamp(0.8, 2.0);
        self.cluster_cache.clear();
    }

    fn measure_cells(&mut self, scale: f32) -> (f32, f32) {
        let size = self.font_size * scale;
        let family = terminal_family(&self.resolved_family);
        let attrs = Attrs::new()
            .family(family)
            .style(if self.font_style_italic {
                Style::Italic
            } else {
                Style::Normal
            });
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(size, size));
        buffer.set_text("0", &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);
        let measured = buffer.layout_runs().next().and_then(|run| {
            let glyph = run.glyphs.first()?;
            let font = self
                .font_system
                .get_font(glyph.font_id, glyph.font_weight)?;
            let metrics = font.as_swash().metrics(&[]).scale(size);
            let line = metrics.ascent.abs() + metrics.descent.abs() + metrics.leading.max(0.0);
            (run.line_w > 0.0 && line > 0.0).then_some((run.line_w, line))
        });
        // Preserve a usable viewport if the system has no loadable font.
        let (advance, line) = measured.unwrap_or((size * 0.6, size * 1.2));
        self.font_px = size;
        self.cell_px = (
            advance.round().max(1.0),
            (line * self.line_height).round().max(1.0),
        );
        self.cell_px
    }

    pub(super) fn resize_to_grid(&mut self, cols: u16, rows: u16, scale: f32) -> (u32, u32) {
        let cell = self.measure_cells(scale);
        let width = u32::from(cols) * cell.0 as u32;
        let height = u32::from(rows) * cell.1 as u32;
        self.resize_grid(width, height, cols, rows);
        (width, height)
    }

    #[cfg(test)]
    pub fn resize(&mut self, width: u32, height: u32, scale: f32, cols: u16, rows: u16) {
        self.measure_cells(scale);
        self.resize_grid(width, height, cols, rows);
    }

    pub(crate) fn resize_viewport(&mut self, width: u32, height: u32, scale: f32) -> (f32, f32) {
        text_measure::set_scale(scale);
        let cell = self.measure_cells(scale);
        let cols = (width as f32 / cell.0).floor().max(1.0) as u16;
        let rows = (height as f32 / cell.1).floor().max(1.0) as u16;
        let rows = rows.min(self.storage_row_limit(usize::from(cols)) as u16);
        self.resize_grid(width, height, cols, rows);
        cell
    }

    fn resize_grid(&mut self, width: u32, height: u32, cols: u16, rows: u16) {
        self.cols = cols;
        self.viewport = (width.max(1) as f32, height.max(1) as f32);
        self.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&ViewUniform {
                size: [self.viewport.0, self.viewport.1, 0.0, 0.0],
                timeline: [1.0, 1.0, 1.0, 0.0],
                popover: [0.0; 4],
                backdrop: [0.0; 4],
            }),
        );
        self.resize_storage(rows);
    }

    fn resize_storage(&mut self, rows: u16) {
        self.rows = rows;
        let required = self.cols as usize * rows as usize;
        if required > self.cell_capacity {
            self.cell_capacity = required.next_power_of_two().max(1);
            self.cells = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terminal cell instances"),
                size: (self.cell_capacity * std::mem::size_of::<CellInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.cell_offsets.resize(required, Some([0.0; 2]));
        self.cell_offsets.fill(Some([0.0; 2]));
        self.cell_transforms.resize(required, IDENTITY_TRANSFORM);
        self.cell_transforms.fill(IDENTITY_TRANSFORM);
        self.cell_instances.clear();
        self.cell_instances.resize(required, CellInstance::zeroed());
        self.glyph_instances.clear();
        self.glyph_instances
            .resize(required * Self::GLYPHS_PER_CELL, CellInstance::zeroed());
        self.glyphs = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terminal glyph instances"),
            size: (required.max(1) * Self::GLYPHS_PER_CELL * std::mem::size_of::<CellInstance>())
                as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if required > 0 {
            self.queue
                .write_buffer(&self.cells, 0, bytemuck::cast_slice(&self.cell_instances));
        }
    }

    pub(super) fn storage_row_limit(&self, cols: usize) -> usize {
        Self::row_limit(self.device.limits().max_buffer_size, cols)
    }

    pub(super) fn default_storage_row_limit(cols: usize) -> usize {
        Self::row_limit(wgpu::Limits::default().max_buffer_size, cols)
    }

    fn row_limit(buffer_size: u64, cols: usize) -> usize {
        let bytes_per_row =
            cols.max(1) * Self::GLYPHS_PER_CELL * std::mem::size_of::<CellInstance>();
        (buffer_size / bytes_per_row as u64).min(u16::MAX as u64) as usize
    }

    /// Whether the last frame had approval text the renderer could not fit whole.
    pub(crate) fn approval_clipped(&self) -> bool {
        self.ui.approval_clipped()
    }

    pub(crate) fn set_ui(&mut self, scene: &UiScene, scale: f32) {
        self.ui.set_foreground(scene, scale);
    }

    /// The inline images to draw (see `ImageDraw`); textures upload now when missing.
    pub(crate) fn set_images(&mut self, draws: &[ImageDraw]) {
        self.images.set(&self.device, &self.queue, draws);
    }

    /// Whether the image's pixels are on the GPU, so a caller need not fetch them.
    pub(crate) fn has_image(&mut self, key: &ImageKey) -> bool {
        self.images.has_texture(key)
    }

    /// Whether an image of this size can be shown on this GPU.
    pub(crate) fn image_fits(&self, width: u32, height: u32) -> bool {
        self.images.fits(width, height)
    }

    pub(crate) fn set_underlay(&mut self, scene: &UiScene, scale: f32) {
        self.ui.set_underlay(scene, scale);
    }

    pub(crate) fn upload_rows(&mut self, screen: &Screen, rows: &[usize]) {
        self.upload_rows_positioned_animated(screen, rows, &[], &[]);
    }

    /// Offsets are physical pixel deltas from the regular grid, indexed by
    /// screen row and column. The cursor uses the offset of its cell.
    #[cfg(test)]
    pub(crate) fn upload_rows_positioned(
        &mut self,
        screen: &Screen,
        rows: &[usize],
        offsets: &[Option<[f32; 2]>],
    ) {
        self.upload_rows_positioned_animated(screen, rows, offsets, &[]);
    }

    /// Updates placement for the dirty rows. Animation maps the resulting
    /// physical positions to their start positions.
    pub(crate) fn upload_rows_positioned_animated(
        &mut self,
        screen: &Screen,
        rows: &[usize],
        offsets: &[Option<[f32; 2]>],
        transforms: &[[f32; 5]],
    ) {
        let cols = usize::from(self.cols);
        for &y in rows.iter().filter(|&&y| y < usize::from(self.rows)) {
            for index in y * cols..(y + 1) * cols {
                self.cell_offsets[index] = offsets
                    .get(index)
                    .copied()
                    .unwrap_or(Some([0.0; 2]))
                    .map(|offset| offset.map(f32::round));
                self.cell_transforms[index] = transforms
                    .get(index)
                    .map_or(IDENTITY_TRANSFORM, |&[x, y, sx, sy, _]| [x, y, sx, sy]);
            }
        }
        self.upload_rows_with_atlas_retry(screen, rows, true);
    }

    fn rebuild_terminal_atlas(&mut self, screen: &Screen) {
        self.glyph_atlas.clear(&self.queue);
        let rows = (0..usize::from(self.rows)).collect::<Vec<_>>();
        self.upload_rows_with_atlas_retry(screen, &rows, false);
    }

    fn upload_rows_with_atlas_retry(&mut self, screen: &Screen, rows: &[usize], retry_atlas: bool) {
        let cols = self.cols as usize;
        let bg = screen.background;
        let mut reported_atlas_error = false;
        let required = cols * self.rows as usize;
        if self.cell_instances.len() != required {
            self.cell_instances.resize(required, blank_instance(bg));
            self.glyph_instances
                .resize(required * Self::GLYPHS_PER_CELL, CellInstance::zeroed());
        }
        for &y in rows {
            if y >= self.rows as usize {
                continue;
            }
            let row = screen.rows.get(y);
            for x in 0..cols {
                let cell = row.and_then(|r| r.get(x));
                let index = y * cols + x;
                let glyph_start = index * Self::GLYPHS_PER_CELL;
                self.glyph_instances[glyph_start..glyph_start + Self::GLYPHS_PER_CELL]
                    .fill(CellInstance::zeroed());
                let Some(offset) = self.cell_offsets[index] else {
                    self.cell_instances[index] = CellInstance::zeroed();
                    continue;
                };
                self.cell_instances[index] = cell.map_or_else(
                    || blank_instance(bg),
                    |c| make_instance(x, y, self.cell_px, c, bg),
                );
                let transform = self.cell_transforms[index];
                position_instance(&mut self.cell_instances[index], offset, transform);
                if let Some(cell) = cell
                    && !cell.text.is_empty()
                    && !cell.text.chars().all(char::is_whitespace)
                {
                    let wide = cell.flags & WIDE != 0;
                    let key = ClusterKey {
                        text: cell.text.clone(),
                        style: ((cell.flags & BOLD != 0) as u8)
                            | (((cell.flags & ITALIC != 0) as u8) << 1),
                        wide,
                        size_bits: self.font_px.to_bits(),
                    };
                    let cluster = if let Some(cached) = self.cluster_cache.get(&key) {
                        cached.clone()
                    } else {
                        let shaped = match self.shape_cluster(cell, wide) {
                            Ok(shaped) => shaped,
                            Err(error) => {
                                if !reported_atlas_error {
                                    eprintln!("glyph cluster: {error}");
                                    reported_atlas_error = true;
                                }
                                continue;
                            }
                        };
                        if self.cluster_cache.len() >= Self::MAX_CLUSTER_CACHE {
                            self.cluster_cache.clear();
                        }
                        self.cluster_cache.insert(key, shaped.clone());
                        shaped
                    };
                    let fg = text_fg(cell, bg);
                    for (slot, shaped) in cluster.iter().take(Self::GLYPHS_PER_CELL).enumerate() {
                        let atlas = match self.glyph_atlas.rasterize(
                            &self.queue,
                            &mut self.font_system,
                            &mut self.swash_cache,
                            shaped.cache_key,
                            shaped.ch,
                            CellFit {
                                size: (self.cell_px.0.ceil() as i32, self.cell_px.1.ceil() as i32),
                                exact: true,
                            },
                        ) {
                            Ok(glyph) => glyph,
                            Err(error) => {
                                if matches!(error, AtlasError::Full) && retry_atlas {
                                    self.rebuild_terminal_atlas(screen);
                                    return;
                                }
                                if !reported_atlas_error {
                                    eprintln!("glyph atlas: {error}");
                                    reported_atlas_error = true;
                                }
                                continue;
                            }
                        };
                        let (glyph_x, glyph_y) = if atlas.procedural {
                            // Procedural glyphs are cell-aligned, ignore font shaping offsets
                            (x as f32 * self.cell_px.0, y as f32 * self.cell_px.1)
                        } else {
                            // Font glyphs use shaping offsets and bearings
                            (
                                x as f32 * self.cell_px.0 + shaped.x as f32 + atlas.left as f32,
                                y as f32 * self.cell_px.1 + shaped.y as f32 - atlas.top as f32,
                            )
                        };
                        let mut glyph = glyph_instance(glyph_x, glyph_y, atlas, fg);
                        position_instance(&mut glyph, offset, transform);
                        self.glyph_instances[glyph_start + slot] = glyph;
                    }
                }
            }
        }
        // Upload contiguous dirty rows together. A full redraw uses two writes
        // while isolated changes still touch only the changed rows.
        let row_count = usize::from(self.rows);
        let stride = std::mem::size_of::<CellInstance>();
        for run in rows.chunk_by(|before, after| before.checked_add(1) == Some(*after)) {
            let start = run[0].min(row_count) * cols;
            let end = run[run.len() - 1].saturating_add(1).min(row_count) * cols;
            if start == end {
                continue;
            }
            self.queue.write_buffer(
                &self.cells,
                (start * stride) as u64,
                bytemuck::cast_slice(&self.cell_instances[start..end]),
            );
            let start = start * Self::GLYPHS_PER_CELL;
            let end = end * Self::GLYPHS_PER_CELL;
            self.queue.write_buffer(
                &self.glyphs,
                (start * stride) as u64,
                bytemuck::cast_slice(&self.glyph_instances[start..end]),
            );
        }
    }

    fn shape_cluster(&mut self, cell: &Cell, wide: bool) -> Result<Vec<ClusterGlyph>, String> {
        let size = self.font_px;
        let ch = cell.text.chars().next().unwrap_or('\0');
        let mut features = FontFeatures::new();
        if !self.ligatures {
            features.disable(FeatureTag::STANDARD_LIGATURES);
            features.disable(FeatureTag::CONTEXTUAL_LIGATURES);
        }
        let mut attrs = Attrs::new()
            .family(terminal_family(&self.resolved_family))
            .font_features(features);
        if cell.flags & BOLD != 0 {
            attrs = attrs.weight(Weight::BOLD);
        }
        if cell.flags & ITALIC != 0 || self.font_style_italic {
            attrs = attrs.style(Style::Italic);
        }
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(size, self.cell_px.1));
        buffer.set_size(
            Some(self.cell_px.0 * if wide { 2.0 } else { 1.0 }),
            Some(self.cell_px.1),
        );
        buffer.set_wrap(Wrap::None);
        buffer.set_text(&cell.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);
        let mut shaped = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let physical = glyph.physical((0.0, run.line_y), 1.0);
                shaped.push(ClusterGlyph {
                    cache_key: physical.cache_key,
                    x: physical.x,
                    y: physical.y,
                    ch,
                });
                if shaped.len() > Self::GLYPHS_PER_CELL {
                    return Err(format!(
                        "cluster requires more than {} glyph layers",
                        Self::GLYPHS_PER_CELL
                    ));
                }
            }
        }
        Ok(shaped)
    }

    pub(crate) fn render(
        &mut self,
        view: &wgpu::TextureView,
        _size: (u32, u32),
        screen: &Screen,
        blink_visible: bool,
    ) -> Result<wgpu::SubmissionIndex, String> {
        self.render_animated(
            view,
            None,
            screen,
            blink_visible,
            FrameAnimation {
                cursor_transform: [0.0, 0.0, 1.0, 1.0, 1.0],
                pane_progress: 1.0,
                popover_progress: 1.0,
                popover_opening: true,
                swap_fade: false,
                popover_origin: [0.0; 2],
                popover_raw: 1.0,
                popover_drop: false,
                clock: 0.0,
            },
        )
    }

    fn render_animated(
        &mut self,
        view: &wgpu::TextureView,
        present: Option<(
            &wgpu::util::TextureBlitter,
            &wgpu::TextureView,
            &wgpu::TextureView,
        )>,
        screen: &Screen,
        blink_visible: bool,
        animation: FrameAnimation,
    ) -> Result<wgpu::SubmissionIndex, String> {
        self.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&ViewUniform {
                size: [
                    self.viewport.0,
                    self.viewport.1,
                    if animation.swap_fade { 1.0 } else { 0.0 },
                    // The terminal background as packed sRGB bytes (the bits of a float): while a
                    // swap fades, cells of exactly this colour draw nothing, so the card behind
                    // them is not lightened by a second, separately fading rectangle.
                    f32::from_bits(
                        u32::from(screen.background.0) << 16
                            | u32::from(screen.background.1) << 8
                            | u32::from(screen.background.2),
                    ),
                ],
                timeline: [
                    animation.pane_progress.clamp(0.0, 1.0),
                    animation.popover_progress.clamp(0.0, 1.0),
                    if animation.popover_opening { 1.0 } else { 0.0 },
                    animation.clock,
                ],
                popover: [
                    animation.popover_origin[0],
                    animation.popover_origin[1],
                    animation.popover_raw,
                    if animation.popover_drop { 1.0 } else { 0.0 },
                ],
                backdrop: ui_backdrop(screen.background),
            }),
        );
        if !self.ui.prepare(
            &self.device,
            &self.queue,
            &mut self.glyph_atlas,
            &mut self.font_system,
            &mut self.swash_cache,
            true,
        )? {
            self.rebuild_terminal_atlas(screen);
            self.ui.prepare(
                &self.device,
                &self.queue,
                &mut self.glyph_atlas,
                &mut self.font_system,
                &mut self.swash_cache,
                false,
            )?;
        }
        self.images_visible = animation.pane_progress >= 1.0;
        let mut cursor_instance = cursor_instance(screen, self.cell_px, blink_visible);
        let offset = screen
            .cursor
            .filter(|c| c.x < self.cols && c.y < self.rows)
            .map_or([0.0; 2], |c| {
                self.cell_offsets[usize::from(c.y) * usize::from(self.cols) + usize::from(c.x)]
                    .unwrap_or_default()
            });
        let [x, y, sx, sy, _] = animation.cursor_transform;
        position_instance(&mut cursor_instance, offset, [x, y, sx, sy]);
        self.queue
            .write_buffer(&self.cursor, 0, bytemuck::bytes_of(&cursor_instance));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("terminal frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("terminal cell and glyph pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: srgb_to_linear(screen.background.0) as f64,
                            g: srgb_to_linear(screen.background.1) as f64,
                            b: srgb_to_linear(screen.background.2) as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
            self.ui.draw_underlay(&mut pass);
            let cursor_row = screen
                .cursor
                .filter(|_| blink_visible)
                .map(|cursor| usize::from(cursor.y));
            self.draw_cells(&mut pass, 0..usize::from(self.rows), cursor_row);
            self.ui.draw_foreground(&mut pass);
        }
        if let Some((blitter, source, surface)) = present {
            blitter.copy(&self.device, &mut encoder, source, surface);
        }
        Ok(self.queue.submit(Some(encoder.finish())))
    }

    fn draw_cells(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        rows: std::ops::Range<usize>,
        cursor_row: Option<usize>,
    ) {
        if rows.is_empty() || self.cols == 0 {
            return;
        }
        let cols = self.cols as u32;
        let cells = (rows.start as u32 * cols)..(rows.end as u32 * cols);
        let glyphs = Self::GLYPHS_PER_CELL as u32;
        let target = (self.viewport.0 as u32, self.viewport.1 as u32);
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.cells.slice(..));
        pass.draw(0..6, cells.clone());
        if self.images_visible {
            self.images.draw(pass, &self.bind_group, false, target);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
        }
        pass.set_vertex_buffer(0, self.glyphs.slice(..));
        pass.draw(0..6, cells.start * glyphs..cells.end * glyphs);
        if cursor_row.is_some_and(|row| rows.contains(&row)) {
            pass.set_vertex_buffer(0, self.cursor.slice(..));
            pass.draw(0..6, 0..1);
        }
        if self.images_visible {
            self.images.draw(pass, &self.bind_group, true, target);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
        }
    }

    #[cfg(test)]
    pub fn render_rgba(&mut self, size: (u32, u32), screen: &Screen) -> Result<Vec<u8>, String> {
        let frame = self.render_snapshot(size, screen)?;
        frame.readback(&self.device, &self.queue)?.pixels()
    }

    #[cfg(test)]
    pub(crate) fn render_snapshot(
        &mut self,
        size: (u32, u32),
        screen: &Screen,
    ) -> Result<FrameTexture, String> {
        // Refresh the snapshot's cell content while keeping pane pixel origins.
        self.upload_rows_with_atlas_retry(
            screen,
            &(0..usize::from(self.rows)).collect::<Vec<_>>(),
            true,
        );
        let target = FrameTexture::new(self, size, false);
        self.render(&target.view, size, screen, true)?;
        Ok(target)
    }

    /// A snapshot part way through an animation (`animation` carries the progress, the swap
    /// flag and the popover origin).
    pub(crate) fn render_snapshot_animated(
        &mut self,
        size: (u32, u32),
        screen: &Screen,
        animation: FrameAnimation,
    ) -> Result<FrameTexture, String> {
        self.upload_rows_with_atlas_retry(
            screen,
            &(0..usize::from(self.rows)).collect::<Vec<_>>(),
            true,
        );
        let target = FrameTexture::new(self, size, false);
        self.render_animated(&target.view, None, screen, true, animation)?;
        Ok(target)
    }
}

/// A device without a window, for measurements and tests.
async fn open_headless() -> Result<(wgpu::Device, wgpu::Queue, wgpu::AdapterInfo, bool), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .map_err(|e| e.to_string())?;
    let info = adapter.get_info();
    let hardware = !matches!(
        info.device_type,
        wgpu::DeviceType::Cpu | wgpu::DeviceType::Other
    );
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("seyal terminal benchmark GPU"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok((device, queue, info, hardware))
}

pub(crate) async fn create_headless() -> Result<(GpuPainter, wgpu::AdapterInfo, bool), String> {
    #[cfg(not(test))]
    let (device, queue, info, hardware) = open_headless().await?;
    // The tests share one device that is never closed: some versions of the system's Vulkan loader
    // crash when one thread opens a device while another opens or closes its own.
    #[cfg(test)]
    let (device, queue, info, hardware) = {
        type Opened = Result<(wgpu::Device, wgpu::Queue, wgpu::AdapterInfo, bool), String>;
        static SHARED: std::sync::OnceLock<Opened> = std::sync::OnceLock::new();
        SHARED
            .get_or_init(|| pollster::block_on(open_headless()))
            .clone()?
    };
    Ok((
        GpuPainter::new(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb),
        info,
        hardware,
    ))
}

const IDENTITY_TRANSFORM: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
