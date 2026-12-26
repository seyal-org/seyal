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
    pub anchor: Option<(usize, usize)>,
    pub sel: Sel,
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

    /// Moves the selection anchor with the content when the viewport scrolls by `delta` rows
    /// (positive = scrolled up toward history, so content shifts down). The cursor stays pinned to
    /// its viewport row, but the anchor is fixed to a piece of text, so without this a scrolled
    /// selection would copy the wrong lines. Clamped into the current `rows`.
    pub(crate) fn shift_anchor(&mut self, delta: i64, rows: usize) {
        if delta == 0 || rows == 0 {
            return;
        }
        if let Some((r, c)) = self.anchor {
            let nr = (r as i64 + delta).clamp(0, rows as i64 - 1) as usize;
            self.anchor = Some((nr, c));
        }
    }

    pub(crate) fn swap_ends(&mut self) {
        if let Some(a) = self.anchor {
            self.anchor = Some((self.row, self.col));
            (self.row, self.col) = a;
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
    fn anchor_follows_content_when_the_view_scrolls() {
        let mut m = CopyMode::new(0, 3);
        m.anchor = Some((2, 1));
        // Scroll up two rows: content shifts down, so the anchor row rises by two.
        m.shift_anchor(2, 5);
        assert_eq!(m.anchor, Some((4, 1)));
        // A further scroll clamps the anchor into the viewport instead of running off the end.
        m.shift_anchor(3, 5);
        assert_eq!(m.anchor, Some((4, 1)));
        // With no anchor there is nothing to move.
        m.anchor = None;
        m.shift_anchor(-1, 5);
        assert_eq!(m.anchor, None);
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
        m.swap_ends();
        assert_eq!((m.row, m.col), (0, 6));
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
