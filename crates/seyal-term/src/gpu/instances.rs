use super::*;

pub(super) fn position_instance(
    instance: &mut CellInstance,
    offset: [f32; 2],
    transform: [f32; 4],
) {
    instance.rect[0] += offset[0];
    instance.rect[1] += offset[1];
    instance.transform = transform;
}

pub(super) fn make_instance(
    x: usize,
    y: usize,
    cell: (f32, f32),
    c: &Cell,
    default_bg: Rgb,
) -> CellInstance {
    let bg = if c.flags & SELECTED != 0 {
        selection_colors(default_bg).0
    } else {
        c.bg
    };
    let fg = text_fg(c, default_bg);
    CellInstance {
        rect: [x as f32 * cell.0, y as f32 * cell.1, cell.0, cell.1],
        background: rgba(bg, 1.0),
        foreground: rgba(fg, 1.0),
        uv: [0.0; 4],
        flags: c.flags as u32,
        transform: [0.0, 0.0, 1.0, 1.0],
    }
}

/// The colour a cell's text and decorations are drawn in: the selection colour when selected,
/// the faint blend when faint, else the cell's own foreground.
pub(super) fn text_fg(c: &Cell, default_bg: Rgb) -> Rgb {
    if c.flags & SELECTED != 0 {
        selection_colors(default_bg).1
    } else if c.flags & FAINT != 0 {
        faint_fg(c.fg, c.bg)
    } else {
        c.fg
    }
}

/// Foreground of faint text: half strength, blended toward the cell background so it
/// dims on light and dark themes alike and stays opaque.
pub(super) fn faint_fg(fg: Rgb, bg: Rgb) -> Rgb {
    let mix = |f: u8, b: u8| (u16::from(f) + u16::from(b)).div_ceil(2) as u8;
    Rgb(mix(fg.0, bg.0), mix(fg.1, bg.1), mix(fg.2, bg.2))
}

pub(super) fn blank_instance(bg: Rgb) -> CellInstance {
    CellInstance {
        rect: [0.0; 4],
        background: rgba(bg, 1.0),
        foreground: rgba(bg, 1.0),
        uv: [0.0; 4],
        flags: 0,
        transform: [0.0, 0.0, 1.0, 1.0],
    }
}

pub(super) fn glyph_instance(x: f32, y: f32, glyph: AtlasGlyph, fg: Rgb) -> CellInstance {
    CellInstance {
        rect: [x, y, glyph.width as f32, glyph.height as f32],
        background: [0.0; 4],
        foreground: rgba(fg, 1.0),
        uv: glyph.uv,
        flags: (1 << 31)
            | if glyph.color { 1 << 30 } else { 0 }
            // Cell-exact drawings keep their coverage levels as perceptual mixes (see the shader).
            | if glyph.procedural { 1 << 28 } else { 0 },
        transform: [0.0, 0.0, 1.0, 1.0],
    }
}

#[cfg(test)]
pub(super) fn is_wide_continuation(row: &[Cell], x: usize) -> bool {
    x > 0 && row[x].text.is_empty() && row[x - 1].flags & WIDE != 0 && !row[x - 1].text.is_empty()
}

#[cfg(test)]
pub(super) fn clipped_row(row: &[Cell], cols: u16) -> &[Cell] {
    &row[..row.len().min(cols as usize)]
}

pub(super) fn light_background(Rgb(r, g, b): Rgb) -> bool {
    299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) >= 128_000
}

pub(super) fn selection_colors(background: Rgb) -> (Rgb, Rgb) {
    if light_background(background) {
        (Rgb(188, 214, 251), Rgb(25, 48, 86))
    } else {
        (Rgb(58, 73, 118), Rgb(248, 249, 255))
    }
}

pub(super) fn cursor_instance(screen: &Screen, cell: (f32, f32), visible: bool) -> CellInstance {
    let Some(cursor) = screen.cursor.filter(|_| visible) else {
        return CellInstance::zeroed();
    };
    let mut rect = [
        cursor.x as f32 * cell.0,
        cursor.y as f32 * cell.1,
        cell.0,
        cell.1,
    ];
    let light = light_background(screen.background);
    let ink = if light {
        Rgb(36, 86, 159)
    } else {
        Rgb(158, 193, 255)
    };
    let (color, flags) = match screen.cursor_style {
        CursorStyle::Block => (rgba(ink, if light { 0.58 } else { 0.42 }), 0),
        CursorStyle::Bar => {
            rect[2] = (2.0 * cell.0 / 9.0).max(1.0);
            (rgba(ink, 0.95), 0)
        }
        CursorStyle::Underline => {
            rect[1] += cell.1 - 2.0;
            rect[3] = 2.0;
            (rgba(ink, 0.95), 0)
        }
        CursorStyle::Hollow => (rgba(ink, 0.95), 1 << 31),
    };
    CellInstance {
        rect,
        background: color,
        foreground: color,
        uv: [0.0; 4],
        flags: if flags & (1 << 31) != 0 { 1 << 29 } else { 0 },
        transform: [0.0, 0.0, 1.0, 1.0],
    }
}

pub(super) fn rgba(c: Rgb, a: f32) -> [f32; 4] {
    [
        srgb_to_linear(c.0),
        srgb_to_linear(c.1),
        srgb_to_linear(c.2),
        a,
    ]
}

pub(super) fn srgb_to_linear(channel: u8) -> f32 {
    let value = channel as f32 / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub(super) fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
