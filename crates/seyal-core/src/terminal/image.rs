//! SVG and PNG export of the visible viewport (SCRIPT-024). Both come from the screen model's
//! resolved cell colours, never from program text interpreted as markup: SVG text is escaped
//! and styles are numbers only. PNG uses a built-in 5x7 bitmap font (printable ASCII); other
//! characters are drawn as a hollow box, so the PNG is a faithful picture of colours and layout
//! but not of every glyph. SVG keeps the real text. Sizes are capped.

use std::fmt::Write as _;

use crate::engine::api::{BOLD, ITALIC, Rgb, STRIKE, Screen, UNDERLINE, WIDE};

/// PNG cell size in pixels (5x7 glyph at 2x with a one pixel margin).
const CW: usize = 12;
const CH: usize = 16;
/// Largest picture produced, in pixels.
pub(crate) const MAX_PIXELS: usize = 8 * 1024 * 1024;

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

fn esc(out: &mut String, t: &str) {
    for ch in t.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}

/// One SVG document: background rectangles per run of equal background, then one `<text>`
/// per row with a `<tspan>` per run of equal style, each pinned to its column.
pub(crate) fn svg(s: &Screen) -> String {
    let (cw, ch) = (8usize, 16usize);
    let cols = s.cols as usize;
    let (w, h) = (cols * cw, s.rows.len() * ch);
    let mut o = String::new();
    let _ = write!(
        o,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" fill=\"{}\"/>",
        hex(s.background)
    );
    // Backgrounds that differ from the screen background.
    for (y, row) in s.rows.iter().enumerate() {
        let mut x = 0;
        while x < row.len() {
            let bg = row[x].bg;
            let mut e = x;
            while e < row.len() && row[e].bg == bg {
                e += 1;
            }
            if bg != s.background {
                let _ = write!(
                    o,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{ch}\" fill=\"{}\"/>",
                    x * cw,
                    y * ch,
                    (e - x) * cw,
                    hex(bg)
                );
            }
            x = e;
        }
    }
    let _ = write!(
        o,
        "<g font-family=\"monospace\" font-size=\"13\" xml:space=\"preserve\">"
    );
    for (y, row) in s.rows.iter().enumerate() {
        let mut spans = String::new();
        let mut x = 0;
        while x < row.len() {
            let key = |c: &crate::engine::api::Cell| {
                (c.fg, c.flags & (BOLD | ITALIC | UNDERLINE | STRIKE))
            };
            let k = key(&row[x]);
            let mut e = x;
            let mut text = String::new();
            let mut skip = false;
            // One past the last column that holds visible content. Trailing blank cells often
            // share the run's style; stretching the trimmed text across them (textLength below)
            // would smear the last glyphs over empty columns, so the width stops at `last`.
            let mut last = x;
            while e < row.len() && key(&row[e]) == k {
                let c = &row[e];
                if std::mem::take(&mut skip) && c.text.is_empty() {
                    // A wide glyph's trailing spacer belongs to the glyph just before it.
                    if last == e {
                        last = e + 1;
                    }
                    e += 1;
                    continue;
                }
                skip = c.flags & WIDE != 0;
                let visible = !c.text.trim().is_empty();
                esc(&mut text, if c.text.is_empty() { " " } else { &c.text });
                e += 1;
                if visible {
                    last = e;
                }
            }
            if !text.trim().is_empty() {
                let mut st = format!("fill=\"{}\"", hex(k.0));
                if k.1 & BOLD != 0 {
                    st.push_str(" font-weight=\"bold\"");
                }
                if k.1 & ITALIC != 0 {
                    st.push_str(" font-style=\"italic\"");
                }
                let mut deco = vec![];
                if k.1 & UNDERLINE != 0 {
                    deco.push("underline");
                }
                if k.1 & STRIKE != 0 {
                    deco.push("line-through");
                }
                if !deco.is_empty() {
                    let _ = write!(st, " text-decoration=\"{}\"", deco.join(" "));
                }
                let _ = write!(
                    spans,
                    "<tspan x=\"{}\" {st} textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\">{}</tspan>",
                    x * cw,
                    (last - x) * cw,
                    text.trim_end()
                );
            }
            x = e;
        }
        if !spans.is_empty() {
            let _ = write!(o, "<text y=\"{}\">{spans}</text>", y * ch + 12);
        }
    }
    o.push_str("</g></svg>\n");
    o
}

/// Classic 5x7 font, ASCII 32..=126; each glyph is five columns, bit 0 the top row.
#[rustfmt::skip]
const FONT: [[u8; 5]; 95] = [
    [0x00,0x00,0x00,0x00,0x00],[0x00,0x00,0x5F,0x00,0x00],[0x00,0x07,0x00,0x07,0x00],[0x14,0x7F,0x14,0x7F,0x14],
    [0x24,0x2A,0x7F,0x2A,0x12],[0x23,0x13,0x08,0x64,0x62],[0x36,0x49,0x56,0x20,0x50],[0x00,0x05,0x03,0x00,0x00],
    [0x00,0x1C,0x22,0x41,0x00],[0x00,0x41,0x22,0x1C,0x00],[0x2A,0x1C,0x7F,0x1C,0x2A],[0x08,0x08,0x3E,0x08,0x08],
    [0x00,0x50,0x30,0x00,0x00],[0x08,0x08,0x08,0x08,0x08],[0x00,0x60,0x60,0x00,0x00],[0x20,0x10,0x08,0x04,0x02],
    [0x3E,0x51,0x49,0x45,0x3E],[0x00,0x42,0x7F,0x40,0x00],[0x42,0x61,0x51,0x49,0x46],[0x21,0x41,0x45,0x4B,0x31],
    [0x18,0x14,0x12,0x7F,0x10],[0x27,0x45,0x45,0x45,0x39],[0x3C,0x4A,0x49,0x49,0x30],[0x01,0x71,0x09,0x05,0x03],
    [0x36,0x49,0x49,0x49,0x36],[0x06,0x49,0x49,0x29,0x1E],[0x00,0x36,0x36,0x00,0x00],[0x00,0x56,0x36,0x00,0x00],
    [0x08,0x14,0x22,0x41,0x00],[0x14,0x14,0x14,0x14,0x14],[0x00,0x41,0x22,0x14,0x08],[0x02,0x01,0x51,0x09,0x06],
    [0x32,0x49,0x79,0x41,0x3E],[0x7E,0x11,0x11,0x11,0x7E],[0x7F,0x49,0x49,0x49,0x36],[0x3E,0x41,0x41,0x41,0x22],
    [0x7F,0x41,0x41,0x22,0x1C],[0x7F,0x49,0x49,0x49,0x41],[0x7F,0x09,0x09,0x09,0x01],[0x3E,0x41,0x49,0x49,0x7A],
    [0x7F,0x08,0x08,0x08,0x7F],[0x00,0x41,0x7F,0x41,0x00],[0x20,0x40,0x41,0x3F,0x01],[0x7F,0x08,0x14,0x22,0x41],
    [0x7F,0x40,0x40,0x40,0x40],[0x7F,0x02,0x0C,0x02,0x7F],[0x7F,0x04,0x08,0x10,0x7F],[0x3E,0x41,0x41,0x41,0x3E],
    [0x7F,0x09,0x09,0x09,0x06],[0x3E,0x41,0x51,0x21,0x5E],[0x7F,0x09,0x19,0x29,0x46],[0x46,0x49,0x49,0x49,0x31],
    [0x01,0x01,0x7F,0x01,0x01],[0x3F,0x40,0x40,0x40,0x3F],[0x1F,0x20,0x40,0x20,0x1F],[0x3F,0x40,0x38,0x40,0x3F],
    [0x63,0x14,0x08,0x14,0x63],[0x07,0x08,0x70,0x08,0x07],[0x61,0x51,0x49,0x45,0x43],[0x00,0x7F,0x41,0x41,0x00],
    [0x02,0x04,0x08,0x10,0x20],[0x00,0x41,0x41,0x7F,0x00],[0x04,0x02,0x01,0x02,0x04],[0x40,0x40,0x40,0x40,0x40],
    [0x00,0x01,0x02,0x04,0x00],[0x20,0x54,0x54,0x54,0x78],[0x7F,0x48,0x44,0x44,0x38],[0x38,0x44,0x44,0x44,0x20],
    [0x38,0x44,0x44,0x48,0x7F],[0x38,0x54,0x54,0x54,0x18],[0x08,0x7E,0x09,0x01,0x02],[0x08,0x14,0x54,0x54,0x3C],
    [0x7F,0x08,0x04,0x04,0x78],[0x00,0x44,0x7D,0x40,0x00],[0x20,0x40,0x44,0x3D,0x00],[0x00,0x7F,0x10,0x28,0x44],
    [0x00,0x41,0x7F,0x40,0x00],[0x7C,0x04,0x18,0x04,0x78],[0x7C,0x08,0x04,0x04,0x78],[0x38,0x44,0x44,0x44,0x38],
    [0x7C,0x14,0x14,0x14,0x08],[0x08,0x14,0x14,0x18,0x7C],[0x7C,0x08,0x04,0x04,0x08],[0x48,0x54,0x54,0x54,0x20],
    [0x04,0x3F,0x44,0x40,0x20],[0x3C,0x40,0x40,0x20,0x7C],[0x1C,0x20,0x40,0x20,0x1C],[0x3C,0x40,0x30,0x40,0x3C],
    [0x44,0x28,0x10,0x28,0x44],[0x0C,0x50,0x50,0x50,0x3C],[0x44,0x64,0x54,0x4C,0x44],[0x00,0x08,0x36,0x41,0x00],
    [0x00,0x00,0x7F,0x00,0x00],[0x00,0x41,0x36,0x08,0x00],[0x10,0x08,0x08,0x10,0x08],
];

/// Glyph columns for a cell's text; `None` for blank, a box for anything not in the font.
fn glyph(t: &str) -> Option<[u8; 5]> {
    let mut it = t.chars();
    let c = it.next()?;
    if c == ' ' {
        return None;
    }
    if it.next().is_none() && (' '..='~').contains(&c) {
        return Some(FONT[c as usize - 32]);
    }
    Some([0x7F, 0x41, 0x41, 0x41, 0x7F]) // box
}

/// PNG of the viewport: cell backgrounds, ASCII glyphs from the built-in font, bold drawn
/// heavier, underline and strike as lines. Returns an error text when over the pixel cap.
pub(crate) fn png(s: &Screen) -> Result<Vec<u8>, String> {
    let cols = s.cols as usize;
    let (w, h) = (cols * CW, s.rows.len() * CH);
    if w == 0 || h == 0 {
        return Err("empty screen".into());
    }
    if w * h > MAX_PIXELS {
        return Err(format!(
            "{w}x{h} pixels exceeds the {MAX_PIXELS} pixel cap; capture a smaller pane"
        ));
    }
    let mut px = vec![0u8; w * h * 3];
    let mut put = |x: usize, y: usize, c: Rgb| {
        if x < w && y < h {
            let i = (y * w + x) * 3;
            px[i..i + 3].copy_from_slice(&[c.0, c.1, c.2]);
        }
    };
    for (cy, row) in s.rows.iter().enumerate() {
        let mut skip = false;
        for (cx, c) in row.iter().enumerate().take(cols) {
            let (x0, y0) = (cx * CW, cy * CH);
            for dy in 0..CH {
                for dx in 0..CW {
                    put(x0 + dx, y0 + dy, c.bg);
                }
            }
            if std::mem::take(&mut skip) && c.text.is_empty() {
                continue;
            }
            skip = c.flags & WIDE != 0;
            if let Some(g) = glyph(&c.text) {
                for (col, bits) in g.iter().enumerate() {
                    for r in 0..7 {
                        if bits >> r & 1 == 1 {
                            let bold = if c.flags & BOLD != 0 { 3 } else { 2 };
                            for dx in 0..bold {
                                for dy in 0..2 {
                                    put(x0 + 1 + col * 2 + dx, y0 + 1 + r * 2 + dy, c.fg);
                                }
                            }
                        }
                    }
                }
            }
            if c.flags & UNDERLINE != 0 {
                for dx in 0..CW {
                    put(x0 + dx, y0 + CH - 2, c.fg);
                }
            }
            if c.flags & STRIKE != 0 {
                for dx in 0..CW {
                    put(x0 + dx, y0 + CH / 2, c.fg);
                }
            }
        }
    }
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&px).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::api::Cell;

    fn cell(t: &str, fg: Rgb, bg: Rgb) -> Cell {
        Cell {
            text: t.into(),
            fg,
            bg,
            flags: 0,
        }
    }

    fn screen() -> Screen {
        Screen {
            cols: 3,
            foreground: Rgb(200, 200, 200),
            background: Rgb(0, 0, 0),
            rows: vec![vec![
                cell("<", Rgb(255, 0, 0), Rgb(0, 0, 0)),
                cell("A", Rgb(255, 0, 0), Rgb(0, 0, 90)),
                cell("é", Rgb(0, 255, 0), Rgb(0, 0, 0)),
            ]],
            ..Default::default()
        }
    }

    #[test]
    fn svg_escapes_text_and_carries_colours() {
        let v = svg(&screen());
        assert!(v.starts_with("<svg ") && v.contains("&lt;") && !v.contains("<A"));
        assert!(v.contains("fill=\"#ff0000\"") && v.contains("fill=\"#00005a\""));
    }

    #[test]
    fn svg_does_not_stretch_a_run_across_trailing_blanks() {
        let fg = Rgb(10, 20, 30);
        let bg = Rgb(0, 0, 0);
        let mut row = vec![cell("H", fg, bg), cell("i", fg, bg)];
        row.extend((0..4).map(|_| cell(" ", fg, bg)));
        let s = Screen {
            cols: 6,
            foreground: fg,
            background: bg,
            rows: vec![row],
            ..Default::default()
        };
        let v = svg(&s);
        assert!(v.contains(">Hi</tspan>"), "{v}");
        // Two visible cells at 8px each; the four trailing blanks must not widen the run.
        assert!(
            v.contains("textLength=\"16\"") && !v.contains("textLength=\"48\""),
            "run should span only the visible text: {v}"
        );
    }

    #[test]
    fn png_decodes_with_expected_size_and_pixels() {
        let b = png(&screen()).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(b))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        assert_eq!((info.width as usize, info.height as usize), (3 * CW, CH));
        // Cell 1 background (0,0,90) appears at its bottom-right corner (no glyph there).
        let i = ((CH - 1) * 3 * CW + (2 * CW - 1)) * 3;
        assert_eq!(&buf[i..i + 3], &[0, 0, 90]);
        assert!(
            png(&Screen {
                cols: 60000,
                rows: vec![vec![]; 100],
                ..Default::default()
            })
            .is_err()
        );
    }
}
