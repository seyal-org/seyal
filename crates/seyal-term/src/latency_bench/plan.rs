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

/// The last non-empty screen line must be the prompt followed by exactly `sequence` (blanks
/// between them are ignored: a screen read may trim them). Anything extra (a leftover trial
/// character, a duplicate) or missing (a lost or reordered key) fails.
pub(crate) fn verify_typed(screen_text: &str, prompt: &str, sequence: &str) -> Verification {
    let prompt = prompt.trim_end();
    let found = screen_text
        .lines()
        .map(str::trim_end)
        .rfind(|line| !line.is_empty())
        .unwrap_or("")
        .to_string();
    let typed = found.strip_prefix(prompt).map(str::trim_start);
    let reason = match typed {
        Some(typed) if typed == sequence => None,
        Some(_) => Some("the typed text differs from the sequence that was sent".to_string()),
        None => Some("the last screen line does not start with the prompt".to_string()),
    };
    Verification {
        ok: reason.is_none(),
        expected: format!("{prompt} {sequence}"),
        found,
        reason,
    }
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
}
