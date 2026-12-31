//! The whole code review journey in the window, against a real Core, a real checkout and a real
//! agent process: comment on two changed lines, send both, watch one move and one go outdated,
//! resolve one, and find both again after a restart.

use super::super::panels::{PanelFocus, ReviewAnchor, ReviewMode};
use super::support::{click_rect, input, sheet, type_words};
use super::*;
use crate::test_support::{remove_own, root};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::keyboard::{Key as WinitKey, NamedKey};

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// Twenty lines, so that two edits make two hunks.
fn source(edit: impl Fn(usize) -> String) -> String {
    (1..=20).map(|n| edit(n) + "\n").collect()
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = remove_own(&self.0);
    }
}

fn scratch() -> Scratch {
    let dir = root().join(format!("review-journey-{}", std::process::id()));
    let _ = remove_own(&dir);
    std::fs::create_dir_all(dir.join("repo")).expect("scratch folder");
    let dir = std::fs::canonicalize(&dir).expect("scratch path");
    let repo = dir.join("repo");
    git(&repo, &["init", "-q", "--template=", "-b", "main"]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    std::fs::write(repo.join("f.txt"), source(|n| format!("line {n}"))).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    std::fs::write(
        repo.join("f.txt"),
        source(|n| match n {
            3 => "first change".into(),
            15 => "second change".into(),
            _ => format!("line {n}"),
        }),
    )
    .unwrap();
    Scratch(dir)
}

fn app_on(state: &Path) -> App {
    let mut app = App::with_runtime(None, Runtime::with_state(Some(state.to_owned())));
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn key(app: &mut App, key: NamedKey) {
    assert!(app.panel_key(&WinitKey::Named(key)), "{key:?} was not used");
}

fn letter(app: &mut App, c: &str) {
    assert!(
        app.panel_key(&WinitKey::Character(c.into())),
        "{c} was not used"
    );
}

/// Moves the line cursor to the first diff row holding `text` and comments on it.
fn comment(app: &mut App, text: &str, words: &str) {
    let (lines, _) = app.panels.review_rows();
    let to = lines
        .iter()
        .position(|(_, line)| line == text)
        .unwrap_or_else(|| panic!("{text} is not in the diff"));
    loop {
        let ReviewMode::Cursor { at, .. } = app.panels.review.mode else {
            panic!("no line cursor");
        };
        match at.cmp(&to) {
            std::cmp::Ordering::Less => key(app, NamedKey::ArrowDown),
            std::cmp::Ordering::Greater => key(app, NamedKey::ArrowUp),
            std::cmp::Ordering::Equal => break,
        }
    }
    key(app, NamedKey::Enter);
    // Written under the line and added with real keys.
    type_words(app, words);
    app.modifiers = winit::keyboard::ModifiersState::CONTROL;
    if cfg!(target_os = "macos") {
        app.modifiers = winit::keyboard::ModifiersState::SUPER;
    }
    app.handle_key(&input(WinitKey::Named(NamedKey::Enter), None));
    app.modifiers = Default::default();
    assert!(
        app.panels.review.composer.is_none(),
        "the comment was refused: {:?}",
        app.panels
            .review
            .composer
            .as_ref()
            .and_then(|c| c.error.clone())
    );
}

#[test]
fn comment_send_track_resolve_and_keep_across_a_restart() {
    let dir = scratch();
    let repo = dir.0.join("repo");
    let state = dir.0.join("layout.json");
    let received = dir.0.join("received.txt");

    let mut app = app_on(&state);
    let workspace = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":workspace,"cwd":repo,"argv":["/bin/sh","-c","sleep 60"]}),
    );
    app.action("workspace.activate", json!({"workspace":workspace}));
    app.refresh_layout();
    let started = app.call(
        "agent.start",
        json!({"name":"fixer","kind":"fake","argv":["/bin/sh","-c",
            format!("while IFS= read -r line; do printf '%s\\n' \"$line\" >> {}; done", received.display())]}),
    );
    assert!(started.get("error").is_none(), "{started}");
    app.set_panel("changes", true, true);
    until("the changes of the checkout", || {
        app.panels.changes_at = None;
        app.refresh_panels();
        !app.panels.changes.files.is_empty()
    });
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    assert!(
        !app.panels.review.tree.is_empty(),
        "changes.get gave no tree"
    );

    key(&mut app, NamedKey::ArrowDown);
    letter(&mut app, "m");
    comment(&mut app, "+first change", "Check the first change");
    comment(&mut app, "+second change", "Check the second change");
    assert_eq!(app.panels.review.comments.len(), 2);

    letter(&mut app, "s");
    // The agent was started outside this checkout, so it is chosen by hand, then sent.
    assert_eq!(sheet(&app).to(), "Choose an agent");
    let to = app.sheet_parts().expect("the sheet on screen").to;
    click_rect(&mut app, to);
    let row = app.sheet_parts().expect("the agents").options[0].0;
    click_rect(&mut app, row);
    assert_eq!(sheet(&app).to(), "fixer");
    until("the agent to take the prompt", || {
        if app.panels.review.sheet.is_none() {
            return true;
        }
        let send = app.sheet_parts().expect("the sheet on screen").send;
        click_rect(&mut app, send);
        app.panels.review.sheet.is_none()
    });
    until("the agent to receive both", || {
        std::fs::read_to_string(&received).is_ok_and(|text| {
            text.contains("Check the first change") && text.contains("Check the second change")
        })
    });
    assert!(
        app.panels
            .review
            .status
            .as_deref()
            .is_some_and(|s| s.starts_with("Sent 2 to fixer")),
        "{:?}",
        app.panels.review.status
    );
    assert!(app.panels.review.comments.iter().all(|c| !c.unsent()));

    // The agent's turn: two lines are inserted above, and the second commented line is rewritten.
    let edited = source(|n| match n {
        1 => "new top\nnew next\nline 1".into(),
        3 => "first change".into(),
        15 => "rewritten".into(),
        _ => format!("line {n}"),
    });
    std::fs::write(repo.join("f.txt"), edited).unwrap();
    until("the comments to follow the code", || {
        app.panels.changes_at = None;
        app.refresh_panels();
        app.review_refresh();
        let anchors: Vec<_> = app
            .panels
            .review
            .comments
            .iter()
            .map(|c| c.anchor)
            .collect();
        anchors.contains(&ReviewAnchor::Outdated)
    });
    let first = app.panels.review.comments[0].clone();
    assert!(
        matches!(
            first.anchor,
            ReviewAnchor::Moved | ReviewAnchor::ChangedAround
        ),
        "{first:?}"
    );
    assert_eq!(first.line, 5);
    assert_eq!(app.panels.review.comments[1].anchor, ReviewAnchor::Outdated);

    // Still in the line cursor the comments were written from.
    letter(&mut app, "l");
    while !matches!(app.panels.review.mode, ReviewMode::List { sel: 0, .. }) {
        key(&mut app, NamedKey::ArrowUp);
    }
    key(&mut app, NamedKey::Space);
    assert_eq!(app.panels.review.comments[0].resolved, Some(false));
    drop(app);

    let app = app_on(&state);
    let listed = app.call("review.list", json!({"path":repo}));
    let comments = listed["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 2, "{listed}");
    assert_eq!(comments[0]["resolved"]["by"], "person");
    assert_eq!(comments[1]["state"], "outdated");
    assert!(
        comments.iter().all(|c| c["sent"]["agent"] == "fixer"),
        "{listed}"
    );
}
