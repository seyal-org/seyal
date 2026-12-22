//! Findings of the real-agent orchestration list (#374), one test each.
use seyal_core::agent::State;
use seyal_core::agents::manifest::Store;

fn observed(screen: &str) -> State {
    Store::default().active.detect("generic", screen).observed()
}

/// The bare word "approve" in ordinary output (a review, a changelog) is not a pending approval.
#[test]
fn the_word_approve_in_output_is_not_a_prompt() {
    for screen in [
        "I will approve the PR once the tests pass.\nDone.\n> ",
        "Reviewers approve changes in the usual way\n",
        "approved by two reviewers; approve button is on the PR page\n",
    ] {
        assert_ne!(observed(screen), State::Blocked, "{screen:?}");
    }
}

/// A real approval question still blocks.
#[test]
fn an_approval_question_still_blocks() {
    for screen in [
        "Approve?\n",
        "Approve this change? (y/n)\n",
        "Approve? [y/n]\n",
    ] {
        assert_eq!(observed(screen), State::Blocked, "{screen:?}");
    }
}
