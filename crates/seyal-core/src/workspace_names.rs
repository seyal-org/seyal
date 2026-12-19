//! Generated workspace names: an adjective and a noun joined by a hyphen (`quiet-harbor`). The
//! word lists are settings (`workspace.name_adjectives`, `workspace.name_nouns`), each a comma
//! separated list, so a person can replace them.

use std::{
    collections::HashSet,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const DEFAULT_ADJECTIVES: &str = "quiet,brisk,amber,gentle,lucid,mellow,nimble,patient,rugged,silver,\
    steady,sunny,swift,tidy,velvet,wild,woolly,bright,calm,clever,cosy,crisp,dapper,eager,fresh,\
    golden,hardy,hazy,humble,jolly,keen,lively,mossy,narrow,open,plucky,proud,rosy,sandy,serene";

pub(crate) const DEFAULT_NOUNS: &str = "harbor,meadow,lantern,orchard,summit,willow,anchor,beacon,canyon,compass,\
    delta,ember,fjord,glacier,grove,hollow,island,juniper,kettle,lagoon,marsh,nest,oasis,pebble,\
    quarry,ridge,river,sparrow,thicket,tundra,valley,wharf,workshop,yard,atlas,bridge,cabin,dune,\
    forge,garden";

/// Words of a comma or whitespace separated list: lower case, letters and digits only, no empties.
fn words(list: &str) -> Vec<String> {
    list.split(|c: char| c == ',' || c.is_whitespace())
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// A name no workspace in `taken` has. `seed` picks the first candidate; the search walks every
/// adjective-noun pair from there, and only when all are taken adds a number.
pub(crate) fn generate(adjectives: &str, nouns: &str, taken: &HashSet<&str>, seed: u64) -> String {
    let mut adjectives = words(adjectives);
    let mut nouns = words(nouns);
    if adjectives.is_empty() {
        adjectives = words(DEFAULT_ADJECTIVES);
    }
    if nouns.is_empty() {
        nouns = words(DEFAULT_NOUNS);
    }
    let pairs = adjectives.len() * nouns.len();
    let start = (seed % pairs as u64) as usize;
    for step in 0..pairs {
        let n = (start + step) % pairs;
        let name = format!("{}-{}", adjectives[n / nouns.len()], nouns[n % nouns.len()]);
        if !taken.contains(name.as_str()) {
            return name;
        }
    }
    let base = format!(
        "{}-{}",
        adjectives[start / nouns.len()],
        nouns[start % nouns.len()]
    );
    (2..)
        .map(|suffix| format!("{base}-{suffix}"))
        .find(|name| !taken.contains(name.as_str()))
        .unwrap_or(base)
}

/// A varying seed: the clock's nanoseconds. Names need to differ, not to be unpredictable.
pub(crate) fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        >> 17
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_an_adjective_and_a_noun_from_the_lists() {
        let name = generate("quiet", "harbor", &HashSet::new(), 5);
        assert_eq!(name, "quiet-harbor");
    }

    #[test]
    fn names_avoid_the_taken_ones_then_number_when_every_pair_is_used() {
        let mut taken: HashSet<&str> = HashSet::new();
        taken.insert("a-x");
        assert_eq!(generate("a,b", "x", &taken, 0), "b-x");
        taken.insert("b-x");
        assert_eq!(generate("a,b", "x", &taken, 0), "a-x-2");
    }

    #[test]
    fn empty_or_junk_lists_fall_back_to_the_defaults() {
        let name = generate(" , ", "", &HashSet::new(), 3);
        let (adjective, noun) = name.split_once('-').unwrap();
        assert!(words(DEFAULT_ADJECTIVES).iter().any(|w| w == adjective));
        assert!(words(DEFAULT_NOUNS).iter().any(|w| w == noun));
    }

    #[test]
    fn the_default_lists_are_large_distinct_single_words() {
        for list in [DEFAULT_ADJECTIVES, DEFAULT_NOUNS] {
            let w = words(list);
            assert!(w.len() >= 30);
            assert_eq!(w.iter().collect::<HashSet<_>>().len(), w.len());
        }
    }
}
