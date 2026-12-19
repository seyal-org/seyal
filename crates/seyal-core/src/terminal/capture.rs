//! Pane capture (SCRIPT-024, CORE-029) and opt-in bounded log capture (SCRIPT-025).
//! Text, ANSI and HTML come from the screen model; HTML is escaped, never raw program text.
//! Log capture is explicit, visible in `capture.list` and events, and bounded.

use crate::sync::LockExt;
use std::{
    fmt::Write as _,
    io::Write,
    sync::{Arc, Mutex},
};

use crate::engine::api::{BOLD, ITALIC, Rgb, STRIKE, Screen, UNDERLINE, WIDE};

pub(crate) const DEFAULT_MAX: usize = 1024 * 1024;
/// Two MiB: a capture (png as base64 included) must fit one 4 MiB screen-class reply.
pub(crate) const HARD_MAX: usize = 2 * 1024 * 1024;

fn same(a: Rgb, b: Rgb) -> bool {
    (a.0, a.1, a.2) == (b.0, b.1, b.2)
}

/// Visible text with ANSI styling: SGR only where a cell differs from the screen defaults.
pub(crate) fn ansi(s: &Screen) -> String {
    let mut out = String::new();
    for row in &s.rows {
        let mut cur: Option<(Rgb, Rgb, u8)> = None;
        let mut line = String::new();
        let mut skip = false;
        for c in row {
            if std::mem::take(&mut skip) && c.text.is_empty() {
                continue;
            }
            skip = c.flags & WIDE != 0;
            let style = (c.fg, c.bg, c.flags & (BOLD | ITALIC | UNDERLINE | STRIKE));
            let plain = same(style.0, s.foreground) && same(style.1, s.background) && style.2 == 0;
            let was_plain =
                cur.is_none_or(|p| same(p.0, s.foreground) && same(p.1, s.background) && p.2 == 0);
            if cur.map(|p| (p.0.0, p.0.1, p.0.2, p.1.0, p.1.1, p.1.2, p.2))
                != Some((
                    style.0.0, style.0.1, style.0.2, style.1.0, style.1.1, style.1.2, style.2,
                ))
            {
                if plain {
                    if !was_plain {
                        line.push_str("\x1b[0m");
                    }
                } else {
                    line.push_str("\x1b[0");
                    for (bit, code) in [(BOLD, 1), (ITALIC, 3), (UNDERLINE, 4), (STRIKE, 9)] {
                        if style.2 & bit != 0 {
                            let _ = write!(line, ";{code}");
                        }
                    }
                    if !same(style.0, s.foreground) {
                        let _ = write!(line, ";38;2;{};{};{}", style.0.0, style.0.1, style.0.2);
                    }
                    if !same(style.1, s.background) {
                        let _ = write!(line, ";48;2;{};{};{}", style.1.0, style.1.1, style.1.2);
                    }
                    line.push('m');
                }
                cur = Some(style);
            }
            line.push_str(if c.text.is_empty() { " " } else { &c.text });
        }
        let t = line.trim_end();
        out.push_str(t);
        if cur.is_some_and(|p| !(same(p.0, s.foreground) && same(p.1, s.background) && p.2 == 0)) {
            out.push_str("\x1b[0m");
        }
        out.push('\n');
    }
    out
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

/// A self-contained `<pre>`; every text node is escaped and styles come only from numbers.
pub(crate) fn html(s: &Screen) -> String {
    let hex = |c: Rgb| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
    let style_of = |c: &crate::engine::api::Cell| -> Option<String> {
        let styled = !same(c.fg, s.foreground)
            || !same(c.bg, s.background)
            || c.flags & (BOLD | ITALIC | UNDERLINE | STRIKE) != 0;
        styled.then(|| {
            let mut st = format!("color:{};background:{}", hex(c.fg), hex(c.bg));
            if c.flags & BOLD != 0 {
                st.push_str(";font-weight:bold");
            }
            if c.flags & ITALIC != 0 {
                st.push_str(";font-style:italic");
            }
            let mut deco = vec![];
            if c.flags & UNDERLINE != 0 {
                deco.push("underline");
            }
            if c.flags & STRIKE != 0 {
                deco.push("line-through");
            }
            if !deco.is_empty() {
                let _ = write!(st, ";text-decoration:{}", deco.join(" "));
            }
            st
        })
    };
    let mut out = format!(
        "<pre style=\"color:{};background:{};font-family:monospace;margin:0\">",
        hex(s.foreground),
        hex(s.background)
    );
    for row in &s.rows {
        let mut skip = false;
        let mut line = String::new();
        let mut open: Option<String> = None;
        for c in row {
            if std::mem::take(&mut skip) && c.text.is_empty() {
                continue;
            }
            skip = c.flags & WIDE != 0;
            let text = if c.text.is_empty() { " " } else { &c.text };
            let st = style_of(c);
            if st != open {
                if open.is_some() {
                    line.push_str("</span>");
                }
                if let Some(x) = &st {
                    let _ = write!(line, "<span style=\"{x}\">");
                }
                open = st;
            }
            esc(&mut line, text);
        }
        if open.is_some() {
            line.push_str("</span>");
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.push_str("</pre>\n");
    out
}

/// Shared with the tap running on the PTY reader thread.
#[derive(Default)]
pub(crate) struct Progress {
    pub bytes: u64,
    pub truncated: bool,
    pub failed: Option<String>,
}

/// The capture file plus, when redacting, the partial line not yet written.
pub(crate) struct Writer {
    file: std::fs::File,
    pending: Vec<u8>,
    redact: bool,
    max: u64,
    progress: Arc<Mutex<Progress>>,
}

const MAX_PENDING: usize = 16 * 1024;

impl Writer {
    fn put(&mut self, b: &[u8]) -> bool {
        let mut p = self.progress.locked();
        let room = self.max.saturating_sub(p.bytes) as usize;
        let take = &b[..b.len().min(room)];
        if let Err(e) = self.file.write_all(take) {
            p.failed = Some(e.to_string());
            return false;
        }
        p.bytes += take.len() as u64;
        if take.len() < b.len() {
            p.truncated = true;
            let _ = self.file.flush();
            return false;
        }
        true
    }

    /// One line (with its terminator, if any) with secret values masked.
    fn put_redacted(&mut self, line: &[u8]) -> bool {
        let body_end = line
            .iter()
            .rposition(|c| *c != b'\n' && *c != b'\r')
            .map_or(0, |i| i + 1);
        let text = String::from_utf8_lossy(&line[..body_end]);
        let mut out = crate::redact::redact_line(&text).into_bytes();
        out.extend_from_slice(&line[body_end..]);
        self.put(&out)
    }

    fn write(&mut self, b: &[u8]) -> bool {
        if !self.redact {
            return self.put(b);
        }
        self.pending.extend_from_slice(b);
        while let Some(nl) = self.pending.iter().position(|c| *c == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=nl).collect();
            if !self.put_redacted(&line) {
                return false;
            }
        }
        if self.pending.len() > MAX_PENDING {
            let line = std::mem::take(&mut self.pending);
            return self.put_redacted(&line);
        }
        true
    }

    /// Writes any partial last line (redacted) and flushes; called when the capture ends.
    pub(crate) fn finish(&mut self) {
        let line = std::mem::take(&mut self.pending);
        if !line.is_empty() {
            self.put_redacted(&line);
        }
        let _ = self.file.flush();
    }
}

pub(crate) struct Active {
    pub path: std::path::PathBuf,
    pub parent: std::fs::File,
    pub identity: (u64, u64),
    pub max: u64,
    pub redact: bool,
    pub progress: Arc<Mutex<Progress>>,
    pub writer: Arc<Mutex<Writer>>,
}

/// The tap: appends program output until the cap, then detaches. With `redact`, output is
/// buffered by line and secret values are masked best-effort before they reach the file.
pub(crate) fn tap(
    file: std::fs::File,
    max: u64,
    progress: Arc<Mutex<Progress>>,
    redact: bool,
) -> (crate::session::Tap, Arc<Mutex<Writer>>) {
    let w = Arc::new(Mutex::new(Writer {
        file,
        pending: vec![],
        redact,
        max,
        progress,
    }));
    let w2 = w.clone();
    (Box::new(move |b: &[u8]| w2.locked().write(b)), w)
}

// ---- retention -----------------------------------------------------------------------------

pub(crate) const INDEX: &str = ".seyal-captures";
const INDEX_MAX: usize = 1000;

/// Records a capture file in its directory's index so retention can find exactly the files
/// capture created (and never anything else in that directory).
pub(crate) fn index_add(
    rt: &crate::runtime::Runtime,
    dir: &std::path::Path,
    name: &str,
    at_ms: u64,
) -> std::io::Result<()> {
    if name.contains(['\n', '\r']) {
        return Ok(());
    }
    let parent = rt
        .open_dir_in(&dir.to_string_lossy(), &rt.read_roots())
        .map_err(|e| std::io::Error::other(e.message))?;
    let mut entries = index_read(rt, &parent, dir);
    entries.retain(|e| e.0 != name);
    entries.push((name.to_string(), at_ms));
    entries.drain(..entries.len().saturating_sub(INDEX_MAX));
    index_write(rt, &parent, dir, &entries)
}

/// An index entry must be one plain file name: no separator, no `.` or `..`, not the index. An
/// absolute name or `../x` would make retention delete a file outside the capture directory.
fn plain_name(n: &str) -> bool {
    let mut c = std::path::Path::new(n).components();
    matches!(c.next(), Some(std::path::Component::Normal(_)))
        && c.next().is_none()
        && n != INDEX
        && !n.contains(['\0', '/', '\\'])
}

pub(crate) fn index_read(
    rt: &crate::runtime::Runtime,
    parent: &std::fs::File,
    dir: &std::path::Path,
) -> Vec<(String, u64)> {
    let Ok(mut f) = rt.read_named_held(parent, &dir.join(INDEX), INDEX) else {
        return vec![];
    };
    let mut t = String::new();
    if std::io::Read::read_to_string(&mut f, &mut t).is_err() {
        return vec![];
    }
    t.lines()
        .filter_map(|l| {
            let (ms, name) = l.split_once(' ')?;
            plain_name(name).then_some(())?;
            Some((name.to_string(), ms.parse().ok()?))
        })
        .collect()
}

fn index_write(
    rt: &crate::runtime::Runtime,
    parent: &std::fs::File,
    dir: &std::path::Path,
    entries: &[(String, u64)],
) -> std::io::Result<()> {
    let body: String = entries
        .iter()
        .map(|(n, ms)| format!("{ms} {n}\n"))
        .collect();
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let temp = format!("{INDEX}.tmp-{:x}-{:x}", std::process::id(), NEXT_TEMP.fetch_add(1, Ordering::Relaxed));
    rt.atomic_write_held(parent, dir, &temp, INDEX, body.as_bytes())
        .map_err(|e| std::io::Error::other(e.message))
}

/// Capture files in `dir` older than `max_age_ms` or beyond the newest `keep`, never in
/// `active`. Only files recorded in the index qualify, and only regular files (not links).
pub(crate) fn expired(
    rt: &crate::runtime::Runtime,
    dir: &std::path::Path,
    keep: Option<usize>,
    max_age_ms: Option<u64>,
    now_ms: u64,
    active: &[std::path::PathBuf],
) -> Vec<String> {
    let Ok(parent) = rt.open_dir_in(&dir.to_string_lossy(), &rt.read_roots()) else {
        return vec![];
    };
    let mut entries = index_read(rt, &parent, dir);
    entries.sort_by_key(|e| e.1);
    let n = entries.len();
    entries
        .into_iter()
        .enumerate()
        .filter(|(i, (name, at))| {
            let too_many = keep.is_some_and(|k| n - i > k);
            let too_old = max_age_ms.is_some_and(|a| now_ms.saturating_sub(*at) > a);
            (too_many || too_old) && !active.contains(&dir.join(name))
        })
        .map(|(_, (name, _))| name)
        .collect()
}

/// Deletes `names` (regular files only) and drops them from the index; returns those removed.
pub(crate) fn remove(
    rt: &crate::runtime::Runtime,
    dir: &std::path::Path,
    names: &[String],
) -> (Vec<String>, std::io::Result<()>) {
    let parent = match rt.open_dir_in(&dir.to_string_lossy(), &rt.read_roots()) {
        Ok(parent) => parent,
        Err(e) => return (vec![], Err(std::io::Error::other(e.message))),
    };
    let mut gone = vec![];
    for n in names {
        // Through the directory descriptor, by plain name, never a store (see `unlink_in`).
        if plain_name(n) && rt.unlink_named_held(&parent, &dir.join(n), n) {
            gone.push(n.clone());
        }
    }
    let mut entries = index_read(rt, &parent, dir);
    entries.retain(|e| !gone.contains(&e.0));
    let r = index_write(rt, &parent, dir, &entries);
    (gone, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::api::Cell;

    fn cell(t: &str, fg: Rgb, flags: u8) -> Cell {
        Cell {
            text: t.into(),
            fg,
            bg: Rgb(0, 0, 0),
            flags,
        }
    }

    fn screen() -> Screen {
        Screen {
            cols: 4,
            foreground: Rgb(200, 200, 200),
            background: Rgb(0, 0, 0),
            rows: vec![vec![
                cell("<", Rgb(200, 200, 200), 0),
                cell("b", Rgb(255, 0, 0), BOLD),
                cell("&", Rgb(255, 0, 0), BOLD),
                cell("", Rgb(200, 200, 200), 0),
            ]],
            ..Default::default()
        }
    }

    #[test]
    fn ansi_styles_only_where_needed_and_resets() {
        let a = ansi(&screen());
        assert_eq!(a, "<\x1b[0;1;38;2;255;0;0mb&\x1b[0m\n");
    }

    #[test]
    fn html_is_escaped_and_never_raw() {
        let h = html(&screen());
        assert!(h.contains("&lt;") && h.contains("&amp;") && !h.contains("<b"));
        assert!(h.contains("font-weight:bold") && h.starts_with("<pre style="));
    }
}
