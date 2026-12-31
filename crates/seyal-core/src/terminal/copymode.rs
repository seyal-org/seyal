//! Copy mode over the screen model (CORE-027/028). All state lives in core and nothing is ever
//! written to the program, so no bytes leak into the child. Coordinates are viewport cells;
//! moving past the top or bottom scrolls the viewport so history is reachable.

use crate::engine::api::{Screen, WIDE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sel {
    Char,
    Line,
    Rect,
}

#[derive(Clone, Debug)]
pub(crate) struct CopyMode {
    pub row: usize,
    pub col: usize,
    /// Where the anchor shows in the current view (clamped to its edge when scrolled away).
    pub anchor: Option<(usize, usize)>,
    /// Where the anchor really is: `anchor` is derived from it for every call.
    pub held: Option<Held>,
    pub sel: Sel,
}

/// A selection anchor on a piece of text: a line counted from the oldest line kept, not a place
/// in the view, so scrolling and new output leave it where it was set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub line: u64,
    pub col: usize,
    /// Set on the full-screen (alternate) screen; it means nothing on the other one.
    pub alt: bool,
    /// The anchored line's text, and the one above it: how the line is found again once old
    /// lines were dropped from the scrollback or rows re-wrapped.
    pub text: String,
    pub above: Option<String>,
}

/// One row of the grid as a line of text.
pub(crate) fn row_text(row: &[String]) -> String {
    row.concat().trim_end().to_string()
}

impl Held {
    /// The anchor at view cell (`row`, `col`), with `top` the line shown first.
    pub(crate) fn at(g: &[Vec<String>], top: u64, row: usize, col: usize, alt: bool) -> Held {
        let line = |r: usize| g.get(r).map(|l| row_text(l));
        Held {
            line: top + row as u64,
            col,
            alt,
            text: line(row).unwrap_or_default(),
            above: row.checked_sub(1).and_then(line),
        }
    }

    /// The view cell standing for this anchor in a `rows` x `cols` view starting at line `top`.
    /// Outside the view it is the nearest edge: the lines shown between it and the cursor are
    /// wholly selected (a block selection keeps its column).
    pub(crate) fn project(
        &self,
        top: u64,
        rows: usize,
        cols: usize,
        block: bool,
    ) -> (usize, usize) {
        let (last_row, last_col) = (rows.saturating_sub(1), cols.saturating_sub(1));
        let col = self.col.min(last_col);
        match self.line.checked_sub(top) {
            None => (0, if block { col } else { 0 }),
            Some(r) if r > last_row as u64 => (last_row, if block { col } else { last_col }),
            Some(r) => (r as usize, col),
        }
    }

    /// Where the anchored text is now among `lines`, the first of which is line `start`: at the
    /// same place, else the nearest one before it (dropped history moves lines up), else after.
    /// The line above must match too.
    pub(crate) fn find(&self, lines: &[&str], start: u64) -> Option<u64> {
        let hit = |i: usize| {
            lines.get(i).is_some_and(|l| l.trim_end() == self.text)
                && self.above.as_ref().is_none_or(|a| {
                    i.checked_sub(1)
                        .is_none_or(|j| lines[j].trim_end() == a.as_str())
                })
        };
        let here = usize::try_from(self.line.saturating_sub(start)).unwrap_or(usize::MAX);
        let before = (0..lines.len().min(here.saturating_add(1))).rev();
        let after = here.saturating_add(1)..lines.len();
        before
            .chain(after)
            .find(|&i| hit(i))
            .map(|i| start + i as u64)
    }
}

/// The screen as columns of text: blank cells are " ", wide-glyph spacers are "".
pub(crate) fn grid(s: &Screen) -> Vec<Vec<String>> {
    s.rows
        .iter()
        .map(|r| {
            let mut spacer = false;
            r.iter()
                .map(|c| {
                    let t = if std::mem::take(&mut spacer) && c.text.is_empty() {
                        String::new()
                    } else if c.text.is_empty() {
                        " ".into()
                    } else {
                        c.text.clone()
                    };
                    spacer = c.flags & WIDE != 0;
                    t
                })
                .collect()
        })
        .collect()
}

fn blank(g: &[Vec<String>], r: usize) -> bool {
    g[r].iter().all(|c| c.trim().is_empty())
}

fn class(c: &str) -> u8 {
    match c.chars().next() {
        None => 0,
        Some(ch) if ch.is_whitespace() => 0,
        Some(ch) if ch.is_alphanumeric() || ch == '_' => 1,
        Some(_) => 2,
    }
}

fn last_text_col(g: &[Vec<String>], r: usize) -> usize {
    g[r].iter().rposition(|c| !c.trim().is_empty()).unwrap_or(0)
}

/// Result of a motion: the new position and how many rows the viewport must scroll (negative up).
pub(crate) struct Moved {
    pub scroll: i32,
}

impl CopyMode {
    pub(crate) fn new(row: usize, col: usize) -> CopyMode {
        CopyMode {
            row,
            col,
            anchor: None,
            held: None,
            sel: Sel::Char,
        }
    }

    pub(crate) fn motion(
        &mut self,
        g: &[Vec<String>],
        name: &str,
        count: usize,
    ) -> Result<Moved, String> {
        let rows = g.len();
        let cols = g.first().map_or(0, |r| r.len());
        if rows == 0 || cols == 0 {
            return Err("screen is empty".into());
        }
        let mut scroll = 0i32;
        for _ in 0..count.max(1) {
            match name {
                "left" => self.col = self.col.saturating_sub(1),
                "right" => self.col = (self.col + 1).min(cols - 1),
                "up" => {
                    if self.row == 0 {
                        scroll -= 1;
                    } else {
                        self.row -= 1;
                    }
                }
                "down" => {
                    if self.row + 1 >= rows {
                        scroll += 1;
                    } else {
                        self.row += 1;
                    }
                }
                "line_start" => self.col = 0,
                "line_end" => self.col = last_text_col(g, self.row),
                "first_nonblank" => {
                    self.col = g[self.row]
                        .iter()
                        .position(|c| !c.trim().is_empty())
                        .unwrap_or(0)
                }
                "page_up" => {
                    scroll -= rows as i32;
                }
                "page_down" => {
                    scroll += rows as i32;
                }
                "top" => self.row = 0,
                "bottom" => self.row = rows - 1,
                "history_top" => {
                    scroll = i32::MIN / 2;
                    self.row = 0;
                }
                "history_bottom" => {
                    scroll = i32::MAX / 2;
                    self.row = rows - 1;
                }
                "word_next" => {
                    // Skip the rest of this word, then blanks (crossing lines), to the next word.
                    let total = rows * cols;
                    let at = |i: usize| class(&g[i / cols][i % cols]);
                    let mut i = self.row * cols + self.col;
                    let start = at(i);
                    if start != 0 {
                        while i + 1 < total && at(i) == start && !(i + 1).is_multiple_of(cols) {
                            i += 1;
                        }
                        if at(i) == start {
                            i += 1;
                        }
                    }
                    while i < total && at(i) == 0 {
                        i += 1;
                    }
                    let i = i.min(total - 1);
                    (self.row, self.col) = (i / cols, i % cols);
                }
                "word_prev" => {
                    let (mut r, mut c) = (self.row, self.col);
                    loop {
                        if c == 0 {
                            if r == 0 {
                                break;
                            }
                            r -= 1;
                            c = cols - 1;
                        } else {
                            c -= 1;
                        }
                        if class(&g[r][c]) != 0 {
                            break;
                        }
                    }
                    let k = class(&g[r][c]);
                    while c > 0 && class(&g[r][c - 1]) == k && k != 0 {
                        c -= 1;
                    }
                    (self.row, self.col) = (r, c);
                }
                "paragraph_next" => {
                    let mut r = self.row;
                    while r + 1 < rows && !blank(g, r) {
                        r += 1;
                    }
                    while r + 1 < rows && blank(g, r) {
                        r += 1;
                    }
                    self.row = r;
                    self.col = 0;
                }
                "paragraph_prev" => {
                    let mut r = self.row;
                    while r > 0 && !blank(g, r) {
                        r -= 1;
                    }
                    while r > 0 && blank(g, r) {
                        r -= 1;
                    }
                    self.row = r;
                    self.col = 0;
                }
                other => return Err(format!("unknown motion {other}")),
            }
        }
        self.col = self.col.min(cols - 1);
        Ok(Moved { scroll })
    }

    /// Keeps the cursor and the anchor inside a screen that may have shrunk; an anchor whose row
    /// is gone is dropped.
    pub(crate) fn clamp_to(&mut self, g: &[Vec<String>]) {
        self.row = self.row.min(g.len().saturating_sub(1));
        if self.anchor.is_some_and(|(r, _)| r >= g.len()) {
            self.anchor = None;
        }
    }

    /// Finds `q` after the cursor (or before, when backward); moves there.
    pub(crate) fn search(&mut self, g: &[Vec<String>], q: &str, backward: bool) -> bool {
        if q.is_empty() {
            return false;
        }
        // Row text with a byte-offset -> column map.
        let line = |r: usize| -> (String, Vec<usize>) {
            let mut s = String::new();
            let mut map = vec![];
            for (ci, c) in g[r].iter().enumerate() {
                for _ in 0..c.len() {
                    map.push(ci);
                }
                s.push_str(c);
            }
            (s, map)
        };
        let n = g.len();
        let here = (self.row, self.col);
        let order: Vec<usize> = if backward {
            (0..n).rev().collect()
        } else {
            (0..n).collect()
        };
        let mut best: Option<(usize, usize)> = None;
        for r in order {
            let (s, map) = line(r);
            let mut hits: Vec<usize> = s
                .match_indices(q)
                .filter_map(|(i, _)| map.get(i).copied())
                .collect();
            if backward {
                hits.reverse();
            }
            for c in hits {
                let after = (r, c) > here;
                let before = (r, c) < here;
                if (!backward && after) || (backward && before) {
                    best = Some((r, c));
                    break;
                }
            }
            if best.is_some() {
                break;
            }
        }
        // Wrap around once.
        if best.is_none() {
            'w: for r in 0..n {
                let (s, map) = line(r);
                if let Some((i, _)) = s.match_indices(q).next()
                    && let Some(&c) = map.get(i)
                {
                    best = Some((r, c));
                    break 'w;
                }
            }
        }
        if let Some((r, c)) = best {
            (self.row, self.col) = (r, c);
            true
        } else {
            false
        }
    }

    /// The selected text, or from the cursor to end of line when `to_eol`.
    pub(crate) fn text(&self, g: &[Vec<String>], to_eol: bool) -> String {
        let join = |r: usize, a: usize, b: usize| -> String {
            // The screen may have shrunk since the cursor or anchor were set (HNA-05).
            let Some(line) = g.get(r) else {
                return String::new();
            };
            let b = b.min(line.len().saturating_sub(1));
            let s: String = if a > b {
                String::new()
            } else {
                line[a..=b].concat()
            };
            s.trim_end().to_string()
        };
        if to_eol {
            return join(self.row, self.col, g.get(self.row).map_or(0, Vec::len));
        }
        let Some(a) = self.anchor else {
            return join(self.row, self.col, self.col);
        };
        let (s, e) = if a <= (self.row, self.col) {
            (a, (self.row, self.col))
        } else {
            ((self.row, self.col), a)
        };
        let width = g.first().map_or(0, |r| r.len());
        let lines: Vec<String> = match self.sel {
            Sel::Line => (s.0..=e.0).map(|r| join(r, 0, width)).collect(),
            Sel::Rect => {
                let (c0, c1) = (a.1.min(self.col), a.1.max(self.col));
                (s.0..=e.0).map(|r| join(r, c0, c1)).collect()
            }
            Sel::Char => (s.0..=e.0)
                .map(|r| {
                    let from = if r == s.0 { s.1 } else { 0 };
                    let to = if r == e.0 { e.1 } else { width };
                    join(r, from, to)
                })
                .collect(),
        };
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(lines: &[&str]) -> Vec<Vec<String>> {
        let w = lines.iter().map(|l| l.chars().count()).max().unwrap();
        lines
            .iter()
            .map(|l| format!("{l:<w$}").chars().map(|c| c.to_string()).collect())
            .collect()
    }

    #[test]
    fn words_lines_and_scrolling() {
        let gr = g(&["foo bar.baz", "", "next para"]);
        let mut m = CopyMode::new(0, 0);
        m.motion(&gr, "word_next", 1).unwrap();
        assert_eq!((m.row, m.col), (0, 4));
        m.motion(&gr, "word_next", 1).unwrap();
        assert_eq!((m.row, m.col), (0, 7), "punctuation is its own word");
        m.motion(&gr, "word_prev", 1).unwrap();
        assert_eq!(m.col, 4);
        m.motion(&gr, "line_end", 1).unwrap();
        assert_eq!(m.col, 10);
        m.motion(&gr, "paragraph_next", 1).unwrap();
        assert_eq!(m.row, 2);
        let up = m.motion(&gr, "top", 1).map(|x| x.scroll).unwrap();
        assert_eq!((m.row, up), (0, 0));
        assert_eq!(
            m.motion(&gr, "up", 3).unwrap().scroll,
            -3,
            "past the top scrolls history"
        );
        assert!(m.motion(&gr, "sideways", 1).is_err());
    }

    #[test]
    fn a_held_anchor_is_clamped_only_for_the_view() {
        let gr = g(&["one", "two", "three"]);
        let held = Held::at(&gr, 10, 1, 2, false);
        assert_eq!((held.line, held.text.as_str()), (11, "two"));
        assert_eq!(held.above.as_deref(), Some("one"));
        assert_eq!(held.project(10, 3, 5, false), (1, 2));
        assert_eq!(held.project(9, 3, 5, false), (2, 2));
        // Scrolled away: the nearest edge, the whole of the lines shown; a block keeps its column.
        assert_eq!(held.project(20, 3, 5, false), (0, 0));
        assert_eq!(held.project(20, 3, 5, true), (0, 2));
        assert_eq!(held.project(0, 3, 5, false), (2, 4));
        assert_eq!(held.project(0, 3, 5, true), (2, 2));
        // And back: nothing was lost.
        assert_eq!(held.project(10, 3, 5, false), (1, 2));
    }

    #[test]
    fn a_held_anchor_is_found_again_by_its_text() {
        let held = Held {
            line: 5,
            col: 0,
            alt: false,
            text: "b".into(),
            above: Some("a".into()),
        };
        // Older lines dropped: it moved up, and a lookalike without the line above is passed by.
        assert_eq!(held.find(&["a", "b", "x", "b", "y"], 2), Some(3));
        assert_eq!(held.find(&["x", "y", "z", "w", "v", "a", "b"], 0), Some(6));
        assert_eq!(held.find(&["x", "b"], 0), None);
        assert_eq!(held.find(&[], 0), None);
    }

    #[test]
    fn selections_swap_search_and_yank() {
        let gr = g(&["alpha beta", "gamma delta", "eps"]);
        let mut m = CopyMode::new(0, 6);
        m.anchor = Some((0, 6));
        m.row = 1;
        m.col = 4;
        assert_eq!(m.text(&gr, false), "beta\ngamma");
        m.sel = Sel::Line;
        assert_eq!(m.text(&gr, false), "alpha beta\ngamma delta");
        m.sel = Sel::Rect;
        assert_eq!(m.text(&gr, false), "a b\na d");
        (m.row, m.col) = (0, 6);
        m.anchor = None;
        assert_eq!(m.text(&gr, true), "beta");
        assert!(m.search(&gr, "delta", false));
        assert_eq!((m.row, m.col), (1, 6));
        assert!(m.search(&gr, "alpha", false), "wraps");
        assert!(!m.search(&gr, "zzz", true));
    }
}

#[cfg(test)]
mod shrink_tests {
    use super::*;

    #[test]
    fn a_shrunk_screen_drops_the_anchor_and_never_panics() {
        // HNA-05
        let wide: Vec<Vec<String>> = (0..5)
            .map(|_| "abcdef".chars().map(|c| c.to_string()).collect())
            .collect();
        let mut m = CopyMode::new(4, 5);
        m.anchor = Some((4, 0));
        let small = &wide[..2];
        m.clamp_to(small);
        assert_eq!(m.anchor, None);
        assert!(m.text(small, false).len() <= 6);
        // Even unclamped, a row past the end yields no text instead of a panic.
        let mut m = CopyMode::new(4, 5);
        m.anchor = Some((3, 0));
        let _ = m.text(small, false);
        let _ = m.text(small, true);
    }
}
