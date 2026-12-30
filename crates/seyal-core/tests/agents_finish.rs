//! Finishing tests for the agent rows (history reads, hook install, gates, merge, ...), through `Runtime::call`.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    common::code(r.call(m, p).expect_err(m))
}
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syext-it-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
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
fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = tmp(name);
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    for (f, c) in files {
        std::fs::write(d.join(f), c).unwrap();
    }
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}
fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn start(r: &Arc<Runtime>, name: &str, kind: &str, script: &str) -> Value {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["sh", "-c", script]}),
    )
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}
fn wait_text(r: &Arc<Runtime>, name: &str, needle: &str) {
    until(&format!("{name} shows {needle}"), 30, || {
        screen(r, name).contains(needle).then_some(())
    });
}
fn state(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.get", json!({"agent": name}))["state"]
        .as_str()
        .unwrap()
        .to_string()
}
/// The token an agent got in its environment, read off its own screen.
fn token(r: &Arc<Runtime>, name: &str) -> String {
    wait_text(r, name, "TOK=");
    let t = screen(r, name);
    t.lines()
        .find_map(|l| l.strip_prefix("TOK="))
        .unwrap()
        .trim()
        .to_string()
}

// ---------------------------------------------------------------- AGT-005

#[test]
fn read_returns_scrollback_history_unwrapped_and_ansi() {
    let r = rt();
    start(
        &r,
        "hist",
        "shell",
        "i=1; while [ $i -le 120 ]; do echo row$i; i=$((i+1)); done; printf '\\033[31mRED\\033[0m plain\\n'; printf '%0200d\\n' 7; echo token=hunter2value; echo END; sleep 60",
    );
    wait_text(&r, "hist", "END");
    let v = ok(
        &r,
        "agent.read",
        json!({"agent": "hist", "scope": "history", "lines": 300, "redact": false}),
    );
    let t = v["text"].as_str().unwrap();
    assert!(
        t.contains("row1\n") && t.contains("row120"),
        "history reaches the oldest line"
    );
    assert!(v["history_lines_available"].as_u64().unwrap() > 50);
    // bounded and positioned: back skips the newest lines
    let v = ok(
        &r,
        "agent.read",
        json!({"agent": "hist", "scope": "history", "lines": 5, "back": 4, "redact": false}),
    );
    assert_eq!(v["lines"], 5);
    assert!(!v["text"].as_str().unwrap().contains("END"));
    // wrapped line: unwrapped joins the 200-digit row
    let w = ok(
        &r,
        "agent.read",
        json!({"agent": "hist", "scope": "history", "lines": 6, "unwrap": true, "redact": false}),
    );
    assert!(
        w["text"].as_str().unwrap().lines().any(|l| l.len() >= 200),
        "{}",
        w["text"]
    );
    // ansi keeps the colour; redaction downgrades instead of leaking through escapes
    let a = ok(
        &r,
        "agent.read",
        json!({"agent": "hist", "scope": "history", "lines": 8, "format": "ansi", "redact": false}),
    );
    assert_eq!(a["format"], "ansi");
    assert!(
        a["text"].as_str().unwrap().contains("\u{1b}["),
        "{}",
        a["text"]
    );
    let d = ok(
        &r,
        "agent.read",
        json!({"agent": "hist", "scope": "history", "lines": 8, "format": "ansi"}),
    );
    assert_eq!(d["format"], "plain");
    assert_eq!(d["format_downgraded"], true);
    assert!(!d["text"].as_str().unwrap().contains("hunter2"));
    assert_eq!(
        code(&r, "agent.read", json!({"agent": "hist", "scope": "nope"})),
        "invalid_params"
    );
}

// ---------------------------------------------------------------- AGT-007 / AGT-006

#[test]
fn prompt_is_bracketed_only_when_asked_and_oversize_sends_nothing() {
    let r = rt();
    // program that turns bracketed paste on and shows raw input
    start(
        &r,
        "bp",
        "shell",
        "printf '\\033[?2004h'; echo READY; cat -v",
    );
    wait_text(&r, "bp", "READY");
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "bp", "text": "hello world"}),
    );
    wait_text(&r, "bp", "^[[200~hello world^[[201~");
    // not bracketed: plain text
    start(&r, "pl", "shell", "echo READY; cat -v");
    wait_text(&r, "pl", "READY");
    ok(
        &r,
        "agent.prompt",
        json!({"agent": "pl", "text": "plain words"}),
    );
    wait_text(&r, "pl", "plain words");
    assert!(!screen(&r, "pl").contains("200~"));
    // oversize and control characters are refused before anything is sent
    let big = "x".repeat(70_000);
    assert_eq!(
        code(&r, "agent.prompt", json!({"agent": "pl", "text": big})),
        "too_large"
    );
    assert_eq!(
        code(
            &r,
            "agent.prompt",
            json!({"agent": "pl", "text": "a\u{1b}[201~b"})
        ),
        "invalid_params"
    );
    assert!(!screen(&r, "pl").contains("xxxx"));
}

#[test]
fn keys_follow_the_programs_cursor_key_mode() {
    let r = rt();
    start(&r, "ck", "shell", "echo READY; cat -v");
    wait_text(&r, "ck", "READY");
    ok(&r, "agent.keys", json!({"agent": "ck", "keys": ["Up"]}));
    wait_text(&r, "ck", "^[[A");
    // application cursor mode switches the encoding
    start(&r, "ck2", "shell", "printf '\\033[?1h'; echo READY; cat -v");
    wait_text(&r, "ck2", "READY");
    ok(
        &r,
        "agent.keys",
        json!({"agent": "ck2", "keys": ["Up", "shift+Tab", "alt+x", "F5"]}),
    );
    wait_text(&r, "ck2", "^[OA");
    wait_text(&r, "ck2", "^[[Z");
    wait_text(&r, "ck2", "^[x");
    wait_text(&r, "ck2", "^[[15~");
}

// ---------------------------------------------------------------- AGT-015 recorder

/// Records the first screen of each installed harness into tests/fixtures/screens (no prompt is
/// sent, so nothing runs a model). Run: SEYAL_RECORD=1 cargo test --test agents_finish record -- --ignored
#[test]
#[ignore]
fn record_first_screens_of_installed_harnesses() {
    if std::env::var_os("SEYAL_RECORD").is_none() {
        return;
    }
    let r = rt();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens");
    std::fs::create_dir_all(&out).unwrap();
    for exe in ["claude", "codex"] {
        let dir = tmp(&format!("rec-{exe}"));
        let ver = Command::new(exe).arg("--version").output();
        let Ok(ver) = ver else { continue };
        let ver = String::from_utf8_lossy(&ver.stdout).trim().to_string();
        start(&r, exe, exe, &format!("cd {} && exec {exe}", dir.display()));
        thread::sleep(Duration::from_secs(8));
        let t = ok(
            &r,
            "agent.read",
            json!({"agent": exe, "lines": 60, "redact": false}),
        );
        let text = format!("# recorded: {exe} {ver}\n{}\n", t["text"].as_str().unwrap());
        std::fs::write(out.join(format!("{exe}-first.txt")), text).unwrap();
        ok(&r, "agent.close", json!({"agent": exe}));
    }
}

// ---------------------------------------------------------------- AGT-015 recorded screens

#[path = "agents_finish/screen_fixtures.rs"]
mod screen_fixtures;
use screen_fixtures::{fixture, show_file};

#[test]
fn recorded_harness_screens_are_classified_without_guessing() {
    let r = rt();
    // the folder-trust dialog of a real harness is a block that is never answered with Enter
    for (i, wrap) in [false, true].into_iter().enumerate() {
        let n = format!("trust{i}");
        show_file(&r, &n, "claude", &fixture("claude-first.txt"), wrap);
        until("blocked", 10, || (state(&r, &n) == "blocked").then_some(()));
        let info = ok(&r, "agent.blocked", json!({"agent": n}));
        assert_eq!(info["rule"]["id"], "trust-folder", "wrapped={wrap}: {info}");
        assert_eq!(info["can_approve"], false);
        assert_eq!(info["inferred"], true);
        let fp = info["fingerprint"].as_str().unwrap();
        assert_eq!(
            code(
                &r,
                "agent.answer",
                json!({"agent": n, "fingerprint": fp, "choice": "approve"})
            ),
            "no_keys"
        );
        let e = ok(&r, "agent.explain", json!({"agent": n}));
        assert_eq!(e["detection"]["rule"]["scope"], "kind");
    }
    // the idle composer of another harness is not mistaken for a block or for work
    show_file(&r, "cmp", "codex", &fixture("codex-first.txt"), false);
    wait_text(&r, "cmp", "Ask Codex");
    // The recognised composer must remain visible through the settle window.
    until("the codex composer settles to idle", 30, || {
        (state(&r, "cmp") == "idle").then_some(())
    });
    let st = ok(&r, "agent.explain", json!({"agent": "cmp"}));
    assert_eq!(state(&r, "cmp"), "idle", "{st}");
    // the same trust text under an unrelated kind has no kind rule: it is not claimed as that harness
    show_file(&r, "other", "shell", &fixture("claude-first.txt"), false);
    wait_text(&r, "other", "Quick safety");
    let e = ok(&r, "agent.explain", json!({"agent": "other"}));
    assert_ne!(e["detection"]["rule"]["id"], "trust-folder");
}

// ---------------------------------------------------------------- AGT-016 update source

fn serve_once(body: String, hits: usize) -> u16 {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    thread::spawn(move || {
        for _ in 0..hits {
            let Ok((mut s, _)) = l.accept() else { return };
            let mut b = [0u8; 2048];
            let _ = s.read(&mut b);
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

fn sha(s: &str) -> String {
    use std::io::Write;
    let mut c = Command::new("shasum")
        .args(["-a", "256"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
    String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap()[..64].to_string()
}

#[test]
fn manifest_update_from_a_url_is_pinned_and_falls_back_on_any_failure() {
    if Command::new("curl").arg("--version").output().is_err() {
        common::skipped("curl is not installed");
        return;
    }
    let r = rt();
    let m = r#"{"version":1,"kinds":{"upd":{"rules":[{"id":"u1","state":"blocked","contains":["awaiting upd"]}]}}}"#;
    // The provenance is the pinned digest: plain sha256 of the bytes.
    let port = serve_once(m.to_string(), 4);
    let url = format!("http://127.0.0.1:{port}/m.json");
    // unpinned and non-https remote URLs are refused before any request
    assert_eq!(
        code(&r, "agent.manifest_load", json!({"url": url})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "agent.manifest_load",
            json!({"url": "http://example.com/m.json", "sha256": sha(m)})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "agent.manifest_load",
            json!({"url": "https://user:pw@example.com/m", "sha256": sha(m)})
        ),
        "invalid_params"
    );
    // wrong digest: nothing changes
    let before = ok(&r, "agent.manifest", json!({}));
    assert_eq!(
        code(
            &r,
            "agent.manifest_load",
            json!({"url": url, "sha256": "0".repeat(64)})
        ),
        "invalid_manifest"
    );
    assert_eq!(
        ok(&r, "agent.manifest", json!({}))["sha256"],
        before["sha256"]
    );
    // right digest: loaded, source recorded, rollback restores
    let v = ok(
        &r,
        "agent.manifest_load",
        json!({"url": url, "sha256": sha(m)}),
    );
    assert!(
        v["source"]
            .as_str()
            .unwrap()
            .starts_with("url:http://127.0.0.1")
    );
    assert!(v["kinds"].as_array().unwrap().iter().any(|k| k == "upd"));
    ok(&r, "agent.manifest_rollback", json!({}));
    assert_eq!(
        ok(&r, "agent.manifest", json!({}))["sha256"],
        before["sha256"]
    );
    // a server that is not there: explicit error, active manifest untouched
    assert_eq!(
        code(
            &r,
            "agent.manifest_load",
            json!({"url": "http://127.0.0.1:9/m.json", "sha256": sha(m)})
        ),
        "fetch_failed"
    );
}

// ---------------------------------------------------------------- AGT-051

#[test]
fn merge_needs_the_checked_digest_and_restores_the_base_on_conflict() {
    let r = rt();
    let d = repo("mg", &[("f.txt", "base\n"), ("keep.txt", "keep\n")]);
    git(&d, &["checkout", "-q", "-b", "ff"]);
    std::fs::write(d.join("new.txt"), "n\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "ff change"]);
    git(&d, &["checkout", "-q", "main"]);
    let base = git(&d, &["rev-parse", "HEAD"]);
    let c = ok(
        &r,
        "ship.merge_check",
        json!({"repo": d, "branch": "ff", "base": "main"}),
    );
    let confirm = c["confirm"].as_str().unwrap().to_string();
    assert_eq!(c["fast_forward"], true);
    // wrong digest, bad strategy: nothing happens
    assert_eq!(
        code(
            &r,
            "ship.merge",
            json!({"repo": d, "branch": "ff", "confirm": "nope"})
        ),
        "stale_plan"
    );
    assert_eq!(
        code(
            &r,
            "ship.merge",
            json!({"repo": d, "branch": "ff", "confirm": confirm, "strategy": "rebase"})
        ),
        "invalid_params"
    );
    assert_eq!(git(&d, &["rev-parse", "HEAD"]), base);
    let m = ok(
        &r,
        "ship.merge",
        json!({"repo": d, "branch": "ff", "confirm": confirm, "base": "main"}),
    );
    assert_eq!(m["merged"], true);
    assert_eq!(m["pushed"], false);
    assert!(d.join("new.txt").exists());
    assert_eq!(
        git(&d, &["rev-parse", "ff"]),
        git(&d, &["rev-parse", "HEAD"])
    );
    assert!(
        git(&d, &["branch", "--list", "ff"]).contains("ff"),
        "branch kept"
    );

    // squash needs a message and makes one commit
    git(&d, &["checkout", "-q", "-b", "sq"]);
    std::fs::write(d.join("a.txt"), "a\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("b.txt"), "b\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "two"]);
    git(&d, &["checkout", "-q", "main"]);
    let c = ok(&r, "ship.merge_check", json!({"repo": d, "branch": "sq"}));
    let cf = c["confirm"].clone();
    assert_eq!(
        code(
            &r,
            "ship.merge",
            json!({"repo": d, "branch": "sq", "confirm": cf, "strategy": "squash"})
        ),
        "invalid_params"
    );
    let before = git(&d, &["rev-list", "--count", "HEAD"])
        .parse::<u32>()
        .unwrap();
    ok(
        &r,
        "ship.merge",
        json!({"repo": d, "branch": "sq", "confirm": cf, "strategy": "squash", "message": "squashed"}),
    );
    assert_eq!(
        git(&d, &["rev-list", "--count", "HEAD"])
            .parse::<u32>()
            .unwrap(),
        before + 1
    );
    assert_eq!(git(&d, &["log", "-1", "--format=%s"]), "squashed");
    assert!(d.join("b.txt").exists());

    // conflict: refused untouched, and a base that moved after the check makes the digest stale
    git(&d, &["checkout", "-q", "-b", "left"]);
    std::fs::write(d.join("f.txt"), "left\n").unwrap();
    git(&d, &["commit", "-qam", "left"]);
    git(&d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("f.txt"), "main\n").unwrap();
    git(&d, &["commit", "-qam", "main"]);
    let head = git(&d, &["rev-parse", "HEAD"]);
    let c = ok(&r, "ship.merge_check", json!({"repo": d, "branch": "left"}));
    assert_eq!(
        code(
            &r,
            "ship.merge",
            json!({"repo": d, "branch": "left", "confirm": c["confirm"], "strategy": "merge", "message": "m"})
        ),
        "conflicts"
    );
    assert_eq!(git(&d, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&d, &["status", "--porcelain"]), "");
    // a clean merge needs ff only when ff is possible
    git(&d, &["checkout", "-q", "-b", "side", "HEAD~1"]);
    std::fs::write(d.join("side.txt"), "s\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "side"]);
    git(&d, &["checkout", "-q", "main"]);
    let c = ok(&r, "ship.merge_check", json!({"repo": d, "branch": "side"}));
    assert_eq!(c["fast_forward"], false);
    assert_eq!(
        code(
            &r,
            "ship.merge",
            json!({"repo": d, "branch": "side", "confirm": c["confirm"]})
        ),
        "not_fast_forward"
    );
    ok(
        &r,
        "ship.merge",
        json!({"repo": d, "branch": "side", "confirm": c["confirm"], "strategy": "merge", "message": "join"}),
    );
    assert!(d.join("side.txt").exists());
    assert_eq!(
        git(&d, &["rev-list", "--parents", "-n1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
}

// ---------------------------------------------------------------- AGT-032

#[test]
fn ship_push_and_merge_obey_the_evidence_gate() {
    let r = rt();
    let d = repo("gt", &[("f.txt", "one\n")]);
    let bare = tmp("gt-bare");
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    ok(
        &r,
        "gate.require",
        json!({"dir": d, "checks": ["test"], "commands": {"test": ["true"]}}),
    );
    std::fs::write(d.join("f.txt"), "two\n").unwrap();
    let p = ok(&r, "ship.preview", json!({"path": d}));
    let plan = p["plan"].clone();
    let c = ok(
        &r,
        "ship.commit",
        json!({"plan": plan, "confirm": p["steps"]["commit"]["confirm"], "message": "two"}),
    );
    // no evidence yet: push is refused and nothing reaches the remote
    assert_eq!(
        code(
            &r,
            "ship.push",
            json!({"plan": plan, "confirm": c["commit"]})
        ),
        "gate_not_satisfied"
    );
    assert!(
        Command::new("git")
            .current_dir(&bare)
            .args(["rev-parse", "refs/heads/feature"])
            .output()
            .unwrap()
            .status
            .code()
            != Some(0)
    );
    // a hand-recorded result does not count; an observed run does
    ok(
        &r,
        "gate.record",
        json!({"dir": d, "check": "test", "passed": true}),
    );
    assert_eq!(
        code(
            &r,
            "ship.push",
            json!({"plan": plan, "confirm": c["commit"]})
        ),
        "gate_not_satisfied"
    );
    ok(&r, "gate.run", json!({"dir": d, "check": "test"}));
    let pu = ok(
        &r,
        "ship.push",
        json!({"plan": plan, "confirm": c["commit"]}),
    );
    assert_eq!(pu["verified"], true);
    // the merge into a gated checkout needs the gate too (stale after the base changed)
    git(&d, &["checkout", "-q", "main"]);
    ok(
        &r,
        "gate.require",
        json!({"dir": d, "checks": ["test"], "commands": {"test": ["true"]}}),
    );
    let mc = ok(
        &r,
        "ship.merge_check",
        json!({"repo": d, "branch": "feature"}),
    );
    assert_eq!(
        code(
            &r,
            "ship.merge",
            json!({"repo": d, "branch": "feature", "confirm": mc["confirm"]})
        ),
        "gate_not_satisfied"
    );
    ok(&r, "gate.run", json!({"dir": d, "check": "test"}));
    ok(
        &r,
        "ship.merge",
        json!({"repo": d, "branch": "feature", "confirm": mc["confirm"]}),
    );
    assert_eq!(
        git(&d, &["rev-parse", "HEAD"]),
        git(&d, &["rev-parse", "feature"])
    );
}

// ---------------------------------------------------------------- AGT-046

#[test]
fn fan_verify_runs_per_attempt_in_its_own_tree_and_goes_stale_on_change() {
    let r = rt();
    let d = repo("fv", &[("a.txt", "base\n")]);
    ok(
        &r,
        "fan.start",
        json!({"id": "fv", "repo": d, "prompt": "go", "max_parallel": 2,
        "attempts": [
            {"kind": "fake", "argv": ["sh", "-c", "echo good > result.txt; sleep 60"]},
            {"kind": "fake", "argv": ["sh", "-c", "echo bad > result.txt; sleep 60"]}]}),
    );
    until("both wrote", 10, || {
        let c = ok(&r, "fan.compare", json!({"id": "fv"}));
        c["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["observed_changes"]["files"] == 1)
            .then_some(())
    });
    // the same command passes in one worktree and fails in the other: results are independent
    let v = ok(
        &r,
        "fan.verify",
        json!({"id": "fv", "argv": ["sh", "-c", "grep -q good result.txt"]}),
    );
    let res = v["results"].as_array().unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0]["verification"]["passed"], true);
    assert_eq!(res[1]["verification"]["passed"], false);
    assert_eq!(res[0]["verification"]["source"], "observed");
    let c = ok(&r, "fan.compare", json!({"id": "fv"}));
    assert_eq!(c["attempts"][0]["verification"]["stale"], false);
    assert_eq!(c["attempts"][1]["verification"]["passed"], false);
    // change attempt 0's tree: its result is stale, the other is not
    let wt = c["attempts"][0]["worktree"].as_str().unwrap().to_string();
    std::fs::write(Path::new(&wt).join("late.txt"), "x").unwrap();
    let c = ok(&r, "fan.compare", json!({"id": "fv"}));
    assert_eq!(c["attempts"][0]["verification"]["stale"], true);
    assert_eq!(c["attempts"][1]["verification"]["stale"], false);
    // a subset, bad argv and unknown fan
    let one = ok(
        &r,
        "fan.verify",
        json!({"id": "fv", "argv": ["true"], "attempts": [1]}),
    );
    assert_eq!(one["results"].as_array().unwrap().len(), 1);
    assert_eq!(
        code(&r, "fan.verify", json!({"id": "fv", "argv": []})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "fan.verify", json!({"id": "nope", "argv": ["true"]})),
        "not_found"
    );
    // verification never selects or deletes anything
    assert!(ok(&r, "fan.compare", json!({"id": "fv"}))["selected"].is_null());
}

// ---------------------------------------------------------------- AGT-047

#[test]
fn review_comments_follow_a_moved_hunk_and_report_hunk_changes() {
    let r = rt();
    let body = "a1\na2\na3\nTARGET\nb1\nb2\nb3\n";
    let d = repo("rh", &[("f.txt", body)]);
    let cp = ok(&r, "checkpoint.create", json!({"path": d, "label": "c"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c = ok(
        &r,
        "review.comment",
        json!({"path": d, "checkpoint": cp, "file": "f.txt", "line": 4, "text": "why?"}),
    );
    let list = |r: &Arc<Runtime>| {
        let l = ok(r, "review.list", json!({"path": d, "checkpoint": cp}));
        l["comments"][0].clone()
    };
    assert_eq!(list(&r)["hunk_changed"], false);
    // lines inserted above: the hunk moved, the comment follows it and is still current
    std::fs::write(d.join("f.txt"), format!("new1\nnew2\n{body}")).unwrap();
    let m = list(&r);
    assert_eq!(
        (
            m["outdated"].clone(),
            m["line"].clone(),
            m["original_line"].clone()
        ),
        (json!(false), json!(6), json!(4))
    );
    assert!(m["anchor"].as_str().unwrap().starts_with("moved"));
    // a neighbour edited: the line is intact but its hunk changed (disclosed, not hidden)
    std::fs::write(d.join("f.txt"), "a1\na2\nXX\nTARGET\nb1\nb2\nb3\n").unwrap();
    let h = list(&r);
    assert_eq!(
        (
            h["outdated"].clone(),
            h["hunk_changed"].clone(),
            h["line"].clone()
        ),
        (json!(false), json!(true), json!(4))
    );
    // the commented line itself rewritten: outdated
    std::fs::write(d.join("f.txt"), "a1\na2\na3\nCHANGED\nb1\nb2\nb3\n").unwrap();
    assert_eq!(list(&r)["outdated"], true);
    // and a vanished file
    std::fs::remove_file(d.join("f.txt")).unwrap();
    assert_eq!(list(&r)["outdated"], true);
    let _ = c;
}

// ---------------------------------------------------------------- AGT-037

#[test]
fn thread_fills_itself_from_prompts_and_reports_with_source_labels() {
    let r = rt();
    start(
        &r,
        "th",
        "shell",
        "echo TOK=$SEYAL_AGENT_TOKEN; echo REP=$SEYAL_AGENT_REPORT; cat",
    );
    let t = token(&r, "th");
    let prompt = ok(
        &r,
        "agent.prompt",
        json!({"agent": "th", "text": "fix the bug token=hunter2value"}),
    );
    let rep = json!({"token": t, "seq": 1, "state": "idle",
        "submission": prompt["submission"], "reply": "done: fixed it"});
    let f = PathBuf::from(
        ok(
            &r,
            "agent.read",
            json!({"agent": "th", "scope": "history", "unwrap": true, "redact": false}),
        )["text"]
            .as_str()
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix("REP="))
            .unwrap()
            .trim()
            .to_string(),
    );
    use std::io::Write;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(f)
            .unwrap(),
        "{rep}"
    )
    .unwrap();
    let th = until("reply on thread", 10, || {
        ok(&r, "agent.get", json!({"agent": "th"}));
        let th = ok(&r, "thread.get", json!({"agent": "th"}));
        (th["entries"].as_array().unwrap().len() >= 2).then_some(th)
    });
    let e = th["entries"].as_array().unwrap();
    assert_eq!(
        (e[0]["role"].clone(), e[0]["source"].clone()),
        (json!("prompt"), json!("typed"))
    );
    assert!(
        !e[0]["text"].as_str().unwrap().contains("hunter2"),
        "secrets scrubbed: {}",
        e[0]["text"]
    );
    assert_eq!(
        (e[1]["role"].clone(), e[1]["source"].clone()),
        (json!("reply"), json!("reported"))
    );
    assert_eq!(th["structured"], true);
    // a closed agent's thread does not leak into the next occupant of the name
    ok(&r, "agent.close", json!({"agent": "th"}));
    start(&r, "th", "shell", "sleep 60");
    assert_eq!(
        ok(&r, "thread.get", json!({"agent": "th"}))["entries"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

// ---------------------------------------------------------------- AGT-026 / AGT-020 / AGT-009

#[test]
fn negotiated_cancel_uses_the_control_file_and_turn_ids_are_reported() {
    let r = rt();
    // stand-in adapter: reports a turn, shows work, and cancels itself when asked on its control file
    let script = r#"
printf '{"token":"%s","seq":1,"state":"working","turn":"turn-7"}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
echo "esc to interrupt"
tail -n 0 -F "$SEYAL_AGENT_CONTROL" 2>/dev/null | while read l; do
  clear; echo "GOT:$l"
  printf '{"token":"%s","seq":2,"state":"idle","turn":"turn-7","ack":"cancel"}\n' "$SEYAL_AGENT_TOKEN" >> "$SEYAL_AGENT_REPORT"
  break
done
sleep 60"#;
    start(&r, "ad", "adapter", script);
    until("turn id visible", 10, || {
        let v = ok(&r, "agent.get", json!({"agent": "ad"}));
        (v["turn"]["id"] == "turn-7").then_some(())
    });
    let g = ok(&r, "agent.get", json!({"agent": "ad"}));
    assert_eq!(g["turn"]["source"], "reported");
    let n = ok(
        &r,
        "adapter.negotiate",
        json!({"agent": "ad", "capabilities": ["cancel", "turn_ids", "bogus"]}),
    );
    assert_eq!(n["agreed"].as_array().unwrap().len(), 2);
    assert_eq!(n["unsupported"][0]["capability"], "bogus");
    wait_text(&r, "ad", "esc to interrupt");
    // a process that did not negotiate gets the interrupt fallback
    start(&r, "plain", "shell", "echo 'esc to interrupt'; sleep 60");
    wait_text(&r, "plain", "esc to interrupt");
    let c = ok(
        &r,
        "agent.cancel",
        json!({"agent": "plain", "wait_ms": 500}),
    );
    assert_eq!(c["method"], "interrupt");
    // the adapter agent: request goes through the control file, no signal, then ack + observed idle
    let c = ok(&r, "agent.cancel", json!({"agent": "ad", "wait_ms": 5000}));
    assert_eq!(c["method"], "adapter");
    assert_eq!(c["requested"], true);
    assert_eq!(c["adapter_ack"], true, "{c}");
    wait_text(&r, "ad", "GOT:");
    assert!(
        screen(&r, "ad").contains("\"op\": \"cancel\"")
            || screen(&r, "ad").contains("\"op\":\"cancel\"")
    );
    assert_eq!(c["confirmed"], true, "{c}");
}

// ---------------------------------------------------------------- AGT-024

#[test]
fn saved_views_project_without_changing_global_counts() {
    let r = rt();
    start(&r, "va", "alpha", "echo esc to interrupt; sleep 60");
    start(&r, "vb", "beta", "sleep 60");
    ok(
        &r,
        "agent.label",
        json!({"agent": "va", "labels": {"team": "red"}}),
    );
    wait_text(&r, "va", "esc to interrupt");
    ok(
        &r,
        "agent.view_save",
        json!({"name": "red-team", "filter": {"label": {"team": "red"}}}),
    );
    ok(
        &r,
        "agent.view_save",
        json!({"name": "working-only", "filter": {"state": "working"}}),
    );
    assert_eq!(
        code(
            &r,
            "agent.view_save",
            json!({"name": "bad", "filter": {"shell": "rm"}})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "agent.view_save",
            json!({"name": "Bad Name", "filter": {}})
        ),
        "invalid_params"
    );
    assert_eq!(
        ok(&r, "agent.view_list", json!({}))["views"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let all = ok(&r, "agent.rollup", json!({}));
    let red = ok(&r, "agent.rollup", json!({"view": "red-team"}));
    let wk = ok(&r, "agent.rollup", json!({"view": "working-only"}));
    assert_eq!(red["filtered"]["agents"].as_array().unwrap().len(), 1);
    assert_eq!(red["filtered"]["agents"][0]["agent"], "va");
    assert_eq!(wk["filtered"]["agents"][0]["agent"], "va");
    // the global side is identical whichever view is applied
    assert_eq!(all["global"], red["global"]);
    assert_eq!(all["global"], wk["global"]);
    assert_eq!(all["global"]["total"], 2);
    assert_eq!(
        code(&r, "agent.rollup", json!({"view": "nope"})),
        "not_found"
    );
    ok(&r, "agent.view_delete", json!({"name": "red-team"}));
    assert_eq!(
        code(&r, "agent.rollup", json!({"view": "red-team"})),
        "not_found"
    );
    assert_eq!(
        code(&r, "agent.view_delete", json!({"name": "red-team"})),
        "not_found"
    );
}

// ---------------------------------------------------------------- AGT-031

#[test]
fn attribution_names_an_agent_only_with_a_lease_and_a_sole_observed_process() {
    if Command::new("lsof").arg("-v").output().is_err() {
        common::skipped("lsof is not installed");
        return;
    }
    let r = rt();
    let d = repo("at", &[("a.txt", "base\n")]);
    ok(
        &r,
        "fan.start",
        json!({"id": "at", "repo": d, "prompt": "go", "max_parallel": 1,
        "attempts": [{"kind": "fake", "argv": ["sh", "-c", "echo mine > made.txt; sleep 60"]}]}),
    );
    let wt = until("worktree path", 60, || {
        let c = ok(&r, "fan.compare", json!({"id": "at"}));
        (c["attempts"][0]["observed_changes"]["files"] == 1)
            .then(|| c["attempts"][0]["worktree"].as_str().unwrap().to_string())
    });
    // the fan made the worktree for this agent: provenance, sole process
    let a = until("attributed", 60, || {
        let a = ok(&r, "attribution.changes", json!({"dir": wt}));
        (!a["files"][0]["candidates"].as_array().unwrap().is_empty()).then_some(a)
    });
    assert_eq!(a["files"][0]["attributed_to"]["agent"], "at-0");
    assert!(
        a["files"][0]["attributed_to"]["excludes"]
            .as_str()
            .unwrap()
            .contains("not observed")
    );
    // a second process in the same worktree breaks exclusivity: nobody is named. A candidate must
    // have existed when the file last changed, so touch the file after the intruder exists
    // (otherwise the result depends on how fast the intruder starts); then judge one observation:
    // lsof can miss a process under load, which only delays the two-candidate reading.
    start(&r, "intruder", "shell", &format!("cd '{wt}' && sleep 60"));
    std::fs::write(Path::new(&wt).join("made.txt"), "mine\n").unwrap();
    until("two candidates, nobody named", 60, || {
        let a = ok(&r, "attribution.changes", json!({"dir": wt}));
        (a["files"][0]["candidates"].as_array().unwrap().len() == 2).then(|| {
            assert!(a["files"][0]["attributed_to"].is_null(), "{a}");
        })
    });
    ok(&r, "agent.close", json!({"agent": "intruder"}));
    // a plain directory with a lone agent but no lease: candidate only
    let d2 = repo("at2", &[("a.txt", "base\n")]);
    start(
        &r,
        "solo",
        "shell",
        &format!("cd '{}' && echo x > new.txt; sleep 60", d2.display()),
    );
    until("solo candidate, nobody named without a lease", 60, || {
        let a = ok(&r, "attribution.changes", json!({"dir": d2}));
        (a["files"].as_array().is_some_and(|f| !f.is_empty())
            && !a["files"][0]["candidates"].as_array().unwrap().is_empty())
        .then(|| assert!(a["files"][0]["attributed_to"].is_null(), "{a}"))
    });
    // an explicit lease supplies the provenance; a conflicting lease is refused; release removes it
    ok(&r, "attribution.lease", json!({"dir": d2, "agent": "solo"}));
    until("leased solo is named", 60, || {
        let a = ok(&r, "attribution.changes", json!({"dir": d2}));
        (!a["files"][0]["candidates"].as_array().unwrap().is_empty()).then(|| {
            assert_eq!(a["files"][0]["attributed_to"]["agent"], "solo", "{a}");
        })
    });
    assert_eq!(
        code(&r, "attribution.lease", json!({"dir": d2, "agent": "at-0"})),
        "conflict"
    );
    assert_eq!(
        code(
            &r,
            "attribution.lease",
            json!({"dir": d2, "agent": "ghost"})
        ),
        "not_found"
    );
    ok(
        &r,
        "attribution.lease",
        json!({"dir": d2, "agent": "solo", "release": true}),
    );
    assert!(
        ok(&r, "attribution.changes", json!({"dir": d2}))["files"][0]["attributed_to"].is_null()
    );
}

// ---------------------------------------------------------------- AGT-035 / AGT-001

#[test]
fn preset_options_are_checked_against_the_installed_harness_help() {
    let r = rt();
    let all = ok(&r, "agent.presets", json!({"verify": true}));
    let mut checked = 0;
    for k in all.as_array().unwrap() {
        if k["installed"] != true {
            assert_eq!(k["options"]["model"]["supported"], Value::Null);
            continue;
        }
        let kind = k["kind"].as_str().unwrap();
        if k["verified_against"] != true {
            continue;
        }
        checked += 1;
        for p in k["permissions"].as_array().unwrap() {
            assert_eq!(p["verified"]["supported"], true, "{kind}: {p}");
        }
        assert_eq!(k["options"]["model"]["supported"], true, "{kind}: {k}");
    }
    // a made-up harness whose preset flag its own help does not list is reported unsupported
    let dir = tmp("fakeh");
    let exe = dir.join("fakeh");
    std::fs::write(&exe, "#!/bin/sh\necho 'usage: fakeh [--known]'; echo 'a fake harness used for tests; options listed here'\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let m = format!(
        r#"{{"version":1,"kinds":{{"fakeh":{{"command":["{}"],"model_args":["--model","{{}}"],
        "permissions":[{{"name":"ok","args":["--known"]}},{{"name":"bad","args":["--nonexistent-flag"]}}]}}}}}}"#,
        exe.display()
    );
    ok(&r, "agent.manifest_load", json!({"json": m}));
    let all = ok(&r, "agent.presets", json!({"verify": true}));
    let f = all
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "fakeh")
        .unwrap();
    assert_eq!(f["permissions"][0]["verified"]["supported"], true);
    assert_eq!(f["permissions"][1]["verified"]["supported"], false);
    assert_eq!(
        f["permissions"][1]["verified"]["missing"][0],
        "--nonexistent-flag"
    );
    assert_eq!(
        f["options"]["model"]["supported"], false,
        "--model is not in its help"
    );
    eprintln!("presets verified against real help: {checked}");
}

// ---------------------------------------------------------------- AGT-033

#[test]
fn a_real_container_wrapper_is_classified_unknown_never_by_name() {
    let have = Command::new("docker")
        .args(["image", "inspect", "ubuntu:24.04"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !have {
        common::skipped("docker or the ubuntu:24.04 image is not available");
        return;
    }
    let r = rt();
    let cname = format!("seyal-wrap-{}", std::process::id());
    // An unidentifiable process behind the wrapper, with no agent markers on screen.
    start(
        &r,
        "wrap",
        "claude",
        &format!(
            "exec docker run --rm -it --name {cname} ubuntu:24.04 sh -c 'echo INSIDE-CONTAINER; sleep 60'"
        ),
    );
    wait_text(&r, "wrap", "INSIDE-CONTAINER");
    let d = ok(&r, "agent.discover", json!({"agent": "wrap"}));
    let _ = Command::new("docker").args(["rm", "-f", &cname]).output();
    assert_eq!(d["classification"], "unknown", "{d}");
    assert_eq!(d["confirmed"], false);
    assert!(d["reason"].as_str().unwrap().contains("wrapper"), "{d}");
    assert!(
        d["wrappers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "docker")
    );
    // the declared kind and the screen text never promote it
    assert_eq!(d["declared_kind"], "claude");
}

#[test]
fn a_real_sandbox_wrapper_is_classified_unknown() {
    if !Path::new("/usr/bin/sandbox-exec").exists() {
        return;
    }
    let r = rt();
    start(
        &r,
        "sbx",
        "claude",
        "exec sandbox-exec -p '(version 1)(allow default)' sh -c 'echo INSIDE-SANDBOX; sleep 60'",
    );
    wait_text(&r, "sbx", "INSIDE-SANDBOX");
    let d = ok(&r, "agent.discover", json!({"agent": "sbx"}));
    assert_eq!(d["classification"], "unknown", "{d}");
    assert!(
        d["wrappers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "sandbox-exec")
            || d["processes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["name"] != "claude"),
        "{d}"
    );
}

// ---------------------------------------------------------------- AGT-003

#[test]
fn start_validates_the_program_and_can_wait_for_a_settled_screen() {
    let r = rt();
    // a program that does not exist is refused before any session is made
    assert_eq!(
        code(
            &r,
            "agent.start",
            json!({"name": "ghost", "kind": "x", "argv": ["/nonexistent/prog"]})
        ),
        "not_installed"
    );
    assert_eq!(
        code(
            &r,
            "agent.start",
            json!({"name": "ghost", "kind": "x", "argv": ["definitely-not-a-command-xyz"]})
        ),
        "not_installed"
    );
    assert_eq!(
        code(
            &r,
            "agent.start",
            json!({"name": "ghost", "kind": "x", "argv": ["sh", "bad\u{0}arg"]})
        ),
        "invalid_params"
    );
    assert_eq!(
        ok(&r, "agent.list", json!({})).as_array().unwrap().len(),
        0,
        "nothing was started"
    );
    // a data file is not executable
    let f = tmp("noexec").join("plain.txt");
    std::fs::write(&f, "x").unwrap();
    assert_eq!(
        code(
            &r,
            "agent.start",
            json!({"name": "ghost", "kind": "x", "argv": [f]})
        ),
        "not_installed"
    );
    // wait_ready: a slow starter is reported ready only once its screen settles
    let v = ok(
        &r,
        "agent.start",
        json!({"name": "slow", "kind": "x", "wait_ready": true, "ready_timeout_ms": 10000,
        "argv": ["sh", "-c", "sleep 0.5; echo BANNER; printf ' >'; sleep 60"]}),
    );
    assert_eq!(v["ready"]["ready"], true, "{v}");
    assert_eq!(v["ready"]["reason"], "settled");
    assert!(screen(&r, "slow").contains("BANNER"));
    // never ready within the timeout: said so, the agent still exists
    let v = ok(
        &r,
        "agent.start",
        json!({"name": "silent", "kind": "x", "wait_ready": true, "ready_timeout_ms": 600,
        "argv": ["sh", "-c", "sleep 60"]}),
    );
    assert_eq!(v["ready"]["ready"], false);
    assert_eq!(v["ready"]["reason"], "timeout");
    // exited before ready
    let v = ok(
        &r,
        "agent.start",
        json!({"name": "dies", "kind": "x", "wait_ready": true, "argv": ["sh", "-c", "exit 3"]}),
    );
    assert_eq!(v["ready"]["ready"], false);
    assert!(matches!(
        v["ready"]["reason"].as_str(),
        Some("exited") | Some("settled")
    ));
}

// ---------------------------------------------------------------- AGT-008 / AGT-009

#[test]
fn prompt_wait_reports_observed_outcomes_and_wait_matches_immediately() {
    let r = rt();
    // shows work for a moment after input, then settles
    start(
        &r,
        "pw",
        "x",
        "echo ready; while read l; do clear; echo 'working (esc to interrupt)'; sleep 1.2; clear; echo done-with:$l; printf ' >'; done",
    );
    wait_text(&r, "pw", "ready");
    let v = ok(
        &r,
        "agent.prompt",
        json!({"agent": "pw", "text": "job1", "wait": true, "timeout_ms": 20000}),
    );
    assert_eq!(v["started"], true, "{v}");
    assert_eq!(v["outcome"], "settled_after_activity");
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .contains("not say the task succeeded")
    );
    // wait on an already-settled agent returns at once and says so
    let w = ok(
        &r,
        "agent.wait",
        json!({"agents": ["pw"], "until": ["idle", "working", "blocked", "done", "unknown"], "timeout_ms": 5000}),
    );
    assert_eq!(w["satisfied"], true);
    assert_eq!(w["already_matched"], true);
    assert!(w["waited_ms"].as_u64().unwrap() < 1000);
    // work that never ends within the timeout is a stall, not a success
    start(
        &r,
        "st",
        "x",
        "echo ready; while read l; do echo 'working (esc to interrupt)'; sleep 60; done",
    );
    wait_text(&r, "st", "ready");
    let v = ok(
        &r,
        "agent.prompt",
        json!({"agent": "st", "text": "x", "wait": true, "timeout_ms": 2500}),
    );
    assert_eq!(v["timed_out"], true, "{v}");
    assert_eq!(v["outcome"], "stalled_working");
    let w = ok(
        &r,
        "agent.wait",
        json!({"agents": ["st"], "until": ["done"], "timeout_ms": 300}),
    );
    assert_eq!(
        (
            w["satisfied"].clone(),
            w["timed_out"].clone(),
            w["already_matched"].clone()
        ),
        (json!(false), json!(true), json!(false))
    );
    // a program that shows no reaction is uncertain, never assumed to have worked
    start(&r, "mute", "x", "echo ready; sleep 60");
    wait_text(&r, "mute", "ready");
    let v = ok(
        &r,
        "agent.prompt",
        json!({"agent": "mute", "text": "x", "wait": true, "timeout_ms": 7000}),
    );
    assert_eq!(v["outcome"], "uncertain_no_activity_seen", "{v}");
}

// ---------------------------------------------------------------- AGT-027..029

#[test]
fn worktree_list_reports_validity_ownership_and_provenance() {
    use std::os::unix::fs::MetadataExt;
    let r = rt();
    let d = repo("wl", &[("a.txt", "1\n")]);
    let w = ok(
        &r,
        "worktree.create",
        json!({"repo": d, "name": "one", "group": "batch-1", "by": "alice"}),
    );
    assert_eq!(w["existing_branch"], false);
    let l = ok(&r, "worktree.list", json!({"repo": d}));
    let ws = l["worktrees"].as_array().unwrap();
    assert_eq!(ws.len(), 2);
    assert_eq!(ws[0]["is_base"], true, "base checkout first");
    assert_eq!(l["base"], ws[0]["path"]);
    let one = &ws[1];
    assert_eq!(
        (
            one["branch"].clone(),
            one["valid"].clone(),
            one["owner_trusted"].clone()
        ),
        (
            json!(format!("{}/one", seyal_client::channel::DIR)),
            json!(true),
            json!(true)
        )
    );
    assert_eq!(one["provenance"]["group"], "batch-1");
    assert_eq!(one["provenance"]["by"], "alice");
    assert_eq!(one["provenance"]["baseline"], w["baseline"]);
    // a checkout whose directory vanished is listed as not valid (prunable), not silently dropped
    common::remove_own(w["path"].as_str().unwrap()).unwrap();
    let l = ok(&r, "worktree.list", json!({"repo": d}));
    let one = &l["worktrees"][1];
    assert_eq!(
        (one["exists"].clone(), one["valid"].clone()),
        (json!(false), json!(false))
    );
    // a repository owned by someone else is refused before git runs; the override names the exact path
    let not_mine = Path::new("/usr");
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if std::fs::metadata(not_mine).map(|m| m.uid()).unwrap_or(0) != me {
        assert_eq!(
            code(&r, "worktree.list", json!({"repo": not_mine})),
            "untrusted_ownership"
        );
        assert_eq!(
            code(
                &r,
                "worktree.list",
                json!({"repo": not_mine, "trust": ["/tmp"]})
            ),
            "untrusted_ownership"
        );
        assert_eq!(
            code(
                &r,
                "worktree.list",
                json!({"repo": not_mine, "trust": ["/usr"]})
            ),
            "not_a_repository",
            "override reaches git, which finds no repository there"
        );
        assert_eq!(
            code(
                &r,
                "worktree.create",
                json!({"repo": not_mine, "name": "x"})
            ),
            "untrusted_ownership"
        );
    }
}

#[test]
fn worktree_create_options_existing_branch_and_open() {
    let r = rt();
    let d = repo("wc", &[("a.txt", "1\n")]);
    let base = git(&d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("a.txt"), "2\n").unwrap();
    git(&d, &["commit", "-qam", "second"]);
    let out = tmp("wc-out").join("custom");
    // explicit branch + path + base
    let w = ok(
        &r,
        "worktree.create",
        json!({"repo": d, "name": "ex", "branch": "feat/x", "path": out, "base": base}),
    );
    assert_eq!(w["branch"], "feat/x");
    assert_eq!(w["baseline"], base.as_str());
    assert_eq!(
        Path::new(w["path"].as_str().unwrap()),
        std::fs::canonicalize(out.parent().unwrap())
            .unwrap()
            .join("custom")
    );
    assert_eq!(std::fs::read_to_string(out.join("a.txt")).unwrap(), "1\n");
    // refuse bad paths and branch names; the branch is checked out so a second checkout fails
    for bad in [
        json!({"path": "relative/dir"}),
        json!({"path": d.join(".git/inside")}),
        json!({"branch": "-bad"}),
        json!({"branch": "a..b"}),
        json!({"path": d}),
    ] {
        let mut p = json!({"repo": d, "name": "bad"});
        for (k, v) in bad.as_object().unwrap() {
            p[k] = v.clone();
        }
        assert!(r.call("worktree.create", p.clone()).is_err(), "{p}");
    }
    assert!(
        r.call(
            "worktree.create",
            json!({"repo": d, "name": "dup", "branch": "feat/x"})
        )
        .is_err()
    );
    // remove the checkout: the branch stays; reusing it keeps it as it is and refuses a base
    let rm = ok(&r, "worktree.remove", json!({"repo": d, "name": "ex"}));
    assert_eq!(rm["branch_kept"], true);
    assert!(!out.exists());
    assert!(git(&d, &["branch", "--list", "feat/x"]).contains("feat/x"));
    let tip = git(&d, &["rev-parse", "feat/x"]);
    assert!(
        r.call(
            "worktree.create",
            json!({"repo": d, "name": "again", "branch": "feat/x", "base": "HEAD"})
        )
        .is_err()
    );
    let w2 = ok(
        &r,
        "worktree.create",
        json!({"repo": d, "name": "again", "branch": "feat/x"}),
    );
    assert_eq!(
        (w2["existing_branch"].clone(), w2["baseline"].clone()),
        (json!(true), json!(tip))
    );
    assert_eq!(git(&d, &["rev-parse", "feat/x"]), tip, "never reset");
    // open + focus: a tab in the new directory
    let ws = ok(&r, "workspace.create", json!({"name": "wt"}));
    let w3 = ok(
        &r,
        "worktree.create",
        json!({"repo": d, "name": "opened", "open": true, "workspace": ws["workspace"], "focus": true}),
    );
    assert_eq!(w3["opened"]["focused"], true);
    assert!(w3["opened"]["session"].is_string());
    assert_eq!(
        code(
            &r,
            "worktree.create",
            json!({"repo": d, "name": "o2", "open": true})
        ),
        "invalid_params"
    );
}

#[test]
fn worktree_remove_takes_only_the_checkout_and_needs_force_for_work() {
    let r = rt();
    let d = repo("wr", &[("a.txt", "1\n")]);
    let w = ok(&r, "worktree.create", json!({"repo": d, "name": "rm1"}));
    let p = PathBuf::from(w["path"].as_str().unwrap());
    std::fs::write(p.join("new.txt"), "x").unwrap();
    assert_eq!(
        code(&r, "worktree.remove", json!({"repo": d, "name": "rm1"})),
        "git_failed"
    );
    assert!(p.exists());
    let rm = ok(
        &r,
        "worktree.remove",
        json!({"repo": d, "name": "rm1", "force": true}),
    );
    assert_eq!(rm["branch_kept"], true);
    assert!(!p.exists());
    let branch = format!("{}/rm1", seyal_client::channel::DIR);
    assert!(
        git(&d, &["branch", "--list", &branch]).contains(&branch),
        "branch never deleted automatically"
    );
    assert_eq!(
        code(&r, "worktree.remove", json!({"repo": d, "name": "ghost"})),
        "git_failed"
    );
}

/// A worktree the person made themselves has no creation record: Seyal never removes it, not
/// even with force (#548).
#[test]
fn worktree_remove_refuses_a_worktree_seyal_did_not_create() {
    let r = rt();
    let d = repo("wmine", &[("a.txt", "1\n")]);
    let p = common::channel_worktree(&d, "mine");
    git(
        &d,
        &["worktree", "add", "-q", "-b", "mine", p.to_str().unwrap()],
    );
    for force in [false, true] {
        let asked = json!({"repo": d, "name": "mine", "force": force});
        assert_eq!(code(&r, "worktree.remove", asked), "not_made_by_seyal");
        assert!(p.exists(), "the person's worktree stays (force {force})");
    }
}

/// A worktree created from inside another nests under `<outer>/worktrees/<inner>`, which the
/// outer worktree's status hides. Removing the outer one must not silently delete the inner
/// checkout and its uncommitted work, even with force.
#[test]
fn worktree_remove_refuses_while_it_contains_a_nested_worktree() {
    let r = rt();
    let d = repo("wnest", &[("a.txt", "1\n")]);
    let outer = PathBuf::from(
        ok(&r, "worktree.create", json!({"repo": d, "name": "outer"}))["path"]
            .as_str()
            .unwrap(),
    );
    let inner = PathBuf::from(
        ok(
            &r,
            "worktree.create",
            json!({"repo": outer.to_str().unwrap(), "name": "inner"}),
        )["path"]
            .as_str()
            .unwrap(),
    );
    assert!(
        inner.starts_with(&outer),
        "inner nested under outer: {inner:?}"
    );
    std::fs::write(inner.join("precious.txt"), "unsaved work").unwrap();
    for force in [false, true] {
        assert_eq!(
            code(
                &r,
                "worktree.remove",
                json!({"repo": d, "name": "outer", "force": force})
            ),
            "nested_worktree"
        );
        assert!(
            inner.join("precious.txt").exists(),
            "inner worktree's uncommitted work survives (force {force})"
        );
    }
    // Removing the inner one first, then the outer, works.
    ok(
        &r,
        "worktree.remove",
        json!({"repo": outer.to_str().unwrap(), "name": "inner", "force": true}),
    );
    ok(&r, "worktree.remove", json!({"repo": d, "name": "outer"}));
    assert!(!outer.exists(), "outer removed once empty");
}

// ---------------------------------------------------------------- AGT-030

#[test]
fn change_review_starts_from_a_recorded_dirty_state_and_lists_every_kind() {
    let r = rt();
    let d = repo(
        "cr",
        &[
            ("keep.txt", "k\n"),
            ("gone.txt", "g\n"),
            ("old.txt", "one\ntwo\nthree\nfour\nfive\n"),
            ("pre.txt", "p\n"),
        ],
    );
    // dirt that exists before the agent starts
    std::fs::write(d.join("pre.txt"), "p changed before\n").unwrap();
    std::fs::write(d.join("pre-untracked.txt"), "u\n").unwrap();
    let b = ok(&r, "changes.begin", json!({"path": d, "label": "agent1"}));
    assert_eq!(b["dirty_at_start"].as_array().unwrap().len(), 2);
    let id = b["id"].as_str().unwrap().to_string();
    // the agent's work: modify, delete, rename, add untracked, and one commit
    std::fs::write(d.join("keep.txt"), "k2\n").unwrap();
    std::fs::remove_file(d.join("gone.txt")).unwrap();
    git(&d, &["mv", "old.txt", "renamed.txt"]);
    std::fs::write(d.join("fresh.txt"), "f\n").unwrap();
    git(&d, &["add", "keep.txt"]);
    git(&d, &["commit", "-qm", "agent commit"]);
    std::fs::write(d.join("keep.txt"), "k3\n").unwrap();
    let c = ok(&r, "changes.get", json!({"path": d, "begin": id}));
    let by = |p: &str| {
        c["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == p)
            .cloned()
    };
    assert_eq!(by("keep.txt").unwrap()["kind"], "modified");
    assert_eq!(by("gone.txt").unwrap()["kind"], "deleted");
    let rn = by("renamed.txt").unwrap();
    assert_eq!(
        (rn["kind"].clone(), rn["from"].clone()),
        (json!("renamed"), json!("old.txt"))
    );
    let fr = by("fresh.txt").unwrap();
    assert_eq!(
        (fr["kind"].clone(), fr["untracked"].clone()),
        (json!("added"), json!(true))
    );
    // what was dirty before is not the agent's change, and is named as the starting state
    assert!(
        by("pre.txt").is_none() && by("pre-untracked.txt").is_none(),
        "{}",
        c["files"]
    );
    assert_eq!(c["baseline_dirty"].as_array().unwrap().len(), 2);
    assert_eq!(c["committed"][0]["subject"], "agent commit");
    assert!(c["uncommitted_paths"].as_u64().unwrap() >= 4);
    assert!(c["diff"].as_str().unwrap().contains("+k3"));
    assert_eq!(c["started_from"], id.as_str());
    // the plain form keeps its shape for existing clients
    let plain = ok(&r, "changes.get", json!({"path": d}));
    assert!(
        plain["observed"] == true
            && plain["files"][0]["path"].is_string()
            && plain["files"][0]["status"].is_string()
    );
    assert_eq!(
        code(&r, "changes.get", json!({"path": d, "begin": "nope"})),
        "git_failed"
    );
}

// ---------------------------------------------------------------- AGT-048 / AGT-049

#[test]
fn checkpoints_disclose_exclusions_and_leave_head_and_index_alone() {
    let r = rt();
    let d = repo(
        "cp",
        &[("a.txt", "1\n"), (".gitignore", "secret.env\nbuild/\n")],
    );
    std::fs::write(d.join("secret.env"), "TOKEN=x\n").unwrap();
    std::fs::create_dir_all(d.join("build")).unwrap();
    std::fs::write(d.join("build/out.bin"), "b").unwrap();
    std::fs::write(d.join("a.txt"), "staged\n").unwrap();
    git(&d, &["add", "a.txt"]);
    std::fs::write(d.join("untracked.txt"), "u\n").unwrap();
    let (head, cached) = (
        git(&d, &["rev-parse", "HEAD"]),
        git(&d, &["diff", "--cached"]),
    );
    let c = ok(&r, "checkpoint.create", json!({"path": d, "label": "one"}));
    assert_eq!(git(&d, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&d, &["diff", "--cached"]), cached, "index untouched");
    assert!(
        git(&d, &["branch", "--list"]).lines().count() == 1,
        "no branches created"
    );
    let ex = &c["excluded"];
    assert!(ex["ignored_count"].as_u64().unwrap() >= 2);
    let sample = ex["ignored_sample"].to_string();
    assert!(
        sample.contains("secret.env") && sample.contains("build/"),
        "{sample}"
    );
    // the snapshot holds the untracked file but not the ignored ones
    let id = c["id"].as_str().unwrap();
    let tree = git(
        &d,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            &common::channel_ref(format_args!("cp/{id}")),
        ],
    );
    assert!(
        tree.contains("untracked.txt")
            && !tree.contains("secret.env")
            && !tree.contains("build/out.bin"),
        "{tree}"
    );
}

#[test]
fn checkpoint_turn_boundary_and_automatic_checkpoints() {
    let r = rt();
    let d = repo("cpt", &[("a.txt", "1\n")]);
    // The agent stays busy until the test releases it (a fixed busy time would end before a
    // loaded machine finished the checkpoint calls below), then stops; the screen is cleared and
    // rewritten in one write so no blank frame (state unknown) sits between working and idle.
    let go = tmp("cpt-go").join("go");
    start(
        &r,
        "tb",
        "x",
        &format!(
            "cd '{}' && echo 'esc to interrupt'; echo w > made.txt; while [ ! -e '{}' ]; do sleep 0.05; done; printf '\\033[2J\\033[Hfinished\\n> '; sleep 60",
            d.display(),
            go.display()
        ),
    );
    wait_text(&r, "tb", "esc to interrupt");
    ok(&r, "checkpoint.auto", json!({"agent": "tb", "path": d}));
    assert_eq!(
        code(
            &r,
            "checkpoint.create",
            json!({"path": d, "label": "mid", "agent": "tb"})
        ),
        "not_at_turn_boundary"
    );
    ok(
        &r,
        "checkpoint.create",
        json!({"path": d, "label": "forced", "agent": "tb", "force": true}),
    );
    std::fs::write(&go, "").unwrap();
    wait_text(&r, "tb", "finished");
    // observing the turn end creates the automatic checkpoint
    let id = until("auto checkpoint", 30, || {
        ok(&r, "agent.get", json!({"agent": "tb"}));
        ok(&r, "checkpoint.list", json!({"path": d}))
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c.as_str().unwrap().starts_with("turn-1-"))
            .map(|c| c.as_str().unwrap().to_string())
    });
    let msg = git(
        &d,
        &[
            "log",
            "-1",
            "--format=%B",
            &common::channel_ref(format_args!("cp/{id}")),
        ],
    );
    assert!(
        msg.contains("\"agent\":\"tb\"") && msg.contains("observed"),
        "{msg}"
    );
    let tree = git(
        &d,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            &common::channel_ref(format_args!("cp/{id}")),
        ],
    );
    assert!(tree.contains("made.txt"));
    assert_eq!(
        code(&r, "checkpoint.auto", json!({"agent": "ghost", "path": d})),
        "not_found"
    );
}

#[test]
fn checkpoint_diff_preview_and_verified_restore_with_guards() {
    let r = rt();
    let d = repo("cpr", &[("a.txt", "1\n"), (".gitignore", "cache.tmp\n")]);
    std::fs::write(d.join("a.txt"), "v1\n").unwrap();
    let c1 = ok(&r, "checkpoint.create", json!({"path": d, "label": "v1"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    std::fs::write(d.join("a.txt"), "v2\n").unwrap();
    std::fs::write(d.join("added.txt"), "x\n").unwrap();
    let c2 = ok(&r, "checkpoint.create", json!({"path": d, "label": "v2"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    // diff between checkpoints and against the working tree
    let df = ok(&r, "checkpoint.diff", json!({"path": d, "a": c1, "b": c2}));
    let paths: Vec<_> = df["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect();
    assert!(paths.contains(&"a.txt".to_string()) && paths.contains(&"added.txt".to_string()));
    assert!(df["diff"].as_str().unwrap().contains("+v2"));
    std::fs::write(d.join("a.txt"), "v3\n").unwrap();
    let wt = ok(&r, "checkpoint.diff", json!({"path": d, "a": c2}));
    assert_eq!(wt["to"], "working tree");
    assert_eq!(wt["files"].as_array().unwrap().len(), 1);
    assert_eq!(
        code(&r, "checkpoint.diff", json!({"path": d, "a": "nope"})),
        "git_failed"
    );
    // preview changes nothing and names what would happen
    let pv = ok(
        &r,
        "checkpoint.restore",
        json!({"path": d, "id": c1, "preview": true}),
    );
    assert_eq!(pv["changed_anything"], false);
    assert_eq!(pv["would_write"], json!(["a.txt"]));
    assert_eq!(pv["would_remove"], json!(["added.txt"]));
    assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "v3\n");
    // an ignored file the checkpoint would write over is a conflict until allowed
    git(&d, &["checkout", "-q", "--", ".gitignore"]);
    std::fs::write(d.join(".gitignore"), "cache.tmp\na.txt\n").unwrap();
    let pv = ok(
        &r,
        "checkpoint.restore",
        json!({"path": d, "id": c1, "preview": true}),
    );
    assert_eq!(pv["excluded_conflicts"], json!(["a.txt"]));
    assert_eq!(
        code(&r, "checkpoint.restore", json!({"path": d, "id": c1})),
        "excluded_overwrite"
    );
    assert_eq!(
        std::fs::read_to_string(d.join("a.txt")).unwrap(),
        "v3\n",
        "refused untouched"
    );
    std::fs::write(d.join(".gitignore"), "cache.tmp\n").unwrap();
    // restore verifies the result and hands back an undo that verifies too
    let rs = ok(&r, "checkpoint.restore", json!({"path": d, "id": c1}));
    assert_eq!(rs["verified"], true);
    assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "v1\n");
    assert!(!d.join("added.txt").exists());
    let undo = &rs["undo"]["params"];
    let u = ok(
        &r,
        "checkpoint.restore",
        json!({"path": undo["path"], "id": undo["id"]}),
    );
    assert_eq!(u["verified"], true);
    assert_eq!(
        std::fs::read_to_string(d.join("a.txt")).unwrap(),
        "v3\n",
        "undo returns the pre-restore state"
    );
    // an agent working in the directory blocks a restore
    start(
        &r,
        "wk",
        "x",
        &format!("cd '{}' && echo 'esc to interrupt'; sleep 60", d.display()),
    );
    wait_text(&r, "wk", "esc to interrupt");
    if Command::new("lsof").arg("-v").output().is_ok() {
        until("writer seen", 10, || {
            (code(&r, "checkpoint.restore", json!({"path": d, "id": c1})) == "active_writer")
                .then_some(())
        });
        let pv = ok(
            &r,
            "checkpoint.restore",
            json!({"path": d, "id": c1, "preview": true}),
        );
        assert_eq!(pv["active_writers"], json!(["wk"]));
        ok(
            &r,
            "checkpoint.restore",
            json!({"path": d, "id": c1, "allow_active": true}),
        );
    }
}

// ---------------------------------------------------------------- AGT-045

#[test]
fn fan_attempts_record_their_own_validated_model_and_options() {
    let r = rt();
    let dir = tmp("fan-h");
    let exe = dir.join("fanh");
    std::fs::write(&exe, "#!/bin/sh\necho ARGS:$*\nsleep 60\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let m = format!(
        r#"{{"version":1,"kinds":{{"fanh":{{"command":["{}"],"models":["m1","m2"],"model_args":["--model","{{}}"],
        "permissions":[{{"name":"safe"}},{{"name":"yolo","args":["--yolo"],"weakens":true}}],"default_permission":"safe"}}}}}}"#,
        exe.display()
    );
    ok(&r, "agent.manifest_load", json!({"json": m}));
    let d = repo("fanm", &[("a.txt", "x\n")]);
    // an unsupported model or an unconfirmed weakening fails the whole fan before any worktree exists
    assert_eq!(
        code(
            &r,
            "fan.start",
            json!({"id": "bad", "repo": d, "prompt": "p", "attempts": [{"kind": "fanh", "model": "m1"}, {"kind": "fanh", "model": "zzz"}]})
        ),
        "unsupported_option"
    );
    assert_eq!(
        code(
            &r,
            "fan.start",
            json!({"id": "bad", "repo": d, "prompt": "p", "attempts": [{"kind": "fanh", "permission": "yolo"}]})
        ),
        "weakens_approvals"
    );
    assert_eq!(
        code(
            &r,
            "fan.start",
            json!({"id": "bad", "repo": d, "prompt": "p", "attempts": [{"kind": "fanh", "model": "m1", "argv": ["true"]}]})
        ),
        "invalid_params"
    );
    assert!(
        !d.join("worktrees").exists()
            || std::fs::read_dir(d.join("worktrees"))
                .unwrap()
                .next()
                .is_none()
    );
    let f = ok(
        &r,
        "fan.start",
        json!({"id": "fm", "repo": d, "prompt": "go", "max_parallel": 2,
        "attempts": [{"kind": "fanh", "model": "m1"}, {"kind": "fanh", "model": "m2"}]}),
    );
    assert_eq!(f["attempts"][0]["model"], "m1");
    assert_eq!(f["attempts"][1]["model"], "m2");
    assert_eq!(f["attempts"][0]["options"][1]["permission"], "safe");
    wait_text(&r, "fm-0", "ARGS:--model m1");
    wait_text(&r, "fm-1", "ARGS:--model m2");
    assert!(
        !screen(&r, "fm-0").contains("m2"),
        "each attempt has only its own options"
    );
}

#[test]
fn fan_holds_a_live_slot_after_an_uncorrelated_done() {
    let r = rt();
    let d = repo("fan-stamp", &[("a.txt", "base\n")]);
    let fan = ok(
        &r,
        "fan.start",
        json!({"id":"stamps","repo":d,"prompt":"go","max_parallel":1,
        "attempts":[{"kind":"fake","argv":["sh","-c","sleep 60"]},
                    {"kind":"fake","argv":["sh","-c","sleep 60"]}]}),
    );
    assert_eq!(fan["attempts"][0]["status"], "started");
    let agent = fan["attempts"][0]["agent"].clone();
    let stamp = ok(&r, "agent.get", json!({"agent":agent}))["submission"].clone();
    assert!(!stamp.is_null());
    common::report_ok(
        &r,
        json!({"agent":agent,"state":"working","submission":stamp}),
    );
    common::report_ok(&r, json!({"agent":agent,"state":"done"}));
    let status = || ok(&r, "fan.compare", json!({"id":"stamps"}))["attempts"][1]["status"].clone();
    assert_eq!(status(), "pending");
    common::report_ok(
        &r,
        json!({"agent":agent,"state":"idle","submission":stamp,"seq":1}),
    );
    assert_eq!(status(), "started");
}

#[path = "agents_finish/resolver.rs"]
mod resolver;
#[path = "agents_finish/run_identity.rs"]
mod run_identity;

#[test]
fn worktree_remove_protects_a_nested_checkout_from_another_repository() {
    let r = rt();
    let outer_repo = repo("wnest-other-outer", &[("a.txt", "outer")]);
    let other_repo = repo("wnest-other-inner", &[("b.txt", "inner")]);
    let outer = PathBuf::from(
        ok(
            &r,
            "worktree.create",
            json!({"repo": outer_repo, "name": "outer"}),
        )["path"]
            .as_str()
            .unwrap(),
    );
    let inner = outer.join("worktrees/other");
    git(
        &other_repo,
        &["worktree", "add", "--detach", inner.to_str().unwrap()],
    );
    std::fs::write(inner.join("precious.txt"), "unsaved work").unwrap();
    for force in [false, true] {
        assert_eq!(
            code(
                &r,
                "worktree.remove",
                json!({"repo": outer_repo, "name": "outer", "force": force})
            ),
            "nested_worktree"
        );
        assert_eq!(
            std::fs::read_to_string(inner.join("precious.txt")).unwrap(),
            "unsaved work"
        );
    }
    git(
        &other_repo,
        &["worktree", "remove", "--force", inner.to_str().unwrap()],
    );
    ok(
        &r,
        "worktree.remove",
        json!({"repo": outer_repo, "name": "outer"}),
    );
    assert!(!outer.exists());
}
