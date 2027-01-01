//! `worktree.repositories`: the repositories offered for a new or removed worktree (#523).
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "swr{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::canonicalize(d).unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}");
}

fn repo(name: &str) -> PathBuf {
    let d = tmp(name);
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    std::fs::write(d.join("a"), "a").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}

fn open_pane(rt: &Arc<Runtime>, ws: &str, dir: &Path) -> String {
    rt.call(
        "tab.create",
        json!({"workspace": ws, "cwd": dir, "argv": ["/bin/sh", "-c", "sleep 60"]}),
    )
    .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn listed(rt: &Arc<Runtime>, p: Value) -> Vec<Value> {
    rt.call("worktree.repositories", p).unwrap()["repositories"]
        .as_array()
        .unwrap()
        .clone()
}

/// Repeats the listing until `want` of the repositories are there (a pane's folder is read
/// from its process, which can lag the pane's creation).
fn listed_until(rt: &Arc<Runtime>, p: Value, want: usize) -> Vec<Value> {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let rows = listed(rt, p.clone());
        if rows.len() >= want || Instant::now() > end {
            return rows;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn workspace(rt: &Arc<Runtime>) -> String {
    rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn paths(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|r| r["path"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn two_repositories_are_listed_once_each_however_many_panes_and_worktrees() {
    let (a, b) = (repo("a"), repo("b"));
    let rt = Runtime::new();
    let ws = workspace(&rt);
    std::fs::create_dir_all(a.join("src/deep")).unwrap();
    let made = rt
        .call("worktree.create", json!({"repo": a, "name": "wt"}))
        .unwrap();
    let linked = PathBuf::from(made["path"].as_str().unwrap());
    // Two panes in A (the root and a subfolder), one in A's linked worktree, one in B.
    open_pane(&rt, &ws, &a);
    open_pane(&rt, &ws, &a.join("src/deep"));
    open_pane(&rt, &ws, &linked);
    open_pane(&rt, &ws, &b);
    let rows = listed_until(&rt, json!({}), 2);
    let mut got = paths(&rows);
    got.sort();
    let mut want = vec![
        a.to_str().unwrap().to_owned(),
        b.to_str().unwrap().to_owned(),
    ];
    want.sort();
    assert_eq!(got, want, "each repository once, by its main root");
    // B holds the focused pane (the last tab opened), and comes first.
    assert_eq!(rows[0]["path"], b.to_str().unwrap());
    assert_eq!(rows[0]["focused"], true);
    assert_eq!(rows[0]["name"], b.file_name().unwrap().to_str().unwrap());
    assert_eq!(rows[1]["focused"], false);
}

#[test]
fn a_repository_with_a_created_worktree_stays_listed_without_any_pane() {
    let a = repo("known");
    let rt = Runtime::new();
    assert!(listed(&rt, json!({})).is_empty());
    rt.call("worktree.create", json!({"repo": a, "name": "wt"}))
        .unwrap();
    let rows = listed(&rt, json!({}));
    assert_eq!(paths(&rows), vec![a.to_str().unwrap().to_owned()]);
    assert_eq!(rows[0]["sources"], json!(["worktree"]));
    // Created from inside its own linked worktree it is still the one main root.
    let wt = common::channel_worktree(&a, "wt");
    rt.call("worktree.create", json!({"repo": wt, "name": "wt2"}))
        .unwrap();
    assert_eq!(listed(&rt, json!({})).len(), 1);
}

#[test]
fn a_repository_that_no_longer_exists_is_left_out() {
    let a = repo("gone");
    let rt = Runtime::new();
    rt.call("worktree.create", json!({"repo": a, "name": "wt"}))
        .unwrap();
    common::remove_own(&a).unwrap();
    assert!(listed(&rt, json!({})).is_empty());
}

#[test]
fn worktrees_are_added_on_request_and_never_include_the_main_checkout() {
    let a = repo("rows");
    let rt = Runtime::new();
    rt.call("worktree.create", json!({"repo": a, "name": "wt"}))
        .unwrap();
    assert!(listed(&rt, json!({}))[0].get("worktrees").is_none());
    let rows = listed(&rt, json!({"worktrees": true}));
    let wts = rows[0]["worktrees"].as_array().unwrap();
    assert_eq!(wts.len(), 1);
    assert_eq!(wts[0]["name"], "wt");
}

#[test]
fn a_folder_that_is_not_a_repository_is_refused_in_plain_words() {
    let plain = tmp("plain");
    let rt = Runtime::new();
    for (method, params) in [
        ("worktree.create", json!({"repo": plain, "name": "x"})),
        ("worktree.list", json!({"repo": plain})),
        ("worktree.remove", json!({"repo": plain, "name": "x"})),
    ] {
        let e = rt.call(method, params).unwrap_err();
        assert_eq!(common::code(e.clone()), "not_a_repository", "{method}");
        assert!(
            e.message.contains("is not a Git repository"),
            "{method}: {}",
            e.message
        );
    }
    let e = rt
        .call(
            "worktree.create",
            json!({"repo": plain.join("missing"), "name": "x"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "not_a_repository");
    assert!(
        e.message.contains("is not a folder that exists"),
        "{}",
        e.message
    );
}

#[test]
fn repo_arguments_are_described_as_repositories() {
    let rt = Runtime::new();
    let list = rt.call("actions.list", json!({})).unwrap();
    for name in ["worktree.create", "worktree.remove", "worktree.list"] {
        let row = list
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == name)
            .unwrap();
        let arg = row["args"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "repo")
            .unwrap();
        assert_eq!(arg["kind"], "repository", "{name}");
    }
}

#[test]
fn a_connection_limited_to_targets_learns_no_repository() {
    let a = repo("hidden");
    let rt = Runtime::new();
    let ws = workspace(&rt);
    let pane = open_pane(&rt, &ws, &a);
    let session = rt.call("session.list", json!({})).unwrap()[0]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(listed_until(&rt, json!({}), 1).len(), 1);
    let sock = tmp("sock").join("core.sock");
    let s = sock.clone();
    let served = rt.clone();
    thread::spawn(move || server::serve_with(served, &s, &[]).unwrap());
    common::wait_ready(&sock);
    // Even when the connection is limited to the very pane and session the repository is in.
    let mut limited = Client::connect(&sock).unwrap();
    limited
        .call(
            "core.restrict",
            json!({"target": {"panes": [pane], "sessions": [session]}}),
        )
        .unwrap();
    for p in [json!({}), json!({"worktrees": true})] {
        let e = limited.call("worktree.repositories", p).unwrap_err();
        assert!(e.to_string().starts_with("denied"), "{e}");
    }
    // An unrestricted connection of the same user is answered.
    let mut open = Client::connect(&sock).unwrap();
    let rows = open.call("worktree.repositories", json!({})).unwrap();
    assert_eq!(rows["repositories"][0]["path"], a.to_str().unwrap());
}

#[test]
fn linked_worktrees_of_a_bare_repository_name_the_bare_folder_and_a_separate_git_dir_main_is_its_own_root()
 {
    let rt = Runtime::new();
    // A bare repository with a linked worktree: both resolve to the bare folder.
    let seed = repo("seed");
    let bare = tmp("bare").join("r.git");
    git(
        bare.parent().unwrap(),
        &["clone", "-q", "--bare", seed.to_str().unwrap(), "r.git"],
    );
    git(&bare, &["worktree", "add", "-q", "../linked", "-b", "work"]);
    let linked = bare.parent().unwrap().join("linked");
    let ws = workspace(&rt);
    open_pane(&rt, &ws, &linked);
    let rows = listed_until(&rt, json!({}), 1);
    assert_eq!(paths(&rows), vec![bare.to_str().unwrap().to_owned()]);
    // A repository whose git directory lives elsewhere, with a linked worktree of it.
    let sep = tmp("sep");
    let (work, gitdir) = (sep.join("work"), sep.join("gitdir"));
    std::fs::create_dir_all(&work).unwrap();
    git(
        &work,
        &[
            "init",
            "-q",
            "-b",
            "main",
            "--separate-git-dir",
            gitdir.to_str().unwrap(),
        ],
    );
    git(&work, &["config", "user.name", "t"]);
    git(&work, &["config", "user.email", "t@t"]);
    std::fs::write(work.join("a"), "a").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "init"]);
    let made = rt
        .call("worktree.create", json!({"repo": work, "name": "w"}))
        .unwrap();
    open_pane(&rt, &ws, Path::new(made["path"].as_str().unwrap()));
    open_pane(&rt, &ws, &work);
    let rows = listed_until(&rt, json!({}), 2);
    // The main checkout is its own root. Git does not say where it is from a linked worktree of
    // such a layout, so that one stands as itself (a known limit).
    let got = paths(&rows);
    assert!(got.contains(&work.to_str().unwrap().to_owned()), "{got:?}");
}

#[test]
fn a_bare_repository_entry_lists_creates_and_removes() {
    let rt = Runtime::new();
    let seed = repo("bseed");
    let bare = tmp("bare2").join("r.git");
    git(
        bare.parent().unwrap(),
        &["clone", "-q", "--bare", seed.to_str().unwrap(), "r.git"],
    );
    git(&bare, &["worktree", "add", "-q", "../linked", "-b", "work"]);
    let ws = workspace(&rt);
    open_pane(&rt, &ws, &bare.parent().unwrap().join("linked"));
    let rows = listed_until(&rt, json!({"worktrees": true}), 1);
    let entry = rows[0]["path"].as_str().unwrap().to_owned();
    assert_eq!(entry, bare.to_str().unwrap());
    // The hand-made sibling is the person's own: it is not offered for removal.
    assert!(rows[0]["worktrees"].as_array().unwrap().is_empty());
    // The listed entry is usable as it is: list, create by name, remove.
    let listing = rt.call("worktree.list", json!({"repo": entry})).unwrap();
    assert_eq!(listing["worktrees"].as_array().unwrap().len(), 2);
    let made = rt
        .call("worktree.create", json!({"repo": entry, "name": "feat"}))
        .unwrap();
    let path = PathBuf::from(made["path"].as_str().unwrap());
    assert_eq!(path, bare_worktree(&bare, "feat"));
    assert!(path.is_dir());
    rt.call("worktree.remove", json!({"repo": entry, "name": "feat"}))
        .unwrap();
    assert!(!path.exists());
}

#[test]
fn a_hand_made_sibling_of_a_bare_repository_is_never_removed_by_name() {
    let rt = Runtime::new();
    let seed = repo("bseed3");
    let bare = tmp("bare3").join("r.git");
    git(
        bare.parent().unwrap(),
        &["clone", "-q", "--bare", seed.to_str().unwrap(), "r.git"],
    );
    git(&bare, &["worktree", "add", "-q", "../mine", "-b", "work"]);
    let mine = bare.parent().unwrap().join("mine");
    let e = rt
        .call("worktree.remove", json!({"repo": bare, "name": "mine"}))
        .unwrap_err();
    assert!(e.message.contains("recorded by Seyal"), "{}", e.message);
    assert!(mine.is_dir(), "the folder is untouched");
    // The default folder beside the bare repository is never reused.
    std::fs::create_dir_all(bare_worktree(&bare, "taken")).unwrap();
    let e = rt
        .call("worktree.create", json!({"repo": bare, "name": "taken"}))
        .unwrap_err();
    assert!(e.message.contains("already exists"), "{}", e.message);
}

#[test]
fn the_picker_offers_only_worktrees_remove_accepts() {
    let a = repo("offer");
    let rt = Runtime::new();
    rt.call("worktree.create", json!({"repo": a, "name": "mine"}))
        .unwrap();
    // A worktree made by hand outside the default folder.
    let other = tmp("offer-out").join("by-hand");
    git(
        &a,
        &[
            "worktree",
            "add",
            "-q",
            other.to_str().unwrap(),
            "-b",
            "hand",
        ],
    );
    let rows = listed(&rt, json!({"worktrees": true}));
    let names: Vec<_> = rows[0]["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["mine"]);
    let e = rt
        .call("worktree.remove", json!({"repo": a, "name": "by-hand"}))
        .unwrap_err();
    assert!(e.message.contains("no worktree"), "{}", e.message);
    rt.call("worktree.remove", json!({"repo": a, "name": "mine"}))
        .unwrap();
}

#[test]
fn another_channels_same_named_worktree_is_visible_without_our_provenance() {
    let root = repo("channel-worktrees");
    let rt = Runtime::new();
    let other = if seyal_client::channel::RELEASE {
        root.join("worktrees/.seyal-dev/same")
    } else {
        root.join("worktrees/same")
    };
    let foreign_branch = if seyal_client::channel::RELEASE {
        "seyal-dev/same"
    } else {
        "seyal/same"
    };
    git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            foreign_branch,
            other.to_str().unwrap(),
        ],
    );

    let made = rt
        .call("worktree.create", json!({"repo": root, "name": "same"}))
        .unwrap();
    let own = common::channel_worktree(&root, "same");
    assert_eq!(made["path"], json!(own));
    let all = rt.call("worktree.list", json!({"repo": root})).unwrap();
    let entries = all["worktrees"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e["path"] == json!(other) && e["provenance"].is_null())
    );
    assert!(
        entries
            .iter()
            .any(|e| e["path"] == json!(own) && e["provenance"].is_object())
    );
    let rows = listed(&rt, json!({"worktrees": true}));
    let removable = rows[0]["worktrees"].as_array().unwrap();
    assert_eq!(removable.len(), 1);
    assert_eq!(removable[0]["path"], json!(own));
    rt.call("worktree.remove", json!({"repo": root, "name": "same"}))
        .unwrap();
    assert!(other.is_dir());
    assert!(!own.exists());
}

#[test]
fn another_channels_checkpoint_refs_are_not_part_of_the_current_channel() {
    let root = repo("channel-checkpoints");
    let rt = Runtime::new();
    let foreign = if seyal_client::channel::RELEASE {
        "seyal-dev"
    } else {
        "seyal"
    };
    git(
        &root,
        &["update-ref", &format!("refs/{foreign}/cp/foreign"), "HEAD"],
    );
    let local = rt
        .call("checkpoint.create", json!({"path": root, "label": "mine"}))
        .unwrap();
    let listed = rt.call("checkpoint.list", json!({"path": root})).unwrap();
    assert_eq!(listed, json!([local["id"]]));
    let refused = rt.call("checkpoint.diff", json!({"path": root, "a": "foreign"}));
    assert!(refused.is_err());
}

fn bare_worktree(repo: &Path, name: &str) -> PathBuf {
    let parent = repo.parent().unwrap();
    if seyal_client::channel::RELEASE {
        parent.join(name)
    } else {
        parent
            .join(format!(".{}-worktrees", seyal_client::channel::DIR))
            .join(repo.file_name().unwrap())
            .join(name)
    }
}

#[test]
fn a_worktree_open_refusal_still_returns_the_created_checkout() {
    use seyal_core::access::{self, Caller};

    let directory = repo("placement-refusal");
    let rt = Runtime::new();
    rt.call("files.roots", json!({"set":[directory]})).unwrap();
    let ws = workspace(&rt);
    rt.call(
        "tab.create",
        json!({"workspace":ws,"cols":40,"rows":24,
        "argv":["/bin/sh","-c","exec sleep 60"]}),
    )
    .unwrap();
    let caller = Caller {
        scopes: vec!["control".into()],
        ..Caller::full()
    };
    let created = access::with_caller(Some(caller), || {
        rt.call(
            "worktree.create",
            json!({"repo":directory,"name":"untiled",
            "workspace":ws,"open":true,"focus":true}),
        )
        .unwrap()
    });
    assert!(Path::new(created["path"].as_str().unwrap()).is_dir());
    assert!(created["opened"].is_null());
    assert_eq!(created["placement"]["reason"], "minimum_size");
    assert_eq!(
        created["placement"]["available"],
        json!({"columns":40,"lines":24})
    );
}
