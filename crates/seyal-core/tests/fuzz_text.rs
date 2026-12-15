//! F17 fuzz: secret masking. Random text and patterns: a configured secret never survives
//! (whatever the case, position, overlap or Unicode), credential shapes are masked, nothing
//! panics, and hostile near-miss input finishes in time proportional to its length.
//!
//! Replay and long runs: `docs/fuzzing.md`.
mod common;
mod fuzz_support;

use std::{sync::mpsc, thread, time::Duration};

use fuzz_support::{Rng, corpus, mutate, run};
use seyal_core::redact::{mask_literals, redact, replace_ci};

const ALPHABET: &[char] = &[
    'a',
    'b',
    'c',
    'A',
    'B',
    'x',
    'Y',
    '0',
    '9',
    '_',
    '-',
    ' ',
    '=',
    ':',
    '"',
    '\'',
    '\n',
    '\u{e9}',
    '\u{c9}',
    '\u{df}',
    '\u{130}',
    '\u{212a}',
    '\u{65e5}',
    '\u{1f600}',
    '\u{200b}',
    '\u{0}',
];

fn text(rng: &mut Rng, max: usize) -> String {
    rng.string_upto(ALPHABET, max)
}

fn lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// One character compares equal to another under simple case folding (one-to-one lowercase).
fn same_char(a: char, b: char) -> bool {
    let one = |c: char| {
        let mut l = c.to_lowercase();
        match (l.next(), l.next()) {
            (Some(x), None) => x,
            _ => c,
        }
    };
    a == b || one(a) == one(b)
}

/// The reference masker: every occurrence of every literal (and of its full lowercase form),
/// overlapping ones included, as character spans; spans that overlap are merged, spans that only
/// touch stay separate; each merged span becomes one `with`. Slow and obvious on purpose.
fn reference_mask(text: &str, lits: &[String], with: &str) -> String {
    let t: Vec<char> = text.chars().collect();
    let mut spans: Vec<(usize, usize)> = vec![];
    for l in lits.iter().filter(|l| !l.is_empty()) {
        for pat in [l.clone(), l.to_lowercase()] {
            let p: Vec<char> = pat.chars().collect();
            for s in 0..t.len() {
                if s + p.len() <= t.len() && p.iter().zip(&t[s..]).all(|(a, b)| same_char(*a, *b)) {
                    spans.push((s, s + p.len()));
                }
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = vec![];
    for (s, e) in spans {
        match merged.last_mut() {
            Some(last) if s < last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    let (mut out, mut at) = (String::new(), 0);
    for (s, e) in merged {
        out.extend(&t[at..s]);
        out.push_str(with);
        at = e;
    }
    out.extend(&t[at..]);
    out
}

fn check_mask(text: &str, lits: &[String]) {
    let out = mask_literals(text, lits, "###");
    // Exactly the characters covered by some occurrence of some secret are masked: not a whole
    // secret absent, but no fragment of one left either (and nothing else touched).
    assert_eq!(
        out,
        reference_mask(text, lits, "###"),
        "secrets {lits:?} in {text:?}"
    );
    let low = lower(&out);
    for l in lits.iter().filter(|l| !l.is_empty()) {
        assert!(
            !low.contains(&lower(l)),
            "secret {l:?} survived in {out:?} (from {text:?})"
        );
    }
    // Idempotent: masking the output again changes nothing.
    assert_eq!(mask_literals(&out, lits, "###"), out);
    // The fallback matcher agrees that nothing is left.
    for l in lits {
        let r = replace_ci(text, l, "###");
        if !l.is_empty() {
            assert!(
                !lower(&r).contains(&lower(l)) || lower(l).contains("###"),
                "replace_ci left {l:?} in {r:?}"
            );
        }
    }
}

#[test]
fn configured_secrets_never_survive_masking() {
    for (name, bytes) in corpus("text_mask") {
        let s = String::from_utf8_lossy(&bytes).into_owned();
        let (lit, body) = s.split_once('\n').unwrap_or(("secret", &s));
        check_mask(body, &[lit.to_owned()]);
        eprintln!("corpus {name}: ok");
    }
    run("text_mask", 4_000, |c| {
        let rng = &mut c.rng;
        let n = rng.range(1, 6);
        let mut lits: Vec<String> = (0..n)
            .map(|_| {
                let mut s = text(rng, 12);
                // Secrets are not made of the mask character.
                s.retain(|ch| ch != '#');
                s
            })
            .collect();
        // Hide secrets in the text: whole, upper-cased, split by nothing, overlapping.
        let mut body = String::new();
        for _ in 0..rng.range(1, 10) {
            body.push_str(&text(rng, 20));
            if !lits.is_empty() && rng.chance(2, 3) {
                let l = rng.pick(&lits).clone();
                body.push_str(&match rng.below(3) {
                    0 => l,
                    // Simple (ASCII) case changes. Full Unicode case mapping of `\u{130}` and
                    // friends (`i` + combining dot) is a known gap, see docs/fuzzing.md.
                    1 => l.to_ascii_uppercase(),
                    _ => l.to_ascii_lowercase(),
                });
            }
        }
        lits.push(String::new()); // an empty pattern is ignored, not a match-everywhere
        c.record(format!("{}\n{body}", lits[0]).as_bytes());
        check_mask(&body, &lits);
    });
}

fn line_with_secret(rng: &mut Rng, marker: &str) -> String {
    const KEYS: &[&str] = &[
        "password",
        "PASSWD",
        "Passphrase",
        "secret",
        "TOKEN",
        "api_key",
        "api-key",
        "apikey",
        "Authorization",
        "bearer",
    ];
    let key = *rng.pick(KEYS);
    let sep = *rng.pick(&["=", ": ", " = ", "=\"", ": '", "\":\""]);
    format!(
        "{}{key}{sep}{marker}{}",
        text(rng, 10).replace(['\n', '\r'], " "),
        rng.pick(&["", "\"", " tail"])
    )
}

#[test]
fn credentials_in_text_are_masked_and_nothing_panics() {
    run("text_redact", 4_000, |c| {
        let rng = &mut c.rng;
        let marker = format!("M{:016x}Q", rng.next());
        let mut lines = vec![];
        for _ in 0..rng.range(1, 8) {
            lines.push(if rng.chance(2, 3) {
                line_with_secret(rng, &marker)
            } else {
                text(rng, 40).replace('\n', " ")
            });
        }
        let token = format!("syt_{marker}");
        lines.push(format!("see {token} here"));
        let input = lines.join(if rng.chance(1, 2) { "\n" } else { "\r\n" });
        c.record(input.as_bytes());
        let out = redact(&input);
        assert!(
            !out.contains(&marker),
            "a secret survived: {out:?} from {input:?}"
        );
        assert!(!out.contains(&token));
        // Arbitrary bytes (lossy) never panic either.
        let mut raw = input.into_bytes();
        mutate(&mut c.rng, &mut raw);
        let _ = redact(&String::from_utf8_lossy(&raw));
    });
}

/// Runs `f` on a thread and fails if it does not finish: a quadratic or looping masker would
/// hold a session's output path. This is a hang detector, not a speed assertion: the budget is
/// far above any linear implementation on the slowest machine.
fn finishes(what: &str, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|_| panic!("{what}: did not finish within 60 s (superlinear?)"));
}

#[test]
fn hostile_inputs_finish_in_time_proportional_to_their_size() {
    const MIB: usize = 1 << 20;
    finishes("many credential tokens on one line", || {
        let out = redact(&"syt_ab ".repeat(MIB / 7));
        assert!(!out.contains("syt_ab"));
    });
    finishes("near-miss keys", || {
        let _ = redact(&"password".repeat(MIB / 8));
        let _ = redact(&"passwor ".repeat(MIB / 8));
        let _ = redact(&format!("{}=", "token ".repeat(MIB / 6)));
    });
    finishes("near-miss literals", || {
        let lits: Vec<String> = (0..32)
            .map(|i| format!("{}b{i}", "a".repeat(200)))
            .collect();
        let t = "a".repeat(MIB);
        let out = mask_literals(&t, &lits, "###");
        assert_eq!(out, t);
        let out = mask_literals(&"ab".repeat(MIB / 2), &["ab".into()], "#");
        assert_eq!(out.len(), MIB / 2);
    });
    finishes("fallback matcher", || {
        let _ = replace_ci(&"a".repeat(MIB / 4), &format!("{}b", "a".repeat(300)), "#");
    });
}

/// Found by the fuzzer: the matcher folded case with the regex engine's simple folding only,
/// so a secret containing `\u{130}` (capital I with dot) is not matched when the text holds its
/// full lowercase form (`i` + combining dot above). Fixed (#90).
/// Found by the reference masker: overlapping occurrences of one secret left a fragment.
#[test]
fn overlapping_occurrences_of_one_secret_are_masked_whole() {
    assert_eq!(mask_literals("xababab", &["abab".to_owned()], "#"), "x#");
    assert_eq!(mask_literals("aaa", &["aa".to_owned()], "#"), "#");
    // The reviewer's case: two secrets that overlap leave nothing of either.
    assert_eq!(
        mask_literals(
            "abxxxxxxxxx",
            &["ab".to_owned(), "bxxxxxxxxx".to_owned()],
            "#"
        ),
        "#"
    );
}

#[test]
fn a_secret_in_its_full_lowercase_unicode_form_is_masked() {
    let out = mask_literals("x i\u{307} y", &["\u{130}".to_owned()], "###");
    assert!(!out.contains("i\u{307}"), "{out:?}");
}
