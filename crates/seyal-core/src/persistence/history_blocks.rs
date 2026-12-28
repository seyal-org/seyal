//! History presentation markers. The position-based test model below covers the earlier draft.

#[cfg(test)]
use serde::{Deserialize, Serialize};

/// The most line records held for all blocks together; past it the oldest blocks keep only
/// their marks, which is what finds them.
#[cfg(test)]
pub(crate) const MAX_HELD_LINES: usize = 100_000;

/// The fewest lines of a block, in order at the very top, that are taken once both its marks
/// are gone from a history at its limit.
#[cfg(test)]
const RUN: usize = 3;

/// The rows a mark's own wrapped remainder may add to a block.
#[cfg(test)]
const MARK_ROWS: usize = 3;

/// How a mark starts. A line that starts so anywhere else is no mark, and is not put on a screen
/// or saved as one.
const MARKS: [&str; 3] = [
    "── restored history:",
    "── end of restored history",
    "— reconnected ",
];

/// A visible reference code for each displayed history block.
pub(crate) fn tag() -> String {
    crate::security::token::random_hex(3).unwrap_or_else(|_| {
        // Without the system's randomness: still different each time.
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!(
            "{:06x}",
            line_of(&format!("{n} {}", crate::platform::now_ms())) & 0xff_ffff
        )
    })
}

/// `line`, made not to be a mark when it is shaped like one.
pub(crate) fn unmarked(line: &str) -> String {
    let text = line.trim_start();
    if !MARKS.iter().any(|mark| text.starts_with(mark)) {
        return line.to_owned();
    }
    line.replacen("──", "--", 1).replacen('—', "-", 1)
}

/// The line above restored lines starts with this.
pub(crate) fn head(tag: &str) -> String {
    format!("── restored history: #{tag},")
}

/// The line below restored lines starts with this.
pub(crate) fn foot(tag: &str) -> String {
    format!("── end of restored history #{tag};")
}

/// The line below the lines a Reconnect carried.
pub(crate) fn reconnected(time: &str, tag: &str) -> String {
    format!("— reconnected {time} · {tag} —")
}

#[cfg(test)]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum Mark {
    /// Restored history, between a line above and one below that carry this value.
    Restored(String),
    /// The lines a Reconnect carried, from the top down to its line (`None` once that has
    /// scrolled off a screen handed over).
    Above(Option<String>),
}

#[cfg(test)]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Screen {
    /// The history is at its limit: the oldest lines may have been pushed out.
    pub full: bool,
    /// `text` is the history and screen, not the other (full screen) screen.
    pub whole: bool,
    /// Lines have scrolled off the screen into the history.
    pub scrolled: bool,
}

#[cfg(test)]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Block {
    /// Whose lines they are.
    pub from: Vec<String>,
    pub mark: Mark,
    /// The most lines the block's inside takes.
    pub count: usize,
    /// What the lines read, in order, for a block whose marks are gone.
    pub lines: Vec<u64>,
    /// The order blocks were put; a save drops only one that was there before it read.
    #[serde(default)]
    pub seq: u64,
    /// Handed over with a screen: what was above it is gone, as from a history at its limit.
    #[serde(default)]
    pub trimmed: bool,
}

/// One number per text, the same in every build: a handoff passes them on.
pub(crate) fn line_of(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
impl Block {
    /// Takes the block out of `text`, the lines of `screen`. False when nothing of it is there.
    pub(crate) fn cut(&self, text: &mut Vec<String>, screen: &Screen) -> bool {
        let Some(range) = self.range(text, screen) else {
            return false;
        };
        text.drain(range);
        true
    }

    /// The rows that still belong to this block in the inherited screen.
    pub(crate) fn range(&self, text: &[String], screen: &Screen) -> Option<std::ops::Range<usize>> {
        let full = screen.whole && (screen.full || self.trimmed);
        match &self.mark {
            Mark::Restored(tag) => {
                self.between(text, &head(tag), &foot(tag), full, screen.scrolled)
            }
            // Its line had scrolled off the screen handed over, and all above it with it.
            Mark::Above(None) => None,
            Mark::Above(Some(line)) => {
                let at = text
                    .iter()
                    .position(|l| l == line)
                    // One further down than the block can reach is a program's.
                    .filter(|at| *at <= self.count);
                if let Some(at) = at {
                    return Some(0..at + 1);
                }
                // Its line is wiped. A wipe of the screen takes all of the block that had not
                // scrolled off, so only with scrolled lines is anything of it left, at the top.
                if screen.scrolled || full {
                    self.top_range(text, 1, screen.scrolled)
                } else {
                    None
                }
            }
        }
    }

    fn between(
        &self,
        text: &[String],
        head: &str,
        foot: &str,
        full: bool,
        scrolled: bool,
    ) -> Option<std::ops::Range<usize>> {
        let above = text.iter().position(|l| l.starts_with(head));
        if let Some(below) = text.iter().position(|l| l.starts_with(foot)) {
            // With the line above gone, the block's rest is the top of the text.
            let from = above.filter(|above| *above < below);
            let reaches = match from {
                Some(above) => below - above - 1 <= self.count,
                None => below <= self.count + MARK_ROWS,
            };
            if reaches {
                return Some(from.unwrap_or(0)..below + 1);
            }
        }
        if let Some(above) = above {
            let first = above + 1;
            return Some(above..first + self.run(text, first, Some(0)));
        }
        // If both marks are gone, only use a matching run when older screen rows dropped out.
        // A handoff already trimmed the rows above the block.
        let least = if self.trimmed && scrolled { 1 } else { RUN };
        if full {
            self.top_range(text, least, scrolled)
        } else {
            None
        }
    }

    /// How many lines from `at` are the block's, in order, from its line `first`.
    fn run(&self, text: &[String], at: usize, first: Option<usize>) -> usize {
        let first = first.unwrap_or(0);
        text.iter()
            .skip(at)
            .zip(self.lines.iter().skip(first))
            .take_while(|(line, held)| line_of(line) == **held)
            .count()
    }

    /// Takes a run of at least `least` of the block's lines at the very top, where the first
    /// line may be what is left of a wrapped one cut in two.
    fn top_range(
        &self,
        text: &[String],
        least: usize,
        scrolled: bool,
    ) -> Option<std::ops::Range<usize>> {
        let longest = |from: usize| {
            let top = text.get(from).map(|l| line_of(l));
            (0..self.lines.len())
                .filter(|at| Some(self.lines[*at]) == top)
                .map(|at| self.run(text, from, Some(at)))
                .max()
                .unwrap_or(0)
        };
        let (whole, cut) = (longest(0), longest(1));
        let end = if whole >= least {
            whole
        } else if scrolled && whole == 0 && cut >= least.max(RUN) {
            cut + 1
        } else {
            0
        };
        (end > 0).then_some(0..end)
    }
}

/// Keeps the line records of all blocks within [`MAX_HELD_LINES`], newest first.
#[cfg(test)]
pub(crate) fn bound<'a>(blocks: impl Iterator<Item = &'a mut Block>) {
    let mut blocks: Vec<&mut Block> = blocks.collect();
    blocks.sort_by_key(|b| std::cmp::Reverse(b.seq));
    let mut held = 0;
    for block in blocks {
        held += block.lines.len();
        if held > MAX_HELD_LINES {
            block.lines = Vec::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    fn restored(lines: &[&str]) -> Block {
        Block {
            from: vec!["s1".into()],
            mark: Mark::Restored("7".into()),
            count: lines.len(),
            lines: lines.iter().map(|l| line_of(l)).collect(),
            seq: 0,
            trimmed: false,
        }
    }

    fn screen(full: bool) -> Screen {
        Screen {
            full,
            whole: true,
            scrolled: false,
        }
    }

    const HEAD: &str = "── restored history: #7, 3 lines";
    const FOOT: &str = "── end of restored history #7; new shell output below ──";

    fn left(block: &Block, lines: &[&str]) -> (bool, Vec<String>) {
        let mut text = text(lines);
        let found = block.cut(&mut text, &screen(false));
        (found, text)
    }

    /// As from a history at its limit.
    fn left_full(block: &Block, lines: &[&str]) -> Vec<String> {
        let mut text = text(lines);
        block.cut(&mut text, &screen(true));
        text
    }

    #[test]
    fn a_block_goes_by_its_place_and_own_lines_that_read_the_same_stay() {
        let block = restored(&["a", "b", "c"]);
        let (found, kept) = left(&block, &["a", HEAD, "a", "b", "c", FOOT, "a", "b"]);
        assert!(found);
        assert_eq!(kept, text(&["a", "a", "b"]));
        // Another restore's marks are not this one's.
        let other = "── restored history: #8, 3 lines";
        assert!(!left(&block, &[other, "x"]).0);
    }

    #[test]
    fn a_line_above_that_scrolled_off_leaves_the_rest_at_the_top() {
        let block = restored(&["a", "b", "c"]);
        let (_, kept) = left(&block, &["b", "c", FOOT, "a", "b"]);
        assert_eq!(kept, text(&["a", "b"]));
        // A program prints the line above afterwards: its own.
        let (_, kept) = left(&block, &["c", FOOT, "own", HEAD, "a"]);
        assert_eq!(kept, text(&["own", HEAD, "a"]));
    }

    #[test]
    fn a_wiped_line_below_takes_only_the_run_in_order() {
        let block = restored(&["a", "b", "c"]);
        let (_, kept) = left(&block, &["o", HEAD, "a", "b", "own", "c"]);
        assert_eq!(kept, text(&["o", "own", "c"]));
        // The mark below, printed again far down by a program, does not reach back.
        let (_, kept) = left(&block, &[HEAD, "a", "own", "more", "yet", "and", FOOT]);
        assert_eq!(kept, text(&["own", "more", "yet", "and", FOOT]));
    }

    #[test]
    fn with_both_marks_gone_only_a_full_history_loses_a_run_at_the_top() {
        let block = restored(&["a", "b", "c", "d"]);
        for lines in [
            &["a", "b", "c", "own"][..],
            &["b", "c", "d"],
            &["own", "a", "b", "c"],
        ] {
            assert_eq!(left(&block, lines), (false, text(lines)));
        }
        assert_eq!(left_full(&block, &["b", "c", "d", "own"]), text(&["own"]));
        // Fewer than three, or further down, is the session's own.
        assert_eq!(
            left_full(&block, &["c", "d", "own"]),
            text(&["c", "d", "own"])
        );
        assert_eq!(
            left_full(&block, &["own", "a", "b", "c"]),
            text(&["own", "a", "b", "c"])
        );
    }

    #[test]
    fn a_reconnect_block_ends_at_its_line_and_no_further_than_it_reaches() {
        let line = "— reconnected 10:00 · abc —";
        let block = Block {
            mark: Mark::Above(Some(line.into())),
            ..restored(&["a", "b"])
        };
        assert_eq!(
            left(&block, &["a", "b", line, "a", line]).1,
            text(&["a", line])
        );
        assert_eq!(
            left(&block, &["own", "x", "y", line, "z"]).1,
            text(&["own", "x", "y", line, "z"])
        );
        // Its line wiped: with lines scrolled off, what is left stands at the top; without, a
        // wipe took all of it, and what reads like it is the session's own.
        let gone = ["a", "b", "own"];
        assert_eq!(left(&block, &gone).1, text(&gone));
        let mut lines = text(&["b", "own"]);
        let scrolled = Screen {
            scrolled: true,
            ..screen(false)
        };
        assert!(block.cut(&mut lines, &scrolled));
        assert_eq!(lines, text(&["own"]));
    }

    #[test]
    fn a_line_shaped_like_a_mark_is_made_none() {
        for line in [head("abc"), foot("abc"), reconnected("10:00", "abc")] {
            let made = unmarked(&line);
            assert!(!MARKS.iter().any(|m| made.starts_with(m)), "{made}");
            assert!(made.contains("abc"), "{made}");
        }
        assert_eq!(unmarked("a — reconnected b"), "a — reconnected b");
    }

    #[test]
    fn a_thousand_blocks_of_a_full_history_hold_a_fixed_number_of_lines() {
        let mut blocks: Vec<Block> = (0..1000)
            .map(|seq| Block {
                lines: (0..20_000).collect(),
                count: 20_000,
                seq,
                ..restored(&[])
            })
            .collect();
        // Put one by one, as restores come.
        for upto in 1..=blocks.len() {
            if upto % 100 == 0 || upto < 10 {
                bound(blocks[..upto].iter_mut());
            }
        }
        let held: usize = blocks.iter().map(|b| b.lines.len()).sum();
        assert!(held <= MAX_HELD_LINES, "{held}");
        assert_eq!(blocks[999].lines.len(), 20_000);
    }
}
