//! The built-in `generic` screen rules: the only list Seyal reads a terminal with. Every kind uses
//! them after its own rules unless its entry replaces one (a rule with the same `id`) or drops it
//! (`drop_rules`); a loaded `generic` entry adds, replaces or drops them for every kind.

use super::{InputProfile, Rule, r};

/// Sign-in, setup and press-a-key screens: blocked, with no keys (`agent.answer` never types a
/// password or picks a setting; answer them in the pane).
const NO_KEYS: &[(&str, &str)] = &[
    ("password-colon", "password:"),
    ("enter-password", "enter your password"),
    ("please-authenticate", "please authenticate"),
    ("authentication-required", "authentication required"),
    ("sign-in-to", "sign in to"),
    ("sign-in-with", "sign in with"),
    ("sign-in-required", "sign-in required"),
    ("log-in-to", "log in to"),
    ("log-in-with", "log in with"),
    ("login-required", "login required"),
    ("login-colon", "login:"),
    ("api-key-colon", "api key:"),
    ("enter-api-key", "enter your api key"),
    ("enter-api-key-underscore", "enter your api_key"),
    ("enter-code", "enter your code"),
    ("enter-2fa", "enter your 2fa"),
    ("enter-two-factor", "enter your two-factor"),
    ("enter-verification-code", "enter your verification code"),
    ("verification-code-colon", "verification code:"),
    ("code-required", "code required"),
    ("choose-theme", "choose theme"),
    ("select-theme", "select theme"),
    ("choose-a-theme", "choose a theme"),
    ("select-a-theme", "select a theme"),
    ("select-a-color-scheme", "select a color scheme"),
    ("select-language", "select language"),
    ("choose-a-language", "choose a language"),
    ("press-enter", "press enter"),
    ("press-any-key", "press any key"),
    ("enter-bracket", "[enter]"),
    ("yn-prompt-open", "[y/n"),
];

/// A prompt line that is only a mark: the last non-blank line, trimmed, is exactly one of these.
const PROMPT_MARKS: [&str; 3] = [">", "❯", "›"];

pub(super) fn rules() -> Vec<Rule> {
    let mut rules = vec![
        r(
            "yn-prompt",
            "blocked",
            &["(y/n)"],
            &["y", "Enter"],
            &["n", "Enter"],
        ),
        r(
            "yn-prompt-brackets",
            "blocked",
            &["[y/n]"],
            &["y", "Enter"],
            &["n", "Enter"],
        ),
        r(
            "do-you-want",
            "blocked",
            &["do you want to"],
            &["Enter"],
            &["Escape"],
        ),
        r(
            "allow-this",
            "blocked",
            &["allow this"],
            &["Enter"],
            &["Escape"],
        ),
        // Not the bare word: output that talks about approving (a review, a changelog) is not a
        // pending approval (#374). The id stays: a manifest may name it in `drop_rules`.
        r("approve", "blocked", &["approve?"], &["Enter"], &["Escape"]),
        // Prompts the bare word used to catch; not from a recorded screen of a current release.
        r(
            "approve-exact-command",
            "blocked",
            &["approve this exact command"],
            &["Enter"],
            &["Escape"],
        ),
        r(
            "allow-command",
            "blocked",
            &["allow command?"],
            &["Enter"],
            &["Escape"],
        ),
        r(
            "confirm",
            "blocked",
            &["press enter to confirm"],
            &["Enter"],
            &["Escape"],
        ),
        r(
            "dont-ask-again",
            "blocked",
            &["yes, and don't ask again"],
            &["Enter"],
            &["Escape"],
        ),
        // Not the bare word: a recorded idle screen lists a "/permissions" command.
        r(
            "permission",
            "blocked",
            &["permission to"],
            &["Enter"],
            &["Escape"],
        ),
        r(
            "requires-permission",
            "blocked",
            &["requires permission"],
            &["Enter"],
            &["Escape"],
        ),
        r("esc-interrupt", "working", &["esc to interrupt"], &[], &[]),
        r(
            "ctrlc-interrupt",
            "working",
            &["ctrl+c to interrupt"],
            &[],
            &[],
        ),
        r(
            "ctrlc-interrupt-dash",
            "working",
            &["ctrl-c to interrupt"],
            &[],
            &[],
        ),
        r("esc-cancel", "working", &["press esc to cancel"], &[], &[]),
        r("working-paren", "working", &["working ("], &[], &[]),
        r("thinking", "working", &["thinking"], &[], &[]),
    ];
    rules.extend(
        NO_KEYS
            .iter()
            .map(|(id, text)| r(id, "blocked", &[text], &[], &[])),
    );
    rules.push(Rule {
        last_line: PROMPT_MARKS.map(String::from).to_vec(),
        ..r("prompt-mark", "idle", &[], &[], &[])
    });
    rules
}

/// The shared input profile: the prompt marks the rules above read, the box borders full-screen
/// agents draw, and the placeholder some of them show in an empty box.
pub(super) fn input() -> InputProfile {
    let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
    InputProfile {
        marks: PROMPT_MARKS.map(String::from).to_vec(),
        borders: own(&["│", "┃", "|"]),
        placeholders: own(&["try \""]),
    }
}
