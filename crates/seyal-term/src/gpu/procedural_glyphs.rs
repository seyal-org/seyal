//! Procedural glyph rendering for special characters using real cell metrics.
//! Glyphs are rasterized into cell-sized bitmaps with line weights derived from cell size.

/// Characters always drawn procedurally, even when the font has a glyph, so they stay uniform.
pub(crate) fn always_procedural(ch: char) -> bool {
    // The full block and the shades: a font's own antialiased edges leave seams between cells.
    matches!(ch, '\u{2588}' | '\u{2591}'..='\u{2593}')
}

/// Generate a cell-sized bitmap for a character that might not be in the font.
/// Cell width and height are in device pixels.
/// Returns Some(bitmap) if we can draw it procedurally, None to use font.
pub(crate) fn procedural_glyph(ch: char, cell_width: i32, cell_height: i32) -> Option<Vec<u8>> {
    if cell_width <= 0 || cell_height <= 0 {
        return None;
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
        // Block elements - full block
        '\u{2588}' => Some(draw_full_block(cell_width, cell_height)),
        // Block elements - 3/4 block
        '\u{2593}' => Some(draw_dark_shade(cell_width, cell_height)),
        // Block elements - 1/2 block
        '\u{2592}' => Some(draw_medium_shade(cell_width, cell_height)),
        // Block elements - 1/4 block
        '\u{2591}' => Some(draw_light_shade(cell_width, cell_height)),
        // Block elements - upper 1/8
        '\u{2594}' => Some(draw_block_upper_1_8(cell_width, cell_height)),
        // Block elements - lower 1/8
        '\u{2581}' => Some(draw_block_lower_1_8(cell_width, cell_height)),
        // Block elements - left 1/2
        '\u{2590}' => Some(draw_block_right_1_2(cell_width, cell_height)),
        // Block elements - right 1/2
        '\u{258F}' => Some(draw_block_left_1_2(cell_width, cell_height)),
        // Powerline arrow right (heavy variant)
        '\u{E0B2}' => Some(draw_powerline_arrow_right_heavy(cell_width, cell_height)),
        // Powerline arrow left (heavy variant)
        '\u{E0B3}' => Some(draw_powerline_arrow_left_heavy(cell_width, cell_height)),
        _ => None,
    }
}

fn line_weight(cell_h: i32) -> i32 {
    std::cmp::max(1, cell_h / 14)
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
        for dx in -weight_half..weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from x to w, centered at y
    for xx in x..w {
        for dy in -weight_half..weight_half {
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
        for dx in -weight_half..weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from 0 to x
    for xx in 0..=x {
        for dy in -weight_half..weight_half {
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
        for dx in -weight_half..weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from x to w
    for xx in x..w {
        for dy in -weight_half..weight_half {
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
        for dx in -weight_half..weight_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Horizontal line from 0 to x
    for xx in 0..=x {
        for dy in -weight_half..weight_half {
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
        for dy in -weight_half..weight_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    // Vertical line
    for yy in 0..h {
        for dx in -weight_half..weight_half {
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
        for dy in -weight_half..weight_half {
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
        for dx in -weight_half..weight_half {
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
        for dx in -heavy_half..heavy_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Light horizontal line
    for xx in 0..w {
        for dy in -light_half..light_half {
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
        for dy in -heavy_half..heavy_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    // Light vertical line
    for yy in 0..h {
        for dx in -light_half..light_half {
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
        for dx in -light_half..light_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Heavy vertical at bottom
    for yy in y..h {
        for dx in -heavy_half..heavy_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Heavy horizontal
    for xx in 0..w {
        for dy in -heavy_half..heavy_half {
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
        for dx in -heavy_half..heavy_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Light vertical at bottom
    for yy in y..h {
        for dx in -light_half..light_half {
            let px = x + dx;
            if px >= 0 && px < w {
                pixels[(yy as usize) * (w as usize) + (px as usize)] = 255;
            }
        }
    }

    // Heavy horizontal
    for xx in 0..w {
        for dy in -heavy_half..heavy_half {
            let py = y + dy;
            if py >= 0 && py < h {
                pixels[(py as usize) * (w as usize) + (xx as usize)] = 255;
            }
        }
    }

    pixels
}

fn draw_full_block(w: i32, h: i32) -> Vec<u8> {
    vec![255; (w * h) as usize]
}

fn draw_dark_shade(w: i32, h: i32) -> Vec<u8> {
    // Uniform fill: adjacent cells meet with no dot pattern or seams. The shader mixes procedural
    // coverage perceptually, so this level reads as a 3/4 mix on light and dark backgrounds.
    vec![192; (w * h) as usize]
}

fn draw_medium_shade(w: i32, h: i32) -> Vec<u8> {
    // Uniform fill at a 1/2 perceptual mix.
    vec![128; (w * h) as usize]
}

fn draw_light_shade(w: i32, h: i32) -> Vec<u8> {
    // Uniform fill at a 1/4 perceptual mix.
    vec![64; (w * h) as usize]
}

fn draw_block_upper_1_8(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let fill_h = h / 8;
    for y in 0..fill_h {
        for x in 0..w {
            pixels[(y as usize) * (w as usize) + (x as usize)] = 255;
        }
    }
    pixels
}

fn draw_block_lower_1_8(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let start_y = h * 7 / 8;
    for y in start_y..h {
        for x in 0..w {
            pixels[(y as usize) * (w as usize) + (x as usize)] = 255;
        }
    }
    pixels
}

fn draw_block_right_1_2(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let start_x = w / 2;
    for y in 0..h {
        for x in start_x..w {
            pixels[(y as usize) * (w as usize) + (x as usize)] = 255;
        }
    }
    pixels
}

fn draw_block_left_1_2(w: i32, h: i32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    let fill_w = w / 2;
    for y in 0..h {
        for x in 0..fill_w {
            pixels[(y as usize) * (w as usize) + (x as usize)] = 255;
        }
    }
    pixels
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

    #[test]
    fn only_shades_override_font_glyphs() {
        assert!(
            ['\u{2588}', '\u{2591}', '\u{2592}', '\u{2593}']
                .into_iter()
                .all(always_procedural)
        );
        assert!(
            !['\u{2580}', '\u{2500}', 'h', '\u{1F600}']
                .into_iter()
                .any(always_procedural)
        );
    }
}
