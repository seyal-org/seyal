//! Files whose names git writes specially, and the other kinds of change, from a real checkout
//! through Core's `changes.get` to the panel.

use super::super::panels::{changes_counts, parse_changes};
use super::support::type_words;
use super::*;
use crate::test_support::{remove_own, root};
use std::path::Path;

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

#[test]
fn odd_names_renames_deletions_binary_and_new_files_list_count_and_open() {
    let dir = root().join(format!("review-names-{}", std::process::id()));
    let _ = remove_own(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let repo = std::fs::canonicalize(&dir).expect("scratch path");
    git(&repo, &["init", "-q", "--template=", "-b", "main"]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    let body: String = (1..=8).map(|n| format!("line {n}\n")).collect();
    for name in ["héllo wörld.rs", "my file.rs", "old name.rs", "gone.rs"] {
        std::fs::write(repo.join(name), body.replace("line", name)).unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    for name in ["héllo wörld.rs", "my file.rs"] {
        let edited = format!("{}more\n", body.replace("line", name));
        std::fs::write(repo.join(name), edited).unwrap();
    }
    std::fs::rename(repo.join("old name.rs"), repo.join("renamed ñ.rs")).unwrap();
    std::fs::remove_file(repo.join("gone.rs")).unwrap();
    std::fs::write(repo.join("blob.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    std::fs::write(repo.join("新しい.txt"), "a\nb\n").unwrap();

    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    let path = repo.to_str().unwrap();
    let value = app.call("changes.get", json!({"path": path}));
    let changes = parse_changes(path, &value);
    let names: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
    for want in [
        "héllo wörld.rs",
        "my file.rs",
        "renamed ñ.rs",
        "gone.rs",
        "blob.bin",
        "新しい.txt",
    ] {
        assert!(names.contains(&want), "{want}: {names:?} {value}");
    }
    let counts = changes_counts(&changes.diff, changes.truncated);
    assert_eq!(counts.get("héllo wörld.rs"), Some(&(1, 0)), "{counts:?}");
    assert_eq!(counts.get("my file.rs"), Some(&(1, 0)));
    assert_eq!(counts.get("新しい.txt"), Some(&(2, 0)));
    assert_eq!(counts.get("gone.rs"), Some(&(0, 8)));
    assert_eq!(counts.get("blob.bin"), None, "no line counts for binary");

    app.set_panel("changes", true, true);
    app.panels.changes = changes;
    app.panels.review.reset(path);
    for name in ["héllo wörld.rs", "my file.rs", "新しい.txt", "gone.rs"] {
        let at = app.panels.changes.files.iter().position(|f| f.path == name);
        app.open_changed_file(at.expect(name));
        let (lines, _) = app.panels.review_rows();
        assert!(lines.len() > 1, "{name}: {lines:?}");
    }
    // A comment on a name git quotes reaches Core under its real name.
    app.show_reading(path, &value);
    let at = app
        .panels
        .changes
        .files
        .iter()
        .position(|f| f.path == "héllo wörld.rs");
    app.open_changed_file(at.expect("listed"));
    let (lines, nos) = app.panels.review_rows();
    let added = lines.iter().position(|l| l.1 == "+more").expect("the line");
    app.open_comment_form(
        crate::app::panels::review_target(&lines, &nos, added, added).expect("a line"),
    );
    type_words(&mut app, "ok");
    app.composer_submit();
    let listed = app.call("review.list", json!({"path": path}));
    assert_eq!(listed["comments"][0]["file"], "héllo wörld.rs", "{listed}");
    let _ = remove_own(&repo);
}
