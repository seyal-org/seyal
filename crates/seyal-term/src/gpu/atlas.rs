use super::*;

#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) struct ClusterKey {
    pub(super) text: String,
    pub(super) style: u8,
    pub(super) wide: bool,
    pub(super) size_bits: u32,
}

#[derive(Clone, Copy)]
pub(super) struct ClusterGlyph {
    pub(super) cache_key: CacheKey,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) ch: char,
}

#[derive(Clone, Copy)]
pub(super) struct AtlasGlyph {
    pub(super) uv: [f32; 4],
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) color: bool,
    /// Drawn by us, cell-aligned (the font has no such glyph); placement ignores font bearings.
    pub(super) procedural: bool,
}

/// The cell a glyph is drawn into. `exact` means the terminal grid: renderer-drawn block elements
/// fill the cell. Text the UI lays out on a baseline passes `false` and keeps the font's glyphs.
#[derive(Clone, Copy)]
pub(super) struct CellFit {
    pub(super) size: (i32, i32),
    pub(super) exact: bool,
}

#[derive(Debug)]
pub(super) enum AtlasError {
    Full,
    Missing(CacheKey),
    MissingProcessMark(char),
}

impl std::fmt::Display for AtlasError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full => f.write_str("glyph atlas is full"),
            Self::Missing(key) => write!(f, "failed to rasterize {key:?}"),
            Self::MissingProcessMark(mark) => {
                write!(f, "failed to rasterize process mark {mark:?}")
            }
        }
    }
}

pub(super) struct Shelf {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) height: u32,
}

pub(super) struct GlyphAtlas {
    pub(super) coverage: wgpu::Texture,
    pub(super) color: wgpu::Texture,
    pub(super) coverage_view: wgpu::TextureView,
    pub(super) color_view: wgpu::TextureView,
    pub(super) sampler: wgpu::Sampler,
    pub(super) entries: HashMap<CacheKey, AtlasGlyph>,
    /// Renderer-drawn block glyphs by character and cell size, so a cell-size change (line height,
    /// font size) draws new ones instead of reusing a bitmap of the old size.
    pub(super) exact: HashMap<(char, i32, i32), AtlasGlyph>,
    process_marks: HashMap<(char, u32), AtlasGlyph>,
    pub(super) coverage_shelf: Shelf,
    pub(super) color_shelf: Shelf,
    pub(super) bitmap_scale: ScaleContext,
    pub(super) generation: u64,
}

pub(super) fn rasterize_bitmap_fallback(
    scale: &mut ScaleContext,
    font_system: &mut FontSystem,
    key: CacheKey,
) -> Option<SwashImage> {
    let font = font_system.get_font(key.font_id, key.font_weight)?;
    let mut scaler = scale
        .builder(font.as_swash())
        .size(f32::from_bits(key.font_size_bits))
        .hint(
            !key.flags
                .contains(cosmic_text::CacheKeyFlags::DISABLE_HINTING),
        )
        .build();
    Render::new(&[Source::Bitmap(StrikeWith::BestFit)])
        .format(Format::Alpha)
        .offset(Vector::new(key.x_bin.as_float(), key.y_bin.as_float()))
        .render(&mut scaler, key.glyph_id)
}

pub(super) fn remove_bitmap_only_faces(db: &mut fontdb::Database) {
    let ids = db
        .faces()
        .filter(|face| {
            face.post_script_name
                .to_ascii_lowercase()
                .contains("bitmap")
        })
        .map(|face| face.id)
        .collect::<Vec<_>>();
    for id in ids {
        db.remove_face(id);
    }
}

impl GlyphAtlas {
    pub(super) const SIZE: u32 = 2048;

    fn upload_procedural_glyph(
        &mut self,
        queue: &wgpu::Queue,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<AtlasGlyph, AtlasError> {
        let (x, y) =
            Self::allocate(&mut self.coverage_shelf, width, height).ok_or(AtlasError::Full)?;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.coverage,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let size = Self::SIZE as f32;
        let glyph = AtlasGlyph {
            procedural: true,
            uv: [
                (x as f32 + 0.5) / size,
                (y as f32 + 0.5) / size,
                (x as f32 + width as f32 - 0.5) / size,
                (y as f32 + height as f32 - 0.5) / size,
            ],
            left: 0,
            top: 0,
            width,
            height,
            color: false,
        };
        Ok(glyph)
    }

    pub(super) fn new(device: &wgpu::Device) -> Self {
        let make_texture = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: Self::SIZE,
                    height: Self::SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let coverage = make_texture("glyph coverage atlas", wgpu::TextureFormat::R8Unorm);
        let color = make_texture("color glyph atlas", wgpu::TextureFormat::Rgba8Unorm);
        let coverage_view = coverage.create_view(&Default::default());
        let color_view = color.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glyph atlas sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shelf = || Shelf {
            x: 1,
            y: 1,
            height: 0,
        };
        Self {
            coverage,
            color,
            coverage_view,
            color_view,
            sampler,
            entries: HashMap::new(),
            exact: HashMap::new(),
            process_marks: HashMap::new(),
            coverage_shelf: shelf(),
            color_shelf: shelf(),
            bitmap_scale: ScaleContext::new(),
            generation: 0,
        }
    }

    pub(super) fn allocate(shelf: &mut Shelf, width: u32, height: u32) -> Option<(u32, u32)> {
        if width + 2 >= Self::SIZE || height + 2 >= Self::SIZE {
            return None;
        }
        if shelf.x + width + 1 >= Self::SIZE {
            shelf.x = 1;
            shelf.y += shelf.height + 1;
            shelf.height = 0;
        }
        if shelf.y + height + 1 >= Self::SIZE {
            return None;
        }
        let result = (shelf.x, shelf.y);
        shelf.x += width + 1;
        shelf.height = shelf.height.max(height);
        Some(result)
    }

    pub(super) fn clear(&mut self, queue: &wgpu::Queue) {
        self.entries.clear();
        self.exact.clear();
        self.process_marks.clear();
        self.generation += 1;
        self.coverage_shelf = Shelf {
            x: 1,
            y: 1,
            height: 0,
        };
        self.color_shelf = Shelf {
            x: 1,
            y: 1,
            height: 0,
        };
        let zero_coverage = vec![0; (Self::SIZE * Self::SIZE) as usize];
        let zero_color = vec![0; (Self::SIZE * Self::SIZE * 4) as usize];
        for (texture, bytes_per_pixel, data) in [
            (&self.coverage, 1, zero_coverage.as_slice()),
            (&self.color, 4, zero_color.as_slice()),
        ] {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(Self::SIZE * bytes_per_pixel),
                    rows_per_image: Some(Self::SIZE),
                },
                wgpu::Extent3d {
                    width: Self::SIZE,
                    height: Self::SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// Load the bundled outlines directly into the UI atlas without adding a fallback font.
    pub(super) fn process_mark(
        &mut self,
        queue: &wgpu::Queue,
        mark: char,
        size: u32,
    ) -> Result<AtlasGlyph, AtlasError> {
        if let Some(glyph) = self.process_marks.get(&(mark, size)) {
            return Ok(*glyph);
        }
        const FONT: &[u8] = include_bytes!("../../assets/process-marks/process-marks.ttf");
        let missing = || AtlasError::MissingProcessMark(mark);
        let font = swash::FontRef::from_index(FONT, 0).ok_or_else(missing)?;
        let id = font.charmap().map(mark);
        if id == 0 {
            return Err(missing());
        }
        let mut scaler = self.bitmap_scale.builder(font).size(size as f32).build();
        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, id)
            .ok_or_else(missing)?;
        let glyph = self.upload_procedural_glyph(
            queue,
            &image.data,
            image.placement.width,
            image.placement.height,
        )?;
        self.process_marks.insert((mark, size), glyph);
        Ok(glyph)
    }

    pub(super) fn rasterize(
        &mut self,
        queue: &wgpu::Queue,
        font_system: &mut FontSystem,
        swash_cache: &mut SwashCache,
        key: CacheKey,
        ch: char,
        cell: CellFit,
    ) -> Result<AtlasGlyph, AtlasError> {
        let CellFit {
            size: (cell_width, cell_height),
            exact: exact_cells,
        } = cell;
        // The terminal grid draws block elements itself, on exact cell edges. Text laid out by the
        // UI places glyphs on a baseline, so it keeps the font's glyph (or the fallback below).
        if exact_cells && super::procedural_glyphs::always_procedural(ch) {
            let size_key = (ch, cell_width, cell_height);
            if let Some(glyph) = self.exact.get(&size_key) {
                return Ok(*glyph);
            }
            if let Some(pixels) =
                super::procedural_glyphs::procedural_glyph(ch, cell_width, cell_height)
            {
                let glyph = self.upload_procedural_glyph(
                    queue,
                    &pixels,
                    cell_width as u32,
                    cell_height as u32,
                )?;
                self.exact.insert(size_key, glyph);
                return Ok(glyph);
            }
        }
        if let Some(glyph) = self.entries.get(&key) {
            return Ok(*glyph);
        }
        // Our own cell-sized drawing is the fallback for box/block/braille/powerline characters
        // when the chosen font (or its fallbacks) has no glyph for them; a font that has them
        // (any Nerd Font, JetBrains Mono, Menlo for box drawing) draws its own, as users expect.
        let font_has_glyph = font_system
            .get_font(key.font_id, key.font_weight)
            .is_some_and(|f| f.as_swash().charmap().map(ch) != 0);
        if !font_has_glyph
            && let Some(proc_pixels) =
                super::procedural_glyphs::procedural_glyph(ch, cell_width, cell_height)
        {
            let glyph = self.upload_procedural_glyph(
                queue,
                &proc_pixels,
                cell_width as u32,
                cell_height as u32,
            )?;
            self.entries.insert(key, glyph);
            return Ok(glyph);
        }
        let cached = swash_cache.get_image(font_system, key).clone();
        let fallback;
        let image = if let Some(image) = cached.as_ref() {
            image
        } else {
            fallback = rasterize_bitmap_fallback(&mut self.bitmap_scale, font_system, key)
                .ok_or(AtlasError::Missing(key))?;
            &fallback
        };
        let width = image.placement.width;
        let height = image.placement.height;
        if width == 0 || height == 0 {
            let empty = AtlasGlyph {
                procedural: false,
                uv: [0.0; 4],
                left: 0,
                top: 0,
                width: 0,
                height: 0,
                color: false,
            };
            self.entries.insert(key, empty);
            return Ok(empty);
        }
        let (is_color, pixels, bytes_per_pixel) = match image.content {
            SwashContent::Mask => (false, image.data.clone(), 1),
            SwashContent::Color => (true, image.data.clone(), 4),
            SwashContent::SubpixelMask => {
                let coverage = image
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|rgba| {
                        ((u16::from(rgba[0]) + u16::from(rgba[1]) + u16::from(rgba[2])) / 3) as u8
                    })
                    .collect();
                (false, coverage, 1)
            }
        };
        let shelf = if is_color {
            &mut self.color_shelf
        } else {
            &mut self.coverage_shelf
        };
        if width + 2 >= Self::SIZE || height + 2 >= Self::SIZE {
            return Err(AtlasError::Missing(key));
        }
        let (x, y) = Self::allocate(shelf, width, height).ok_or(AtlasError::Full)?;
        let texture = if is_color {
            &self.color
        } else {
            &self.coverage
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * bytes_per_pixel),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let size = Self::SIZE as f32;
        let glyph = AtlasGlyph {
            procedural: false,
            uv: [
                (x as f32 + 0.5) / size,
                (y as f32 + 0.5) / size,
                (x as f32 + width as f32 - 0.5) / size,
                (y as f32 + height as f32 - 0.5) / size,
            ],
            left: image.placement.left,
            top: image.placement.top,
            width,
            height,
            color: is_color,
        };
        self.entries.insert(key, glyph);
        Ok(glyph)
    }
}
