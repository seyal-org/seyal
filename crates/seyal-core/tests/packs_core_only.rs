//! Core stands alone: with all six packs off, the terminal, layout, restore, settings,
//! permissions, events, alerts and single-agent control still work, every pack refuses its own
//! actions, and the choice survives a restart.

mod common;

use std::{path::Path, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    packs,
    runtime::Runtime,
};

const PACKS: [(&str, &str); 6] = [
    ("review", "review.status"),
    ("remote", "host.list"),
    ("plugins", "plugin.list"),
    ("teamwork", "usage.summary"),
    ("automation", "job.list"),
    ("browser", "browser.list"),
];

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn open(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn every_pack_refuses(r: &Arc<Runtime>) {
    for (id, action) in PACKS {
        let e = r.call(action, json!({})).unwrap_err();
        assert_eq!(e.code, "disabled", "{action}: {}", e.message);
        assert_eq!(
            packs::refusal_detail(&e),
            Some(json!({"pack": id, "reason": "pack_off", "can_enable_by": "person"})),
            "{action}"
        );
    }
}

#[test]
fn core_works_with_every_pack_off_and_the_choice_survives_a_restart() {
    let dir = common::unique_dir("core-only");
    let r = open(&dir);
    for (id, _) in PACKS {
        ok(
            &r,
            "settings.set",
            json!({"key": format!("packs.{id}"), "value": "off"}),
        );
    }
    every_pack_refuses(&r);

    // Terminal: create, write, read.
    let made = ok(&r, "session.create", json!({"argv": ["/bin/sh"]}));
    let session = made["session"].as_str().unwrap().to_owned();
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": "echo core-$((40+2))\n"}),
    );
    let waited = ok(
        &r,
        "session.wait",
        json!({"session": session, "contains": "core-42", "timeout_ms": 10000}),
    );
    assert_eq!(waited["matched"], true, "{waited}");
    ok(&r, "session.screen", json!({"session": session}));

    // Layout: split a pane and close it again.
    let panes = |r: &Arc<Runtime>| {
        ok(r, "layout.get", json!({}))["model"]
            .to_string()
            .matches("\"session\"")
            .count()
    };
    let dir_text = dir.to_str().unwrap();
    let made = ok(
        &r,
        "workspace.create",
        json!({"name": "solo", "cwd": dir_text}),
    );
    let tab = ok(&r, "tab.create", json!({"workspace": made["workspace"]}));
    let pane = tab["pane"]
        .as_str()
        .unwrap_or_else(|| panic!("{tab}"))
        .to_owned();
    let before = panes(&r);
    let split = ok(&r, "pane.split", json!({"pane": pane, "dir": "right"}));
    assert_eq!(panes(&r), before + 1, "{split}");
    ok(
        &r,
        "pane.close",
        json!({"pane": split["pane"], "confirm": true}),
    );
    assert_eq!(panes(&r), before);

    // Single-agent control, with a stand-in program.
    let started = ok(
        &r,
        "agent.start",
        json!({"name": "stand-in", "argv": ["/bin/sh", "-c", "exec cat"]}),
    );
    assert!(
        ok(&r, "agent.list", json!({}))
            .to_string()
            .contains("stand-in"),
        "{started}"
    );
    ok(
        &r,
        "agent.close",
        json!({"agent": "stand-in", "confirm": true}),
    );

    // Settings, events and alerts.
    ok(
        &r,
        "settings.set",
        json!({"key": "budget.day_tokens", "value": 5}),
    );
    let events = ok(&r, "events.poll", json!({"after": 0, "timeout_ms": 0}));
    assert!(events.to_string().contains("pack.changed"), "{events}");
    ok(&r, "inbox.list", json!({}));

    // Permissions: a caller without the scope is refused.
    let mut reader = Caller::full();
    reader.scopes = vec!["read".into()];
    let e = access::with_caller(Some(reader), || {
        r.call("session.create", json!({"argv": ["/bin/sh"]}))
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);

    // Restart on the same state: the packs stay off and the layout comes back.
    let restored = panes(&r);
    drop(r);
    let r = open(&dir);
    assert_eq!(panes(&r), restored);
    every_pack_refuses(&r);

    // Turning one back on works.
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.teamwork", "value": "on"}),
    );
    ok(&r, "usage.summary", json!({}));
    let _ = common::remove_own(&dir);
}

/// The first step of `scripts/test-core-only.sh`: the machine policy it places is in force, so a
/// later pass is a pass without packs.
#[test]
#[ignore = "run by scripts/test-core-only.sh, which places the policy it checks"]
fn the_machine_policy_locks_every_pack_off() {
    let dir = common::unique_dir("core-only-policy");
    let r = open(&dir);
    let list = ok(&r, "packs.list", json!({}));
    let rows = list["packs"].as_array().unwrap();
    let mut ids: Vec<&str> = rows.iter().map(|p| p["id"].as_str().unwrap()).collect();
    ids.sort_unstable();
    let mut want = PACKS.map(|(id, _)| id);
    want.sort_unstable();
    assert_eq!(ids, want);
    for p in rows {
        assert!(p["state"] == "off" && p["locked"] == true, "{p}");
    }
    for (id, action) in PACKS {
        let e = r.call(action, json!({})).unwrap_err();
        assert_eq!(e.code, "locked", "{id}: {}", e.message);
    }
    let _ = common::remove_own(&dir);
}
