//! F19 final security recheck: an approval is shown whole or refused (NEW-1), a read never runs a
//! signature verifier the repository names (NEW-2).
mod common;

use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Command, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{gitsafe, runtime::Runtime};

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let base = std::fs::canonicalize(common::unique_dir(name)).unwrap();
    let state = base.join("state");
    std::fs::create_dir_all(&state).unwrap();
    (Runtime::with_state(Some(state.join("layout.json"))), base)
}

fn request(rt: &Arc<Runtime>, text: &str) -> Result<Value, seyal_core::proto::ErrorBody> {
    rt.call(
        "approval.request",
        json!({"action": "session.send_text", "params": {"session": "s1", "text": text}}),
    )
}

fn request_detail(rt: &Arc<Runtime>, text: &str) -> String {
    let r = request(rt, text).expect("a request within the approval detail cap is retained whole");
    let list = rt.call("request.list", json!({})).unwrap();
    list.as_array()
        .or_else(|| list["items"].as_array())
        .unwrap()
        .iter()
        .find(|x| x["id"] == r["request"])
        .map(|x| x["detail"].as_str().unwrap().to_string())
        .expect("the request is listed")
}

#[test]
fn approval_detail_keeps_the_original_cap_and_is_never_cut() {
    const APPROVAL_DETAIL_CAP: usize = 2_000;
    let (rt, _b) = rt("approval-detail-cap");
    let empty = json!({"session": "s1", "text": ""}).to_string();
    let overhead = empty.chars().count();

    let under_text = "u".repeat(APPROVAL_DETAIL_CAP - overhead - 1);
    let under_expected = json!({"session": "s1", "text": under_text}).to_string();
    assert_eq!(under_expected.chars().count(), APPROVAL_DETAIL_CAP - 1);
    assert_eq!(request_detail(&rt, &under_text), under_expected);

    let exact_text = "x".repeat(APPROVAL_DETAIL_CAP - overhead);
    let exact_expected = json!({"session": "s1", "text": exact_text}).to_string();
    assert_eq!(exact_expected.chars().count(), APPROVAL_DETAIL_CAP);
    assert_eq!(request_detail(&rt, &exact_text), exact_expected);

    let listed_ids = || {
        let list = rt.call("request.list", json!({})).unwrap();
        list.as_array()
            .or_else(|| list["items"].as_array())
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let before = listed_ids();
    let over_text = "o".repeat(APPROVAL_DETAIL_CAP - overhead + 1);
    let e = request(&rt, &over_text).expect_err("details over the display cap must be refused");
    assert_eq!(e.code, "invalid_params", "{e:?}");
    assert_eq!(
        listed_ids(),
        before,
        "the refused detail created no request"
    );
}

fn git(dir: &std::path::Path, args: &[&str], stdin: Option<&str>) -> String {
    use std::io::Write;
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdout(std::process::Stdio::piped())
        .stdin(std::process::Stdio::piped());
    let mut ch = c.spawn().unwrap();
    if let Some(s) = stdin {
        ch.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
    } else {
        drop(ch.stdin.take());
    }
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "git {args:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// A repository whose last commit carries a forged signature header, `log.showSignature` on and
/// `gpg.format=ssh`: no program is named, so git looks `ssh-keygen` up on PATH.
fn forged_signature_repo(d: &std::path::Path) -> PathBuf {
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "main"], None);
    std::fs::write(r.join("f"), "1\n").unwrap();
    git(&r, &["add", "-A"], None);
    git(&r, &["commit", "-q", "-m", "1"], None);
    let tree = git(&r, &["rev-parse", "HEAD^{tree}"], None);
    let parent = git(&r, &["rev-parse", "HEAD"], None);
    let body = format!(
        "tree {tree}\nparent {parent}\nauthor t <t@t> 1700000000 +0000\ncommitter t <t@t> 1700000000 +0000\ngpgsig -----BEGIN SSH SIGNATURE-----\n AAAA\n -----END SSH SIGNATURE-----\n\nforged\n"
    );
    let c = git(
        &r,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        Some(&body),
    );
    git(&r, &["update-ref", "HEAD", &c], None);
    std::fs::write(r.join("allowed"), "").unwrap();
    for (k, v) in [
        ("log.showSignature", "true"),
        ("gpg.format", "ssh"),
        (
            "gpg.ssh.allowedSignersFile",
            r.join("allowed").to_str().unwrap(),
        ),
    ] {
        git(&r, &["config", k, v], None);
    }
    r
}

/// Runs inside a child test process whose PATH starts with a directory holding a fake
/// `ssh-keygen` (a test cannot change its own environment): reads through gitsafe.
#[test]
fn signature_inner() {
    let Ok(repo) = std::env::var("SEYAL_SIG_REPO") else {
        return;
    };
    for args in [
        &["log", "-1", "--format=%B", "HEAD"][..],
        &["log", "-1", "HEAD"][..],
        &["show", "-s", "HEAD"][..],
    ] {
        let output = gitsafe::git(&repo, args).expect("guarded normal read succeeds");
        assert!(
            !output.is_empty(),
            "guarded read returns normal output: {args:?}"
        );
    }
    // The control: plain git, same environment.
    if std::env::var("SEYAL_SIG_CONTROL").is_ok() {
        let _ = Command::new("git")
            .current_dir(&repo)
            .args(["log", "-1", "HEAD"])
            .output();
    }
}

fn run_inner(d: &std::path::Path, control: bool) -> usize {
    let marks = d.join("marks");
    let fake = d.join("fake");
    std::fs::create_dir_all(&marks).unwrap();
    std::fs::create_dir_all(&fake).unwrap();
    let prog = fake.join("ssh-keygen");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\necho \"$0 $@\" > '{}'/ran-$$\nexit 1\n",
            marks.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = forged_signature_repo(d);
    let path = format!(
        "{}:{}",
        fake.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "signature_inner", "--test-threads=1"])
        .env("PATH", path)
        .env("SEYAL_SIG_REPO", &r)
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    if control {
        c.env("SEYAL_SIG_CONTROL", "1");
    }
    assert!(c.output().unwrap().status.success());
    std::fs::read_dir(&marks).unwrap().count()
}

#[test]
fn a_read_never_runs_a_signature_verifier_found_on_path() {
    // Control: plain git in that environment does run the verifier (else this test proves nothing).
    let c = std::fs::canonicalize(common::unique_dir("sig-control")).unwrap();
    assert!(
        run_inner(&c, true) > 0,
        "control: the fake verifier was not run by plain git"
    );
    let d = std::fs::canonicalize(common::unique_dir("sig-read")).unwrap();
    assert_eq!(
        run_inner(&d, false),
        0,
        "a read ran the repository's verifier"
    );
}

#[test]
fn the_file_the_config_watcher_applies_is_readable_but_not_writable_through_files() {
    let (rt, base) = rt("watched-config");
    let state = base.join("state");
    let conf = state.join("config.conf");
    std::fs::write(&conf, "# mine\n").unwrap();
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let session = tab["session"].as_str().unwrap().to_owned();
    // Still readable.
    assert_eq!(
        rt.call("files.preview", json!({"path": conf})).unwrap()["text"],
        "# mine\n"
    );
    // Not writable by content writers, by name or through an alias (one that has the same
    // identity but another name; a second hard link is also refused for its own reason, so the
    // plain names are tried before the alias exists).
    let try_write = |target: &std::path::Path| {
        common::code(
            rt.call(
                "capture.start",
                json!({"session": session, "path": target, "overwrite": true}),
            )
            .expect_err("a content writer must not reach the watched config"),
        )
    };
    assert_eq!(try_write(&conf), "denied");
    assert_eq!(try_write(&state.join("CONFIG.CONF")), "denied");
    let alias = state.join("alias.txt");
    std::os::unix::fs::symlink(&conf, &alias).unwrap();
    assert_eq!(try_write(&alias), "denied");
    assert_eq!(std::fs::read_to_string(&conf).unwrap(), "# mine\n");
    // Another file in the state directory is still writable by a content writer.
    assert!(
        rt.call(
            "capture.start",
            json!({"session": session, "path": state.join("capture.txt"), "overwrite": true}),
        )
        .is_ok()
    );
}
