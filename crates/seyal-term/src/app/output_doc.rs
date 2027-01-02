//! The text of one command's output as the Open Output view holds it: cleaned, wrapped to a
//! number of cells, selectable and searchable. Pure: it knows no window, pane or session.
//!
//! Positions are `(line, byte)` with the byte on a character boundary. Nothing is interpreted:
//! control and hidden characters are removed and tabs become spaces.

/// A place in the text: a line and a byte offset in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Pos {
    pub line: usize,
    pub byte: usize,
}

/// One screen row of a wrapped line: bytes `from..to` of line `line`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seg {
    pub line: usize,
    pub from: usize,
    pub to: usize,
}

/// A hit of a search: a range of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub line: usize,
    pub from: usize,
    pub to: usize,
}

/// The most hits one search keeps; the count then says "more than".
pub(super) const MAX_HITS: usize = 5000;
const TAB: usize = 4;

#[derive(Debug, Default)]
pub(super) struct Doc {
    lines: Vec<String>,
}

/// How many cells a character takes: 0 for combining marks and joiners, 2 for wide and emoji.
pub(super) fn cells(c: char) -> usize {
    let u = c as u32;
    if u < 0x300 {
        return 1;
    }
    match u {
        0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F | 0x20D0..=0x20FF => 0,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F680..=0x1F6FF
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || seyal_protocol::text::is_invisible(c)
}

/// One line with controls and hidden characters removed and tabs as spaces.
fn clean_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            out.push_str(&" ".repeat(TAB));
        } else if !hidden(c) {
            out.push(c);
        }
    }
    out
}

impl Doc {
    /// `text` as Core read it: lines split at line breaks, a final break ending the last line.
    pub(super) fn new(text: &str) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let body = text.strip_suffix('\n').unwrap_or(&text);
        let lines = if text.is_empty() {
            Vec::new()
        } else {
            body.split('\n').map(clean_line).collect()
        };
        Self { lines }
    }

    pub(super) fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub(super) fn line(&self, i: usize) -> &str {
        self.lines.get(i).map_or("", String::as_str)
    }

    /// The end of the text.
    pub(super) fn end(&self) -> Pos {
        let line = self.lines.len().saturating_sub(1);
        Pos {
            line,
            byte: self.line(line).len(),
        }
    }

    /// Cuts every line into rows of at most `cols` cells (one character at least per row).
    pub(super) fn layout(&self, cols: usize) -> Vec<Seg> {
        let cols = cols.max(1);
        let mut segs = Vec::with_capacity(self.lines.len());
        for (line, text) in self.lines.iter().enumerate() {
            let mut from = 0;
            let mut used = 0;
            for (at, c) in text.char_indices() {
                let w = cells(c);
                if used + w > cols && at > from {
                    segs.push(Seg {
                        line,
                        from,
                        to: at,
                    });
                    from = at;
                    used = 0;
                }
                used += w;
            }
            segs.push(Seg {
                line,
                from,
                to: text.len(),
            });
        }
        segs
    }

    /// The row of `segs` that holds `pos` (the last row of its line at the line's end).
    pub(super) fn row_of(segs: &[Seg], pos: Pos) -> usize {
        let first = segs.partition_point(|s| s.line < pos.line);
        let last = segs.partition_point(|s| s.line <= pos.line);
        if first == last {
            return first.min(segs.len().saturating_sub(1));
        }
        (first..last)
            .find(|&i| pos.byte < segs[i].to)
            .unwrap_or(last - 1)
    }

    /// The position under cell column `col` of row `seg`.
    pub(super) fn pos_at(&self, seg: Seg, col: usize) -> Pos {
        let text = &self.line(seg.line)[seg.from..seg.to];
        let mut used = 0;
        for (at, c) in text.char_indices() {
            let w = cells(c);
            if col < used + w.max(1) && (w > 0 || col == used) {
                // The right half of a wide character still means that character.
                return Pos {
                    line: seg.line,
                    byte: seg.from + at,
                };
            }
            used += w;
        }
        Pos {
            line: seg.line,
            byte: seg.to,
        }
    }

    /// The cell column of byte `byte` in row `seg`.
    pub(super) fn col_of(&self, seg: Seg, byte: usize) -> usize {
        let to = byte.clamp(seg.from, seg.to);
        self.line(seg.line)[seg.from..to].chars().map(cells).sum()
    }

    /// The text from `a` to `b` (either order), lines joined with line breaks.
    pub(super) fn slice(&self, a: Pos, b: Pos) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if self.lines.is_empty() {
            return String::new();
        }
        let b = Pos {
            line: b.line.min(self.lines.len() - 1),
            byte: b.byte.min(self.line(b.line.min(self.lines.len() - 1)).len()),
        };
        if a.line == b.line {
            return self.line(a.line)[a.byte.min(b.byte)..b.byte].to_owned();
        }
        let mut out = self.line(a.line)[a.byte.min(self.line(a.line).len())..].to_owned();
        for i in a.line + 1..b.line {
            out.push('\n');
            out += self.line(i);
        }
        out.push('\n');
        out += &self.line(b.line)[..b.byte];
        out
    }

    /// All the text, lines joined with line breaks.
    pub(super) fn all(&self) -> String {
        self.lines.join("\n")
    }

    /// Every place `query` occurs, ignoring case, in order; at most `MAX_HITS`.
    pub(super) fn find(&self, query: &str) -> Vec<Hit> {
        let needle: Vec<char> = query.chars().map(fold).collect();
        let mut hits = Vec::new();
        if needle.is_empty() {
            return hits;
        }
        for (line, text) in self.lines.iter().enumerate() {
            let hay: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, fold(c))).collect();
            let mut i = 0;
            while i + needle.len() <= hay.len() {
                if hay[i..i + needle.len()]
                    .iter()
                    .map(|(_, c)| *c)
                    .eq(needle.iter().copied())
                {
                    let to = hay
                        .get(i + needle.len())
                        .map_or(text.len(), |(at, _)| *at);
                    hits.push(Hit {
                        line,
                        from: hay[i].0,
                        to,
                    });
                    if hits.len() >= MAX_HITS {
                        return hits;
                    }
                    i += needle.len();
                } else {
                    i += 1;
                }
            }
        }
        hits
    }
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}
