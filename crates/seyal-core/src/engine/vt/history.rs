//! Private cell ownership for text displayed by History and Reconnect.

use super::{Coordinate, GridRef, Point, Terminal, VtEngine};
use crate::engine::api::{Engine, Result};
use std::sync::OnceLock;

const PREFIX: &str = "seyal-history:";
const CLOSE: &str = "\x1b]8;;\x1b\\";
const TEMPLATE: &str = "\x1b]8;;seyal-history:handoff/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub source: Option<u64>,
    pub text: String,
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
        let _ = write!(out, "\x1b]8;;{PREFIX}{key}/{owner}\x1b\\{text}{CLOSE}");
    }
}

pub(crate) fn handoff_open(out: &mut String, owner: u64) {
    use std::fmt::Write;
    let _ = write!(out, "{TEMPLATE}{owner}\x1b\\");
}

pub(crate) fn close(out: &mut String) {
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
    pub(crate) fn history_replay(&mut self) -> Result<Option<String>> {
        if !self.history_links {
            return Ok(None);
        }
        let screen = self.screen()?;
        let replay = crate::persistence::live::replay_owned(&screen, |x, y| {
            let at = Point::Viewport(Coordinate {
                x: x as u16,
                y: y as u32,
            });
            let cell = self.terminal.grid_ref(at).ok()?;
            with_cell_link(&cell, source).flatten()
        });
        Ok(replay.contains(TEMPLATE).then_some(replay))
    }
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
        if let Some(osc) = rest.strip_prefix("\x1b]8;") {
            let Some((link, tail)) = osc.split_once("\x1b\\") else {
                break;
            };
            owner = link.split_once(';').and_then(|(_, uri)| source(uri));
            rest = tail;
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
