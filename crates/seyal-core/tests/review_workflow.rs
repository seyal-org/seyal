//! The code review workflow through `Runtime::call`, against real repositories and real PTY
//! children: comment on diff lines, send the comments to a running agent, and keep track of them
//! as the code changes, across restarts.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    common::code(r.call(m, p).expect_err(m))
}
fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn write(dir: &Path, file: &str, body: &str) {
    std::fs::write(dir.join(file), body).unwrap();
}
/// A canonical repository with one commit of `files`.
fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::fs::canonicalize(common::unique_dir(name)).unwrap();
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    for (f, c) in files {
        write(&d, f, c);
    }
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}
fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}
fn start(r: &Arc<Runtime>, name: &str, script: &str) -> Value {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": "fake", "argv": ["/bin/sh", "-c", script]}),
    )
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}
fn wait_screen(r: &Arc<Runtime>, name: &str, needle: &str) {
    until(&format!("{name} shows {needle}"), || {
        screen(r, name).contains(needle).then_some(())
    });
}
/// An agent that keeps every byte it is given in `out`, with or without bracketed paste.
fn recorder(r: &Arc<Runtime>, name: &str, out: &Path, bracketed: bool) {
    let mode = if bracketed {
        "printf '\\033[?2004h'; "
    } else {
        ""
    };
    let script = format!(
        "{mode}stty -icanon min 1 time 0; : > '{0}'; echo READY; exec cat > '{0}'",
        out.display()
    );
    start(r, name, &script);
    wait_screen(r, name, "READY");
}
/// What `changes.get` shows: the ids a diff-line comment is made against.
fn diff_ids(r: &Arc<Runtime>, d: &Path) -> (String, String) {
    let v = ok(r, "changes.get", json!({"path": d}));
    let id = |k: &str| v[k].as_str().unwrap().to_string();
    (id("tree"), id("base"))
}
fn comment(r: &Arc<Runtime>, d: &Path, tree: &str, file: &str, line: usize, text: &str) -> Value {
    ok(
        r,
        "review.comment",
        json!({"path": d, "tree": tree, "file": file, "line": line, "text": text}),
    )
}
#[allow(clippy::too_many_arguments, reason = "test helper")]
fn removed(
    r: &Arc<Runtime>,
    d: &Path,
    ids: &(String, String),
    file: &str,
    a: usize,
    b: usize,
) -> Value {
    ok(
        r,
        "review.comment",
        json!({"path": d, "tree": ids.0, "base": ids.1, "side": "old", "file": file,
            "line": a, "end_line": b, "text": "why was this removed?"}),
    )
}
fn listed(r: &Arc<Runtime>, d: &Path) -> Vec<Value> {
    ok(r, "review.list", json!({"path": d}))["comments"]
        .as_array()
        .unwrap()
        .clone()
}
fn one(r: &Arc<Runtime>, d: &Path, id: &Value) -> Value {
    listed(r, d)
        .into_iter()
        .find(|c| c["id"] == *id)
        .unwrap_or_else(|| panic!("comment {id} is not listed"))
}
/// `(state, line, end_line)` of one comment.
fn place(r: &Arc<Runtime>, d: &Path, id: &Value) -> (String, u64, u64) {
    let c = one(r, d, id);
    (
        c["state"].as_str().unwrap().to_string(),
        c["line"].as_u64().unwrap(),
        c["end_line"].as_u64().unwrap(),
    )
}
fn at(state: &str, line: u64, end: u64) -> (String, u64, u64) {
    (state.to_string(), line, end)
}

const SOURCE: &str =
    "fn main() {\n    let a = 1;\n    let b = 2;\n\n\n\n\n    let c = 3;\n    done();\n}\n";

/// A repository whose working copy changes two lines of `src.rs`.
fn under_review(name: &str) -> PathBuf {
    let d = repo(name, &[("src.rs", SOURCE)]);
    write(
        &d,
        "src.rs",
        &SOURCE
            .replace("let a = 1;", "let a = 10;")
            .replace("let c = 3;", "let c = 30;"),
    );
    d
}

#[test]
fn the_full_review_journey_survives_the_agents_edit_and_a_restart() {
    let state = common::unique_dir("journey-state").join("layout.json");
    let r = Runtime::with_state(Some(state.clone()));
    let d = under_review("journey");
    let (tree, _base) = diff_ids(&r, &d);
    let first = comment(&r, &d, &tree, "src.rs", 2, "check the overflow");
    let second = comment(&r, &d, &tree, "src.rs", 8, "name this constant");
    assert_eq!(first["state"], "current");
    assert_eq!(first["checkpoint"], Value::Null);
    assert_eq!(first["revision"], tree.as_str());

    let out = common::unique_dir("journey-out").join("got");
    let src = d.join("src.rs");
    // The agent reads the feedback, then edits the file it was told about.
    let script = format!(
        "IFS= read -r l; printf '%s\\n' \"$l\" > '{out}'; \
         {{ echo '// reviewed'; sed 's/let c = 30;/const C: u8 = 30;/' '{src}'; }} > '{out}.new'; \
         cat '{out}.new' > '{src}'; echo EDITED; sleep 120",
        out = out.display(),
        src = src.display()
    );
    let run = start(&r, "worker", &script)["run_id"]
        .as_str()
        .unwrap()
        .to_string();
    let sent = ok(
        &r,
        "review.send",
        json!({"path": d, "agent": "worker", "run_id": run}),
    );
    assert_eq!(sent["sent"], 2, "{sent}");
    assert_eq!(sent["recorded"], true, "{sent}");
    assert_eq!(sent["sent_ids"], json!([first["id"], second["id"]]));
    assert_eq!(sent["not_sent"], json!([]));
    wait_screen(&r, "worker", "EDITED");
    let got = read(&out);
    for part in [
        "Review feedback (2 comments).",
        "src.rs line 2",
        "let a = 10;",
        "check the overflow",
        "name this constant",
    ] {
        assert!(got.contains(part), "{part}: {got}");
    }

    assert_eq!(place(&r, &d, &first["id"]), at("moved", 3, 3));
    assert_eq!(place(&r, &d, &second["id"]), at("outdated", 8, 8));
    assert_eq!(one(&r, &d, &second["id"])["outdated"], true);
    assert_eq!(one(&r, &d, &first["id"])["sent"]["run_id"], run.as_str());
    ok(&r, "review.resolve", json!({"path": d, "id": first["id"]}));
    ok(&r, "agent.close", json!({"agent": "worker"}));
    let before = listed(&r, &d);
    drop(r);

    let r = Runtime::with_state(Some(state));
    let after = listed(&r, &d);
    assert_eq!(after, before, "text, marks and states come back");
    assert_eq!(after[0]["resolved"]["by"], "person");
    assert_eq!(after[1]["sent"]["agent"], "worker");
}

#[test]
fn a_later_edit_never_moves_a_comment_onto_other_text() {
    let r = Runtime::new();
    let d = under_review("stale-diff");
    let (tree, base) = diff_ids(&r, &d);
    // The file changes after the diff was read and before the comment is made.
    write(&d, "src.rs", &SOURCE.replace("let a = 1;", "let a = 99;"));
    let c = comment(&r, &d, &tree, "src.rs", 2, "about the old ten");
    assert_eq!(c["state"], "outdated");
    let seen = one(&r, &d, &c["id"]);
    assert_eq!(seen["quote"], json!(["    let a = 10;"]));
    assert_eq!(seen["line"], 2);

    let request =
        |tree: &str| json!({"path": d, "tree": tree, "file": "src.rs", "line": 2, "text": "x"});
    assert_eq!(
        code(&r, "review.comment", request(&"0".repeat(40))),
        "stale"
    );
    assert_eq!(code(&r, "review.comment", request(&base)), "stale");
    assert_eq!(
        code(&r, "review.comment", request("HEAD")),
        "invalid_params"
    );
    let mut both = request(&tree);
    both["checkpoint"] = json!("cp");
    assert_eq!(code(&r, "review.comment", both), "invalid_params");
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "file": "src.rs", "line": 2, "text": "x"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "tree": tree, "file": "gone.rs", "line": 1, "text": "x"})
        ),
        "not_found"
    );

    // Blank lines and the last line anchor exactly: nothing reads as changed.
    write(&d, "src.rs", "a\n\n\n\nz\n\n");
    let (tree, _) = diff_ids(&r, &d);
    for line in [2, 3, 6] {
        let c = comment(&r, &d, &tree, "src.rs", line, "blank");
        assert_eq!(c["state"], "current", "line {line}");
        assert_eq!(one(&r, &d, &c["id"])["hunk_changed"], false, "line {line}");
    }
    let cp = ok(&r, "checkpoint.create", json!({"path": d, "label": "c"}))["id"].clone();
    let c = ok(
        &r,
        "review.comment",
        json!({"path": d, "checkpoint": cp, "file": "src.rs", "line": 6, "text": "last"}),
    );
    assert_eq!(c["state"], "current");
    assert_eq!(c["revision"].as_str().unwrap().len(), 40);
}

#[test]
fn a_hunk_on_the_new_side_takes_all_four_states() {
    let r = Runtime::new();
    let d = under_review("new-side");
    let (tree, _) = diff_ids(&r, &d);
    let c = ok(
        &r,
        "review.comment",
        json!({"path": d, "tree": tree, "file": "src.rs", "line": 2, "end_line": 3,
            "hunk": "@@ -1,5 +1,5 @@", "text": "these two"}),
    );
    let id = &c["id"];
    let now = read(&d.join("src.rs"));
    assert_eq!(place(&r, &d, id), at("current", 2, 3));
    assert_eq!(one(&r, &d, id)["hunk"], "@@ -1,5 +1,5 @@");
    write(&d, "src.rs", &format!("// one\n// two\n{now}"));
    assert_eq!(place(&r, &d, id), at("moved", 4, 5));
    assert_eq!(one(&r, &d, id)["original_line"], 2);
    write(&d, "src.rs", &now.replace("fn main", "fn other"));
    assert_eq!(place(&r, &d, id), at("changed_around", 2, 3));
    assert_eq!(one(&r, &d, id)["hunk_changed"], true);
    write(&d, "src.rs", &now.replace("let b = 2;", "let b = 20;"));
    assert_eq!(place(&r, &d, id), at("outdated", 2, 3));
    std::fs::remove_file(d.join("src.rs")).unwrap();
    assert_eq!(place(&r, &d, id), at("outdated", 2, 3));
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "tree": tree, "file": "src.rs", "line": 1, "end_line": 402, "text": "x"})
        ),
        "limit"
    );
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "tree": tree, "file": "src.rs", "line": 3, "end_line": 2, "text": "x"})
        ),
        "invalid_params"
    );
}

#[test]
fn removed_lines_are_commented_and_tracked_by_the_place_they_left() {
    let r = Runtime::new();
    let base_text = "a1\na2\na3\ndrop1\ndrop2\nb1\nb2\nb3\n";
    let d = repo("old-side", &[("f.txt", base_text)]);
    let cut = "a1\na2\na3\nb1\nb2\nb3\n";
    write(&d, "f.txt", cut);
    let ids = diff_ids(&r, &d);
    let c = removed(&r, &d, &ids, "f.txt", 4, 5);
    assert_eq!(
        (c["state"].as_str(), c["side"].as_str()),
        (Some("current"), Some("old"))
    );
    assert_eq!(c["revision"], ids.1.as_str());
    let id = &c["id"];
    assert_eq!(one(&r, &d, id)["quote"], json!(["drop1", "drop2"]));
    // Base line numbers never move; the state says what happened to the place.
    assert_eq!(place(&r, &d, id), at("current", 4, 5));
    write(&d, "f.txt", &format!("top\n{cut}"));
    assert_eq!(place(&r, &d, id), at("moved", 4, 5));
    write(&d, "f.txt", base_text);
    assert_eq!(place(&r, &d, id), at("outdated", 4, 5));
    assert_eq!(one(&r, &d, id)["outdated"], true);
    write(&d, "f.txt", &cut.replace("b1", "B1"));
    assert_eq!(place(&r, &d, id), at("outdated", 4, 5), "half a match");

    write(&d, "f.txt", cut);
    let mut kept = json!({"path": d, "tree": ids.0, "base": ids.1, "side": "old",
        "file": "f.txt", "line": 1, "text": "x"});
    assert_eq!(code(&r, "review.comment", kept.clone()), "invalid_params");
    kept["base"] = json!("0".repeat(40));
    kept["line"] = json!(4);
    assert_eq!(code(&r, "review.comment", kept), "stale");
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "checkpoint": "c", "side": "old", "file": "f.txt", "line": 4, "text": "x"})
        ),
        "invalid_params"
    );
}

#[test]
fn removed_lines_are_found_through_a_rename_a_deletion_and_repeated_lines() {
    let r = Runtime::new();
    let body = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n";
    let braces = "x {\n}\n}\n}\ny {\n}\n";
    let d = repo(
        "renamed",
        &[
            ("old.txt", body),
            ("dead.txt", "d1\nd2\n"),
            ("b.txt", braces),
        ],
    );
    git(&d, &["mv", "old.txt", "new.txt"]);
    write(&d, "new.txt", &body.replace("four\n", ""));
    std::fs::remove_file(d.join("dead.txt")).unwrap();
    write(&d, "b.txt", "x {\n}\n}\ny {\n}\n");
    let ids = diff_ids(&r, &d);

    let renamed = removed(&r, &d, &ids, "new.txt", 4, 4);
    assert_eq!(renamed["state"], "current");
    assert_eq!(one(&r, &d, &renamed["id"])["quote"], json!(["four"]));

    let deleted = removed(&r, &d, &ids, "dead.txt", 1, 2);
    assert_eq!(deleted["state"], "current");
    write(&d, "dead.txt", "d1\nd2\n");
    assert_eq!(place(&r, &d, &deleted["id"]).0, "outdated");

    // git reports the last of the identical braces as the removed one; its siblings are kept.
    let diff = ok(&r, "changes.get", json!({"path": d}))["diff"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(diff.contains("b.txt"));
    let brace = (2..=4)
        .find(|line| {
            r.call(
                "review.comment",
                json!({"path": d, "tree": ids.0, "base": ids.1, "side": "old",
                    "file": "b.txt", "line": line, "text": "brace"}),
            )
            .is_ok()
        })
        .expect("one brace was removed");
    let c = listed(&r, &d)
        .into_iter()
        .find(|c| c["file"] == "b.txt")
        .unwrap();
    assert_eq!(
        (c["line"].as_u64(), c["state"].as_str()),
        (Some(brace), Some("current"))
    );
}

#[test]
fn edit_resolve_and_delete_are_recorded_and_belong_to_the_repository() {
    let r = Runtime::new();
    let d = under_review("edit");
    let other = under_review("edit-other");
    let (tree, _) = diff_ids(&r, &d);
    let id = comment(&r, &d, &tree, "src.rs", 2, "first")["id"].clone();
    recorder(&r, "ed", &common::unique_dir("edit-out").join("in"), false);
    ok(&r, "review.send", json!({"path": d, "agent": "ed"}));
    let sent_at = one(&r, &d, &id)["sent"]["at_ms"].as_u64().unwrap();
    assert_eq!(one(&r, &d, &id)["edited_ms"], Value::Null);
    ok(
        &r,
        "review.edit",
        json!({"path": d, "id": id, "text": "second\u{202e}"}),
    );
    let c = one(&r, &d, &id);
    assert_eq!(c["text"], "second");
    assert!(
        c["edited_ms"].as_u64().unwrap() > sent_at,
        "reads as unsent"
    );
    assert_eq!(
        code(&r, "review.edit", json!({"path": d, "id": id, "text": ""})),
        "invalid_params"
    );
    for (action, extra) in [
        ("review.edit", json!({"text": "x"})),
        ("review.resolve", json!({})),
        ("review.delete", json!({})),
    ] {
        let mut p = extra.clone();
        p["path"] = json!(other);
        p["id"] = id.clone();
        assert_eq!(code(&r, action, p), "not_found", "{action}");
    }
    ok(&r, "review.resolve", json!({"path": d, "id": id}));
    let at = one(&r, &d, &id)["resolved"]["at_ms"].clone();
    ok(
        &r,
        "review.resolve",
        json!({"path": d, "id": id, "resolved": true}),
    );
    assert_eq!(one(&r, &d, &id)["resolved"]["at_ms"], at, "repeatable");
    assert_eq!(
        code(&r, "review.send", json!({"path": d, "agent": "ed"})),
        "nothing_to_send"
    );
    ok(
        &r,
        "review.resolve",
        json!({"path": d, "id": id, "resolved": false}),
    );
    assert_eq!(one(&r, &d, &id)["resolved"], Value::Null);
    ok(&r, "review.delete", json!({"path": d, "id": id}));
    assert!(listed(&r, &d).is_empty());
    assert_eq!(
        code(&r, "review.delete", json!({"path": d, "id": id})),
        "not_found"
    );
    let next = comment(&r, &d, &tree, "src.rs", 2, "again")["id"].clone();
    assert!(next.as_u64() > id.as_u64(), "ids are not used again");
}

#[test]
fn bracketed_paste_gets_one_multi_line_turn_and_other_programs_one_line() {
    let r = Runtime::new();
    let d = under_review("paste");
    let (tree, _) = diff_ids(&r, &d);
    comment(&r, &d, &tree, "src.rs", 2, "first\n\tindented");
    comment(&r, &d, &tree, "src.rs", 8, "second");
    let dir = common::unique_dir("paste-out");

    let lines = dir.join("lines");
    recorder(&r, "plain", &lines, false);
    let sent = ok(&r, "review.send", json!({"path": d, "agent": "plain"}));
    assert_eq!(sent["sent"], 2);
    let got = until("one line arrives", || {
        let s = read(&lines);
        s.ends_with('\n').then_some(s)
    });
    assert_eq!(got.matches('\n').count(), 1, "one submit: {got}");
    assert!(
        got.contains("first  indented") && got.contains(" | 2. src.rs line 8"),
        "{got}"
    );

    let pasted = dir.join("pasted");
    recorder(&r, "modern", &pasted, true);
    assert_eq!(
        ok(&r, "review.send", json!({"path": d, "agent": "modern"}))["sent"],
        2
    );
    let got = until("the paste arrives and is submitted", || {
        let s = read(&pasted);
        s.contains("\u{1b}[201~\n").then_some(s)
    });
    assert!(
        got.starts_with("\u{1b}[200~Review feedback (2 comments)."),
        "{got:?}"
    );
    assert!(got.contains("\n\n1. src.rs line 2\n   > "), "{got:?}");
    assert!(
        got.contains("   Comment: first\n   \tindented\n\n2. "),
        "{got:?}"
    );
    assert!(got.ends_with("\u{1b}[201~\n"), "one submit: {got:?}");
}

#[test]
fn a_structured_agent_receives_the_multi_line_text() {
    let dir = common::unique_dir("review-acp");
    let adapter = dir.join("adapter.sh");
    std::fs::write(&adapter, include_str!("fixtures/acp-adapter.sh")).unwrap();
    let trace = dir.join("trace");
    let command = serde_json::to_string(&[
        "/bin/sh",
        adapter.to_str().unwrap(),
        "--trace",
        trace.to_str().unwrap(),
    ])
    .unwrap();
    let profile = format!(
        "id=\"fixture\"\nversion=\"1\"\nengine=1\n[launch]\ncommand=[\"/bin/cat\"]\n[drivers.acp]\ncommand={command}\n"
    );
    let r = Runtime::with_state(Some(dir.join("state/layout.json")));
    ok(&r, "agent.manifest_load", json!({"json": profile}));
    let d = under_review("acp-repo");
    let (tree, _) = diff_ids(&r, &d);
    comment(&r, &d, &tree, "src.rs", 2, "structured note");
    let started = r.call(
        "agent.start",
        json!({"name": "structured", "kind": "fixture", "driver": "acp", "cwd": dir, "wait_ready": true}),
    );
    let started = match started {
        Err(e) if e.code == "locked" || e.code == "disabled" => {
            common::skipped(&format!("structured agents are unavailable: {}", e.message));
            return;
        }
        other => other.unwrap_or_else(|e| panic!("agent.start: {} {}", e.code, e.message)),
    };
    let sent = ok(
        &r,
        "review.send",
        json!({"path": d, "agent": "structured", "run_id": started["run_id"]}),
    );
    assert_eq!(
        (sent["sent"].clone(), sent["recorded"].clone()),
        (json!(1), json!(true))
    );
    let wire = until("the prompt reaches the adapter", || {
        read(&trace)
            .lines()
            .find(|l| l.contains("session/prompt"))
            .map(String::from)
    });
    assert!(
        wire.contains("instructions.\\n\\n1. src.rs line 2\\n"),
        "{wire}"
    );
    assert!(wire.contains("structured note"), "{wire}");
    let _ = r.call("agent.close", json!({"agent": "structured"}));
}

#[test]
fn a_reused_name_is_stale_and_refusals_record_nothing() {
    let r = Runtime::new();
    let d = under_review("refuse");
    let (tree, _) = diff_ids(&r, &d);
    let id = comment(&r, &d, &tree, "src.rs", 2, "note")["id"].clone();
    let dir = common::unique_dir("refuse-out");
    let unsent = |r: &Arc<Runtime>| assert_eq!(one(r, &d, &id)["sent"], Value::Null);
    let send = |agent: &str| json!({"path": d, "agent": agent});

    recorder(&r, "a", &dir.join("first"), false);
    let old = ok(&r, "agent.get", json!({"agent": "a"}))["run_id"].clone();
    ok(&r, "agent.close", json!({"agent": "a"}));
    until("the name is free", || {
        r.call("agent.get", json!({"agent": "a"}))
            .is_err()
            .then_some(())
    });
    assert_eq!(code(&r, "review.send", send("a")), "not_found");
    recorder(&r, "a", &dir.join("second"), false);
    let mut stale = send("a");
    stale["run_id"] = old;
    assert_eq!(code(&r, "review.send", stale), "stale");
    unsent(&r);

    ok(&r, "agent.attach", json!({"agent": "a", "holder": "human"}));
    assert_eq!(code(&r, "review.send", send("a")), "taken_over");
    unsent(&r);
    ok(
        &r,
        "agent.release",
        json!({"agent": "a", "holder": "human"}),
    );

    ok(
        &r,
        "agent.report",
        json!({"agent": "a", "state": "blocked", "seq": 1}),
    );
    assert_eq!(code(&r, "review.send", send("a")), "blocked");
    unsent(&r);

    recorder(&r, "typing", &dir.join("typing"), false);
    let session = ok(&r, "agent.get", json!({"agent": "typing"}))["session"].clone();
    ok(
        &r,
        "session.send_key",
        json!({"session": session, "key": "x"}),
    );
    assert_eq!(code(&r, "review.send", send("typing")), "human_active");
    unsent(&r);
    assert!(read(&dir.join("second")).is_empty());
    let typed = until("the recorder to read the person's key", || {
        let typed = read(&dir.join("typing"));
        (!typed.is_empty()).then_some(typed)
    });
    assert_eq!(typed, "x");

    ok(&r, "agents.mode", json!({"enabled": false}));
    for action in [
        "review.comment",
        "review.list",
        "review.send",
        "review.edit",
        "review.resolve",
        "review.delete",
    ] {
        let p = json!({"path": d, "id": id, "tree": tree, "file": "src.rs", "line": 2, "text": "x", "agent": "a"});
        let p = p.as_object().unwrap().clone();
        let spec = seyal_core::runtime::ACTIONS
            .iter()
            .find(|a| a.name == action)
            .unwrap();
        let inputs = seyal_core::api_schema::parse_inputs(spec.params);
        let p: serde_json::Map<_, _> = p
            .into_iter()
            .filter(|(k, _)| inputs.iter().any(|i| i["name"] == k.as_str()))
            .collect();
        assert_eq!(code(&r, action, Value::Object(p)), "disabled", "{action}");
    }
    ok(&r, "agents.mode", json!({"enabled": true}));
    match r.call(
        "settings.set",
        json!({"key": "packs.review", "value": "off"}),
    ) {
        Ok(_) => {
            for action in [
                "review.edit",
                "review.resolve",
                "review.delete",
                "review.list",
            ] {
                assert_eq!(
                    code(&r, action, json!({"path": d, "id": id})),
                    "disabled",
                    "{action}"
                );
            }
        }
        Err(e) => panic!("turning the pack off: {} {}", e.code, e.message),
    }
}

#[test]
fn grants_resolve_but_never_rewrite_and_a_narrow_root_gains_no_siblings() {
    let r = Runtime::new();
    let d = under_review("grant");
    let sub = d.join("sub");
    std::fs::create_dir(&sub).unwrap();
    write(&sub, "s.txt", "s\n");
    let (tree, _) = diff_ids(&r, &d);
    let id = comment(&r, &d, &tree, "src.rs", 2, "mine")["id"].clone();
    let cp = ok(&r, "checkpoint.create", json!({"path": d, "label": "g"}))["id"].clone();
    ok(
        &r,
        "review.comment",
        json!({"path": d, "checkpoint": cp, "file": "src.rs", "line": 3, "text": "cp note"}),
    );
    let grant = |scopes: &[&str]| {
        let t = ok(
            &r,
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 120, "scopes": scopes}),
        );
        let mut c = Caller::full();
        c.scopes = scopes.iter().map(|s| s.to_string()).collect();
        c.token = Some(t["token_id"].as_str().unwrap().into());
        c
    };
    let writer = grant(&["read", "control"]);
    let reader = grant(&["read"]);
    let call =
        |c: &Caller, m: &str, p: Value| access::with_caller(Some(c.clone()), || r.call(m, p));
    let refused = |c: &Caller, m: &str, p: Value| call(c, m, p).expect_err(m).code;

    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    for (action, p) in [
        (
            "review.edit",
            json!({"path": d, "id": id, "text": "theirs"}),
        ),
        ("review.delete", json!({"path": d, "id": id})),
    ] {
        assert_eq!(refused(&writer, action, p), "denied", "{action}");
    }
    assert_eq!(
        refused(&reader, "review.resolve", json!({"path": d, "id": id})),
        "denied"
    );
    call(&writer, "review.resolve", json!({"path": d, "id": id})).unwrap();
    assert_eq!(one(&r, &d, &id)["resolved"]["by"], "grant");
    assert_eq!(one(&r, &d, &id)["text"], "mine");

    ok(&r, "files.roots", json!({"set": [sub.to_str().unwrap()]}));
    for (action, p) in [
        ("review.list", json!({"path": sub})),
        (
            "review.resolve",
            json!({"path": sub, "id": id, "resolved": false}),
        ),
        (
            "review.comment",
            json!({"path": sub, "tree": tree, "file": "src.rs", "line": 1, "text": "x"}),
        ),
    ] {
        assert_eq!(refused(&writer, action, p), "denied", "{action}");
    }
    // The checkpoint form keeps its access, and shows only what was made through that directory.
    let narrow = call(
        &writer,
        "review.list",
        json!({"path": sub, "checkpoint": cp}),
    )
    .unwrap();
    assert_eq!(narrow["comments"], json!([]), "{narrow}");
    assert_eq!(
        refused(&writer, "review.list", json!({"path": d})),
        "denied"
    );
    ok(&r, "files.roots", json!({"set": []}));
    assert_eq!(
        refused(&writer, "review.list", json!({"path": d, "checkpoint": cp})),
        "denied"
    );
}

#[test]
fn comments_can_be_listed_and_deleted_after_the_checkout_is_gone() {
    let r = Runtime::new();
    let d = under_review("gone");
    let (tree, _) = diff_ids(&r, &d);
    let keep = comment(&r, &d, &tree, "src.rs", 2, "one")["id"].clone();
    let drop_it = comment(&r, &d, &tree, "src.rs", 8, "two")["id"].clone();
    common::remove_own(&d).unwrap();
    assert_eq!(
        code(&r, "review.send", json!({"path": d, "agent": "nobody"})),
        "nothing_to_send"
    );
    let all = listed(&r, &d);
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|c| c["state"] == "outdated"), "{all:?}");
    ok(&r, "review.resolve", json!({"path": d, "id": keep}));
    ok(&r, "review.delete", json!({"path": d, "id": drop_it}));
    assert_eq!(listed(&r, &d).len(), 1);
}

#[test]
fn the_cap_refuses_and_a_full_list_is_paged_and_sent_whole_comments_only() {
    let r = Runtime::new();
    let long: String = (0..6)
        .map(|i| format!("{i}{}\n", "q".repeat(300)))
        .collect();
    let d = repo("cap", &[("f.txt", "seed\n")]);
    write(&d, "f.txt", &long);
    let (tree, _) = diff_ids(&r, &d);
    let text = "\"word\" ".repeat(285);
    for i in 0..256 {
        ok(
            &r,
            "review.comment",
            json!({"path": d, "tree": tree, "file": "f.txt", "line": i % 4 + 1,
                "end_line": i % 4 + 3, "text": text}),
        );
    }
    let e = r
        .call(
            "review.comment",
            json!({"path": d, "tree": tree, "file": "f.txt", "line": 1, "text": "one more"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "limit");
    assert!(e.message.contains("review.delete"), "{}", e.message);
    assert!(
        e.message.contains("cap") && e.message.contains("(256)"),
        "the refusal says where the comments are: {}",
        e.message
    );
    // A malformed list of ids is not "send everything".
    assert_eq!(
        code(
            &r,
            "review.send",
            json!({"path": d, "agent": "nobody", "ids": 3})
        ),
        "invalid_params"
    );

    let (mut offset, mut seen, mut pages) = (0, vec![], 0);
    loop {
        let page = ok(&r, "review.list", json!({"path": d, "offset": offset}));
        assert!(
            page.to_string().len() < 512 * 1024,
            "{}",
            page.to_string().len()
        );
        assert_eq!(page["total"], 256);
        assert_eq!(page["offset"], offset);
        seen.extend(
            page["comments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["id"].clone()),
        );
        pages += 1;
        if page["more"] != true {
            assert_eq!(page["next"], Value::Null);
            break;
        }
        offset = page["next"].as_u64().unwrap();
    }
    assert!(pages > 1);
    assert_eq!(seen, (1..=256).map(|i| json!(i)).collect::<Vec<_>>());
    let two = ok(
        &r,
        "review.list",
        json!({"path": d, "offset": 4, "limit": 2}),
    );
    assert_eq!(two["comments"].as_array().unwrap().len(), 2);
    assert_eq!(two["next"], 6);

    let out = common::unique_dir("cap-out").join("in");
    recorder(&r, "big", &out, true);
    let sent = ok(&r, "review.send", json!({"path": d, "agent": "big"}));
    let ids = |k: &str| sent[k].as_array().unwrap().clone();
    assert!(
        !ids("sent_ids").is_empty() && !ids("not_sent").is_empty(),
        "{sent}"
    );
    assert_eq!(ids("sent_ids").len() + ids("not_sent").len(), 256);
    assert_eq!(sent["sent"], ids("sent_ids").len());
    let got = until("the whole paste", || {
        let s = read(&out);
        s.contains("\u{1b}[201~").then_some(s)
    });
    assert_eq!(
        got.matches(text.as_str()).count(),
        ids("sent_ids").len(),
        "none cut"
    );
    let marked: Vec<Value> = ok(&r, "review.list", json!({"path": d, "limit": 40}))["comments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| !c["sent"].is_null())
        .map(|c| c["id"].clone())
        .collect();
    assert_eq!(marked, ids("sent_ids"), "only what was typed is recorded");
}

#[test]
fn privacy_delete_removes_comments_and_leaves_gates_and_trust() {
    let base = common::unique_dir("privacy-state");
    let r = Runtime::with_state(Some(base.join("layout.json")));
    let d = under_review("privacy");
    ok(
        &r,
        "git.trust",
        json!({"path": d, "trusted": true, "confirm": "trust"}),
    );
    ok(
        &r,
        "gate.require",
        json!({"dir": d, "checks": ["ci"], "commands": {"ci": ["true"]}}),
    );
    let (tree, _) = diff_ids(&r, &d);
    comment(&r, &d, &tree, "src.rs", 2, "very-private-note");
    let file = base.join("more/review.json");
    assert!(read(&file).contains("very-private-note"));
    std::fs::copy(&file, base.join("more/review.json.corrupt-1-0")).unwrap();
    let out = ok(
        &r,
        "privacy.delete",
        json!({"what": ["review_comments"], "confirm": "delete"}),
    );
    assert_eq!(out["complete"], true, "{out}");
    assert!(listed(&r, &d).is_empty());
    let left = read(&file);
    assert!(!left.contains("very-private-note"));
    assert!(
        left.contains("\"gates\"") && left.contains("\"ci\""),
        "{left}"
    );
    assert!(left.contains(d.to_str().unwrap()), "trust stays: {left}");
    assert!(!base.join("more/review.json.corrupt-1-0").exists());
    assert!(!base.join("work").exists(), "the work store is not opened");
}

#[test]
fn entries_this_build_cannot_read_never_set_the_review_file_aside() {
    let base = common::unique_dir("tolerant-state");
    let state = base.join("layout.json");
    let r = Runtime::with_state(Some(state.clone()));
    let d = under_review("tolerant");
    ok(
        &r,
        "git.trust",
        json!({"path": d, "trusted": true, "confirm": "trust"}),
    );
    let (tree, _) = diff_ids(&r, &d);
    comment(&r, &d, &tree, "src.rs", 2, "keep me");
    drop(r);
    let file = base.join("more/review.json");
    let mut v: Value = serde_json::from_str(&read(&file)).unwrap();
    v["data"]["later_top"] = json!("kept");
    v["data"]["local"]["later_local"] = json!([1]);
    let list = v["data"]["local"]["review_comments"]
        .as_array_mut()
        .unwrap();
    list[0]["later_field"] = json!("kept too");
    list[0]["resolved"] = json!({"by": "a-later-kind", "at_ms": 5, "why": "x"});
    list.push(json!({"id": "seven", "path": 9}));
    list.push(json!({"id": 50, "path": d, "side": "sideways", "line": 1, "count": 1}));
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();

    let r = Runtime::with_state(Some(state));
    let all = listed(&r, &d);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0]["text"], "keep me");
    assert_eq!(all[0]["resolved"]["by"], "a-later-kind");
    let next = comment(&r, &d, &tree, "src.rs", 3, "another")["id"]
        .as_u64()
        .unwrap();
    assert_eq!(next, 51);
    let saved = read(&file);
    for kept in [
        "later_top",
        "later_local",
        "later_field",
        "\"seven\"",
        "sideways",
    ] {
        assert!(saved.contains(kept), "{kept}: {saved}");
    }
    assert!(saved.contains("gittrust"));
    assert!(
        !std::fs::read_dir(base.join("more"))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains("corrupt")),
        "nothing was set aside"
    );
}
