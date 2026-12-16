//! Procedural glyph rendering for special characters using real cell metrics.
//! Glyphs are rasterized into cell-sized bitmaps with line weights derived from cell size.

/// Characters always drawn procedurally, even when the font has a glyph, so they stay exact.
pub(crate) fn always_procedural(ch: char) -> bool {
    // Block elements: a font's antialiased edges leave seams between cells and its half blocks
    // need not match its full block, so every one is drawn to the exact cell grid.
    ('\u{2580}'..='\u{259F}').contains(&ch)
}

/// Generate a cell-sized bitmap for a character that might not be in the font.
/// Cell width and height are in device pixels.
/// Returns Some(bitmap) if we can draw it procedurally, None to use font.
pub(crate) fn procedural_glyph(ch: char, cell_width: i32, cell_height: i32) -> Option<Vec<u8>> {
    if cell_width <= 0 || cell_height <= 0 {
        return None;
    }

    if let Some(pixels) = block_element(ch, cell_width, cell_height) {
        return Some(pixels);
    }

    match ch {
        // Git branch symbol fallback
        '\u{E0A0}' => Some(draw_branch_glyph(cell_width, cell_height)),
        // Powerline arrow right
        '\u{E0B0}' => Some(draw_powerline_arrow_right(cell_width, cell_height)),
        // Powerline arrow left
        '\u{E0B1}' => Some(draw_powerline_arrow_left(cell_width, cell_height)),
        // Box drawing - light horizontal
        '\u{2500}' => Some(draw_box_light_horizontal(cell_width, cell_height)),
        // Box drawing - light vertical
        '\u{2502}' => Some(draw_box_light_vertical(cell_width, cell_height)),
        // Box drawing - light corner top-left
        '\u{250C}' => Some(draw_box_light_tl(cell_width, cell_height)),
        // Box drawing - light corner top-right
        '\u{2510}' => Some(draw_box_light_tr(cell_width, cell_height)),
        // Box drawing - light corner bottom-left
        '\u{2514}' => Some(draw_box_light_bl(cell_width, cell_height)),
        // Box drawing - light corner bottom-right
        '\u{2518}' => Some(draw_box_light_br(cell_width, cell_height)),
        // Box drawing - light cross
        '\u{253C}' => Some(draw_box_light_cross(cell_width, cell_height)),
        // Box drawing - heavy horizontal
        '\u{2501}' => Some(draw_box_heavy_horizontal(cell_width, cell_height)),
        // Box drawing - heavy vertical
        '\u{2503}' => Some(draw_box_heavy_vertical(cell_width, cell_height)),
        // Box drawing - light horizontal / heavy vertical
        '\u{251C}' => Some(draw_box_light_h_heavy_v(cell_width, cell_height)),
        // Box drawing - heavy horizontal / light vertical
        '\u{2524}' => Some(draw_box_heavy_h_light_v(cell_width, cell_height)),
        // Box drawing - light top / heavy bottom
        '\u{2534}' => Some(draw_box_light_top_heavy_bottom(cell_width, cell_height)),
        // Box drawing - heavy top / light bottom
        '\u{252C}' => Some(draw_box_heavy_top_light_bottom(cell_width, cell_height)),
        // Powerline arrow right (heavy variant)
        '\u{E0B2}' => Some(draw_powerline_arrow_right_heavy(cell_width, cell_height)),
        // Powerline arrow left (heavy variant)
        '\u{E0B3}' => Some(draw_powerline_arrow_left_heavy(cell_width, cell_height)),
        _ => None,
    }
}

/// Light stroke thickness in device pixels: 5% of the cell height, at least one pixel.
fn line_weight(cell_h: i32) -> i32 {
    std::cmp::max(1, (cell_h as f32 * 0.05).round() as i32)
}

fn draw_filled_circle(pixels: &mut [u8], w: i32, h: i32, cx: i32, cy: i32, radius: i32) {
    for y in -radius..=radius {
        for x in -radius..=radius {
            if x * x + y * y <= radius * radius {
                let py = cy + y;
                let px = cx + x;
                if py >= 0 && py < h && px >= 0 && px < w {
                    pixels[(py as usize) * (w as usize) + (px as usize)] = 255;
                }
            }
        }
    }
}

fn draw_branch_glyph(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);

    // Draw a simple Y-shaped branch symbol
    let mid_x = w / 2;
    let left_x = w / 3;
    let right_x = w * 2 / 3;
    let top_y = h / 4;
    let mid_y = h / 2;
    let bottom_y = h * 3 / 4;

    // Upper left branch from top-left to center
    for step in 0..=(mid_y - top_y) {
        let y = top_y + step;
        let progress = if mid_y > top_y {
            step as f32 / (mid_y - top_y) as f32
        } else {
            0.0
        };
        let x = (left_x as f32 + (mid_x - left_x) as f32 * progress) as i32;
        for dy in -weight / 2..=(weight - weight / 2 - 1) {
            for dx in -weight / 2..=(weight - weight / 2 - 1) {
                let py = y + dy;
                let px = x + dx;
                if py >= 0 && py < h && px >= 0 && px < w {
                    pixels[(py as usize) * (w as usize) + (px as usize)] = 255;
                }
            }
        }
    }

    // Upper right branch from top-right to center
    for step in 0..=(mid_y - top_y) {
        let y = top_y + step;
        let progress = if mid_y > top_y {
            step as f32 / (mid_y - top_y) as f32
        } else {
            0.0
        };
        let x = (right_x as f32 - (right_x - mid_x) as f32 * progress) as i32;
        for dy in -weight / 2..=(weight - weight / 2 - 1) {
            for dx in -weight / 2..=(weight - weight / 2 - 1) {
                let py = y + dy;
                let px = x + dx;
                if py >= 0 && py < h && px >= 0 && px < w {
                    pixels[(py as usize) * (w as usize) + (px as usize)] = 255;
                }
            }
        }
    }

    // Lower branch from center to bottom
    for step in 0..=(bottom_y - mid_y) {
        let y = mid_y + step;
        let x = mid_x;
        for dy in -weight / 2..=(weight - weight / 2 - 1) {
            for dx in -weight / 2..=(weight - weight / 2 - 1) {
                let py = y + dy;
                let px = x + dx;
                if py >= 0 && py < h && px >= 0 && px < w {
                    pixels[(py as usize) * (w as usize) + (px as usize)] = 255;
                }
            }
        }
    }

    // Center dot
    let dot_radius = (weight * 2).max(2);
    draw_filled_circle(&mut pixels, w, h, mid_x, mid_y, dot_radius);

    pixels
}

fn draw_powerline_arrow_right(w: i32, h: i32) -> Vec<u8> {
    // Solid right-pointing triangle filling the cell height
    let mut pixels = vec![0; (w * h) as usize];
    let mid_y = h / 2;

    for y in 0..h {
        let distance_from_mid = (y - mid_y).abs();
        // Triangle: wider at center, narrow at edges
        let fill_width = ((w * (h - distance_from_mid)) / h).max(1);
        for x in 0..fill_width.min(w) {
            pixels[(y as usize) * (w as usize) + (x as usize)] = 255;
        }
    }
    pixels
}

fn draw_powerline_arrow_left(w: i32, h: i32) -> Vec<u8> {
    // Solid left-pointing triangle filling the cell height
    let mut pixels = vec![0; (w * h) as usize];
    let mid_y = h / 2;

    for y in 0..h {
        let distance_from_mid = (y - mid_y).abs();
        // Triangle: starts from right, narrowing leftward
        let fill_width = ((w * (h - distance_from_mid)) / h).max(1);
        let start_x = (w - fill_width).max(0);
        for x in start_x..w {
            if x >= 0 && x < w {
                pixels[(y as usize) * (w as usize) + (x as usize)] = 255;
            }
        }
    }
    pixels
}

fn draw_powerline_arrow_right_heavy(w: i32, h: i32) -> Vec<u8> {
    // Same as light for now
    draw_powerline_arrow_right(w, h)
}

fn draw_powerline_arrow_left_heavy(w: i32, h: i32) -> Vec<u8> {
    // Same as light for now
    draw_powerline_arrow_left(w, h)
}

fn draw_box_light_horizontal(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let y = h / 2;
    for x in 0..w {
        for dy in -weight / 2..=(weight - weight / 2 - 1) {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (x as usize)] = 255;
            }
        }
    }
    pixels
}

fn draw_box_light_vertical(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let x = w / 2;
    for y in 0..h {
        for dx in -weight / 2..=(weight - weight / 2 - 1) {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(y as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }
    pixels
}

fn draw_box_light_tl(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let weight_half = weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Vertical line from y to h, centered at x
    for yy in y..h {
        for dx in -weight_half..weight - weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from x to w, centered at y
    for xx in x..w {
        for dy in -weight_half..weight - weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_light_tr(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let weight_half = weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Vertical line from y to h
    for yy in y..h {
        for dx in -weight_half..weight - weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from 0 to x
    for xx in 0..=x {
        for dy in -weight_half..weight - weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_light_bl(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let weight_half = weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Vertical line from 0 to y
    for yy in 0..=y {
        for dx in -weight_half..weight - weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from x to w
    for xx in x..w {
        for dy in -weight_half..weight - weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_light_br(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let weight_half = weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Vertical line from 0 to y
    for yy in 0..=y {
        for dx in -weight_half..weight - weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from 0 to x
    for xx in 0..=x {
        for dy in -weight_half..weight - weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_light_cross(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h);
    let weight_half = weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Horizontal line
    for xx in 0..w {
        for dy in -weight_half..weight - weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    // Vertical line
    for yy in 0..h {
        for dx in -weight_half..weight - weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_heavy_horizontal(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h) * 2;
    let weight_half = weight / 2;
    let y = h / 2;
    for x in 0..w {
        for dy in -weight_half..weight - weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (x as usize)] = 255;
            }
        }
    }
    pixels
}

fn draw_box_heavy_vertical(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let weight = line_weight(h) * 2;
    let weight_half = weight / 2;
    let x = w / 2;
    for y in 0..h {
        for dx in -weight_half..weight - weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(y as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }
    pixels
}

fn draw_box_light_h_heavy_v(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let light_weight = line_weight(h);
    let heavy_weight = light_weight * 2;
    let light_half = light_weight / 2;
    let heavy_half = heavy_weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Heavy vertical line
    for yy in 0..h {
        for dx in -heavy_half..heavy_weight - heavy_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Light horizontal line
    for xx in 0..w {
        for dy in -light_half..light_weight - light_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_heavy_h_light_v(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let light_weight = line_weight(h);
    let heavy_weight = light_weight * 2;
    let light_half = light_weight / 2;
    let heavy_half = heavy_weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Heavy horizontal line
    for xx in 0..w {
        for dy in -heavy_half..heavy_weight - heavy_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    // Light vertical line
    for yy in 0..h {
        for dx in -light_half..light_weight - light_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_light_top_heavy_bottom(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let light_weight = line_weight(h);
    let heavy_weight = light_weight * 2;
    let light_half = light_weight / 2;
    let heavy_half = heavy_weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Light vertical at top
    for yy in 0..y {
        for dx in -light_half..light_weight - light_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Heavy vertical at bottom
    for yy in y..h {
        for dx in -heavy_half..heavy_weight - heavy_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Heavy horizontal
    for xx in 0..w {
        for dy in -heavy_half..heavy_weight - heavy_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_box_heavy_top_light_bottom(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let light_weight = line_weight(h);
    let heavy_weight = light_weight * 2;
    let light_half = light_weight / 2;
    let heavy_half = heavy_weight / 2;
    let x = w / 2;
    let y = h / 2;

    // Heavy vertical at top
    for yy in 0..y {
        for dx in -heavy_half..heavy_weight - heavy_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Light vertical at bottom
    for yy in y..h {
        for dx in -light_half..light_weight - light_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Heavy horizontal
    for xx in 0..w {
        for dy in -heavy_half..heavy_weight - heavy_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

/// U+2580..=U+259F on the exact cell grid. Shades are one flat level (adjacent cells meet with no
/// dot pattern or seams); the shader mixes procedural coverage perceptually, so 64/128/192 read as
/// 1/4, 1/2 and 3/4 mixes on light and dark backgrounds. Everything else is filled rectangles
/// whose edges sit on whole pixels, measured in eighths of the cell.
fn block_element(ch: char, w: i32, h: i32) -> Option<Vec<u8>> {
    let cp = ch as u32;
    if !(0x2580..=0x259F).contains(&cp) {
        return None;
    }
    let mut pixels = vec![0u8; (w * h) as usize];
    let mut fill = |x0: i32, y0: i32, x1: i32, y1: i32| {
        let edge = |n: i32, size: i32| (n * size + 4) / 8;
        // At least one pixel, kept inside the cell even when the edge lands on its far side.
        let spans = |a: i32, b: i32, size: i32| {
            let (lo, hi) = (edge(a, size), edge(b, size).min(size));
            let hi = hi.max(lo + 1).min(size);
            (hi - 1).min(lo)..hi
        };
        let (xs, ys) = (spans(x0, x1, w), spans(y0, y1, h));
        let (px0, px1, py0, py1) = (xs.start, xs.end, ys.start, ys.end);
        for y in py0..py1 {
            for x in px0..px1 {
                pixels[(y * w + x) as usize] = 255;
            }
        }
    };
    let n = cp as i32;
    match cp {
        0x2580 => fill(0, 0, 8, 4),
        0x2581..=0x2587 => fill(0, 8 - (n - 0x2580), 8, 8),
        0x2588 => fill(0, 0, 8, 8),
        0x2589..=0x258F => fill(0, 0, 0x2590 - n, 8),
        0x2590 => fill(4, 0, 8, 8),
        0x2591 => pixels.fill(64),
        0x2592 => pixels.fill(128),
        0x2593 => pixels.fill(192),
        0x2594 => fill(0, 0, 8, 1),
        0x2595 => fill(7, 0, 8, 8),
        // Quadrants U+2596..=U+259F; bit 0 upper left, 1 upper right, 2 lower left, 3 lower right.
        _ => {
            const QUADRANTS: [u8; 10] = [
                0b0100, 0b1000, 0b0001, 0b1101, 0b1001, 0b0111, 0b1011, 0b0010, 0b0110, 0b1110,
            ];
            let mask = QUADRANTS[(cp - 0x2596) as usize];
            for (bit, (x, y)) in [(0, 0), (4, 0), (0, 4), (4, 4)].into_iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    fill(x, y, x + 4, y + 4);
                }
            }
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shades_are_uniform_and_ordered() {
        let level = |ch| {
            let px = procedural_glyph(ch, 19, 38).unwrap();
            assert_eq!(px.len(), 19 * 38);
            assert!(
                px.iter().all(|p| *p == px[0]),
                "{ch:?} must be one flat level"
            );
            px[0]
        };
        let (light, medium, dark) = (level('\u{2591}'), level('\u{2592}'), level('\u{2593}'));
        assert!(0 < light && light < medium && medium < dark && dark < 255);
        assert_eq!(
            (light, medium, dark),
            (64, 128, 192),
            "1/4, 1/2 and 3/4 of full coverage"
        );
    }

    fn filled(ch: char, w: i32, h: i32) -> Vec<bool> {
        procedural_glyph(ch, w, h)
            .unwrap()
            .into_iter()
            .map(|p| p == 255)
            .collect()
    }

    #[test]
    fn every_block_element_is_drawn_and_nothing_else_is_forced() {
        for cp in 0x2580..=0x259F {
            let ch = char::from_u32(cp).unwrap();
            assert!(always_procedural(ch), "{ch:?}");
            assert_eq!(
                procedural_glyph(ch, 19, 38).unwrap().len(),
                19 * 38,
                "{ch:?}"
            );
        }
        assert!(
            !['\u{257F}', '\u{25A0}', '\u{2500}', 'h', '\u{1F600}']
                .into_iter()
                .any(always_procedural)
        );
    }

    #[test]
    fn partial_blocks_sit_on_whole_pixel_edges_of_the_cell() {
        let (w, h) = (19, 38);
        let at = |px: &[bool], x: i32, y: i32| px[(y * w + x) as usize];
        // Full block covers the cell; the lower half and the right half cover exactly half.
        assert!(filled('\u{2588}', w, h).iter().all(|p| *p));
        let lower = filled('\u{2584}', w, h);
        assert!(!at(&lower, 3, h / 2 - 1) && at(&lower, 3, h / 2) && at(&lower, 3, h - 1));
        let right = filled('\u{2590}', w, h);
        assert!(!at(&right, 9, 5) && at(&right, 10, 5) && at(&right, w - 1, 5));
        // The left eighth is narrow (not a half) and the upper eighth is short.
        let left = filled('\u{258F}', w, h);
        assert!(at(&left, 0, 0) && at(&left, 1, 0) && !at(&left, 4, 0));
        let upper = filled('\u{2594}', w, h);
        assert!(at(&upper, 0, 0) && at(&upper, 0, 4) && !at(&upper, 0, 6));
    }

    #[test]
    fn thin_edges_stay_inside_tiny_cells() {
        // The lower eighth and right eighth would round onto the cell's far edge; keep exactly the
        // last row or column, and the upper eighth of a 2-row cell is its first row.
        let rows = |px: &[bool], w: usize| {
            px.chunks(w)
                .map(|r| r.iter().any(|p| *p))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&filled('\u{2581}', 8, 4), 8),
            [false, false, false, true]
        );
        assert_eq!(rows(&filled('\u{2594}', 8, 2), 8), [true, false]);
        let right = filled('\u{2595}', 4, 8);
        let cols = (0..4)
            .map(|x| (0..8).any(|y| right[y * 4 + x]))
            .collect::<Vec<_>>();
        assert_eq!(cols, [false, false, false, true]);
    }

    #[test]
    fn quadrants_combine_to_the_expected_cells() {
        let (w, h) = (8, 8);
        let px = |ch| filled(ch, w, h);
        let (ul, ur, ll, lr) = (
            px('\u{2598}'),
            px('\u{259D}'),
            px('\u{2596}'),
            px('\u{2597}'),
        );
        let union = |parts: &[&Vec<bool>]| -> Vec<bool> {
            (0..(w * h) as usize)
                .map(|i| parts.iter().any(|p| p[i]))
                .collect()
        };
        // Each single quadrant sits in its own corner of the cell.
        let at = |p: &Vec<bool>, x: i32, y: i32| p[(y * w + x) as usize];
        assert!(at(&ul, 0, 0) && !at(&ul, 7, 7) && !at(&ul, 7, 0) && !at(&ul, 0, 7));
        assert!(at(&ur, 7, 0) && !at(&ur, 0, 7) && !at(&ur, 0, 0));
        assert!(at(&ll, 0, 7) && !at(&ll, 7, 0) && !at(&ll, 7, 7));
        assert!(at(&lr, 7, 7) && !at(&lr, 0, 0) && !at(&lr, 0, 7));
        assert_eq!(px('\u{2599}'), union(&[&ul, &ll, &lr]));
        assert_eq!(px('\u{259A}'), union(&[&ul, &lr]));
        assert_eq!(px('\u{259B}'), union(&[&ul, &ur, &ll]));
        assert_eq!(px('\u{259C}'), union(&[&ul, &ur, &lr]));
        assert_eq!(px('\u{259E}'), union(&[&ur, &ll]));
        assert_eq!(px('\u{259F}'), union(&[&ur, &ll, &lr]));
    }
}
