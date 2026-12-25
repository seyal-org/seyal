//! The PR step of shipping, run against a stand-in `gh` that records its arguments.
//! Single test in its own binary: it changes PATH for the process.
mod common;

use std::{os::unix::fs::PermissionsExt, path::Path, process::Command};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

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

#[test]
fn pr_step_runs_gh_with_exact_arguments_and_never_merges() {
    let r = Runtime::new();
    let base = std::env::temp_dir().join(format!("syshp-{}", std::process::id()));
    let _ = common::remove_own(&base);
    let (d, bare, bin) = (base.join("w"), base.join("bare"), base.join("bin"));
    for p in [&d, &bare, &bin] {
        std::fs::create_dir_all(p).unwrap();
    }
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(&d, &["init", "-q", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    std::fs::write(d.join("f.txt"), "1\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    git(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(d.join("f.txt"), "2\n").unwrap();

    let log = base.join("gh.log");
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\necho https://example.invalid/pr/7\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: this binary has one test, so no other thread reads the environment concurrently.
    unsafe {
        std::env::set_var(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        );
    }

    let call = |m: &str, p: Value| r.call(m, p).map_err(common::code);
    // The repository may define hooks or config git would run; a person trusts it explicitly
    // (SEC-021) before commit and push are offered. Trust is a no-op for a clean repository.
    let _ = call("git.trust", json!({"path": d, "confirm": "trust"}));
    let p = call("ship.preview", json!({"path": d})).unwrap();
    let plan = p["plan"].clone();
    let c = call(
        "ship.commit",
        json!({"plan": plan, "confirm": p["steps"]["commit"]["confirm"], "message": "m"}),
    )
    .unwrap();
    // before the push, no gh call happens
    assert_eq!(
        call(
            "ship.pr",
            json!({"plan": plan, "confirm": c["commit"], "title": "T"})
        )
        .unwrap_err(),
        "not_pushed"
    );
    assert!(!log.exists());
    call("ship.push", json!({"plan": plan, "confirm": c["commit"]})).unwrap();
    let pr = call(
        "ship.pr",
        json!({"plan": plan, "confirm": c["commit"], "title": "My title", "body": "Body\nline2"}),
    )
    .unwrap();
    assert_eq!(pr["pr"], "https://example.invalid/pr/7");
    assert_eq!(pr["merged"], false);
    let args = std::fs::read_to_string(&log).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(
        &args[..7],
        [
            "pr", "create", "--head", "feature", "--title", "My title", "--body"
        ]
    );
    assert!(
        args[7] == "Body" && !args.iter().any(|a| a.contains("merge")),
        "{args:?}"
    );
    // a failing gh is an explicit error, not success
    std::fs::write(&gh, "#!/bin/sh\necho boom >&2\nexit 3\n").unwrap();
    assert_eq!(
        call(
            "ship.pr",
            json!({"plan": plan, "confirm": c["commit"], "title": "T"})
        )
        .unwrap_err(),
        "pr_failed"
    );
}
