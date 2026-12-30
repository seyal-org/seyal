//! Where a review comment sits, and where it is now. Pure functions over file text; nothing here
//! locks, spawns or reads.
//!
//! A new-side comment is a block of lines: the block and the three lines either side of it are
//! hashed. An old-side comment points at removed lines, which have no place in the new file; its
//! anchor is the seam where they were (the lines left standing just before and just after).

use std::cell::OnceCell;

use super::sha_hex;

/// Lines of context either side of a block or a seam.
pub(super) const CONTEXT: usize = 3;
/// Candidate places examined for one anchor before it is given up as not unique.
const MAX_CANDIDATES: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
    Current,
    Moved,
    ChangedAround,
    Outdated,
}

impl State {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Moved => "moved",
            State::ChangedAround => "changed_around",
            State::Outdated => "outdated",
        }
    }
}

/// Where a comment is now. `line` is 1-based and is the stored one when the block is not found.
pub(super) struct Tracked {
    pub(super) state: State,
    pub(super) line: usize,
    pub(super) anchor: &'static str,
}

const ANCHOR_CURRENT: &str = "current";
const ANCHOR_MOVED: &str = "moved: the same hunk now sits at a different line";
const ANCHOR_CHANGED: &str = "line changed or gone since the checkpoint";
const ANCHOR_FILE_GONE: &str = "file gone since the checkpoint";
const ANCHOR_SEAM_MOVED: &str = "moved: the place these lines were removed from now sits elsewhere";
const ANCHOR_BACK: &str = "the removed lines are back";
const ANCHOR_SEAM_CHANGED: &str = "the lines around the removal changed or are gone";

fn hash(lines: &[&str]) -> String {
    sha_hex(&[&lines.join("\n")])
}

/// The hashes a new-side comment keeps about the `count` lines from 0-based `start`.
pub(super) struct Block {
    pub(super) head: String,
    pub(super) block: String,
    pub(super) ctx: String,
    /// Lines `ctx` covers: fewer than the full window near either end of the file.
    pub(super) ctx_n: usize,
}

fn window(lines: &[&str], start: usize, count: usize) -> (usize, usize) {
    (
        start.saturating_sub(CONTEXT),
        (start + count + CONTEXT).min(lines.len()),
    )
}

fn ctx_hash(lines: &[&str], start: usize, a: usize, b: usize) -> String {
    sha_hex(&[&lines[a..b].join("\n"), &(start - a).to_string()])
}

/// `start + count` must lie within `lines`.
pub(super) fn block(lines: &[&str], start: usize, count: usize) -> Block {
    let (a, b) = window(lines, start, count);
    Block {
        head: hash(&lines[start..=start]),
        block: hash(&lines[start..start + count]),
        ctx: ctx_hash(lines, start, a, b),
        ctx_n: b - a,
    }
}

/// Tracks a new-side block. In order: untouched where it was; found once, with its surroundings,
/// elsewhere; still where it was with its surroundings changed; else outdated. `heads` keeps the
/// hash of every line of this file, so many comments on one file hash it once.
pub(super) fn track_block(
    lines: Option<&[&str]>,
    line: usize,
    count: usize,
    want: &Block,
    heads: &OnceCell<Vec<String>>,
) -> Tracked {
    let at = |state, line, anchor| Tracked {
        state,
        line,
        anchor,
    };
    let Some(lines) = lines else {
        return at(State::Outdated, line, ANCHOR_FILE_GONE);
    };
    let start = line.saturating_sub(1);
    let fits = |i: usize| count > 0 && i.checked_add(count).is_some_and(|e| e <= lines.len());
    let in_place = fits(start) && hash(&lines[start..start + count]) == want.block;
    let unchanged = in_place && {
        let (a, b) = window(lines, start, count);
        ctx_hash(lines, start, a, b) == want.ctx
    };
    if unchanged {
        return at(State::Current, line, ANCHOR_CURRENT);
    }
    // Elsewhere the same lines are looked for, also those cut short by an end of the file when
    // the comment was made, so lines added there do not lose it.
    let lead = start.min(CONTEXT);
    let around = |i: usize| {
        let a = i.checked_sub(lead)?;
        let b = a
            .checked_add(want.ctx_n)
            .filter(|&b| b <= lines.len() && b >= i + count)?;
        Some(ctx_hash(lines, i, a, b) == want.ctx)
    };
    let heads = heads.get_or_init(|| lines.iter().map(|l| hash(&[l])).collect());
    let found: Vec<usize> = (0..lines.len())
        .filter(|&i| fits(i) && heads.get(i) == Some(&want.head))
        .take(MAX_CANDIDATES)
        .filter(|&i| hash(&lines[i..i + count]) == want.block && around(i) == Some(true))
        .take(2)
        .collect();
    if let [i] = found.as_slice()
        && *i != start
    {
        return at(State::Moved, i + 1, ANCHOR_MOVED);
    }
    if in_place {
        return at(State::ChangedAround, line, ANCHOR_CURRENT);
    }
    at(State::Outdated, line, ANCHOR_CHANGED)
}

/// The seam an old-side comment keeps. Positions are 0-based in the new file: the lines before
/// the removal end at `at`, the lines after it start `gap` lines later (replacement lines sit in
/// between).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Seam {
    pub(super) before: String,
    pub(super) before_n: usize,
    pub(super) after: String,
    pub(super) after_n: usize,
    pub(super) at: usize,
    pub(super) gap: usize,
    /// How often the removed block already stood in the gap when the comment was made.
    pub(super) had: usize,
}

/// One `@@ -a,b +c,d @@` header of a zero-context diff.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Hunk {
    pub(super) old: usize,
    pub(super) old_n: usize,
    pub(super) new: usize,
    pub(super) new_n: usize,
}

impl Hunk {
    /// 0-based index of the first new-side line after the lines before this hunk.
    fn new_start(self) -> usize {
        if self.new_n == 0 {
            self.new
        } else {
            self.new.saturating_sub(1)
        }
    }
}

pub(super) fn hunks(diff: &str) -> Vec<Hunk> {
    fn range(s: &str) -> Option<(usize, usize)> {
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    }
    diff.lines()
        .filter_map(|l| {
            let mut w = l.strip_prefix("@@ -")?.split(' ');
            let (old, old_n) = range(w.next()?)?;
            let (new, new_n) = range(w.next()?.strip_prefix('+')?)?;
            Some(Hunk {
                old,
                old_n,
                new,
                new_n,
            })
        })
        .collect()
}

fn occurrences(hay: &[&str], count: usize, block: &str) -> usize {
    if count == 0 || hay.len() < count {
        return 0;
    }
    (0..=hay.len() - count)
        .filter(|&i| hash(&hay[i..i + count]) == block)
        .count()
}

/// The seam for base lines `first..=last` (1-based), or `None` when the diff did not remove all
/// of them. `removed` is that block's text, `new` the new file.
pub(super) fn seam(
    hunks: &[Hunk],
    first: usize,
    last: usize,
    removed: &[&str],
    new: &[&str],
) -> Option<Seam> {
    let holding = |l: usize| {
        hunks
            .iter()
            .copied()
            .find(|h| h.old_n > 0 && l >= h.old && l < h.old + h.old_n)
    };
    if !(first..=last).all(|l| holding(l).is_some()) {
        return None;
    }
    let (a, b) = (holding(first)?, holding(last)?);
    let at = a.new_start().min(new.len());
    let after_at = (b.new_start() + b.new_n).clamp(at, new.len());
    let before = &new[at.saturating_sub(CONTEXT)..at];
    let after = &new[after_at..(after_at + CONTEXT).min(new.len())];
    Some(Seam {
        before: hash(before),
        before_n: before.len(),
        after: hash(after),
        after_n: after.len(),
        at,
        gap: after_at - at,
        had: occurrences(&new[at..after_at], removed.len(), &hash(removed)),
    })
}

/// Where the lines after the seam start, given that the lines before it end at `p`.
fn seam_end(lines: &[&str], s: &Seam, p: usize) -> Option<usize> {
    let last = (p + s.gap + CONTEXT).min(lines.len());
    let mut fits = (p..=last).filter(|&q| {
        if s.after_n == 0 {
            q == lines.len()
        } else {
            q + s.after_n <= lines.len() && hash(&lines[q..q + s.after_n]) == s.after
        }
    });
    let want = p + s.gap;
    fits.by_ref().min_by_key(|q| q.abs_diff(want))
}

/// Tracks a seam. Both sides must be found: a half match is outdated. `line` is the comment's
/// line in the base file, which never moves; `block` hashes the `count` removed lines.
pub(super) fn track_seam(
    lines: Option<&[&str]>,
    line: usize,
    count: usize,
    block: &str,
    s: &Seam,
) -> Tracked {
    let at = |state, anchor| Tracked {
        state,
        line,
        anchor,
    };
    let Some(lines) = lines else {
        return at(State::Outdated, ANCHOR_FILE_GONE);
    };
    let ends_before = |p: usize| {
        if s.before_n == 0 {
            p == 0
        } else {
            p >= s.before_n && p <= lines.len() && hash(&lines[p - s.before_n..p]) == s.before
        }
    };
    let judge = |p: usize, q: usize, state: State, anchor| {
        if occurrences(&lines[p..q], count, block) > s.had {
            at(State::Outdated, ANCHOR_BACK)
        } else {
            at(state, anchor)
        }
    };
    if ends_before(s.at)
        && let Some(q) = seam_end(lines, s, s.at)
    {
        return judge(s.at, q, State::Current, ANCHOR_CURRENT);
    }
    let found: Vec<(usize, usize)> = (0..=lines.len())
        .filter(|&p| ends_before(p))
        .take(MAX_CANDIDATES)
        .filter_map(|p| Some((p, seam_end(lines, s, p)?)))
        .take(2)
        .collect();
    match found.as_slice() {
        [(p, q)] => judge(*p, *q, State::Moved, ANCHOR_SEAM_MOVED),
        _ => at(State::Outdated, ANCHOR_SEAM_CHANGED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<&str> {
        s.lines().collect()
    }
    fn check(old: &str, new: &str, line: usize, count: usize) -> (State, usize) {
        let old = lines(old);
        let want = block(&old, line - 1, count);
        let t = track_block(Some(&lines(new)), line, count, &want, &OnceCell::new());
        (t.state, t.line)
    }

    const BODY: &str = "a1\na2\na3\nT1\nT2\nb1\nb2\nb3\n";

    #[test]
    fn a_block_is_current_moved_changed_around_or_outdated() {
        assert_eq!(check(BODY, BODY, 4, 2), (State::Current, 4));
        let shifted = format!("x\ny\n{BODY}");
        assert_eq!(check(BODY, &shifted, 4, 2), (State::Moved, 6));
        let near = BODY.replace("a3", "zz");
        assert_eq!(check(BODY, &near, 4, 2), (State::ChangedAround, 4));
        let rewritten = BODY.replace("T2", "zz");
        assert_eq!(check(BODY, &rewritten, 4, 2), (State::Outdated, 4));
        assert_eq!(check(BODY, "", 4, 2), (State::Outdated, 4));
    }

    #[test]
    fn a_moved_block_wins_over_the_same_text_left_at_the_old_line() {
        let old = "a\nb\nc\n}\nd\ne\nf\n";
        let new = "1\n2\n3\n}\n4\n5\n6\na\nb\nc\n}\nd\ne\nf\n";
        assert_eq!(check(old, new, 4, 1), (State::Moved, 11));
    }

    #[test]
    fn a_block_near_an_end_of_the_file_moves_when_lines_are_added_there() {
        assert_eq!(
            check("a\nb\nc\n", "new\na\nb\nc\n", 1, 1),
            (State::Moved, 2)
        );
        assert_eq!(
            check("a\nb\nc\n", "new\na\nb\nc\n", 2, 1),
            (State::Moved, 3)
        );
        assert_eq!(
            check("a\nb\nc\n", "a\nb\nc\nnew\n", 3, 1),
            (State::ChangedAround, 3)
        );
    }

    #[test]
    fn repeated_lines_and_edges_anchor_exactly() {
        let body = "}\n\n}\n\n}\n";
        for l in 1..=5 {
            assert_eq!(check(body, body, l, 1), (State::Current, l), "line {l}");
        }
        // Two identical homes: never a guess.
        let old = "a\nb\nc\nX\nd\ne\nf\n";
        let twice = format!("0\n{old}{old}");
        assert_eq!(check(old, &twice, 4, 1).0, State::Outdated);
    }

    fn old_side(base: &str, tree: &str, diff: &str, first: usize, last: usize, now: &str) -> State {
        let base = lines(base);
        let removed = &base[first - 1..last];
        let s = seam(&hunks(diff), first, last, removed, &lines(tree)).expect("removed");
        track_seam(Some(&lines(now)), first, removed.len(), &hash(removed), &s).state
    }

    #[test]
    fn removed_lines_are_tracked_by_the_seam_they_left() {
        let base = "a1\na2\na3\nX\nY\nb1\nb2\nb3\n";
        let tree = "a1\na2\na3\nb1\nb2\nb3\n";
        let diff = "@@ -4,2 +3,0 @@\n";
        let t = |now: &str| old_side(base, tree, diff, 4, 5, now);
        assert_eq!(t(tree), State::Current);
        assert_eq!(t(&format!("n\n{tree}")), State::Moved);
        assert_eq!(t(base), State::Outdated, "restored");
        assert_eq!(
            t(&tree.replace("a3", "zz")),
            State::Outdated,
            "half a match"
        );
        assert_eq!(
            t(&tree.replace("b1", "zz")),
            State::Outdated,
            "half a match"
        );
        assert_eq!(t(""), State::Outdated);
    }

    #[test]
    fn a_replacement_keeps_its_seam_until_the_old_lines_return() {
        let base = "a1\na2\na3\nX\nb1\nb2\nb3\n";
        let tree = "a1\na2\na3\nN1\nN2\nb1\nb2\nb3\n";
        let diff = "@@ -4 +4,2 @@\n";
        let t = |now: &str| old_side(base, tree, diff, 4, 4, now);
        assert_eq!(t(tree), State::Current);
        assert_eq!(
            t(&tree.replace("N2", "other")),
            State::Current,
            "the fix is inside the gap"
        );
        assert_eq!(t(base), State::Outdated);
        assert_eq!(t(&tree.replace("N2", "X")), State::Outdated);
    }

    #[test]
    fn removals_at_the_start_and_end_of_a_file_anchor() {
        let base = "X\nb1\nb2\n";
        assert_eq!(
            old_side(base, "b1\nb2\n", "@@ -1 +0,0 @@\n", 1, 1, "b1\nb2\n"),
            State::Current
        );
        let base = "a1\na2\nX\n";
        assert_eq!(
            old_side(base, "a1\na2\n", "@@ -3 +2,0 @@\n", 3, 3, "a1\na2\n"),
            State::Current
        );
        assert_eq!(
            old_side(base, "a1\na2\n", "@@ -3 +2,0 @@\n", 3, 3, base),
            State::Outdated
        );
    }

    #[test]
    fn lines_the_diff_kept_have_no_seam() {
        let new = lines("a\nb\n");
        assert!(seam(&hunks("@@ -3 +2,0 @@\n"), 2, 3, &["b", "c"], &new).is_none());
        assert_eq!(
            hunks("@@ -1,2 +1 @@ fn x()\n@@ -9 +8,3 @@\n"),
            [
                Hunk {
                    old: 1,
                    old_n: 2,
                    new: 1,
                    new_n: 1
                },
                Hunk {
                    old: 9,
                    old_n: 1,
                    new: 8,
                    new_n: 3
                }
            ]
        );
    }
}
