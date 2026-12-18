//! Pleasant default names for new workspaces ("sunlit-canyon"), unique among the taken ones.
//! The word lists are data: these are the defaults, and `ui.workspace_name_adjectives` and
//! `ui.workspace_name_nouns` replace them.

use std::collections::HashSet;

pub(crate) const ADJECTIVES: &[&str] = &[
    "sunlit", "quiet", "amber", "north", "velvet", "brisk", "lunar", "mellow", "coral", "silver",
    "gentle", "bright", "calm", "cedar", "dusky", "eager", "fresh", "golden", "hidden", "indigo",
    "jolly", "keen", "lively", "misty", "noble", "opal", "placid", "rustic", "serene", "tidy",
    "umber", "vivid", "warm", "wild", "zesty",
];
pub(crate) const NOUNS: &[&str] = &[
    "canyon", "harbor", "meadow", "lantern", "summit", "orchard", "ember", "tide", "grove", "atlas",
    "bridge", "brook", "cabin", "delta", "dune", "fjord", "glade", "haven", "island", "lagoon",
    "mesa", "oasis", "pine", "quarry", "ridge", "shore", "thicket", "valley", "willow", "yard",
];

/// Splits a comma-separated setting into trimmed, non-empty words without control characters.
pub(crate) fn words(setting: &str) -> Vec<String> {
    setting
        .split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty() && w.len() <= 24 && !w.chars().any(char::is_control))
        .map(str::to_owned)
        .collect()
}

/// An "adjective-noun" name not in `taken`, picked from `seed`. When every pair is taken a
/// number is appended.
pub(crate) fn generate(
    taken: &HashSet<&str>,
    adjectives: &[String],
    nouns: &[String],
    seed: u64,
) -> String {
    let default_a: Vec<String> = ADJECTIVES.iter().map(|w| (*w).to_owned()).collect();
    let default_n: Vec<String> = NOUNS.iter().map(|w| (*w).to_owned()).collect();
    let a = if adjectives.is_empty() { &default_a } else { adjectives };
    let n = if nouns.is_empty() { &default_n } else { nouns };
    let pairs = a.len() * n.len();
    // A cheap mix so neighbouring seeds do not give neighbouring names.
    let start = (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 11) as usize;
    for step in 0..pairs {
        let i = (start + step * 7919) % pairs;
        let name = format!("{}-{}", a[i / n.len()], n[i % n.len()]);
        if !taken.contains(name.as_str()) {
            return name;
        }
    }
    let base = format!("{}-{}", a[start % a.len()], n[start % n.len()]);
    (2..)
        .map(|k| format!("{base}-{k}"))
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_two_words_and_never_one_already_taken() {
        let mut taken = HashSet::new();
        let mut made = Vec::new();
        for seed in 0..200 {
            let name = generate(&taken, &[], &[], seed);
            assert!(!taken.contains(name.as_str()));
            assert_eq!(name.matches('-').count(), 1, "{name}");
            made.push(name);
            taken = made.iter().map(String::as_str).collect();
        }
    }

    #[test]
    fn user_word_lists_replace_the_defaults_and_exhaustion_adds_a_number() {
        let (a, n) = (vec!["x".to_owned()], vec!["y".to_owned()]);
        let mut taken = HashSet::new();
        assert_eq!(generate(&taken, &a, &n, 5), "x-y");
        taken.insert("x-y");
        assert_eq!(generate(&taken, &a, &n, 5), "x-y-2");
    }

    #[test]
    fn a_setting_is_split_trimmed_and_cleaned() {
        assert_eq!(words(" a, b ,,c\u{7} ,d"), ["a", "b", "d"]);
        assert!(words("").is_empty());
    }
}
