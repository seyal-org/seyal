//! Built-in screen rules of single kinds, each taken from a recorded screen
//! (`tests/fixtures/screens`). A kind with no recorded screen has none: it reads `unknown`.

use super::{Rule, r};

/// The input box of the agent: a mark line between two rules, with a footer that changes with its
/// mode. Work and blocks outrank this rule.
pub(super) fn claude_composer() -> Rule {
    r("composer-idle", "idle", &["❯", "────────"], &[], &[])
}

pub(super) fn opencode() -> Vec<Rule> {
    vec![
        r(
            "working-esc-interrupt",
            "working",
            &["esc interrupt"],
            &[],
            &[],
        ),
        r(
            "composer-idle",
            "idle",
            &["ctrl+p commands", "╹▀▀▀"],
            &[],
            &[],
        ),
    ]
}
