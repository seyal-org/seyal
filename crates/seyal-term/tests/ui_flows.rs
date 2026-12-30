#![cfg(unix)]
//! Whole-window flows through the real window pipeline (the offscreen snapshot harness): default
//! shortcuts, typing into a second pane, and overlays that must change what is drawn. Each flow
//! runs `seyal-term --snapshot --script` with its own HOME, state and socket. Skipped, and
//! counted as skipped, when no GPU adapter exists; a software adapter proves the pipeline but
//! not GPU qualification.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// The default shortcut leader as the script's chord syntax spells it.
fn leader() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl+Shift"
    }
}

/// Runs the script; `None` (recorded as skipped) when there is no GPU adapter.
fn run(tag: &str, steps: Vec<Value>) -> Option<PathBuf> {
    run_in(common::unique_dir(tag), tag, steps)
}

fn run_in(dir: PathBuf, tag: &str, steps: Vec<Value>) -> Option<PathBuf> {
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args(["--snapshot"])
        .arg(dir.join("final.png"))
        .args(["--size", "1200x720", "--scale", "1", "--script"])
        .arg(dir.join("steps.json"))
        .env("HOME", &dir)
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .env_remove("SEYAL_PANE")
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_PANE_ROUTE")
        .env_remove("SEYAL_SESSION")
        .env_remove("SEYAL_SHELL_INTEGRATION")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if common::no_gpu(&stderr) {
        common::skipped(&format!("window flow {tag}: {stderr}"));
        return None;
    }
    assert!(out.status.success(), "{tag} failed:\n{stderr}");
    // Names the adapter the picture was drawn on (hardware or software).
    eprintln!("{tag}: {stderr}");
    Some(dir)
}

fn shell_pane(marker: &str) -> Value {
    json!({"action":"pane.restore","params":{"argv":["/bin/sh","-c",
        format!("printf '{marker}\\r\\n'; exec cat")]}})
}

fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_split_shortcut_opens_a_second_shell_that_takes_typed_input() {
    let split = format!("{}+D", leader());
    let Some(dir) = run(
        "flow-split",
        vec![
            shell_pane("first-pane-ready"),
            json!({"assert_pane_text":{"pane":0,"contains":"first-pane-ready"}}),
            json!({"assert_views":1}),
            json!({"key":split}),
            json!({"assert_views":2}),
            json!({"type":"text","session":"focused","text":"echo second-$((6*7))\n"}),
            json!({"assert_pane_text":{"pane":1,"contains":"second-42"}}),
            // The first pane is untouched by what was typed into the second.
            json!({"assert_pane_text":{"pane":0,"absent":"second-42"}}),
        ],
    ) else {
        return;
    };
    assert!(dir.join("final.png").exists());
}

#[test]
fn overlays_change_what_the_window_draws_and_escape_restores_it() {
    // The script handler matches exactly these two spellings, so the leader cannot be reused.
    let palette = if cfg!(target_os = "macos") {
        "Cmd+Shift+P"
    } else {
        "Ctrl+Shift+P"
    };
    let dir = common::unique_dir("flow-overlays");
    let shot = |name: &str| json!({"snapshot": dir.join(name).to_str().unwrap()});
    let Some(dir) = run_in(
        dir.clone(),
        "flow-overlays",
        vec![
            shell_pane("overlay-base"),
            json!({"assert_pane_text":{"pane":0,"contains":"overlay-base"}}),
            shot("plain.png"),
            shot("plain-again.png"),
            json!({"key":palette}),
            shot("palette.png"),
            json!({"key":"Escape"}),
            json!({"key":"Activity"}),
            shot("activity.png"),
            json!({"key":"Escape"}),
        ],
    ) else {
        return;
    };
    let plain = bytes(&dir.join("plain.png"));
    // With nothing changed two frames are identical, so a different frame below is the overlay.
    assert_eq!(
        plain,
        bytes(&dir.join("plain-again.png")),
        "frames are not stable"
    );
    assert_ne!(plain, bytes(&dir.join("palette.png")), "palette not drawn");
    assert_ne!(
        plain,
        bytes(&dir.join("activity.png")),
        "activity not drawn"
    );
    assert_ne!(
        bytes(&dir.join("palette.png")),
        bytes(&dir.join("activity.png")),
        "the two overlays drew the same picture"
    );
}

#[test]
fn five_workers_write_in_separate_worktrees_across_tabs_and_return_to_shell() {
    let dir = common::unique_dir("flow-five-worktrees");
    let tasks_capture = dir.join("tasks.png");
    let now_capture = dir.join("now.png");
    let repo = dir.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    git(&repo, &["config", "user.name", "Fixture"]);
    git(&repo, &["config", "user.email", "fixture@invalid.example"]);
    git(&repo, &["config", "core.hooksPath", "/dev/null"]);
    std::fs::write(repo.join("seed.txt"), "base\n").unwrap();
    git(&repo, &["add", "seed.txt"]);
    git(&repo, &["commit", "--quiet", "-m", "base"]);

    let workers = ["billing", "schema", "docs", "import", "release"];
    let placements = ["tab", "split", "tab", "split", "tab"];
    let ready = "stty -echo; printf 'standin-ready\\r\\n> '; while IFS= read -r line; do case \"$line\" in *\"write-$1\"*) printf 'Updating %s\\r\\n' \"$1\"; printf '%s\\n' \"$PWD\" | tr '[:lower:]' '[:upper:]' > \"$2\"; sleep 1.25; printf 'computed-%s\\r\\nstandin-ready\\r\\n> ' \"$1\" ;; esac; done";
    let mut steps = vec![
        json!({
            "action":"agent.start",
            "params":{"name":"fixture-lead","kind":"standin","cwd":repo,
                "argv":["/bin/sh","-c","printf 'standin-ready\\n> '; while IFS= read -r line; do printf '> '; done"],
                "placement":"tab","focus":false}
        }),
        json!({
            "action":"agent.start",
            "params":{"name":"fixture-aux","kind":"standin","cwd":repo,
                "argv":["/bin/sh","-c","printf 'standin-ready\\n> '; while IFS= read -r line; do printf '> '; done"],
                "placement":"tab","focus":false}
        }),
        json!({"wait_ms":250}),
    ];
    for (index, name) in workers.iter().enumerate() {
        let mut params = json!({
            "name":name,
            "kind":"standin",
            "worktree":{"repo":repo,"name":name},
            "argv":["/bin/sh","-c",ready,"standin",name,format!("worker-{index}.txt")],
            "placement":placements[index],
            "focus":false
        });
        if index == 1 {
            params["from"] = json!("billing");
            params["dir"] = json!("right");
        } else if index == 3 {
            params["from"] = json!("docs");
            params["dir"] = json!("right");
        }
        steps.push(json!({"action":"agent.start","params":params}));
    }
    steps.push(json!({"wait_ms":2600}));
    for (index, worker) in workers.iter().enumerate() {
        steps.push(json!({
            "action":"agent.task",
            "params":{"from":if index < 3 { "fixture-lead" } else { "fixture-aux" },"to":worker,
                "task":format!("write-{worker}"),"wake":false,"reply":"turn"}
        }));
        steps.push(json!({"wait_ms":720}));
    }
    steps.push(json!({"wait_ms":3600}));
    for name in &workers {
        steps.push(json!({"action":"agent.focus","params":{"agent":name,"panel":"changes"}}));
        steps.push(json!({"assert_agent_focused":name}));
        steps.push(
            json!({"assert_pane_text":{"pane":"focused","contains":format!("computed-{name}")}}),
        );
    }

    for name in &workers {
        steps.push(json!({"action":"agent.focus","params":{"agent":name,"panel":"changes"}}));
        steps.push(json!({"assert_agent_focused":name}));
    }
    steps.extend([
        json!({"key":"Activity"}),
        json!({"wait_ms":350}),
        json!({"key":"End"}),
        json!({"key":"Enter"}),
        json!({"wait_ms":250}),
        json!({"assert_run_view":"now"}),
        json!({"key":"T"}),
        json!({"assert_run_view":"timeline"}),
        json!({"key":"K"}),
        json!({"assert_run_view":"tasks"}),
        json!({"snapshot":tasks_capture}),
        json!({"key":"C"}),
        json!({"assert_run_view":"changes"}),
        json!({"key":"N"}),
        json!({"assert_run_view":"now"}),
        json!({"snapshot":now_capture}),
        json!({"action":"agent.focus","params":{"agent":"release","panel":"changes"}}),
        json!({"assert_agent_focused":"release"}),
        json!({"action":"tab.select","params":{"index":0}}),
        json!({"action":"pane.focus","params":{"pane":"initial"}}),
        json!({"action":"session.type_text","params":{"session":"focused","text":"printf 'ordinary-shell-usable\\n'\n"}}),
        json!({"assert_pane_text":{"pane":"focused","contains":"ordinary-shell-usable"}}),
    ]);
    steps.extend([
        json!({"action":"tab.select","params":{"last":true}}),
        json!({"action":"tab.select","params":{"index":0}}),
        json!({"action":"session.type_text","params":{"session":"focused","text":"printf 'ordinary-shell-tab-returned\\n'\n"}}),
        json!({"assert_pane_text":{"pane":"focused","contains":"ordinary-shell-tab-returned"}}),
    ]);

    let Some(_output_dir) = run_in(dir.clone(), "flow-five-worktrees", steps) else {
        return;
    };
    let evidence =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/qualification/ui-five-workers");
    std::fs::create_dir_all(&evidence).unwrap();
    std::fs::copy(&tasks_capture, evidence.join("tasks.png")).unwrap();
    std::fs::copy(&now_capture, evidence.join("now.png")).unwrap();
    for (index, name) in workers.iter().enumerate() {
        // Where this build's channel puts the worktrees it makes.
        let mut worktree = repo.join("worktrees");
        if !seyal_client::channel::RELEASE {
            worktree.push(format!(".{}", seyal_client::channel::DIR));
        }
        worktree.push(name);
        let marker = worktree.join(format!("worker-{index}.txt"));
        let expected = format!("{}\n", worktree.to_string_lossy().to_uppercase());
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap_or_else(|error| {
                panic!("worker {index} did not write {}: {error}", marker.display())
            }),
            expected,
            "worker {index} must compute its marker from its actual working directory"
        );
        assert!(
            !repo.join(format!("worker-{index}.txt")).exists(),
            "worker {index} wrote in the base checkout instead of its own worktree"
        );
    }
    assert!(dir.join("final.png").exists());
}
