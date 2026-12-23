use super::*;

// ---- STATE-019: schema versioning, migration, backup and rollback for the other stores ----

fn rt_in(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn stores(rt: &Arc<Runtime>) -> Value {
    rt.call("state.info", json!({})).unwrap()["stores"].clone()
}

/// Rewrites a versioned file as the bare payload an older build wrote.
fn make_legacy(file: &Path) -> Vec<u8> {
    let v: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let expected = if file.ends_with("tokens.json") { 3 } else { 1 };
    assert_eq!(v["store_schema"], expected, "{file:?} is versioned");
    let bare = serde_json::to_vec(&v["data"]).unwrap();
    std::fs::write(file, &bare).unwrap();
    bare
}

#[test]
fn other_stores_are_versioned_migrate_from_old_files_with_backup_and_roll_back() {
    let dir = tmp("stores");
    let files = [
        ("settings", dir.join("settings.json")),
        ("tokens", dir.join("ext/tokens.json")),
        ("work", dir.join("work/work.json")),
        ("more", dir.join("more/more.json")),
    ];
    {
        let rt = rt_in(&dir);
        rt.call(
            "settings.set",
            json!({"key": "core.restore", "value": "off"}),
        )
        .unwrap();
        rt.call(
            "token.issue",
            json!({"label":"d","kind":"device","subject":"pixel","scopes":["read"],"ttl_secs":600}),
        )
        .unwrap();
        rt.call(
            "work.create",
            json!({"objective": "ship it", "owner": "me"}),
        )
        .unwrap();
        rt.call("resume.rules", json!({"enabled": true, "rules": [{"command": "echo", "keep_flags": ["--keep"], "value_flags": [], "drop_flags": []}]})).unwrap();
        for (name, f) in &files {
            let v: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
            assert_eq!(
                v["store_schema"],
                if *name == "tokens" { 3 } else { 1 },
                "{name} is written versioned"
            );
        }
    }
    // What an older build left on disk: the bare payloads.
    let legacy: Vec<(&str, PathBuf, Vec<u8>)> = files
        .iter()
        .map(|(n, f)| (*n, f.clone(), make_legacy(f)))
        .collect();

    // The new build reads every one of them, keeps a backup and rewrites versioned on next save.
    let rt = rt_in(&dir);
    let info = stores(&rt);
    for (name, f, bytes) in &legacy {
        assert_eq!(info[*name]["migrated_from"], 0, "{name}: {info}");
        let bak = PathBuf::from(info[*name]["backup"].as_str().unwrap());
        assert_eq!(
            &std::fs::read(&bak).unwrap(),
            bytes,
            "{name} backup is the old file"
        );
        assert!(bak.to_string_lossy().ends_with(".v0.bak") && f.exists());
    }
    assert_eq!(
        rt.call("settings.get", json!({"key": "core.restore"}))
            .unwrap()["value"],
        "off"
    );
    assert_eq!(
        rt.call("token.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        rt.call("work.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        rt.call(
            "resume.plan",
            json!({"argv": ["/bin/echo", "--keep"], "cwd": "/tmp"})
        )
        .is_ok()
    );
    rt.call(
        "settings.set",
        json!({"key": "core.restore", "value": "on"}),
    )
    .unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(&legacy[0].1).unwrap()).unwrap();
    assert_eq!(v["store_schema"], 1);

    // Rolling back puts the old bytes back, and saving stays frozen so nothing overwrites them.
    rt.call("token.issue", json!({"label":"post-migration","kind":"device","subject":"post-migration","scopes":["read"],"ttl_secs":600})).unwrap();
    for (name, f, bytes) in &legacy {
        if *name == "tokens" {
            let current = std::fs::read(f).unwrap();
            let error = rt
                .call("state.rollback", json!({"store": name}))
                .unwrap_err();
            assert_eq!(error.code, "unsupported");
            assert_eq!(
                std::fs::read(f).unwrap(),
                current,
                "token rollback preserves schema 2"
            );
            assert_ne!(current, *bytes);
            continue;
        }
        let r = rt.call("state.rollback", json!({"store": name})).unwrap();
        assert_eq!(r["restart_required"], true);
        assert_eq!(&std::fs::read(f).unwrap(), bytes, "{name} rolled back");
    }
    rt.call(
        "settings.set",
        json!({"key": "core.restore", "value": "off"}),
    )
    .unwrap();
    assert_eq!(std::fs::read(&legacy[0].1).unwrap(), legacy[0].2);
    assert!(rt.call("state.rollback", json!({"store": "nope"})).is_err());
    drop(rt);

    // A file from a newer build is never read or overwritten; a corrupt one is set aside.
    let newer = br#"{"store_schema":9,"data":{"core.restore":"off"}}"#.to_vec();
    std::fs::write(&files[0].1, &newer).unwrap();
    std::fs::write(&files[2].1, b"{not json").unwrap();
    let rt = rt_in(&dir);
    let info = stores(&rt);
    assert!(
        info["settings"]["frozen"]
            .as_str()
            .unwrap()
            .contains("newer"),
        "{info}"
    );
    assert_eq!(info["settings"]["found"], 9);
    assert!(info["work"]["quarantined"].is_string(), "{info}");
    rt.call(
        "settings.set",
        json!({"key": "core.restore", "value": "on"}),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(&files[0].1).unwrap(),
        newer,
        "newer file untouched"
    );
    assert_eq!(
        rt.call("work.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
}
