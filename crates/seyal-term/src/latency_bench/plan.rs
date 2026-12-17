//! Trial scheduling and the typed fixture: which keys are posted, how long to wait between
//! trials, and how the final screen is checked against the known ASCII sequence.

/// The character posted (then erased) in every timed trial.
pub(crate) const TRIAL_CHAR: char = 'x';
/// The key code that erases the trial character again so the cursor cell never moves.
pub(crate) const BACKSPACE_KEYCODE: u16 = 51;
/// Typed after the trials to prove no key was lost, reordered or duplicated.
pub(crate) const VERIFY_SEQUENCE: &str = "seyal-latency-0123456789 abcdefghijklmnopqrstuvwxyz";
pub(crate) const MAX_TRIALS: usize = 2000;
const MIN_GAP_MS: u64 = 180;
const MAX_GAP_MS: u64 = 420;

/// The idle gap before each trial: deterministic for a seed (a result can be reproduced) but
/// jittered, so trials do not lock onto the display refresh phase. `None` for 0 or too many trials.
pub(crate) fn schedule(trials: usize, seed: u64) -> Option<Vec<u64>> {
    if trials == 0 || trials > MAX_TRIALS {
        return None;
    }
    let mut state = seed | 1;
    Some(
        (0..trials)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                MIN_GAP_MS + state % (MAX_GAP_MS - MIN_GAP_MS + 1)
            })
            .collect(),
    )
}

/// The US-layout virtual key code of an ASCII character the fixture uses (lowercase letters,
/// digits, space, `-`). The posted event also carries the character itself, so a different
/// layout still types the same text.
pub(crate) fn keycode(ch: char) -> Option<u16> {
    const LETTERS: [u16; 26] = [
        0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16,
        6,
    ];
    const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
    match ch {
        'a'..='z' => LETTERS.get(ch as usize - 'a' as usize).copied(),
        '0'..='9' => DIGITS.get(ch as usize - '0' as usize).copied(),
        ' ' => Some(49),
        '-' => Some(27),
        _ => None,
    }
}

/// Outcome of comparing the final screen with what was typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verification {
    pub(crate) ok: bool,
    pub(crate) expected: String,
    pub(crate) found: String,
    pub(crate) reason: Option<String>,
}

/// The last non-empty row that starts with the prompt, plus every non-empty row after it (the
/// continuation rows of a command line that wrapped), must read as the prompt followed by exactly
/// `sequence`. Blanks before the first typed character are ignored (the sequence starts with a
/// non-blank; at a window as wide as the trimmed prompt the shell's own blank wraps to the next
/// row). The screen text has one line per terminal row with no wrap markers and trailing blanks
/// trimmed, so the rows are joined as given (leading blanks of a continuation row are kept) and
/// the joined text must either equal `sequence` exactly, or equal it with some of its spaces
/// removed where each removed space sits exactly at a row break (the row ended with that space
/// and it was trimmed). A lost, doubled or extra space inside the text, and any lost, reordered,
/// duplicated or extra character, fails. A space typed after the last character, or in the last
/// column of a row, is trimmed by the screen text and cannot be seen, so it is not detected.
pub(crate) fn verify_typed(screen_text: &str, prompt: &str, sequence: &str) -> Verification {
    const FOUND_LIMIT: usize = 200;
    let prompt = prompt.trim_end();
    let rows: Vec<&str> = screen_text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect();
    let start = rows.iter().rposition(|row| row.starts_with(prompt));
    // The joined typed text and the char indices in it where a row break falls.
    let (found_full, breaks) = start.map_or_else(Default::default, |i| {
        let mut joined: Vec<char> = rows[i][prompt.len()..].chars().collect();
        let mut breaks = Vec::new();
        for row in &rows[i + 1..] {
            breaks.push(joined.len());
            joined.extend(row.chars());
        }
        let lead = joined.iter().take_while(|c| **c == ' ').count();
        joined.drain(..lead);
        let breaks = breaks
            .into_iter()
            .map(|b| b.saturating_sub(lead))
            .collect::<Vec<usize>>();
        (joined, breaks)
    });
    let found_full: String = found_full.into_iter().collect();
    let reason = match start {
        Some(_) if matches_with_trimmed_breaks(&found_full, sequence, &breaks) => None,
        Some(_) => Some("the typed text differs from the sequence that was sent".to_string()),
        None => Some("no screen line starts with the prompt".to_string()),
    };
    let found = match start {
        Some(_) => format!("{prompt} {found_full}")
            .chars()
            .take(FOUND_LIMIT)
            .collect(),
        None => rows
            .last()
            .copied()
            .unwrap_or("")
            .chars()
            .take(FOUND_LIMIT)
            .collect(),
    };
    Verification {
        ok: reason.is_none(),
        expected: format!("{prompt} {sequence}"),
        found,
        reason,
    }
}

/// True when `joined` is `sequence`, except that a space of `sequence` may be missing where a
/// row break falls at that index of `joined`.
fn matches_with_trimmed_breaks(joined: &str, sequence: &str, breaks: &[usize]) -> bool {
    let joined: Vec<char> = joined.chars().collect();
    let sequence: Vec<char> = sequence.chars().collect();
    let (mut i, mut j) = (0, 0);
    while i < sequence.len() {
        if j < joined.len() && joined[j] == sequence[i] {
            i += 1;
            j += 1;
        } else if sequence[i] == ' ' && breaks.contains(&j) {
            i += 1;
        } else {
            return false;
        }
    }
    j == joined.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_is_deterministic_bounded_and_jittered() {
        let a = schedule(200, 7).expect("plan");
        assert_eq!(a, schedule(200, 7).expect("plan"));
        assert_ne!(a, schedule(200, 8).expect("plan"));
        assert!(a.iter().all(|g| (MIN_GAP_MS..=MAX_GAP_MS).contains(g)));
        assert!(a.iter().collect::<std::collections::BTreeSet<_>>().len() > 20);
    }

    #[test]
    fn schedule_rejects_empty_and_unbounded_runs() {
        assert!(schedule(0, 1).is_none());
        assert!(schedule(MAX_TRIALS + 1, 1).is_none());
        assert_eq!(
            schedule(MAX_TRIALS, 0).expect("seed 0 still works").len(),
            2000
        );
    }

    #[test]
    fn the_whole_fixture_has_key_codes() {
        assert!(VERIFY_SEQUENCE.chars().all(|c| keycode(c).is_some()));
        assert!(keycode(TRIAL_CHAR).is_some());
        assert_eq!(keycode('a'), Some(0));
        assert_eq!(keycode('z'), Some(6));
        assert_eq!(keycode('0'), Some(29));
        assert_eq!(keycode('A'), None);
    }

    #[test]
    fn key_codes_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for c in VERIFY_SEQUENCE.chars() {
            seen.insert(keycode(c));
        }
        let distinct: std::collections::BTreeSet<char> = VERIFY_SEQUENCE.chars().collect();
        assert_eq!(seen.len(), distinct.len());
    }

    #[test]
    fn typed_sequence_must_match_exactly() {
        let screen = "last login\n$ seyal-latency-0123456789 abcdefghijklmnopqrstuvwxyz   \n\n";
        assert!(verify_typed(screen, "$ ", VERIFY_SEQUENCE).ok);
        let lost = screen.replace("345", "35");
        let v = verify_typed(&lost, "$ ", VERIFY_SEQUENCE);
        assert!(!v.ok && v.reason.is_some());
        let leftover = screen.replace("$ s", "$ xs");
        assert!(!verify_typed(&leftover, "$ ", VERIFY_SEQUENCE).ok);
        let dup = screen.replace("45", "445");
        assert!(!verify_typed(&dup, "$ ", VERIFY_SEQUENCE).ok);
        assert!(!verify_typed("", "$ ", VERIFY_SEQUENCE).ok);
    }

    const LONG_PROMPT: &str = "Host-Name:~ user$ ";

    /// The prompt plus the sequence as one line, hard-wrapped every `width` chars with the
    /// trailing blank of each row trimmed, as the service reports it.
    fn wrapped(prompt: &str, sequence: &str, width: usize) -> String {
        let line: Vec<char> = format!("{prompt}{sequence}").chars().collect();
        line.chunks(width)
            .map(|c| c.iter().collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn wrapped_lines_verify_at_any_column() {
        for width in LONG_PROMPT.len()..=90 {
            let screen = format!("old\n{}\n\n", wrapped(LONG_PROMPT, VERIFY_SEQUENCE, width));
            let v = verify_typed(&screen, LONG_PROMPT, VERIFY_SEQUENCE);
            assert!(v.ok, "width {width}: {v:?}");
        }
    }

    #[test]
    fn wrap_at_the_blank_and_short_last_row_verify() {
        // Break exactly between '9' and the blank, and between the blank and 'a'.
        let head = format!("{LONG_PROMPT}seyal-latency-0123456789");
        let at_blank = format!("{head}\nabcdefghijklmnopqrstuvwxyz");
        assert!(verify_typed(&at_blank, LONG_PROMPT, VERIFY_SEQUENCE).ok);
        let after_blank = format!("{head} \nabcdefghijklmnopqrstuvwxyz");
        assert!(verify_typed(&after_blank, LONG_PROMPT, VERIFY_SEQUENCE).ok);
        // A four-character last row, as on a ~78 column window.
        let len = LONG_PROMPT.len() + VERIFY_SEQUENCE.len();
        let screen = wrapped(LONG_PROMPT, VERIFY_SEQUENCE, len - 4);
        assert_eq!(screen.lines().last(), Some("wxyz"));
        assert!(verify_typed(&screen, LONG_PROMPT, VERIFY_SEQUENCE).ok);
    }

    #[test]
    fn wrapped_corruption_fails_at_several_widths() {
        let corruptions = [
            VERIFY_SEQUENCE.replace("345", "35"),
            VERIFY_SEQUENCE.replace("345", "354"),
            VERIFY_SEQUENCE.replace("45", "445"),
            format!("{VERIFY_SEQUENCE}x"),
            format!("x{VERIFY_SEQUENCE}"),
            VERIFY_SEQUENCE.replace(' ', ""),
            VERIFY_SEQUENCE.replace(' ', "  "),
            format!(" {VERIFY_SEQUENCE}"),
            VERIFY_SEQUENCE.replace(' ', " x "),
        ];
        for width in [20, 26, 33, 40, 47, 55, 64, 78] {
            for seq in &corruptions {
                let screen = wrapped(LONG_PROMPT, seq, width);
                let v = verify_typed(&screen, LONG_PROMPT, VERIFY_SEQUENCE);
                // ` {SEQ}` is allowed (blanks before the first character are ignored). The
                // widths chosen never split the line at the space index (42 or 43 here), so a
                // break cannot legitimise the space corruptions.
                assert!(
                    !v.ok || seq.trim_start() == VERIFY_SEQUENCE,
                    "{width} {seq:?}"
                );
            }
        }
    }

    #[test]
    fn spaces_are_checked_exactly() {
        let line = |seq: &str| format!("$ {seq}\n");
        let ok = |screen: &str| verify_typed(screen, "$ ", VERIFY_SEQUENCE).ok;
        assert!(ok(&line(VERIFY_SEQUENCE)));
        // Lost, doubled and extra spaces fail.
        assert!(!ok(&line(&VERIFY_SEQUENCE.replace(' ', ""))));
        assert!(!ok(&line(&VERIFY_SEQUENCE.replace(' ', "  "))));
        assert!(!ok(&line(&VERIFY_SEQUENCE.replace("seyal", "seyal "))));
        assert!(!ok(&line(&VERIFY_SEQUENCE.replace("xyz", "x yz"))));
        assert!(!ok(&line(&format!("{VERIFY_SEQUENCE} z"))));
        // Lost space with a row break elsewhere fails; exactly at the space passes.
        let lost = VERIFY_SEQUENCE.replace(' ', "");
        let (a, b) = lost.split_at(5);
        assert!(!ok(&format!("$ {a}\n{b}\n")));
        let (a, b) = lost.split_at(VERIFY_SEQUENCE.find(' ').expect("space"));
        assert!(ok(&format!("$ {a}\n{b}\n")));
        // The space kept at the start of the next row passes; doubled there fails.
        assert!(ok(&format!("$ {a}\n {b}\n")));
        assert!(!ok(&format!("$ {a} \n  {b}\n")));
        // An extra row after the sequence fails.
        assert!(!ok(&format!("$ {VERIFY_SEQUENCE}\noutput\n")));
    }

    #[test]
    fn a_trimmed_prompt_verifies_when_the_window_is_as_narrow_as_it() {
        // The prompt as the service reads it (trailing blank trimmed) while the real screen
        // line carries the shell's blank, and sometimes several.
        let trimmed = LONG_PROMPT.trim_end();
        for blanks in [1, 3] {
            let real = format!("{trimmed}{}", " ".repeat(blanks));
            // Narrower windows split the prompt itself across rows, which is not supported.
            for width in trimmed.len()..=trimmed.len() + 3 {
                let screen = wrapped(&real, VERIFY_SEQUENCE, width);
                let v = verify_typed(&screen, trimmed, VERIFY_SEQUENCE);
                assert!(v.ok, "blanks {blanks} width {width}: {v:?}");
            }
        }
    }

    #[test]
    fn only_the_last_prompt_row_counts() {
        let good = wrapped(LONG_PROMPT, VERIFY_SEQUENCE, 40);
        let earlier_empty = format!("{}\n{good}", LONG_PROMPT.trim_end());
        assert!(verify_typed(&earlier_empty, LONG_PROMPT, VERIFY_SEQUENCE).ok);
        let later_empty = format!("{good}\n{}\n", LONG_PROMPT.trim_end());
        assert!(!verify_typed(&later_empty, LONG_PROMPT, VERIFY_SEQUENCE).ok);
        let earlier_bad = format!("{LONG_PROMPT}junk\n{good}");
        assert!(verify_typed(&earlier_bad, LONG_PROMPT, VERIFY_SEQUENCE).ok);
    }

    #[test]
    fn no_prompt_row_fails() {
        let v = verify_typed("hello\nworld", LONG_PROMPT, VERIFY_SEQUENCE);
        assert!(!v.ok && v.reason.is_some());
        assert!(!verify_typed(VERIFY_SEQUENCE, LONG_PROMPT, VERIFY_SEQUENCE).ok);
    }
}
