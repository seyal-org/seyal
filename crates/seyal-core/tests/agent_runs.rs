//! A run identifies one occupancy even when an alias, session or process id is reused.
mod common;

use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    runtime::Runtime,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn call(rt: &Arc<Runtime>, action: &str, args: Value) -> Value {
    rt.call(action, args)
        .unwrap_or_else(|err| panic!("{action}: {err:?}"))
}

fn start(rt: &Arc<Runtime>, name: &str, parent: Option<&str>) -> Value {
    call(
        rt,
        "agent.start",
        json!({
            "name":name, "kind":"generic", "placement":"tab", "parent":parent,
            "argv":["/bin/sh","-c",r#"printf 'run=%s\n' "$SEYAL_RUN"; exec cat"#],
        }),
    )
}

#[test]
fn large_export_pages_are_snapshot_bound_and_stale_after_run_changes() {
    let rt = Runtime::new();
    let run = start(&rt, "paged", None);
    let id = run["run_id"].as_str().unwrap();
    start(&rt, "paged-child", Some("paged"));
    let first = call(
        &rt,
        "run.export",
        json!({"run_id":id,"tree":true,"limit":1}),
    );
    assert_eq!(first["partial"], true, "{first}");
    assert_eq!(first["runs"][0]["events"].as_array().unwrap().len(), 1);
    let cursor = first["next"].clone();
    let second = call(
        &rt,
        "run.export",
        json!({"run_id":id,"tree":true,"limit":1,"cursor":cursor}),
    );
    assert_eq!(second["snapshot"], first["snapshot"]);
    assert_eq!(second["runs"][0]["events"].as_array().unwrap().len(), 1);
    assert!(
        second["next"].is_object(),
        "fixture must retain another page: {second}"
    );
    let markdown_page = call(
        &rt,
        "run.export",
        json!({"run_id":id,"tree":true,"format":"markdown","limit":1}),
    );
    assert_eq!(markdown_page["run_id"], id);
    assert_eq!(markdown_page["next"]["root_run_id"], id);
    let markdown_next = call(
        &rt,
        "run.export",
        json!({"run_id":id,"tree":true,"format":"markdown","limit":1,"cursor":markdown_page["next"]}),
    );
    assert_eq!(markdown_next["run_id"], id);
    call(
        &rt,
        "privacy.config",
        json!({"redact":["export-cursor-sentinel"]}),
    );
    let redaction_changed = rt
        .call(
            "run.export",
            json!({"run_id":id,"limit":1,"cursor":second["next"]}),
        )
        .unwrap_err();
    assert_eq!(redaction_changed.code, "stale");
    call(
        &rt,
        "agent.close",
        json!({"agent":"paged-child","confirm":true}),
    );
    let stale = rt
        .call(
            "run.export",
            json!({"run_id":id,"limit":1,"cursor":second["next"]}),
        )
        .unwrap_err();
    assert_eq!(stale.code, "stale");
}

#[test]
fn a_run_is_assigned_before_launch_survives_rename_and_never_follows_a_reused_name() {
    let rt = Runtime::new();
    let first = start(&rt, "first", None);
    let id = first["run_id"].as_str().expect("the Core run id");
    assert_eq!(id.len(), 32);
    assert_eq!(first["root_run_id"], id);
    assert!(first["parent_run_id"].is_null());
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let view = call(&rt, "agent.get", json!({"agent":"first"}));
        if view["text"]
            .as_str()
            .is_some_and(|s| s.contains(&format!("run={id}")))
        {
            break;
        }
        assert!(Instant::now() < end, "no run id in the child");
        std::thread::sleep(Duration::from_millis(20));
    }
    let second = start(&rt, "second", Some("first"));
    assert_eq!(second["parent_run_id"], id);
    let third = start(&rt, "third", Some("second"));
    assert_eq!(third["parent_run_id"], second["run_id"]);
    assert_eq!(third["root_run_id"], id);
    call(&rt, "agent.rename", json!({"agent":"first","to":"lead"}));
    assert_eq!(
        call(&rt, "agent.get", json!({"agent":"lead"}))["run_id"],
        id
    );
    call(&rt, "agent.close", json!({"agent":"lead","confirm":true}));
    let next = start(&rt, "first", None);
    assert_ne!(next["run_id"], id);
    assert_eq!(
        call(&rt, "agent.get", json!({"agent":"second"}))["root_run_id"],
        id
    );
    let stale = call(
        &rt,
        "agent.report",
        json!({"agent":"first","run_id":id,"state":"done","seq":1}),
    );
    assert_eq!(stale["applied"], false);
    assert!(call(&rt, "agent.get", json!({"agent":"first"}))["report"].is_null());
    for a in ["third", "second", "first"] {
        call(&rt, "agent.close", json!({"agent":a,"confirm":true}));
    }
}

fn close(rt: &Arc<Runtime>, name: &str) {
    call(rt, "agent.close", json!({"agent":name,"confirm":true}));
}

#[test]
fn archive_survives_alias_reuse_and_restart_without_replaying_effects() {
    use std::os::unix::fs::MetadataExt;
    let dir = common::unique_dir("run-archive");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    let lead = start(&rt, "first", None);
    let id = &lead["run_id"];
    let child = start(&rt, "worker", Some("first"));
    call(&rt, "agent.rename", json!({"agent":"first","to":"lead"}));
    close(&rt, "lead");
    let live = start(&rt, "first", None);
    let path = dir.join("runs").join(id.as_str().unwrap()).join("run.json");
    let meta = std::fs::symlink_metadata(&path).expect("run record on disk");
    assert_eq!(meta.mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
        0o700
    );
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("SEYAL_AGENT_TOKEN")
    );
    let _ = rt.shutdown(Duration::from_secs(3));
    drop(rt);

    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let first = call(&rt, "run.get", json!({"run_id":id}));
    assert_eq!(first["agent"], "lead");
    assert_eq!(first["disposition"], "closed");
    assert_eq!(first["driver"], "pty");
    let orphan = call(&rt, "run.get", json!({"run_id":live["run_id"]}));
    assert_eq!(orphan["disposition"], "orphaned");
    assert!(
        call(&rt, "agent.list", json!({}))
            .as_array()
            .unwrap()
            .is_empty()
    );
    let archive = call(&rt, "run.export", json!({"run_id":id, "tree":true}));
    let runs = archive["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2, "{archive}");
    assert!(runs.iter().any(|row| row["run_id"] == child["run_id"]));
    assert!(
        !archive
            .to_string()
            .contains(live["run_id"].as_str().unwrap())
    );
    let timeline = call(&rt, "run.timeline", json!({"run_id":id}));
    let rows = timeline["items"].as_array().unwrap();
    assert!(
        rows.windows(2)
            .all(|w| w[1]["seq"].as_u64().unwrap() > w[0]["seq"].as_u64().unwrap())
    );
    assert_eq!(rows.first().unwrap()["kind"], "started");
    assert_eq!(rows.last().unwrap()["kind"], "closed");
    assert!(
        rows.iter()
            .all(|row| row["run_id"] == *id && row["source"].is_string())
    );
    let markdown = call(
        &rt,
        "run.export",
        json!({"run_id":id, "tree":true, "format":"markdown"}),
    );
    assert_eq!(markdown["run_id"], *id);
    assert!(
        markdown["markdown"]
            .as_str()
            .unwrap()
            .contains(child["run_id"].as_str().unwrap())
    );
    assert!(
        rt.call("run.get", json!({"run_id":"../../settings"}))
            .is_err()
    );
}

#[test]
fn retention_counts_protected_runs_toward_total_limits_without_ever_pruning_them() {
    let dir = common::unique_dir("run-pressure");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.max_records","value":1}),
    );
    let keep = start(&rt, "pinned", None);
    close(&rt, "pinned");
    call(
        &rt,
        "run.pin",
        json!({"run_id":keep["run_id"],"pinned":true}),
    );
    let old = start(&rt, "prunable", None);
    close(&rt, "prunable");
    let live = start(&rt, "busy", None);
    let preview = call(&rt, "run.prune", json!({}));
    assert_eq!(preview["run_ids"], json!([old["run_id"]]), "{preview}");
    assert_eq!(preview["protected"]["records"], 2);
    assert!(preview["protected"]["bytes"].as_u64().unwrap() > 0);
    assert_eq!(
        preview["over_limit_after"], true,
        "cannot prune below pinned and live pressure"
    );
    let result = call(&rt, "run.prune", json!({"digest":preview["digest"]}));
    assert_eq!(result["run_ids"], preview["run_ids"]);
    for id in [&keep["run_id"], &live["run_id"]] {
        assert!(rt.call("run.get", json!({"run_id":id})).is_ok());
    }
    close(&rt, "busy");
    let last = call(&rt, "run.prune", json!({}));
    assert_eq!(last["run_ids"], json!([live["run_id"]]));
    assert_eq!(last["over_limit_after"], false);
}

#[test]
fn prune_requires_fresh_exact_plan_and_skips_live_and_pinned_runs() {
    let dir = common::unique_dir("run-retention");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let ended = start(&rt, "ended", None);
    let id = &ended["run_id"];
    close(&rt, "ended");
    let live = start(&rt, "live", None);
    let preview = call(&rt, "run.prune", json!({"all":true}));
    assert_eq!(preview["run_ids"], json!([id]));
    assert_eq!(preview["applied"], false);
    call(&rt, "run.pin", json!({"run_id":id,"pinned":true}));
    assert!(
        rt.call("run.prune", json!({"all":true,"digest":preview["digest"]}))
            .is_err()
    );
    assert_eq!(
        call(&rt, "run.prune", json!({"all":true}))["run_ids"],
        json!([])
    );
    call(&rt, "run.pin", json!({"run_id":id,"pinned":false}));
    let fresh = call(&rt, "run.prune", json!({"all":true}));
    let done = call(
        &rt,
        "run.prune",
        json!({"all":true,"digest":fresh["digest"]}),
    );
    assert_eq!(done["applied"], true);
    assert!(
        !dir.join("runs")
            .join(id.as_str().unwrap())
            .join("run.json")
            .exists()
    );
    assert!(rt.call("run.get", json!({"run_id":id})).is_err());
    assert_eq!(
        call(&rt, "run.get", json!({"run_id":live["run_id"]}))["disposition"],
        "live"
    );
    close(&rt, "live");
}

#[test]
fn memory_only_runs_never_persist_between_service_instances() {
    let dir = common::unique_dir("run-memory");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.enabled","value":false}),
    );
    let live = start(&rt, "ephemeral", None);
    let id = &live["run_id"];
    close(&rt, "ephemeral");
    assert_eq!(
        call(&rt, "run.get", json!({"run_id":id}))["disposition"],
        "closed"
    );
    let _ = rt.shutdown(Duration::from_secs(3));
    drop(rt);
    assert!(!dir.join("runs").join(id.as_str().unwrap()).exists());
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    assert!(rt.call("run.get", json!({"run_id": id})).is_err());
}

#[test]
fn historical_data_is_person_only_and_text_requires_explicit_opt_in() {
    use seyal_core::access::{Caller, with_caller};
    let dir = common::unique_dir("run-privacy");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let first = start(&rt, "private", None);
    let id = &first["run_id"];
    let sent = call(
        &rt,
        "agent.prompt",
        json!({"agent":"private","text":"a sentence absent from history"}),
    );
    call(
        &rt,
        "agent.report",
        json!({"agent":"private","submission":sent["submission"],"seq":1,"state":"done","reply":"a reply absent from history"}),
    );
    let mut limited = Caller::full();
    limited.scopes = vec!["read".into(), "control".into()];
    with_caller(Some(limited), || {
        for name in [
            "run.list",
            "run.get",
            "run.timeline",
            "run.export",
            "run.pin",
            "run.prune",
        ] {
            let args = match name {
                "run.list" => json!({}),
                "run.pin" => json!({"run_id":id,"pinned":true}),
                _ => json!({"run_id":id}),
            };
            let err = rt.call(name, args).unwrap_err();
            assert_eq!(err.code, "denied", "{name} {err:?}");
        }
        assert!(
            rt.call("settings.set", json!({"key":"runs.save_text","value":true}))
                .is_err()
        );
    });
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.save_text","value":true}),
    );
    call(
        &rt,
        "agent.prompt",
        json!({"agent":"private","text":"visible excerpt password=do-not-persist"}),
    );
    close(&rt, "private");
    let retained =
        std::fs::read_to_string(dir.join("runs").join(id.as_str().unwrap()).join("run.json"))
            .unwrap();
    let exported = call(&rt, "run.export", json!({"run_id":id})).to_string();
    for text in [&retained, &exported] {
        assert!(!text.contains("absent from history"), "{text}");
        assert!(text.contains("visible excerpt"), "{text}");
        assert!(!text.contains("do-not-persist"), "{text}");
        assert!(!text.contains("run=%s"));
    }
}

#[test]
fn invalid_linked_future_or_non_private_run_files_are_never_replayed_or_pruned() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = common::unique_dir("run-invalid");
    let state = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
    let row = start(&rt, "original", None);
    close(&rt, "original");
    let _ = rt.shutdown(Duration::from_secs(2));
    drop(rt);
    let id = row["run_id"].as_str().unwrap();
    let archive = dir.join("runs");
    let file = archive.join(id).join("run.json");
    let bytes = std::fs::read(&file).unwrap();
    let mut doc: Value = serde_json::from_slice(&bytes).unwrap();
    doc["schema"] = json!(999);
    std::fs::write(&file, doc.to_string()).unwrap();
    let outside = common::unique_dir("unrelated-run-data");
    std::fs::write(outside.join("run.json"), &bytes).unwrap();
    symlink(&outside, archive.join("a".repeat(32))).unwrap();
    let bad = archive.join("b".repeat(32));
    std::fs::create_dir(&bad).unwrap();
    std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::hard_link(&file, bad.join("run.json")).unwrap();
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let list = call(&rt, "run.list", json!({}));
    assert!(list["items"].as_array().unwrap().is_empty(), "{list}");
    assert!(list["unreadable"].as_u64().unwrap() >= 3, "{list}");
    let preview = call(&rt, "run.prune", json!({"all":true}));
    assert_eq!(preview["run_ids"], json!([]));
    call(
        &rt,
        "run.prune",
        json!({"all":true,"digest":preview["digest"]}),
    );
    assert_eq!(std::fs::read(&file).unwrap(), doc.to_string().as_bytes());
    assert_eq!(std::fs::read(outside.join("run.json")).unwrap(), bytes);
}

#[test]
fn bounded_timeline_pages_acknowledge_eviction_and_unchanged_reads_are_quiet() {
    let rt = Runtime::new();
    let row = start(&rt, "paged", None);
    let id = &row["run_id"];
    for seq in 1..=290 {
        let r = call(
            &rt,
            "agent.report",
            json!({"agent":"paged","run_id":id,"state":"working","seq":seq}),
        );
        assert_eq!(r["applied"], true);
    }
    let p1 = call(&rt, "run.timeline", json!({"run_id":id,"limit":3}));
    assert_eq!(p1["gap"], true);
    assert_eq!(p1["more"], true);
    assert_eq!(p1["items"][0]["seq"], p1["first_retained_seq"]);
    let next = call(
        &rt,
        "run.timeline",
        json!({"run_id":id,"after":p1["next"],"limit":3}),
    );
    assert_eq!(next["gap"], false);
    assert_eq!(
        next["items"][0]["seq"].as_u64().unwrap(),
        p1["next"].as_u64().unwrap() + 1
    );
    let r = call(&rt, "run.get", json!({"run_id":id}));
    for _ in 0..5 {
        let _ = call(&rt, "run.list", json!({}));
    }
    assert_eq!(
        call(&rt, "run.get", json!({"run_id":id}))["revision"],
        r["revision"]
    );
    close(&rt, "paged");
}

#[test]
fn run_list_cursor_holds_its_original_filtered_snapshot() {
    let rt = Runtime::new();
    let a = start(&rt, "cursor-a", None);
    let b = start(&rt, "cursor-b", None);
    let first = call(&rt, "run.list", json!({"limit":1}));
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert_eq!(first["more"], true);
    let as_of = first["as_of"].clone();
    let cursor = first["cursor"].clone();

    let late = start(&rt, "cursor-late", None);
    let next = call(
        &rt,
        "run.list",
        json!({"limit":1,"cursor":cursor,"as_of":as_of}),
    );
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_ne!(next["items"][0]["run_id"], late["run_id"]);
    assert_eq!(next["more"], false);

    let offset = call(&rt, "run.list", json!({"offset":1,"limit":1}));
    assert_eq!(
        offset["offset"], 1,
        "legacy offset paging remains available"
    );
    for name in ["cursor-a", "cursor-b", "cursor-late"] {
        close(&rt, name);
    }
    assert_ne!(a["run_id"], b["run_id"]);
}

#[test]
fn privacy_cleanup_uses_the_reviewed_plan_and_does_not_delete_task_or_approval_files() {
    let dir = common::unique_dir("run-privacy-cleanup");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let row = start(&rt, "cleanup", None);
    close(&rt, "cleanup");
    let runs = dir.join("runs");
    std::fs::write(runs.join("unrelated"), "keep").unwrap();
    let empty = call(&rt, "privacy.delete", json!({"what":[],"confirm":"delete"}));
    assert_eq!(empty["complete"], true);
    assert!(rt.call("run.get", json!({"run_id":row["run_id"]})).is_ok());
    let plan = call(&rt, "run.prune", json!({"all":true}));
    let mut grant = Caller::full();
    grant.actions = Some(vec!["privacy.delete".into()]);
    let unauthorized = with_caller(Some(grant), || {
        rt.call(
            "privacy.delete",
            json!({"what":[],"confirm":"delete","run_digest":plan["digest"]}),
        )
    })
    .unwrap_err();
    assert_eq!(unauthorized.code, "denied");
    let mixed = rt
        .call(
            "privacy.delete",
            json!({"what":["settings"],"confirm":"delete","run_digest":plan["digest"]}),
        )
        .unwrap_err();
    assert_eq!(mixed.code, "invalid_params");
    let legacy_runs = rt
        .call(
            "privacy.delete",
            json!({"what":["runs"],"confirm":"delete","run_digest":plan["digest"]}),
        )
        .unwrap_err();
    assert_eq!(legacy_runs.code, "invalid_params");
    let stale_plan = rt
        .call(
            "privacy.delete",
            json!({"what":[],"confirm":"delete","run_digest":"stale"}),
        )
        .unwrap_err();
    assert_eq!(stale_plan.code, "stale_plan");
    let result = call(
        &rt,
        "privacy.delete",
        json!({"what":[],"confirm":"delete","run_digest":plan["digest"]}),
    );
    assert_eq!(result["complete"], true);
    assert!(rt.call("run.get", json!({"run_id":row["run_id"]})).is_err());
    assert_eq!(
        std::fs::read_to_string(runs.join("unrelated")).unwrap(),
        "keep"
    );
}

#[path = "agent_runs/git_evidence.rs"]
mod git_evidence;
