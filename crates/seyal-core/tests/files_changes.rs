//! Files browser and changes panel (FILES-001..005, CHANGES-001..003)
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;
use std::{path::PathBuf, process::Command};

fn rt() -> std::sync::Arc<Runtime> {
    Runtime::new()
}

fn ok(r: &std::sync::Arc<Runtime>, m: &str, p: serde_json::Value) -> serde_json::Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn err_code(r: &std::sync::Arc<Runtime>, m: &str, p: serde_json::Value) -> String {
    r.call(m, p).expect_err(m).code
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("seyal-files-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn git(dir: &PathBuf, args: &[&str]) {
    let s = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .status()
        .unwrap();
    assert!(s.success(), "git {args:?}");
}

fn repo(name: &str) -> PathBuf {
    let d = tmp(name);
    git(&d, &["init", "-q", "--template="]);
    std::fs::write(d.join("f.txt"), "one").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}

#[test]
fn files_roots_empty_by_default() {
    let r = rt();
    let roots = ok(&r, "files.roots", json!({}));
    assert_eq!(roots["roots"].as_array().map(|a| a.len()), Some(0));
}

#[test]
fn files_list_denied_when_roots_empty() {
    let r = rt();
    let d = tmp("denied");
    std::fs::create_dir_all(&d).unwrap();
    let code = err_code(&r, "files.list", json!({"path": d.to_string_lossy()}));
    assert_eq!(code, "denied");
}

#[test]
fn files_roots_accepts_valid_directories() {
    let r = rt();
    let d = tmp("root1");
    std::fs::create_dir_all(&d).unwrap();
    let result = ok(&r, "files.roots", json!({"set": [d.to_string_lossy()]}));
    assert_eq!(result["roots"].as_array().map(|a| a.len()), Some(1));
}

#[test]
fn files_list_reads_directory() {
    let r = rt();
    let d = tmp("list");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("file.txt"), "content").unwrap();
    std::fs::create_dir_all(d.join("subdir")).unwrap();
    let _ = ok(&r, "files.roots", json!({"set": [d.to_string_lossy()]}));
    let result = ok(&r, "files.list", json!({"path": d.to_string_lossy()}));
    let entries = result["entries"].as_array().unwrap();
    assert!(entries.len() >= 2, "should list file and subdir");
    assert!(
        entries
            .iter()
            .any(|e| e["name"].as_str() == Some("file.txt"))
    );
    assert!(entries.iter().any(|e| e["name"].as_str() == Some("subdir")));
}

#[test]
fn files_list_reports_entry_kind() {
    let r = rt();
    let d = tmp("kinds");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("file.txt"), "").unwrap();
    std::fs::create_dir_all(d.join("folder")).unwrap();
    let _ = ok(&r, "files.roots", json!({"set": [d.to_string_lossy()]}));
    let result = ok(&r, "files.list", json!({"path": d.to_string_lossy()}));
    let entries = result["entries"].as_array().unwrap();
    for entry in entries {
        if entry["name"].as_str() == Some("file.txt") {
            assert_eq!(entry["kind"].as_str(), Some("file"));
        }
        if entry["name"].as_str() == Some("folder") {
            assert_eq!(entry["kind"].as_str(), Some("dir"));
        }
    }
}

#[test]
fn files_allow_flow_adds_root_and_allows_access() {
    let r = rt();
    let d = tmp("allow");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("content.txt"), "data").unwrap();

    // Start with denied access
    assert_eq!(
        err_code(&r, "files.list", json!({"path": d.to_string_lossy()})),
        "denied"
    );

    // User clicks Allow, which adds the folder to roots
    let _ = ok(&r, "files.roots", json!({"set": [d.to_string_lossy()]}));

    // Now listing should work
    let result = ok(&r, "files.list", json!({"path": d.to_string_lossy()}));
    assert!(
        result["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"].as_str() == Some("content.txt"))
    );
}

#[test]
fn files_multiple_roots() {
    let r = rt();
    let d1 = tmp("multi1");
    let d2 = tmp("multi2");
    std::fs::create_dir_all(&d1).unwrap();
    std::fs::create_dir_all(&d2).unwrap();
    std::fs::write(d1.join("f1.txt"), "").unwrap();
    std::fs::write(d2.join("f2.txt"), "").unwrap();

    let _ = ok(
        &r,
        "files.roots",
        json!({"set": [d1.to_string_lossy(), d2.to_string_lossy()]}),
    );

    let r1 = ok(&r, "files.list", json!({"path": d1.to_string_lossy()}));
    assert!(
        r1["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"].as_str() == Some("f1.txt"))
    );

    let r2 = ok(&r, "files.list", json!({"path": d2.to_string_lossy()}));
    assert!(
        r2["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"].as_str() == Some("f2.txt"))
    );
}

#[test]
fn changes_get_on_git_repo() {
    let r = rt();
    let d = repo("changes");
    std::fs::write(d.join("modified.txt"), "changed").unwrap();
    std::fs::write(d.join("added.txt"), "new").unwrap();
    Command::new("git")
        .current_dir(&d)
        .args(["add", "added.txt"])
        .status()
        .unwrap();

    let result = ok(&r, "changes.get", json!({"path": d.to_string_lossy()}));
    let files = result["files"].as_array().unwrap();
    assert!(!files.is_empty(), "should report changes");

    // added.txt should show as added (A)
    let added = files
        .iter()
        .find(|f| f["path"].as_str() == Some("added.txt"));
    assert!(added.is_some(), "added file should be listed");
}

#[test]
fn changes_get_empty_when_no_changes() {
    let r = rt();
    let d = repo("clean");
    let result = ok(&r, "changes.get", json!({"path": d.to_string_lossy()}));
    let files = result["files"].as_array().unwrap();
    assert_eq!(files.len(), 0, "clean repo should have no changes");
}

#[test]
fn changes_get_includes_diff() {
    let r = rt();
    let d = repo("diff");
    std::fs::write(d.join("f.txt"), "modified content").unwrap();
    let result = ok(&r, "changes.get", json!({"path": d.to_string_lossy()}));
    let diff = result["diff"].as_str().unwrap_or("");
    assert!(!diff.is_empty(), "should include diff text");
    assert!(
        diff.contains("modified content") || diff.contains("@@"),
        "diff should contain changes"
    );
}

/// AUZ-01 / HNC-02: a grant or restricted caller reads a repository only inside `files.roots`
/// (or a session's working directory); a person's own connection is unchanged.
#[test]
fn a_restricted_caller_needs_the_repository_inside_the_roots() {
    use seyal_core::access::{self, Caller};
    let r = rt();
    let d = repo("authz");
    let mut c = Caller::full();
    c.scopes = vec!["read".into()];
    c.token = Some("tok".into());
    let p = json!({"path": d});
    let denied = access::with_caller(Some(c.clone()), || r.call("changes.get", p.clone()));
    assert_eq!(common::code(denied.expect_err("outside roots")), "denied");
    let denied = access::with_caller(Some(c.clone()), || {
        r.call("checkpoint.diff", json!({"path": d, "a": "x"}))
    });
    assert_eq!(common::code(denied.expect_err("outside roots")), "denied");
    ok(&r, "changes.get", p.clone()); // the person's own connection
    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    let allowed = access::with_caller(Some(c), || r.call("changes.get", p));
    assert!(allowed.is_ok(), "{:?}", allowed.err());
}
