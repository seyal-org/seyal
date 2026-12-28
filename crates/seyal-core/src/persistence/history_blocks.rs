//! Where the lines other sessions put on a screen are, so that a save and a Reconnect leave them
//! out by position: never a line elsewhere for reading the same.

use serde::{Deserialize, Serialize};

/// The most line records held for all blocks together; past it the oldest blocks keep only
/// their marks, which is what finds them.
pub(crate) const MAX_HELD_LINES: usize = 100_000;

/// The line above restored lines starts with this.
pub(crate) fn head(restore: u64) -> String {
    format!("── restored history: #{restore},")
}

/// The line below restored lines starts with this.
pub(crate) fn foot(restore: u64) -> String {
    format!("── end of restored history #{restore};")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum Mark {
    /// Restored history, between a numbered line above and one below.
    Restored(u64),
    /// The lines a Reconnect carried, from the top down to its line: that line (`None` once it
    /// has scrolled off a screen handed over) and how many of the carried ones read the same.
    Above(Option<(String, usize)>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Block {
    /// Whose lines they are.
    pub from: Vec<String>,
    pub mark: Mark,
    /// The most lines the block's inside takes.
    pub count: usize,
    /// What the lines read, in order, for a block whose marks a program has wiped.
    pub lines: Vec<u64>,
    /// The order blocks were put; a save drops only one that was there before it read.
    #[serde(default)]
    pub seq: u64,
}

/// One number per text, the same in every build: a handoff passes them on.
pub(crate) fn line_of(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Block {
    /// Takes the block out of `text`, the lines of a screen. False when nothing of it is there.
    pub(crate) fn cut(&self, text: &mut Vec<String>) -> bool {
        match &self.mark {
            Mark::Restored(n) => self.cut_between(text, &head(*n), &foot(*n)),
            Mark::Above(_) => self.cut_at_line(text) || self.cut_run(text, 0, None),
        }
    }

    /// Takes a Reconnect's block out by its line. False without that line.
    pub(crate) fn cut_at_line(&self, text: &mut Vec<String>) -> bool {
        match &self.mark {
            Mark::Above(Some((separator, among))) => {
                let found = text
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| *l == separator)
                    .nth(*among)
                    .map(|(at, _)| at)
                    // One further down than the block can reach is a program's.
                    .filter(|at| *at <= self.count);
                found.map(|at| text.drain(..=at)).is_some()
            }
            _ => false,
        }
    }

    fn cut_between(&self, text: &mut Vec<String>, head: &str, foot: &str) -> bool {
        let above = text.iter().position(|l| l.starts_with(head));
        let below = text.iter().position(|l| l.starts_with(foot));
        if let Some(below) = below {
            // With the line above gone, the block's rest is the top of the text.
            let from = above.filter(|above| *above < below);
            if below - from.map_or(0, |a| a + 1) <= self.count {
                text.drain(from.unwrap_or(0)..=below);
                return true;
            }
        }
        match above {
            Some(above) => {
                text.remove(above);
                self.cut_run(text, above, Some(0));
                true
            }
            None => self.cut_run(text, 0, None),
        }
    }

    /// Takes the run of the block's lines that starts at `at`, in order, from its line `first`
    /// (`None`: from wherever the line at `at` stands in the block).
    fn cut_run(&self, text: &mut Vec<String>, at: usize, first: Option<usize>) -> bool {
        let Some(start) = text.get(at).map(|l| line_of(l)) else {
            return false;
        };
        let Some(first) = first.or_else(|| self.lines.iter().position(|l| *l == start)) else {
            return false;
        };
        let run = text[at..]
            .iter()
            .zip(self.lines.iter().skip(first))
            .take_while(|(line, held)| line_of(line) == **held)
            .count();
        text.drain(at..at + run);
        run > 0
    }
}

/// Keeps the line records of all blocks within [`MAX_HELD_LINES`], newest first.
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
            mark: Mark::Restored(7),
            count: lines.len(),
            lines: lines.iter().map(|l| line_of(l)).collect(),
            seq: 0,
        }
    }

    const HEAD: &str = "── restored history: #7, 3 lines";
    const FOOT: &str = "── end of restored history #7; new shell output below ──";

    fn left(block: &Block, lines: &[&str]) -> (bool, Vec<String>) {
        let mut text = text(lines);
        let found = block.cut(&mut text);
        (found, text)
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
        // Both marks gone: a run at the top, never one further down.
        assert_eq!(left(&block, &["b", "c", "own"]).1, text(&["own"]));
        assert!(!left(&block, &["own", "a", "b", "c"]).0);
    }

    #[test]
    fn a_reconnect_block_ends_at_its_line_and_no_further_than_it_reaches() {
        let block = Block {
            mark: Mark::Above(Some(("— reconnected 10:00 —".into(), 0))),
            ..restored(&["a", "b"])
        };
        let line = "— reconnected 10:00 —";
        assert_eq!(
            left(&block, &["a", "b", line, "a", line]).1,
            text(&["a", line])
        );
        assert_eq!(
            left(&block, &["own", "x", "y", line, "z"]).1,
            text(&["own", "x", "y", line, "z"])
        );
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
