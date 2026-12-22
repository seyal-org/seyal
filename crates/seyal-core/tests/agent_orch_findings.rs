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

/// A narrow pane wraps a screen marker over two rows; the agent is still working.
#[test]
fn a_marker_wrapped_by_a_narrow_pane_still_reads_working() {
    for screen in [
        "Editing files\nesc to\ninterrupt\n❯",
        "Editing files\nesc to inter\nrupt\n❯",
        "Editing files\nctrl+c to\ninterrupt\n>",
    ] {
        assert_eq!(observed(screen), State::Working, "{screen:?}");
    }
    // Wrapping does not invent a marker that is not there.
    assert_eq!(observed("esc to\nexit\n❯"), State::Idle);
}

/// `agent.focus` on an agent in another workspace brings its workspace and tab to the front, not
/// only its place inside a tab nobody is looking at.
#[test]
fn focusing_an_agent_in_another_workspace_shows_it() {
    use serde_json::{Value, json};
    let rt = seyal_core::runtime::Runtime::new();
    let ok = |m: &str, p: Value| {
        rt.call(m, p)
            .unwrap_or_else(|e| panic!("{m}: {}", e.message))
    };
    let active = || {
        let l = ok("layout.get", json!({}));
        let m = &l["model"];
        m["workspaces"][m["active_workspace"].as_u64().unwrap() as usize]["id"].clone()
    };
    let first = ok("workspace.create", json!({"name": "home"}))["workspace"].clone();
    let far = ok("workspace.create", json!({"name": "far"}))["workspace"].clone();
    let a = ok(
        "agent.start",
        json!({"name": "far-one", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"],
               "placement": "tab", "workspace": far}),
    );
    assert!(a["pane"].is_string());
    // Go back to the first workspace, away from the agent.
    ok("workspace.activate", json!({"workspace": first}));
    assert_eq!(active(), first);
    ok("agent.focus", json!({"agent": "far-one"}));
    assert_eq!(active(), far, "the agent's workspace is now the one shown");
    ok(
        "pane.terminate",
        json!({"pane": a["pane"], "confirm": true}),
    );
}
