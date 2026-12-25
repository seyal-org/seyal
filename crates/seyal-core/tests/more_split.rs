//! The `more/` store is one file per owner (docs/core-more.md): the split from the single file is
//! atomic and reversible, and a damaged owner file freezes that file only.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt_in(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn read(f: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap()
}

/// The single shared file an older build wrote, with data in every owner and one unknown key.
fn legacy_file(dir: &Path) -> (PathBuf, Vec<u8>) {
    let more = dir.join("more");
    std::fs::create_dir_all(&more).unwrap();
    let body = json!({"store_schema": 1, "saved_by": "older", "data": {
        "secure": {"secrets": [], "channel": "preview"},
        "flow": {"roots": ["/tmp/split-root"]},
        "remote": {"clipboard": {"default": {"read": "allow", "write": "deny"}, "hosts": {}},
            "items": [{"id": "c1", "host": "h1", "kind": "pane", "target": "p1", "title": "t", "at_ms": 5}],
            "next": 1},
        "market": {"path": "/tmp/index.json", "sha256": "ab"},
        "worktree_repos": ["/tmp/repo-a"],
        "future_field": {"x": 1}
    }});
    let bytes = serde_json::to_vec(&body).unwrap();
    let f = more.join("more.json");
    std::fs::write(&f, &bytes).unwrap();
    (f, bytes)
}

const OWNERS: [&str; 6] = [
    "core",
    "review",
    "remote",
    "plugins",
    "teamwork",
    "automation",
];

fn health_frozen(rt: &Arc<Runtime>) -> Vec<(String, Option<String>)> {
    rt.call("core.health", json!({})).unwrap()["frozen_stores"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["store"].as_str().unwrap().into(),
                f["file"].as_str().map(Into::into),
            )
        })
        .collect()
}

#[test]
fn upgrade_from_the_single_file_gives_the_same_data_per_owner() {
    let dir = common::unique_dir("split-up");
    let (marker, original) = legacy_file(&dir);
    let rt = rt_in(&dir);
    let more = dir.join("more");
    for o in OWNERS {
        let f = read(&more.join(format!("{o}.json")));
        assert_eq!(f["store_schema"], 1, "{o}");
        assert_eq!(f["data"]["version"], 1, "{o}");
        assert!(f["data"]["store_id"].as_str().unwrap().len() >= 16, "{o}");
    }
    let core = read(&more.join("core.json"));
    assert_eq!(core["data"]["shared"]["secure"]["channel"], "preview");
    assert_eq!(
        core["data"]["shared"]["clipboard"]["default"]["read"],
        "allow"
    );
    // Machine-local fields are apart from the shareable ones.
    assert_eq!(
        core["data"]["local"]["flow"]["roots"],
        json!(["/tmp/split-root"])
    );
    assert!(core["data"]["shared"]["flow"]["roots"].is_null());
    // A key no field names is kept (in core's file).
    assert_eq!(core["data"]["shared"]["future_field"], json!({"x": 1}));
    assert_eq!(
        read(&more.join("remote.json"))["data"]["local"]["items"][0]["id"],
        "c1"
    );
    assert_eq!(
        read(&more.join("review.json"))["data"]["local"]["worktree_repos"],
        json!(["/tmp/repo-a"])
    );
    assert_eq!(
        read(&more.join("plugins.json"))["data"]["local"]["market"]["path"],
        "/tmp/index.json"
    );
    // The old file stays, as a marker an older build reads as newer, with an exact copy beside it.
    let m = read(&marker);
    assert_eq!(m["store_schema"], 2);
    assert_eq!(
        std::fs::read(more.join("more.json.pre-split")).unwrap(),
        original
    );
    // The runtime serves the data.
    assert_eq!(
        rt.call("clipboard.policy", json!({})).unwrap()["default"]["read"],
        "allow"
    );
    assert_eq!(
        rt.call("compose.list", json!({})).unwrap()[0]["target"],
        "p1"
    );
    let info = rt.call("state.info", json!({})).unwrap();
    assert_eq!(info["stores"]["more"]["migrated_from"], 1, "{info}");
    drop(rt);
    // A second start reads the owner files and changes nothing.
    let ids: Vec<Value> = OWNERS
        .iter()
        .map(|o| read(&more.join(format!("{o}.json")))["data"]["store_id"].clone())
        .collect();
    let rt = rt_in(&dir);
    assert_eq!(rt.call("compose.list", json!({})).unwrap()[0]["id"], "c1");
    let again: Vec<Value> = OWNERS
        .iter()
        .map(|o| read(&more.join(format!("{o}.json")))["data"]["store_id"].clone())
        .collect();
    assert_eq!(ids, again, "store ids are stable");
}

#[test]
fn an_older_build_sees_the_new_layout_as_a_newer_store_and_opens_it_read_only() {
    let dir = common::unique_dir("split-older");
    let (marker, _) = legacy_file(&dir);
    drop(rt_in(&dir));
    // What the single-file build ran: schema 1.
    let (payload, st) = seyal_core::store_schema::open(&marker, 1, &|_, p| Some(p));
    assert!(payload.is_none());
    assert_eq!(st.found, Some(2));
    assert!(st.frozen.unwrap().contains("newer than this build"));
    assert!(marker.exists(), "left untouched");
}

#[test]
fn rollback_restores_the_single_file_and_the_next_start_splits_it_again() {
    let dir = common::unique_dir("split-rollback");
    let (marker, original) = legacy_file(&dir);
    let rt = rt_in(&dir);
    // A change after the split: lost by the rollback.
    rt.call(
        "clipboard.policy",
        json!({"set": {"default": {"read": "deny", "write": "deny"}}}),
    )
    .unwrap();
    let r = rt.call("state.rollback", json!({"store": "more"})).unwrap();
    assert_eq!(r["restart_required"], true);
    assert_eq!(std::fs::read(&marker).unwrap(), original);
    // Every owner file is frozen until the restart: nothing is written over the restored file.
    rt.call(
        "clipboard.policy",
        json!({"set": {"default": {"read": "ask", "write": "ask"}}}),
    )
    .unwrap();
    assert_eq!(std::fs::read(&marker).unwrap(), original);
    assert!(
        health_frozen(&rt)
            .iter()
            .filter(|(s, _)| s == "more")
            .count()
            >= 6
    );
    drop(rt);
    // The set-aside owner files keep the post-split state for a person to read.
    let aside = std::fs::read_dir(dir.join("more"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".rolled-back-"))
        .count();
    assert_eq!(aside, 6);
    let rt = rt_in(&dir);
    assert_eq!(
        rt.call("clipboard.policy", json!({})).unwrap()["default"]["read"],
        "allow",
        "the post-split change is gone"
    );
    assert_eq!(read(&marker)["store_schema"], 2);
}

#[test]
fn a_fresh_store_has_no_pre_split_copy_to_roll_back_to() {
    let dir = common::unique_dir("split-fresh");
    let rt = rt_in(&dir);
    assert_eq!(read(&dir.join("more/more.json"))["store_schema"], 2);
    let e = rt
        .call("state.rollback", json!({"store": "more"}))
        .unwrap_err();
    assert_eq!(e.code, "not_found");
    // The failed rollback leaves nothing frozen.
    assert!(health_frozen(&rt).iter().all(|(s, _)| s != "more"));
}

#[test]
fn a_damaged_owner_file_freezes_that_file_only() {
    let dir = common::unique_dir("split-damaged");
    legacy_file(&dir);
    drop(rt_in(&dir));
    let remote = dir.join("more/remote.json");
    let newer = br#"{"store_schema":9,"data":{}}"#.to_vec();
    std::fs::write(&remote, &newer).unwrap();
    let rt = rt_in(&dir);
    let frozen = health_frozen(&rt);
    assert_eq!(frozen, [("more".to_string(), Some("remote".to_string()))]);
    // Core's file still works and saves; remote's is left untouched.
    rt.call(
        "clipboard.policy",
        json!({"set": {"default": {"read": "ask", "write": "ask"}}}),
    )
    .unwrap();
    assert_eq!(
        read(&dir.join("more/core.json"))["data"]["shared"]["clipboard"]["default"]["read"],
        "ask"
    );
    rt.call(
        "compose.attach",
        json!({"host": "h", "kind": "pane", "target": "p"}),
    )
    .unwrap();
    assert_eq!(std::fs::read(&remote).unwrap(), newer);
    drop(rt);

    // A corrupt file is set aside and only that owner starts empty.
    let review = dir.join("more/review.json");
    std::fs::write(&review, b"{not json").unwrap();
    let rt = rt_in(&dir);
    let info = rt.call("state.info", json!({})).unwrap();
    assert!(info["stores"]["more"]["files"]["review"]["quarantined"].is_string());
    assert!(info["stores"]["more"]["files"]["core"]["quarantined"].is_null());
    assert_eq!(
        rt.call("clipboard.policy", json!({})).unwrap()["default"]["read"],
        "ask"
    );
}

#[test]
fn keys_this_build_does_not_know_survive_a_save() {
    let dir = common::unique_dir("split-unknown");
    legacy_file(&dir);
    drop(rt_in(&dir));
    let core = dir.join("more/core.json");
    let mut v = read(&core);
    v["data"]["shared"]["setting_from_a_newer_build"] = json!({"a": [1, 2]});
    v["data"]["added_at_the_top"] = json!("kept");
    std::fs::write(&core, serde_json::to_vec(&v).unwrap()).unwrap();
    let rt = rt_in(&dir);
    rt.call(
        "clipboard.policy",
        json!({"set": {"default": {"read": "ask", "write": "ask"}}}),
    )
    .unwrap();
    let after = read(&core);
    assert_eq!(
        after["data"]["shared"]["setting_from_a_newer_build"],
        json!({"a": [1, 2]})
    );
    assert_eq!(after["data"]["added_at_the_top"], "kept");
    assert_eq!(after["data"]["shared"]["future_field"], json!({"x": 1}));
    assert_eq!(after["data"]["store_id"], v["data"]["store_id"]);
}

#[test]
fn a_crash_before_the_marker_leaves_the_old_file_authoritative() {
    let dir = common::unique_dir("split-crash");
    let (marker, original) = legacy_file(&dir);
    // What a crash after some owner files were written (and before the marker) leaves behind.
    let stale = json!({"store_schema": 1, "data": {"version": 1, "store_id": "keepme00000000000000000000000000",
        "shared": {"clipboard": {"default": {"read": "deny", "write": "deny"}, "hosts": {}}}, "local": {}}});
    std::fs::write(
        dir.join("more/core.json"),
        serde_json::to_vec(&stale).unwrap(),
    )
    .unwrap();
    assert_eq!(std::fs::read(&marker).unwrap(), original);
    let rt = rt_in(&dir);
    assert_eq!(
        rt.call("clipboard.policy", json!({})).unwrap()["default"]["read"],
        "allow",
        "the old file's data, not the stale owner file's"
    );
    let core = read(&dir.join("more/core.json"));
    assert_eq!(core["data"]["store_id"], "keepme00000000000000000000000000");
    assert_eq!(read(&marker)["store_schema"], 2);
}

/// Every owner's data in the single file an older build wrote, and the exact bytes the split has
/// always written for each owner: whichever module holds an owner's data, its file is the same.
/// The store id is the one an interrupted earlier split left, so the bytes do not vary.
#[test]
fn an_upgrade_writes_the_same_bytes_for_every_owner() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/more-upgrade");
    let dir = common::unique_dir("split-bytes");
    let more = dir.join("more");
    std::fs::create_dir_all(&more).unwrap();
    std::fs::copy(fixtures.join("more.json"), more.join("more.json")).unwrap();
    for (i, o) in OWNERS.iter().enumerate() {
        let left =
            json!({"store_schema": 1, "data": {"version": 1, "store_id": format!("{i:032x}")}});
        std::fs::write(
            more.join(format!("{o}.json")),
            serde_json::to_vec(&left).unwrap(),
        )
        .unwrap();
    }
    let rt = rt_in(&dir);
    for o in OWNERS {
        let got = std::fs::read_to_string(more.join(format!("{o}.json"))).unwrap();
        let want = std::fs::read_to_string(fixtures.join(format!("{o}.json"))).unwrap();
        let want = want.replace("{VERSION}", env!("CARGO_PKG_VERSION"));
        assert_eq!(got, want.trim_end(), "{o}");
    }
    drop(rt);
}
