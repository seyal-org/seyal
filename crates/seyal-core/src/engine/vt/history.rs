//! Private cell ownership for text displayed by History and Reconnect.

use super::{Coordinate, GridRef, Mode, Point, Terminal, VtEngine};
use crate::engine::api::{
    BOLD, Cell, Engine, ITALIC, Result, Rgb, STRIKE, Screen, UNDERLINE, WIDE,
};
use std::sync::OnceLock;

const PREFIX: &str = "seyal-history:";
const CLOSE: &str = "\x1b]8;;\x1b\\";
const TEMPLATE: &str = "\x1b]8;;seyal-history:handoff/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub source: Option<u64>,
    pub text: String,
}

/// Replay from one screen read, with process-neutral owner tags only when it needs them.
pub(crate) struct Replay {
    pub text: String,
    pub marked: bool,
}

fn key() -> Option<&'static str> {
    static KEY: OnceLock<Option<String>> = OnceLock::new();
    KEY.get_or_init(|| crate::private::random_hex(16).ok())
        .as_deref()
}

pub(crate) fn ready() -> bool {
    key().is_some()
}

fn source(uri: &str) -> Option<u64> {
    let (key_in_uri, number) = uri.strip_prefix(PREFIX)?.split_once('/')?;
    (Some(key_in_uri) == key()).then_some(())?;
    number.parse().ok()
}

pub(crate) fn push(out: &mut String, text: &str, owner: u64) {
    use std::fmt::Write;
    if let Some(key) = key() {
        // Repeated runs from one source share a link identity within each terminal page.
        let _ = write!(
            out,
            "\x1b]8;id=history-{owner};{PREFIX}{key}/{owner}\x1b\\{text}{CLOSE}"
        );
    }
}

fn handoff_open(out: &mut String, owner: u64) {
    use std::fmt::Write;
    let _ = write!(out, "{TEMPLATE}{owner}\x1b\\");
}

fn close(out: &mut String) {
    out.push_str(CLOSE);
}

pub(crate) fn adopt(template: &str) -> Option<String> {
    Some(template.replace(TEMPLATE, &format!("\x1b]8;;{PREFIX}{}/", key()?)))
}

pub(crate) fn is_owned_replay(bytes: &[u8]) -> bool {
    let Some(key) = key() else { return false };
    let private = format!("\x1b]8;;{PREFIX}{key}/");
    bytes
        .windows(private.len())
        .any(|bytes| bytes == private.as_bytes())
}

pub(super) fn private_link(uri: &str) -> bool {
    uri.starts_with(PREFIX)
}

fn with_cell_link<T>(cell: &GridRef<'_>, read: impl FnOnce(&str) -> T) -> Option<T> {
    let mut buf = [0u8; 96];
    let len = cell.hyperlink_uri(&mut buf).ok()?;
    Some(read(std::str::from_utf8(buf.get(..len)?).ok()?))
}

/// The snapshot path only needs a lookup for linked cells in an engine with imports.
pub(super) fn private_cell(terminal: &Terminal<'_>, x: u16, y: u16) -> bool {
    let point = Point::Viewport(Coordinate { x, y: y.into() });
    terminal
        .grid_ref(point)
        .ok()
        .is_some_and(|cell| with_cell_link(&cell, private_link) == Some(true))
}

impl VtEngine {
    pub(crate) fn feed_history(&mut self, bytes: &[u8]) {
        self.history_links = true;
        // Leave any incomplete escape from the program before writing a full marked block.
        self.feed(b"\x18");
        self.feed(bytes);
    }

    /// Read owned glyphs from the same formatter that reads and unwraps the plain scrollback.
    pub(crate) fn owned_history(&mut self) -> Result<Option<Vec<Vec<Span>>>> {
        if !self.history_links {
            return Ok(None);
        }
        let (vt, _) = self.history_format(0, usize::MAX, true, true, true)?;
        Ok(Some(spans(&vt)))
    }

    /// Build the handoff replay while the screen and its cell owners still describe one frame.
    pub(crate) fn history_replay(&mut self) -> Result<Replay> {
        let screen = self.screen()?;
        let apart = matches!(self.terminal.mode(Mode::GRAPHEME_CLUSTER), Ok(false));
        let replay = replay_screen(&screen, apart, |x, y| {
            let at = Point::Viewport(Coordinate {
                x: x as u16,
                y: y as u32,
            });
            let cell = self.terminal.grid_ref(at).ok()?;
            with_cell_link(&cell, source).flatten()
        });
        let marked = replay.contains(TEMPLATE);
        // The rows only come out again if characters join into cells as they did here. A new
        // terminal joins them (mode 2027), so say otherwise around the redraw.
        let text = if apart {
            let mode = Mode::GRAPHEME_CLUSTER.value();
            format!("\x1b[?{mode}l{replay}\x1b[?{mode}h")
        } else {
            replay
        };
        Ok(Replay { marked, text })
    }
}

/// VT that redraws a screen of the same size, with optional process-neutral source tags. A row
/// that continues on the next one is written to its edge and on, so the terminal wraps it again.
/// With `apart` the program turned grapheme clustering (mode 2027) off: characters are redrawn
/// apart, except those in a wide cell, which were joined before it did.
pub(crate) fn replay_screen(
    s: &Screen,
    apart: bool,
    source_at: impl Fn(usize, usize) -> Option<u64>,
) -> String {
    let mut o = String::from("\x1b[0m");
    if s.alt_screen {
        o.push_str("\x1b[?1049h");
    }
    o.push_str("\x1b[2J\x1b[H");
    let clean: String = s
        .title
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if !clean.is_empty() {
        o.push_str(&format!("\x1b]2;{clean}\x07"));
    }
    let blank = |c: &Cell| {
        (c.text.is_empty() || c.text == " ") && c.bg == s.background && c.flags & UNDERLINE == 0
    };
    let mut last: Option<(Rgb, Rgb, u8)> = None;
    let mut owner = None;
    let mut continued = false;
    for (i, row) in s.rows.iter().enumerate() {
        if i > 0 && !continued {
            o.push_str("\r\n");
        }
        let next = s.rows.get(i + 1).and_then(|next| next.first());
        let wraps = next.is_some() && s.wrapped.get(i) == Some(&true);
        // The last cell stayed empty because the wide character after it did not fit there.
        let unfilled = wraps
            && next.is_some_and(|c| c.flags & WIDE != 0)
            && row.last().is_some_and(|c| c.text.is_empty())
            && row.iter().nth_back(1).is_none_or(|c| c.flags & WIDE == 0);
        let end = if wraps {
            row.len() - usize::from(unfilled)
        } else {
            let end = row.iter().rposition(|c| !blank(c)).map_or(0, |p| p + 1);
            // Something has to follow a row for it to wrap.
            end.max(usize::from(continued))
        };
        continued = wraps;
        // Where the character that ends a wrapped row goes. It is placed there explicitly: one
        // that this terminal draws narrower than the last did must not leave the row short.
        let edge = wraps.then(|| {
            let wide = row.iter().nth_back(1).is_some_and(|c| c.flags & WIDE != 0);
            row.len().saturating_sub(1 + usize::from(wide))
        });
        let place = |o: &mut String, x: usize| o.push_str(&format!("\x1b[{};{}H", i + 1, x + 1));
        let mut skip = false;
        for (x, c) in row.iter().enumerate().take(end) {
            if std::mem::take(&mut skip) && c.text.is_empty() {
                continue;
            }
            if edge == Some(x) {
                place(&mut o, x);
            }
            let key = (c.fg, c.bg, c.flags & (BOLD | ITALIC | UNDERLINE | STRIKE));
            if last != Some(key) {
                o.push_str(&format!(
                    "\x1b[0{}{}{}{};38;2;{};{};{};48;2;{};{};{}m",
                    if key.2 & BOLD != 0 { ";1" } else { "" },
                    if key.2 & ITALIC != 0 { ";3" } else { "" },
                    if key.2 & UNDERLINE != 0 { ";4" } else { "" },
                    if key.2 & STRIKE != 0 { ";9" } else { "" },
                    c.fg.0,
                    c.fg.1,
                    c.fg.2,
                    c.bg.0,
                    c.bg.1,
                    c.bg.2
                ));
                last = Some(key);
            }
            let source = source_at(x, i);
            if source != owner {
                if owner.is_some() {
                    close(&mut o);
                }
                if let Some(source) = source {
                    handoff_open(&mut o, source);
                }
                owner = source;
            }
            // A cell ending in a zero-width joiner was never joined to what follows it.
            let joined = apart
                && c.flags & WIDE != 0
                && c.text.chars().nth(1).is_some()
                && !c.text.ends_with('\u{200d}');
            let mode = Mode::GRAPHEME_CLUSTER.value();
            if joined {
                o.push_str(&format!("\x1b[?{mode}h"));
            }
            o.push_str(if c.text.is_empty() { " " } else { &c.text });
            if joined {
                o.push_str(&format!("\x1b[?{mode}l"));
            }
            skip = c.flags & WIDE != 0;
        }
        if unfilled && let Some(x) = edge {
            place(&mut o, x);
        }
    }
    if owner.is_some() {
        close(&mut o);
    }
    o.push_str("\x1b[0m");
    match s.cursor {
        Some(c) => o.push_str(&format!("\x1b[{};{}H", c.y + 1, c.x + 1)),
        None => o.push_str("\x1b[?25l"),
    }
    o
}

fn spans(vt: &str) -> Vec<Vec<Span>> {
    let mut lines = vec![Vec::<Span>::new()];
    let mut owner = None;
    let put = |line: &mut Vec<Span>, src, text: &str| {
        if text.is_empty() {
            return;
        }
        if let Some(last) = line.last_mut().filter(|span| span.source == src) {
            last.text.push_str(text);
        } else {
            line.push(Span {
                source: src,
                text: text.into(),
            });
        }
    };
    let mut rest = vt;
    while !rest.is_empty() {
        let end = rest.find(['\x1b', '\r', '\n']).unwrap_or(rest.len());
        if let Some(line) = lines.last_mut() {
            put(line, owner, &rest[..end]);
        }
        rest = &rest[end..];
        if let Some(osc) = rest.strip_prefix("\x1b]") {
            let Some(end) = osc.find(['\x1b', '\x07']) else {
                break;
            };
            let (body, tail) = osc.split_at(end);
            if let Some(link) = body.strip_prefix("8;") {
                owner = link.split_once(';').and_then(|(_, uri)| source(uri));
            }
            rest = tail
                .strip_prefix("\x1b\\")
                .or_else(|| tail.strip_prefix('\x07'))
                .unwrap_or(tail);
        } else if let Some(csi) = rest.strip_prefix("\x1b[") {
            let Some(end) = csi.bytes().position(|b| (0x40..=0x7e).contains(&b)) else {
                break;
            };
            if csi.as_bytes()[end] == b'C'
                && let Ok(n) = csi[..end].parse::<u16>()
                && let Some(line) = lines.last_mut()
            {
                put(line, None, &" ".repeat(n.into()));
            }
            rest = &csi[end + 1..];
        } else if let Some(tail) = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'))
        {
            lines.push(Vec::new());
            rest = tail;
        } else if !rest.is_empty() {
            rest = &rest[1..];
        }
    }
    lines
}
