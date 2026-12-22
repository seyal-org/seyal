//! Rolling a store back while saves are in flight must leave the restored file in place (F07).
//! Every store is frozen before its file is restored, under the store's write lock, and every save
//! checks the freeze under that lock; so no save can overwrite the restored bytes.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt_in(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

/// Rewrites a versioned file as the bare payload an older build wrote.
fn make_legacy(file: &Path) -> Vec<u8> {
    let v: Value = serde_json::from_slice(
        &std::fs::read(file).unwrap_or_else(|e| panic!("{}: {e}", file.display())),
    )
    .unwrap();
    let bare = serde_json::to_vec(&v["data"]).unwrap();
    std::fs::write(file, &bare).unwrap();
    bare
}

#[test]
fn saves_racing_a_rollback_never_overwrite_the_restored_file() {
    for round in 0..12 {
        let dir = common::unique_dir("rbrace");
        let files: Vec<(&str, PathBuf)> = vec![
            ("settings", dir.join("settings.json")),
            ("work", dir.join("work/work.json")),
        ];
        // The single shared file of an older build: the first start splits it and keeps a copy.
        let more = dir.join("more/more.json");
        std::fs::create_dir_all(more.parent().unwrap()).unwrap();
        let more_bytes = br#"{"store_schema":1,"saved_by":"old","data":{}}"#.to_vec();
        std::fs::write(&more, &more_bytes).unwrap();
        {
            let rt = rt_in(&dir);
            rt.call(
                "settings.set",
                json!({"key": "core.restore", "value": "off"}),
            )
            .unwrap();
            rt.call("work.create", json!({"objective": "x", "owner": "me"}))
                .unwrap();
            rt.call("resume.rules", json!({"enabled": true, "rules": []}))
                .unwrap();
        }
        let legacy: Vec<Vec<u8>> = files.iter().map(|(_, f)| make_legacy(f)).collect();
        // The layout has its own backup naming; any older-build bytes will do for the restore.
        let layout = dir.join("layout.json");
        let layout_bytes = b"{\"older\":\"layout\"}".to_vec();
        std::fs::write(format!("{}.v2.bak", layout.display()), &layout_bytes).unwrap();
        let rt = rt_in(&dir);
        let stop = Arc::new(AtomicBool::new(false));
        // Savers: each hammers one store's write path.
        let savers: Vec<_> = (0..10)
            .map(|i| {
                let (rt, stop) = (rt.clone(), stop.clone());
                thread::spawn(move || {
                    let mut n = 0;
                    while !stop.load(Ordering::SeqCst) {
                        n += 1;
                        let _ = match i % 4 {
                            3 => rt.call("workspace.create", json!({"name": format!("w{n}")})),
                            0 => rt.call("settings.set", json!({"key": "core.restore", "value": if n % 2 == 0 { "on" } else { "off" }})),
                            1 => rt.call("work.create", json!({"objective": format!("w{n}"), "owner": "me"})),
                            _ => rt.call("resume.rules", json!({"enabled": n % 2 == 0, "rules": []})),
                        };
                    }
                })
            })
            .collect();
        // Let saves be in flight, then roll every store back.
        thread::sleep(std::time::Duration::from_millis(5 * (round % 4)));
        for (name, _) in &files {
            rt.call("state.rollback", json!({"store": name})).unwrap();
        }
        rt.call("state.rollback", json!({"store": "more"})).unwrap();
        rt.call("state.rollback", json!({})).unwrap();
        stop.store(true, Ordering::SeqCst);
        for s in savers {
            s.join().unwrap();
        }
        assert_eq!(
            std::fs::read(&layout).unwrap(),
            layout_bytes,
            "round {round}: layout was overwritten after rollback"
        );
        let health = rt.call("core.health", json!({})).unwrap();
        let frozen: Vec<&str> = health["frozen_stores"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["store"].as_str().unwrap())
            .collect();
        for f in health["frozen_stores"].as_array().unwrap() {
            assert_eq!(f["reason"], "rolled_back", "a fixed code, never text: {f}");
        }
        for want in ["layout", "settings", "work", "more"] {
            assert!(
                frozen.contains(&want),
                "core.health reports {want} as frozen: {frozen:?}"
            );
        }
        assert_eq!(
            std::fs::read(&more).unwrap(),
            more_bytes,
            "round {round}: more was overwritten after rollback"
        );
        for ((name, f), bytes) in files.iter().zip(&legacy) {
            assert_eq!(
                &std::fs::read(f).unwrap(),
                bytes,
                "round {round}: {name} was overwritten after rollback"
            );
        }
    }
}

#[test]
fn token_rollback_is_unsupported_and_preserves_schema_two_and_legacy_backup() {
    let dir = common::unique_dir("token-rollback-fence");
    let rt = rt_in(&dir);
    rt.call(
        "token.issue",
        json!({"label":"current","kind":"device","subject":"current","scopes":["read"],"ttl_secs":600}),
    )
    .unwrap();
    let file = dir.join("ext/tokens.json");
    let current = std::fs::read(&file).unwrap();
    let envelope: Value = serde_json::from_slice(&current).unwrap();
    assert_eq!(envelope["store_schema"], 2);
    let backup = PathBuf::from(format!("{}.v0.bak", file.display()));
    let legacy = serde_json::to_vec(&envelope["data"]).unwrap();
    std::fs::write(&backup, &legacy).unwrap();

    let error = rt
        .call("state.rollback", json!({"store":"tokens"}))
        .unwrap_err();
    assert_eq!(error.code, "unsupported");
    assert_eq!(std::fs::read(&file).unwrap(), current);
    assert_eq!(std::fs::read(&backup).unwrap(), legacy);
    assert!(rt
        .call(
            "token.issue",
            json!({"label":"after refusal","kind":"device","subject":"after-refusal","scopes":["read"],"ttl_secs":600}),
        )
        .is_ok());
}

/// `core.health` is readable by every caller: a frozen store's reason is a fixed code, never the
/// stored text (which names the file and so a home directory).
#[test]
fn core_health_reports_a_fixed_reason_code_never_a_path() {
    let dir = common::unique_dir("healthcode");
    let settings = dir.join("settings.json");
    std::fs::write(&settings, br#"{"store_schema":9,"data":{}}"#).unwrap();
    let rt = rt_in(&dir);
    let health = rt.call("core.health", json!({})).unwrap();
    let frozen = health["frozen_stores"].as_array().unwrap();
    let s = frozen
        .iter()
        .find(|f| f["store"] == "settings")
        .expect("settings is frozen");
    assert_eq!(s["reason"], "newer_format");
    let text = health.to_string();
    assert!(
        !text.contains(&dir.to_string_lossy().to_string()),
        "no path in {text}"
    );
    assert!(!text.contains("settings.json"), "no file name in {text}");
}
