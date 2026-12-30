//! All of round 2 against a real Core, a real checkout and a real agent process: open the wide
//! view from the palette, comment on two lines, send with a note, let the agent mark them fixed
//! and edit, look at only what changed since, undo that hunk and put it back, and find it all
//! again after a restart.

use super::super::panels::review_view as view;
use super::super::ui_tests::serve_for_window_tests;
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

fn source(edit: impl Fn(usize) -> String) -> String {
    (1..=30).map(|n| edit(n) + "\n").collect()
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = remove_own(&self.0);
    }
}

fn scratch() -> Scratch {
    let dir = root().join(format!("review-round2-{}", std::process::id()));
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

/// The window on a Core that also serves its socket, so the agent's `seyalctl` reaches it.
fn app_on(state: &Path) -> (App, PathBuf) {
    let runtime = Runtime::with_state(Some(state.to_owned()));
    let socket = serve_for_window_tests(runtime.clone());
    let mut app = App::with_runtime(None, runtime);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    (app, socket)
}

/// Counts a part that was not checked, in the log `scripts/test-runner.sh` reports.
fn skipped(reason: &str) {
    use std::io::Write;
    let name = std::thread::current().name().unwrap_or("?").to_owned();
    eprintln!("SEYAL-TEST-SKIPPED: {name}: {reason}");
    if let Some(root) = std::env::var_os("SEYAL_TEST_ROOT")
        && let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(Path::new(&root).join("skipped.log"))
    {
        let _ = writeln!(log, "{name}: {reason}");
    }
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn press(app: &mut App, key: NamedKey) {
    app.review_view_key(&WinitKey::Named(key));
}

fn letter(app: &mut App, c: &str) {
    app.review_view_key(&WinitKey::Character(c.into()));
}

fn submit(app: &mut App) {
    let form = app.form.as_mut().expect("a form");
    form.focus = form.submit_stop();
    app.form_key(&WinitKey::Named(NamedKey::Enter));
}

/// Moves the view's cursor to the diff line `text` and comments on it.
fn comment(app: &mut App, text: &str, words: &str) {
    let (lines, _) = view::lines(&app.panels);
    let to = lines
        .iter()
        .position(|(_, line)| line == text)
        .unwrap_or_else(|| panic!("{text} is not in the diff"));
    for _ in 0..lines.len() * 2 {
        match app.panels.review.view.cursor.cmp(&to) {
            std::cmp::Ordering::Less => press(app, NamedKey::ArrowDown),
            std::cmp::Ordering::Greater => press(app, NamedKey::ArrowUp),
            std::cmp::Ordering::Equal => break,
        }
    }
    press(app, NamedKey::Enter);
    app.form_text(words);
    submit(app);
    assert!(
        app.form.is_none(),
        "the comment was refused: {:?}",
        app.form.as_ref().and_then(|f| f.fields[0].error.clone())
    );
    assert!(app.overlay == Overlay::ReviewView, "back to the view");
}

/// Accepts the questions an undo or a put-back asks, the second one when an agent works.
fn accept(app: &mut App) {
    while app.overlay == Overlay::Confirm {
        app.close_confirm(true);
    }
}

#[test]
fn comment_send_fix_since_undo_and_keep_across_a_restart() {
    let dir = scratch();
    let repo = dir.0.join("repo");
    let state = dir.0.join("layout.json");
    let received = dir.0.join("received.txt");
    let go = dir.0.join("go");
    let fix = dir.0.join("fix.sh");
    let fixed = dir.0.join("fixed.out");
    let cli = dir.0.join("cli.txt");

    let (mut app, socket) = app_on(&state);
    let workspace = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":workspace,"cwd":repo,"argv":["/bin/sh","-c","sleep 90"]}),
    );
    app.action("workspace.activate", json!({"workspace":workspace}));
    app.refresh_layout();
    let script = format!(
        "printf '%s' \"$SEYAL_CLI\" > {cli}; IFS= read -r line; printf '%s\\n' \"$line\" > {received}; \
         while [ ! -f {go} ]; do sleep 0.1; done; sed -i 's/^line 25$/line 25 fixed/' {file}; \
         sh {fix} > {fixed} 2>&1; touch {fixed}.done; sleep 90",
        cli = cli.display(),
        received = received.display(),
        go = go.display(),
        file = repo.join("f.txt").display(),
        fix = fix.display(),
        fixed = fixed.display(),
    );
    let started = app.call(
        "agent.start",
        json!({"name":"fixer","kind":"fake","cwd":repo,"argv":["/bin/sh","-c",script]}),
    );
    assert!(started.get("error").is_none(), "{started}");
    app.set_panel("changes", true, true);
    until("the changes of the checkout", || {
        app.panels.changes_at = None;
        app.refresh_panels();
        !app.panels.changes.files.is_empty()
    });

    // Opened from the palette.
    app.open_palette_for("Review Changes");
    assert!(
        app.overlay == Overlay::ReviewView,
        "the palette row opens the view"
    );
    until("the view's diff", || !app.panels.review.tree.is_empty());

    comment(&mut app, "+first change", "Check the first change");
    comment(&mut app, "+second change", "Check the second change");
    assert_eq!(app.panels.review.comments.len(), 2);

    // Sent with a note, over the view.
    until("the send form", || {
        if app.form.is_none() {
            letter(&mut app, "s");
        }
        app.form.is_some()
    });
    app.form_key(&WinitKey::Named(NamedKey::ArrowDown));
    app.form_key(&WinitKey::Named(NamedKey::Tab));
    app.form_text("Mind the overflow");
    submit(&mut app);
    until("the agent to receive it", || {
        std::fs::read_to_string(&received).is_ok_and(|text| {
            text.contains("Mind the overflow") && text.contains("Check the second change")
        })
    });
    assert!(app.overlay == Overlay::ReviewView);

    // The agent marks the comments fixed with the command the message gave it, and edits.
    let text = std::fs::read_to_string(&received).unwrap();
    let ids: Vec<u64> = app.panels.review.comments.iter().map(|c| c.id).collect();
    let session = text
        .split("\"session\":\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next());
    let cli = std::fs::read_to_string(&cli).unwrap_or_default();
    let can_fix = !cli.is_empty() && session.is_some();
    std::fs::write(
        &fix,
        format!(
            "SEYAL_SOCKET='{}' \"$SEYAL_CLI\" review.fixed '{}'\n",
            socket.display(),
            json!({"session": session.unwrap_or(""), "ids": ids})
        ),
    )
    .unwrap();
    std::fs::write(&go, "").unwrap();
    until("the agent's turn", || {
        std::path::Path::new(&format!("{}.done", fixed.display())).exists()
    });
    let answer = std::fs::read_to_string(&fixed).unwrap_or_default();

    until("the starting point of the send", || {
        app.review_refresh();
        app.panels.review.since.is_some()
    });
    if can_fix {
        assert!(
            answer.contains("resolved"),
            "the command from the message failed in the agent's pane: {answer}"
        );
        until("the comments marked by the agent", || {
            app.review_refresh();
            app.panels
                .review
                .comments
                .iter()
                .all(|c| c.resolved == Some(true))
        });
    } else {
        // Core offers the command only when it finds `seyalctl` beside the running program.
        skipped("no seyalctl beside the test binary: the agent did not mark its fixes");
    }

    // Only the agent's edit shows since the send.
    letter(&mut app, "v");
    until("the changes since the send", || {
        app.panels.changes_at = None;
        app.refresh_panels();
        app.panels.changes.diff.contains("+line 25 fixed")
    });
    assert!(app.panels.review.show_since);
    assert!(!app.panels.changes.diff.contains("+first change"));
    let (lines, _) = view::lines(&app.panels);
    let at = lines
        .iter()
        .position(|(_, line)| line == "+line 25 fixed")
        .expect("the edit");
    app.panels.review.view.cursor = at;

    // Undo it, then put it back.
    letter(&mut app, "r");
    accept(&mut app);
    until("the hunk undone", || {
        app.overlay != Overlay::Confirm && app.panels.review.undo.is_some()
    });
    assert!(app.overlay == Overlay::ReviewView);
    let file = || std::fs::read_to_string(repo.join("f.txt")).unwrap();
    assert!(!file().contains("line 25 fixed"), "{}", file());
    assert!(file().contains("first change"), "the other hunks stand");
    app.review_undo_last();
    accept(&mut app);
    until("the hunk put back", || file().contains("line 25 fixed"));
    assert_eq!(app.panels.review.undo, None);
    drop(app);

    let (app, _) = app_on(&state);
    let listed = app.call("review.list", json!({"path":repo}));
    let comments = listed["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 2, "{listed}");
    assert!(listed["since"]["begin"].is_string(), "{listed}");
    if can_fix && answer.contains("resolved") {
        assert!(
            comments.iter().all(|c| c["resolved"]["by"] == "agent"),
            "{listed}"
        );
    }
}
