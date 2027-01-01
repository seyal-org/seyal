//! Where an agent works: its fixed home and the repositories its process entered, read with no
//! panel attached (as the CLI and tools read them).
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repository under the temp folder as the system names it, which on some systems is a link.
fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("seyal-places-{name}-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    dir
}

fn canon(p: &Path) -> String {
    std::fs::canonicalize(p).unwrap().display().to_string()
}

fn start(rt: &std::sync::Arc<Runtime>, cwd: &Path, script: &str) {
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":"mover","workspace":ws,"cwd":cwd,"argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
}

/// Reads the agent (no `panel.state` anywhere) until `ready`.
fn until(rt: &std::sync::Arc<Runtime>, ready: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let view = rt.call("agent.get", json!({"agent": "mover"})).unwrap();
        if ready(&view) || Instant::now() > deadline {
            return view;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_headless_reader_sees_the_home_and_the_repositories_entered_once_each() {
    let (home, away, spoof) = (repo("home"), repo("away"), repo("spoof"));
    // The agent starts through a link to its folder; the folder and the link are one place.
    let link = std::env::temp_dir().join(format!("seyal-places-link-{}", std::process::id()));
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&home, &link).unwrap();
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"runs.git_evidence","value":false,"confirm":true}),
    )
    .unwrap();
    let script = format!(
        "echo CWD='{}'; sleep 1; cd '{}'; sleep 320",
        spoof.display(),
        away.display()
    );
    start(&rt, &link, &script);
    let away_text = canon(&away);
    let view = until(&rt, |v| {
        v["repos"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| *x == away_text))
    });
    assert_eq!(view["home"]["path"], canon(&home), "{view}");
    assert_eq!(view["home"]["repo"], canon(&home), "{view}");
    assert_eq!(view["repos"], json!([canon(&home), away_text]), "{view}");
    assert!(
        !view["repos"].to_string().contains(&canon(&spoof)),
        "screen text is not a place: {view}"
    );
    let listed = rt.call("agent.list", json!({})).unwrap();
    let listed = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["agent"] == "mover")
        .unwrap();
    assert_eq!(listed["repos"], json!([canon(&home), canon(&away)]));
    let refs = Command::new("git")
        .current_dir(&home)
        .args(["for-each-ref", &common::channel_ref("runs")])
        .output()
        .unwrap();
    assert!(refs.status.success());
    assert!(refs.stdout.is_empty(), "no run refs are needed for places");
    // A count reaches the activity view; the full list stays in the agent's own view.
    let activity = rt
        .call("activity.state", json!({"processes": false}))
        .unwrap();
    assert_eq!(activity["agents"][0]["repo_count"], 2, "{activity}");
    assert!(activity["agents"][0]["repos"].is_null());
    // One call gives the changes of every repository, the home first.
    let all = rt.call("changes.get", json!({"agent": "mover"})).unwrap();
    let repos = all["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 2, "{all}");
    assert_eq!(
        (repos[0]["repo"].clone(), repos[0]["home"].clone()),
        (json!(canon(&home)), json!(true))
    );
    assert_eq!(repos[1]["home"], false);
    for r in repos {
        assert_eq!(r["changes"]["files"][0]["path"], "a.txt", "{all}");
        assert!(r["changes"]["diff"].is_null(), "no diff text: {all}");
    }
    let both = rt
        .call(
            "changes.get",
            json!({"agent": "mover", "path": canon(&home)}),
        )
        .unwrap_err();
    assert_eq!(both.code, "invalid_params");
    assert_eq!(both.message, "give path or agent, not both");
    let _ = std::fs::remove_file(&link);
    let _ = common::remove_own(&home);
    let _ = common::remove_own(&away);
    let _ = common::remove_own(&spoof);
}

#[test]
fn a_worktree_is_the_home_repository_and_the_repository_it_sits_in_is_another() {
    let main = repo("main");
    git(
        &main,
        &["worktree", "add", "-q", "-b", "fix", "worktrees/fix"],
    );
    let wt = main.join("worktrees/fix");
    let rt = Runtime::new();
    // The agent starts in its worktree and then moves up into the repository holding it.
    let script = format!("sleep 1; cd '{}'; sleep 320", main.display());
    start(&rt, &wt, &script);
    let main_text = canon(&main);
    let view = until(&rt, |v| {
        v["repos"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| *x == main_text))
    });
    assert_eq!(view["home"]["repo"], canon(&wt), "{view}");
    assert_eq!(view["repos"], json!([canon(&wt), main_text]), "{view}");
    assert_eq!(view["home"]["branch"], "fix", "{view}");
    let _ = common::remove_own(&main);
}

#[test]
fn declared_edits_distinguish_shared_unknown_and_changed_since_after_restart() {
    let checkout = repo("edit-evidence");
    let layout = common::unique_dir("p18-edit-restart").join("layout.json");
    let rt = Runtime::try_with_state(Some(layout.clone())).unwrap();
    let profile = json!({"version":1,"kinds":{"writer":{
        "command":["/bin/sh"],
        "hooks":{
            "settings":[".seyal-test-writer","hooks.json"],
            "events":[{"event":"AfterEdit","report":"hook"}],
            "rules":[],
            "edit":{"event":"AfterEdit","path_field":"tool_input.file_path"}
        }
    }}});
    rt.call("agent.manifest_load", json!({"json":profile.to_string()}))
        .unwrap();
    let workspace = rt
        .call("workspace.create", json!({"name":"edits"}))
        .unwrap();
    let mut first = None;
    std::fs::write(checkout.join("package.json"), "first agent").unwrap();
    std::fs::write(checkout.join("by-hand.txt"), "hand edit during the run").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(checkout.join(".git/config"), checkout.join("link.txt")).unwrap();
    for (agent, content) in [("first", "first agent"), ("second", "second agent")] {
        let opened = rt
            .call(
                "agent.start",
                json!({
                    "kind":"writer", "name":agent, "workspace":workspace["workspace"],
                    "cwd":checkout, "argv":["/bin/sh","-c","sleep 320"]
                }),
            )
            .unwrap();
        if agent == "first" {
            first = Some(opened.clone());
        }
        std::fs::write(checkout.join("package.json"), content).unwrap();
        // An in-process stand-in for the caller caps the server gives a verified pane
        // connection. Socket binding and OS ancestry checks run on real service connections.
        let pane_caller = seyal_core::access::Caller {
            scopes: vec!["read".into(), "input".into()],
            sessions: Some(vec![opened["session"].as_str().unwrap().to_owned()]),
            panes: Some(vec![opened["pane"].as_str().unwrap().to_owned()]),
            ..seyal_core::access::Caller::embedded()
        };
        seyal_core::access::with_caller(Some(pane_caller), || {
            let needs = rt.call("pane.report", json!({
                "pane":opened["pane"], "hook":{"kind":"writer","event":"AfterEdit","needs":true}
            })).unwrap();
            for file in ["package.json", "link.txt"] {
                rt.call(
                    "pane.report",
                    json!({
                        "pane":opened["pane"], "hook":{
                            "kind":"writer","event":"AfterEdit","edit_path":checkout.join(file),
                            "revision":needs["revision"], "fields":{"content":"never forward"}
                        }
                    }),
                )
                .unwrap();
            }
        });
    }
    let changes =
        |rt: &std::sync::Arc<Runtime>| rt.call("changes.get", json!({"path":checkout})).unwrap();
    let view = changes(&rt);
    let attribution = &view["attribution"];
    assert_eq!(
        attribution["package.json"]["changed_since"], false,
        "{view}"
    );
    let agents = attribution["package.json"]["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 2, "{view}");
    assert!(agents.iter().any(|a| a["agent"] == "first"));
    assert!(agents.iter().any(|a| a["agent"] == "second"));
    for unknown in ["a.txt", "by-hand.txt", "link.txt"] {
        assert!(attribution[unknown].is_null(), "{view}");
    }
    let sub = checkout.join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("package.json"), "second agent").unwrap();
    git(&checkout, &["config", "diff.relative", "true"]);
    let sub_changes = rt.call("changes.get", json!({"path":sub})).unwrap();
    assert!(
        sub_changes["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == "package.json"),
        "{sub_changes}"
    );
    assert!(
        sub_changes["attribution"]["package.json"].is_null(),
        "{sub_changes}"
    );
    git(&checkout, &["config", "--unset", "diff.relative"]);

    let start = rt.call("changes.begin", json!({"path":checkout})).unwrap();
    std::fs::write(checkout.join("package.json"), "since the different base").unwrap();
    let started = rt
        .call("changes.get", json!({"path":checkout,"begin":start["id"]}))
        .unwrap();
    assert!(started["attribution"].is_null(), "{started}");
    std::fs::write(checkout.join("package.json"), "second agent").unwrap();
    let first = first.unwrap();
    let scope = seyal_core::access::Caller {
        sessions: Some(vec![first["session"].as_str().unwrap().to_owned()]),
        panes: Some(vec![first["pane"].as_str().unwrap().to_owned()]),
        ..seyal_core::access::Caller::embedded()
    };
    let restricted = seyal_core::access::with_caller(Some(scope), || {
        rt.call("changes.get", json!({"path":checkout}))
    });
    assert_eq!(restricted.unwrap_err().code, "denied");
    let mut grant = seyal_core::access::Caller {
        scopes: vec!["read".into()],
        actions: Some(vec!["changes.get".into()]),
        ..seyal_core::access::Caller::full()
    };
    let scoped = seyal_core::access::with_caller(Some(grant.clone()), || changes(&rt));
    assert!(scoped["attribution"].is_null(), "{scoped}");
    grant.actions.as_mut().unwrap().push("agent.get".into());
    let scoped = seyal_core::access::with_caller(Some(grant), || changes(&rt));
    assert_eq!(scoped["attribution"], view["attribution"], "{scoped}");

    std::fs::write(checkout.join("package.json"), "later hand edit").unwrap();
    assert_eq!(
        changes(&rt)["attribution"]["package.json"]["changed_since"],
        true
    );
    let run = rt.call("agent.get", json!({"agent":"first"})).unwrap()["run_id"].clone();
    rt.call("agent.close", json!({"agent":"first", "confirm":true}))
        .unwrap();
    rt.call("agent.close", json!({"agent":"second", "confirm":true}))
        .unwrap();
    rt.shutdown(Duration::from_secs(5));
    drop(rt);

    let records = layout.parent().unwrap().join("runs");
    let run_dir = records.join(run.as_str().unwrap());
    let legacy: Value =
        serde_json::from_slice(&std::fs::read(run_dir.join("run.json")).unwrap()).unwrap();
    assert!(
        legacy.get("edits").is_none() && legacy.get("verified_repos").is_none(),
        "{legacy}"
    );
    let restarted = Runtime::try_with_state(Some(layout)).unwrap();
    assert_eq!(
        changes(&restarted)["attribution"]["package.json"]["changed_since"],
        true
    );
    restarted
        .call("files.roots", json!({"set":[checkout]}))
        .unwrap();
    let grant = seyal_core::access::Caller {
        scopes: vec!["read".into()],
        actions: Some(vec!["changes.get".into(), "agent.get".into()]),
        ..seyal_core::access::Caller::full()
    };
    let scoped = seyal_core::access::with_caller(Some(grant), || changes(&restarted));
    assert!(scoped["attribution"].is_null(), "{scoped}");
    git(&checkout, &["switch", "-q", "-c", "different-branch"]);
    assert!(changes(&restarted)["attribution"].is_null());
    git(&checkout, &["switch", "-q", "work"]);
    assert_eq!(
        changes(&restarted)["attribution"]["package.json"]["changed_since"],
        true
    );
    let retained = restarted.call("run.get", json!({"run_id":run})).unwrap();
    assert_eq!(retained["home"]["path"], canon(&checkout), "{retained}");
    restarted.shutdown(Duration::from_secs(5));
    drop(restarted);
    std::fs::write(run_dir.join("file-evidence.json"), "{broken").unwrap();
    let restarted = Runtime::try_with_state(Some(
        run_dir
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("layout.json"),
    ))
    .unwrap();
    let archive = restarted.call("run.get", json!({"run_id":run})).unwrap();
    assert_eq!(archive["home"]["path"], canon(&checkout), "{archive}");
    let damaged = changes(&restarted);
    assert_eq!(
        damaged["attribution"]["package.json"]["agents"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{damaged}"
    );
    assert_eq!(damaged["attribution_truncated"], true, "{damaged}");
    // A replacement Git marker at the same directory name is a different checkout.
    let git_dir = checkout.join(".git");
    std::fs::rename(&git_dir, checkout.join("old-git-metadata")).unwrap();
    git(&checkout, &["init", "-q", "-b", "replacement"]);
    git(
        &checkout,
        &["commit", "--allow-empty", "-q", "-m", "replacement"],
    );
    assert!(changes(&restarted)["attribution"].is_null());
    let stale = restarted
        .call("changes.get", json!({"run_id":run}))
        .unwrap();
    assert!(stale["repos"][0]["error"]["message"].is_string(), "{stale}");
    assert!(stale["repos"][0]["changes"].is_null(), "{stale}");
}

#[test]
fn live_agent_cd_away_and_back_keeps_home_and_remembers_both_repositories() {
    let (home, away) = (repo("round-trip-home"), repo("round-trip-away"));
    let back = away.join("return-to-home");
    let state = common::unique_dir("p18-place-restart").join("layout.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    let step = |ready: &str| {
        until(&rt, |_| {
            let activity = rt
                .call("activity.state", json!({"processes":false}))
                .unwrap();
            activity["agents"][0]["current_dir"] == ready
        });
        let activity = rt
            .call("activity.state", json!({"processes":false}))
            .unwrap();
        activity["agents"][0].clone()
    };
    let script = format!(
        "cd '{}' || exit; while [ ! -f '{}' ]; do sleep 0.1; done; cd '{}' || exit; exec sleep 320",
        away.display(),
        back.display(),
        home.display()
    );
    start(&rt, &home, &script);
    let left = step(&canon(&away));
    assert_eq!(left["current_dir"], canon(&away), "{left}");
    assert_eq!(left["home"]["path"], canon(&home), "{left}");
    assert_eq!(left["home"]["branch"], "work", "{left}");
    std::fs::write(back, "").unwrap();
    let returned = step(&canon(&home));
    assert_eq!(returned["current_dir"], canon(&home), "{returned}");
    assert_eq!(returned["home"], left["home"], "{returned}");
    assert_eq!(returned["last_other_repo"], canon(&away));
    let run = returned["run_id"].clone();
    rt.call("agent.close", json!({"agent":"mover", "confirm":true}))
        .unwrap();
    rt.shutdown(Duration::from_secs(5));
    drop(rt);

    let restarted = Runtime::try_with_state(Some(state)).unwrap();
    let retained = restarted.call("run.get", json!({"run_id":run})).unwrap();
    assert_eq!(retained["home"], left["home"], "{retained}");
    assert_eq!(
        retained["repos"],
        json!([canon(&home), canon(&away)]),
        "{retained}"
    );
    let changes = restarted
        .call("changes.get", json!({"run_id":run}))
        .unwrap();
    assert_eq!(changes["repos"][0]["repo"], canon(&home), "{changes}");
    assert_eq!(changes["repos"][1]["repo"], canon(&away), "{changes}");
}

#[test]
fn automatic_review_send_rechecks_new_reports_unknown_files_and_the_run_cap() {
    let checkout = repo("review-recipient");
    let rt = Runtime::new();
    let profile = json!({"version":1,"kinds":{"writer":{
        "command":["/bin/sh"],
        "hooks":{
            "settings":[".seyal-test-writer","hooks.json"],
            "events":[{"event":"AfterEdit","report":"hook"}],
            "rules":[],
            "edit":{"event":"AfterEdit","path_field":"tool_input.file_path"}
        }
    }}});
    rt.call("agent.manifest_load", json!({"json":profile.to_string()}))
        .unwrap();
    let workspace = rt
        .call("workspace.create", json!({"name":"review-edits"}))
        .unwrap();
    let start = |name: &str| {
        rt.call(
            "agent.start",
            json!({
                "kind":"writer", "name":name, "workspace":workspace["workspace"],
                "cwd":checkout, "argv":["/bin/sh","-c","exec cat"]
            }),
        )
        .unwrap()
    };
    let first = start("first");
    let second = start("second");
    let report = |opened: &Value, file: &str| {
        let caller = seyal_core::access::Caller {
            scopes: vec!["read".into(), "input".into()],
            sessions: Some(vec![opened["session"].as_str().unwrap().to_owned()]),
            panes: Some(vec![opened["pane"].as_str().unwrap().to_owned()]),
            ..seyal_core::access::Caller::embedded()
        };
        seyal_core::access::with_caller(Some(caller), || {
            let needs = rt.call("pane.report", json!({
                "pane":opened["pane"], "hook":{"kind":"writer","event":"AfterEdit","needs":true}
            })).unwrap();
            rt.call(
                "pane.report",
                json!({
                    "pane":opened["pane"], "hook":{
                        "kind":"writer","event":"AfterEdit","edit_path":checkout.join(file),
                        "revision":needs["revision"]
                    }
                }),
            )
            .unwrap();
        });
    };
    for file in ["shared.txt", "unknown.txt", "sole.txt"] {
        std::fs::write(checkout.join(file), "added text\n").unwrap();
    }
    report(&first, "shared.txt");
    report(&first, "sole.txt");
    let changes = || rt.call("changes.get", json!({"path":checkout})).unwrap();
    let view = changes();
    assert_eq!(
        view["attribution"]["shared.txt"]["agents"][0]["agent"],
        "first"
    );
    let comment = |file: &str| {
        rt.call(
            "review.comment",
            json!({
                "path":checkout,"tree":view["tree"],"file":file,"line":1,"text":"review this"
            }),
        )
        .unwrap()["id"]
            .clone()
    };
    let unknown = comment("unknown.txt");
    let shared = comment("shared.txt");
    let sole = comment("sole.txt");
    let auto = |id: &Value| {
        rt.call(
            "review.send",
            json!({
                "path":checkout,"ids":[id],"agent":"first","run_id":first["run_id"],
                "automatic":view["attribution_context"]
            }),
        )
    };
    assert_eq!(auto(&unknown).unwrap_err().code, "review_recipient_changed");
    report(&second, "shared.txt");
    assert_eq!(auto(&shared).unwrap_err().code, "review_recipient_changed");
    for i in 0..63 {
        let name = format!("cap-{i}.txt");
        std::fs::write(checkout.join(&name), "another edit\n").unwrap();
        report(&second, &name);
    }
    let capped = changes();
    assert_eq!(capped["attribution_truncated"], true, "{capped}");
    assert_eq!(auto(&sole).unwrap_err().code, "review_recipient_changed");
    let comments = rt.call("review.list", json!({"path":checkout})).unwrap();
    assert!(
        comments["comments"]
            .as_array()
            .unwrap()
            .iter()
            .all(|comment| comment["sent"].is_null())
    );
    rt.call(
        "review.send",
        json!({
            "path":checkout,"ids":[sole],"agent":"first","run_id":first["run_id"]
        }),
    )
    .unwrap();
    rt.shutdown(Duration::from_secs(5));
}
