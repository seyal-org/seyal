//! Screen sync, version 1: how a window that is not in the service's process follows terminals.
//!
//! `screen.sync` is a pull protocol, so nothing queues per client and a slow client cannot grow
//! the service: the client says which generation of each session it holds, the service answers
//! with what changed since (a full frame, or only the rows changed after that generation) and
//! waits, up to `wait_ms`, when nothing has. Rows carry the generation at which they last changed
//! (`Tracker`), so a diff needs no history. The client can resume from any generation it holds;
//! a different service `epoch`, a resize, or a generation the service cannot diff from yields a
//! full frame instead. Rows travel in a compact binary encoding (base64 inside the JSON frame).
//! Input, resize, mouse and paste are the existing `session.*` actions.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::screen::{
    Cell, Cursor, CursorStyle, ImagePlacement, PromptMark, Rgb, Screen, ScrollState,
};

pub const VERSION: u32 = 1;
/// Largest grid a frame may describe (cells); bounds what a client allocates for a hostile frame.
pub const MAX_CELLS: usize = 4_000_000;
/// Most image placements one frame carries (the lowest layers first); a program cannot make a
/// frame, or a client's draw list, grow without bound.
pub const MAX_PLACEMENTS: usize = 64;
/// Largest image (RGBA bytes) `screen.image` sends or a client accepts.
pub const MAX_IMAGE_BYTES: usize = 32 << 20;

#[derive(Serialize, Deserialize)]
pub struct Meta {
    cursor: Option<Cursor>,
    cursor_style: CursorStyle,
    cursor_blink: bool,
    images: Vec<ImagePlacement>,
    scroll: ScrollState,
    background: Rgb,
    foreground: Rgb,
    mouse: bool,
    alt_screen: bool,
    title: String,
    marks: Vec<PromptMark>,
    cwd: Option<String>,
    last_exit: Option<i32>,
    commands_finished: u64,
}

impl Meta {
    pub fn of(s: &Screen) -> Meta {
        Meta {
            cursor: s.cursor,
            cursor_style: s.cursor_style,
            cursor_blink: s.cursor_blink,
            images: s.images.iter().take(MAX_PLACEMENTS).copied().collect(),
            scroll: s.scroll,
            background: s.background,
            foreground: s.foreground,
            mouse: s.mouse,
            alt_screen: s.alt_screen,
            title: s.title.clone(),
            marks: s.marks.clone(),
            cwd: s.cwd.clone(),
            last_exit: s.last_exit,
            commands_finished: s.commands_finished,
        }
    }
    pub fn put(self, s: &mut Screen) {
        s.cursor = self.cursor;
        s.cursor_style = self.cursor_style;
        s.cursor_blink = self.cursor_blink;
        s.images = self.images;
        s.scroll = self.scroll;
        s.background = self.background;
        s.foreground = self.foreground;
        s.mouse = self.mouse;
        s.alt_screen = self.alt_screen;
        s.title = self.title;
        s.marks = self.marks;
        s.cwd = self.cwd;
        s.last_exit = self.last_exit;
        s.commands_finished = self.commands_finished;
    }
}

// ---- row encoding -----------------------------------------------------------------------------

pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// One row: wrapped flag, then runs of cells sharing colours and flags, each run followed by the
/// text of its cells (empty text is one zero byte).
pub fn encode_row(out: &mut Vec<u8>, row: &[Cell], wrapped: bool) {
    out.push(u8::from(wrapped));
    let mut i = 0;
    while i < row.len() {
        let c = &row[i];
        let mut n = 1;
        while i + n < row.len()
            && row[i + n].fg == c.fg
            && row[i + n].bg == c.bg
            && row[i + n].flags == c.flags
        {
            n += 1;
        }
        put_varint(out, n as u64);
        out.extend([c.fg.0, c.fg.1, c.fg.2, c.bg.0, c.bg.1, c.bg.2, c.flags]);
        for cell in &row[i..i + n] {
            put_varint(out, cell.text.len() as u64);
            out.extend(cell.text.as_bytes());
        }
        i += n;
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("row data truncated".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn varint(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.take(1)?[0];
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("varint too long".into())
    }
}

fn decode_row(r: &mut Reader, cols: usize) -> Result<(Vec<Cell>, bool), String> {
    let wrapped = r.take(1)?[0] != 0;
    let mut row = Vec::with_capacity(cols);
    while row.len() < cols {
        let n = r.varint()? as usize;
        if n == 0 || n > cols - row.len() {
            return Err("run exceeds row width".into());
        }
        let a = r.take(7)?;
        let (fg, bg, flags) = (Rgb(a[0], a[1], a[2]), Rgb(a[3], a[4], a[5]), a[6]);
        for _ in 0..n {
            let len = r.varint()? as usize;
            let text = std::str::from_utf8(r.take(len)?)
                .map_err(|_| "cell text is not UTF-8".to_string())?
                .to_owned();
            row.push(Cell {
                text,
                fg,
                bg,
                flags,
            });
        }
    }
    Ok((row, wrapped))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

pub fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    let val = |c: u8| B64.iter().position(|&b| b == c).map(|p| p as u32);
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("bad base64 length".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for q in bytes.chunks(4) {
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 {
            return Err("bad base64 padding".into());
        }
        let mut n = 0u32;
        for (i, &c) in q.iter().enumerate() {
            let v = if i >= 4 - pad {
                0
            } else {
                val(c).ok_or("bad base64 digit")?
            };
            n = (n << 6) | v;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

// ---- client side ------------------------------------------------------------------------------

/// An image answer of `screen.image`, checked: sizes agree and are within bounds.
pub fn decode_image(answer: &Value) -> Result<crate::screen::Image, String> {
    let n = |k: &str| {
        answer[k]
            .as_u64()
            .ok_or_else(|| format!("image {k} missing"))
    };
    let (generation, width, height) = (n("generation")?, n("width")?, n("height")?);
    let bytes = width.saturating_mul(height).saturating_mul(4);
    if width == 0 || height == 0 || bytes > MAX_IMAGE_BYTES as u64 {
        return Err("image size out of range".into());
    }
    let data = answer["data"].as_str().ok_or("image data missing")?;
    if data.len() as u64 > bytes.div_ceil(3) * 4 {
        return Err("image data longer than its size".into());
    }
    let rgba = b64_decode(data)?;
    if rgba.len() as u64 != bytes {
        return Err("image data does not match its size".into());
    }
    Ok(crate::screen::Image {
        generation,
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

/// Fetches one image through `call` (which sends `screen.image` params and returns its result),
/// chunk by chunk: each answer is at most [`crate::limits::IMAGE_CHUNK_BYTES`] of pixels, so no
/// frame passes the screen budget however large the image is. Refuses a total over
/// [`MAX_IMAGE_BYTES`], a change of generation between chunks, a chunk out of order and an empty
/// chunk (no progress).
pub fn fetch_image(
    call: &mut dyn FnMut(Value) -> Result<Value, String>,
    session: &str,
    image: u32,
) -> Result<crate::screen::Image, String> {
    let chunk = crate::limits::IMAGE_CHUNK_BYTES;
    let mut first: Option<(u64, u64, u64, u64)> = None; // generation, width, height, total
    let mut rgba: Vec<u8> = Vec::new();
    loop {
        let a = call(
            json!({"session": session, "image": image, "offset": rgba.len(), "length": chunk}),
        )?;
        let n = |k: &str| a[k].as_u64().ok_or_else(|| format!("image {k} missing"));
        let (generation, width, height, total) =
            (n("generation")?, n("width")?, n("height")?, n("total")?);
        match first {
            None => {
                let bytes = width.saturating_mul(height).saturating_mul(4);
                if width == 0 || height == 0 || bytes != total || total > MAX_IMAGE_BYTES as u64 {
                    return Err("image size out of range".into());
                }
                first = Some((generation, width, height, total));
            }
            Some(f) if f != (generation, width, height, total) => {
                return Err("image changed while it was fetched".into());
            }
            Some(_) => {}
        }
        if n("offset")? != rgba.len() as u64 {
            return Err("image chunk out of order".into());
        }
        let part = b64_decode(a["data"].as_str().ok_or("image data missing")?)?;
        if part.is_empty() || part.len() > chunk || rgba.len() as u64 + part.len() as u64 > total {
            return Err("image chunk size out of range".into());
        }
        rgba.extend_from_slice(&part);
        if rgba.len() as u64 == total {
            return Ok(crate::screen::Image {
                generation,
                width: width as u32,
                height: height as u32,
                rgba,
            });
        }
    }
}

/// A client's copy of one session's screen, kept current by applying frames in order.
#[derive(Default)]
pub struct Mirror {
    pub generation: u64,
    pub exited: bool,
    pub screen: Arc<Screen>,
}

/// Why a frame could not be applied; the client then asks again from generation 0.
#[derive(Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The diff is against a generation this mirror does not hold.
    Stale,
    Malformed(String),
}

impl Mirror {
    pub fn apply(&mut self, frame: &Value) -> Result<(), ApplyError> {
        let bad = |m: &str| ApplyError::Malformed(m.to_owned());
        let generation = frame["generation"]
            .as_u64()
            .ok_or_else(|| bad("generation"))?;
        let base = frame["base"].as_u64().ok_or_else(|| bad("base"))?;
        let cols = frame["cols"].as_u64().ok_or_else(|| bad("cols"))? as usize;
        let nrows = frame["nrows"].as_u64().ok_or_else(|| bad("nrows"))? as usize;
        if cols.saturating_mul(nrows) > MAX_CELLS || cols > usize::from(u16::MAX) {
            return Err(bad("grid too large"));
        }
        let idx: Vec<usize> = frame["rows"]
            .as_array()
            .ok_or_else(|| bad("rows"))?
            .iter()
            .map(|v| v.as_u64().map(|n| n as usize))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("row index"))?;
        if idx.iter().any(|&i| i >= nrows) || idx.len() > nrows {
            return Err(bad("row index out of range"));
        }
        let is_diff = base != 0;
        if is_diff && (base != self.generation || self.screen.rows.len() != nrows) {
            return Err(ApplyError::Stale);
        }
        if !is_diff && idx.len() != nrows {
            return Err(bad("full frame without every row"));
        }
        let data = b64_decode(frame["data"].as_str().ok_or_else(|| bad("data"))?)
            .map_err(ApplyError::Malformed)?;
        let meta: Meta = serde_json::from_value(frame["meta"].clone())
            .map_err(|e| ApplyError::Malformed(e.to_string()))?;
        let mut reader = Reader(&data);
        let mut decoded = Vec::with_capacity(idx.len());
        for _ in &idx {
            decoded.push(decode_row(&mut reader, cols).map_err(ApplyError::Malformed)?);
        }
        if !reader.0.is_empty() {
            return Err(bad("trailing row data"));
        }
        // Nothing above changed the mirror: a rejected frame leaves it as it was.
        let screen = Arc::make_mut(&mut self.screen);
        screen.cols = cols as u16;
        if !is_diff {
            screen.rows = vec![Vec::new(); nrows];
            screen.wrapped = vec![false; nrows];
        }
        for (i, (row, wrapped)) in idx.into_iter().zip(decoded) {
            screen.rows[i] = row;
            screen.wrapped[i] = wrapped;
        }
        meta.put(screen);
        self.generation = generation;
        self.exited = frame["exited"].as_bool().unwrap_or(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(t: &str, fg: u8) -> Cell {
        Cell {
            text: t.into(),
            fg: Rgb(fg, 0, 0),
            ..Default::default()
        }
    }

    #[test]
    fn rows_round_trip_with_wide_and_empty_cells() {
        let row = vec![
            cell("a", 1),
            cell("b", 1),
            cell("日", 2),
            cell("", 2),
            cell("", 0),
        ];
        let mut out = Vec::new();
        encode_row(&mut out, &row, true);
        let (back, wrapped) = decode_row(&mut Reader(&out), row.len()).unwrap();
        assert_eq!(back, row);
        assert!(wrapped);
        assert!(decode_row(&mut Reader(&out[..out.len() - 1]), row.len()).is_err());
        // A narrower grid decodes fewer cells and leaves bytes over, which `Mirror::apply` rejects.
        let mut r = Reader(&out);
        decode_row(&mut r, row.len() - 1).unwrap();
        assert!(!r.0.is_empty());
    }

    #[test]
    fn base64_round_trips_every_tail_length() {
        for n in 0..9 {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 + 5) as u8).collect();
            assert_eq!(b64_decode(&b64_encode(&data)).unwrap(), data);
        }
        assert!(b64_decode("a").is_err());
        assert!(b64_decode("a===").is_err());
    }
}
