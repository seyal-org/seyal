//! Headless contracts used by the window's action choices.

mod common;

use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn quiet_alerts_enforce_the_absolute_deadline_and_can_resume() {
    let rt = Runtime::new();
    let call = |method, params| rt.call(method, params).unwrap();
    call(
        "agent.start",
        json!({"name": "alert-agent", "argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let deadline = now + 55_000;
    let reply = call(
        "agent.snooze",
        json!({"agent": "alert-agent", "for_ms": 0, "until_ms": deadline}),
    );
    assert_eq!(reply["snoozed_until_ms"], deadline);
    let reply = call(
        "agent.snooze",
        json!({"agent": "alert-agent", "for_ms": 60_000, "until_ms": now - 1}),
    );
    assert!(reply["snoozed_until_ms"].is_null(), "{reply}");
    let reply = call(
        "agent.snooze",
        json!({"agent": "alert-agent", "for_ms": 60_000}),
    );
    assert!(reply["snoozed_until_ms"].as_u64().unwrap() >= now + 60_000);
    let reply = call("agent.snooze", json!({"agent": "alert-agent", "for_ms": 0}));
    assert!(reply["snoozed_until_ms"].is_null(), "{reply}");
}

#[test]
fn theme_create_if_absent_publishes_only_one_concurrent_import() {
    let dir = common::root().join("theme-state");
    std::fs::create_dir(&dir).unwrap();
    let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
    let gate = Barrier::new(2);
    let replies = std::thread::scope(|scope| {
        ["Ocean", "ocean"]
            .map(|name| {
                let rt = Arc::clone(&rt);
                let gate = &gate;
                scope.spawn(move || {
                    let text = if name == "Ocean" {
                        "background #112233\n"
                    } else {
                        "background #334455\n"
                    };
                    gate.wait();
                    rt.call(
                        "theme.import",
                        json!({"text": text, "name": name, "save": true, "create_if_absent": true}),
                    )
                })
            })
            .map(|handle| handle.join().unwrap())
    });
    let mut successes = replies.iter().filter_map(|reply| reply.as_ref().ok());
    let winner = successes.next().unwrap_or_else(|| panic!("{replies:?}"));
    assert!(successes.next().is_none(), "{replies:?}");
    assert_eq!(
        replies
            .iter()
            .filter_map(|reply| reply.as_ref().err())
            .next()
            .unwrap()
            .code,
        "conflict"
    );
    let saved = std::fs::read(winner["saved"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap(),
        winner["theme"]
    );
    let replaced = rt
        .call(
            "theme.import",
            json!({"text": "background #556677\n", "name": winner["saved"]["name"], "save": true}),
        )
        .unwrap();
    let saved = std::fs::read(replaced["saved"]["path"].as_str().unwrap()).unwrap();
    assert_ne!(winner["theme"], replaced["theme"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap(),
        replaced["theme"]
    );
    drop(rt);
    common::remove_own(&dir).unwrap();
}

#[test]
fn p20c_layout_create_only_is_atomic_and_keeps_legacy_replacement() {
    use seyal_core::access::{Caller, with_caller};

    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"P20"})).unwrap()["workspace"].clone();
    let argv = ["/bin/sh", "-c", "sleep 30"];
    let new_tab = || {
        rt.call("tab.create", json!({"workspace":ws, "argv":argv}))
            .unwrap()
    };
    let first = new_tab();
    let second = new_tab();
    rt.call(
        "pane.split",
        json!({"pane":second["pane"], "dir":"right", "argv":argv}),
    )
    .unwrap();
    let gate = Barrier::new(2);
    let replies = std::thread::scope(|scope| {
        [&first["tab"], &second["tab"]]
            .map(|tab| {
                let rt = &rt;
                let gate = &gate;
                scope.spawn(move || {
                    let grant = Caller {
                        actions: Some(vec!["layout.template.save".into()]),
                        ..Caller::full()
                    };
                    with_caller(Some(grant), || {
                        assert!(rt.call("layout.get", json!({})).is_err());
                        gate.wait();
                        rt.call(
                            "layout.template.save",
                            json!({
                                "name":"new", "tab":tab, "create_if_absent":true
                            }),
                        )
                    })
                })
            })
            .map(|handle| handle.join().unwrap())
    });
    assert_eq!(
        replies.iter().filter(|reply| reply.is_ok()).count(),
        1,
        "{replies:?}"
    );
    assert_eq!(
        replies
            .iter()
            .find_map(|reply| reply.as_ref().err())
            .unwrap()
            .code,
        "conflict"
    );
    let export = || {
        rt.call("layout.template.export", json!({"name":"new"}))
            .unwrap()["root"]
            .clone()
    };
    let original = export();
    let replacement = if replies[0].is_ok() {
        &second["tab"]
    } else {
        &first["tab"]
    };
    rt.call(
        "layout.template.save",
        json!({"name":"new", "tab":replacement}),
    )
    .unwrap();
    assert_ne!(export(), original);
    assert_eq!(
        rt.call("layout.template.list", json!({})).unwrap(),
        json!(["new"])
    );
}
