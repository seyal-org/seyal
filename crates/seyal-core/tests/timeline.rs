//! The pane timeline through the action surface: off by default for screens, visible, bounded,
//! masked, and never in events, diagnostics or exports.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use seyal_protocol::screen_sync::Mirror;

const SENTINEL: &str = "SNTL-5d1e0a77c4b3f912";

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(25);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn set(rt: &Arc<Runtime>, key: &str, value: Value) {
    rt.call("settings.set", json!({"key": key, "value": value}))
        .unwrap();
}

fn pane(rt: &Arc<Runtime>, argv: &[&str]) -> (String, String) {
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call("tab.create", json!({"workspace": ws, "argv": argv}))
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    let session = rt.call("pane.timeline", json!({"pane": pane})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    (pane, session)
}

fn text(frame: &Value) -> String {
    let mut m = Mirror::default();
    m.apply(&frame["frame"]).unwrap();
    m.screen
        .rows
        .iter()
        .map(|r| r.iter().map(|c| c.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn states_are_recorded_by_default_for_agent_panes_scope_and_snapshots_are_off() {
    let rt = Runtime::new();
    let (pane, _) = pane(&rt, &["/bin/sh", "-c", "sleep 30"]);
    // Default scope is agents: a plain shell pane is not recorded, and the answer says so.
    let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
    assert_eq!(t["recording"]["snapshots"], false, "{t}");
    assert_eq!(t["recording"]["states"], false, "{t}");
    assert_eq!(t["recording"]["scope"], "agents");
    // An agent in the pane puts it in scope; its report is the state.
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
    assert_eq!(t["recording"]["states"], true, "{t}");
    assert_eq!(t["recording"]["snapshots"], false);
    let seen = until("a state segment", || {
        let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
        (!t["segments"].as_array().unwrap().is_empty()).then_some(t)
    });
    assert_eq!(seen["segments"][0]["state"], "working", "{seen}");
    assert_eq!(seen["segments"][0]["source"], "agent_report");
    assert!(seen["snapshots"].as_array().unwrap().is_empty());
    // Snapshots are off: no frame is ever returned.
    let e = rt
        .call("pane.snapshot_at", json!({"pane": pane, "at_ms": u64::MAX}))
        .unwrap_err();
    assert_eq!(e.code, "disabled");
}

#[test]
fn a_configured_secret_on_screen_never_comes_back_from_a_snapshot() {
    let rt = Runtime::new();
    rt.call("privacy.config", json!({"redact": [SENTINEL]}))
        .unwrap();
    set(&rt, "timeline.snapshots", json!(true));
    set(&rt, "timeline.snapshot_interval_secs", json!(2));
    let script = format!("echo MARK-$((40+2)); sleep 1; echo token {SENTINEL} visible; sleep 60");
    let (pane, session) = pane(&rt, &["/bin/sh", "-c", &script]);
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    // Wait for a snapshot that shows the masked line.
    let frame = until("a masked snapshot", || {
        let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
        for s in t["snapshots"].as_array().unwrap().iter().rev() {
            let f = rt
                .call("pane.snapshot_at", json!({"pane": pane, "id": s["id"]}))
                .unwrap();
            if text(&f).contains("visible") {
                return Some(f);
            }
            eprintln!("snapshot {} shows {:?}", s["id"], text(&f).trim());
        }
        eprintln!("timeline {t}");
        None
    });
    assert_eq!(frame["redacted"], true);
    assert_eq!(frame["exact"], false);
    assert!(!text(&frame).contains(SENTINEL), "{}", text(&frame));
    assert!(text(&frame).contains("***"), "{}", text(&frame));
    let raw = frame.to_string();
    assert!(!raw.contains(SENTINEL));
    // The same screen is live in the terminal (that is the person's own view)...
    assert!(
        rt.call("session.read", json!({"session": session}))
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("visible")
    );
    // ...but no export, diagnostic or event carries snapshot content or the recorder.
    for action in ["diagnostics.bundle", "privacy.export"] {
        let out = rt.call(action, json!({})).unwrap().to_string();
        assert!(!out.contains(SENTINEL), "{action} leaks the secret");
        assert!(!out.contains("MARK-42"), "{action} carries screen content");
        assert!(
            !out.contains("\"frame\""),
            "{action} carries a snapshot frame"
        );
    }
    let events = rt.call("events.poll", json!({"after": 0})).unwrap();
    let text = events.to_string();
    assert!(!text.contains(SENTINEL) && !text.contains("MARK-42"));
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .all(|e| !e["kind"].as_str().unwrap_or("").contains("timeline")),
        "no event type for the timeline"
    );
}

#[test]
fn clear_needs_confirmation_and_privacy_delete_has_a_timeline_target() {
    let rt = Runtime::new();
    let (pane, _) = pane(&rt, &["/bin/sh", "-c", "sleep 30"]);
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    until("a segment", || {
        let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
        (!t["segments"].as_array().unwrap().is_empty()).then_some(())
    });
    let e = rt
        .call("pane.timeline_clear", json!({"pane": pane}))
        .unwrap_err();
    assert_eq!(e.code, "confirm_required");
    let e = rt
        .call("pane.timeline_clear", json!({"confirm": "clear"}))
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    let out = rt
        .call(
            "pane.timeline_clear",
            json!({"pane": pane, "confirm": "clear"}),
        )
        .unwrap();
    assert_eq!(out["cleared"], 1);
    // Recording continues, so the pane has a new segment soon; delete everything through privacy.
    rt.call(
        "privacy.delete",
        json!({"what": ["timeline"], "confirm": "delete"}),
    )
    .unwrap();
    let out = rt
        .call(
            "pane.timeline_clear",
            json!({"all": true, "confirm": "clear"}),
        )
        .unwrap();
    assert!(out["cleared"].is_number());
}

#[test]
fn a_session_limited_caller_cannot_read_another_panes_timeline() {
    let rt = Runtime::new();
    let (pane, _) = pane(&rt, &["/bin/sh", "-c", "sleep 30"]);
    let caller = seyal_core::access::Caller {
        sessions: Some(vec!["nope".into()]),
        panes: Some(vec![pane.clone()]),
        ..seyal_core::access::Caller::full()
    };
    let r = seyal_core::access::with_caller(Some(caller), || {
        rt.call("pane.timeline", json!({"pane": pane}))
    });
    assert_eq!(r.unwrap_err().code, "denied");
}

fn restricted(pane: &str, session: &str) -> seyal_core::access::Caller {
    seyal_core::access::Caller {
        sessions: Some(vec![session.into()]),
        panes: Some(vec![pane.into()]),
        ..seyal_core::access::Caller::full()
    }
}

#[test]
fn reads_and_clears_are_confined_to_the_callers_targets_and_a_grant_cannot_clear() {
    let rt = Runtime::new();
    set(&rt, "timeline.snapshots", json!(true));
    let (own, own_session) = pane(&rt, &["/bin/sh", "-c", "sleep 30"]);
    let (other, _) = pane(&rt, &["/bin/sh", "-c", "sleep 31"]);
    for p in [&own, &other] {
        rt.call("pane.report", json!({"pane": p, "state": "working"}))
            .unwrap();
    }
    let as_caller = |c: seyal_core::access::Caller, action: &str, p: Value| {
        seyal_core::access::with_caller(Some(c), || {
            // The gate every connection goes through, then the call.
            rt.gate(&seyal_core::access::current(), action, &p)?;
            rt.call(action, p)
        })
    };
    let mine = restricted(&own, &own_session);
    // Another pane: refused for the timeline, a snapshot and a clear.
    for (action, p) in [
        ("pane.timeline", json!({"pane": other})),
        (
            "pane.snapshot_at",
            json!({"pane": other, "at_ms": u64::MAX}),
        ),
        (
            "pane.timeline_clear",
            json!({"pane": other, "confirm": "clear"}),
        ),
    ] {
        let e = as_caller(mine.clone(), action, p).unwrap_err();
        assert_eq!(e.code, "denied", "{action}");
    }
    // `all` is refused to a target-limited caller.
    let e = as_caller(
        mine.clone(),
        "pane.timeline_clear",
        json!({"all": true, "confirm": "clear"}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied");
    // Its own pane it may read, but a grant (a token without approve) may not clear it.
    until("own segment", || {
        let t = as_caller(mine.clone(), "pane.timeline", json!({"pane": own})).ok()?;
        (!t["segments"].as_array().unwrap().is_empty()).then_some(())
    });
    let granted = seyal_core::access::Caller {
        token: Some("t".into()),
        scopes: vec!["read".into(), "control".into()],
        ..mine
    };
    let e = as_caller(
        granted,
        "pane.timeline_clear",
        json!({"pane": own, "confirm": "clear"}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied");
    // A person's own connection clears it, and the count says so.
    let out = rt
        .call(
            "pane.timeline_clear",
            json!({"pane": own, "confirm": "clear"}),
        )
        .unwrap();
    assert_eq!(out["cleared"], 1, "{out}");
    let all = rt
        .call(
            "pane.timeline_clear",
            json!({"all": true, "confirm": "clear"}),
        )
        .unwrap();
    assert!(all["cleared"].as_u64().unwrap() >= 1, "{all}");
}

fn grant(scopes: &[&str]) -> seyal_core::access::Caller {
    seyal_core::access::Caller {
        token: Some("grant".into()),
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
        ..seyal_core::access::Caller::full()
    }
}

fn as_caller(
    rt: &Arc<Runtime>,
    c: seyal_core::access::Caller,
    action: &str,
    p: Value,
) -> Result<Value, seyal_core::proto::ErrorBody> {
    seyal_core::access::with_caller(Some(c), || {
        rt.gate(&seyal_core::access::current(), action, &p)?;
        rt.call(action, p)
    })
}

#[test]
fn erasing_the_timeline_is_for_a_person_by_either_route() {
    let rt = Runtime::new();
    let (pane, _) = pane(&rt, &["/bin/sh", "-c", "sleep 30"]);
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    until("a segment", || {
        let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
        (!t["segments"].as_array().unwrap().is_empty()).then_some(())
    });
    let clear = json!({"pane": pane, "confirm": "clear"});
    let delete = json!({"what": ["timeline"], "confirm": "delete"});
    let no_approve = grant(&["read", "control", "admin"]);
    for (action, p) in [
        ("pane.timeline_clear", clear.clone()),
        ("privacy.delete", delete.clone()),
    ] {
        let e = as_caller(&rt, no_approve.clone(), action, p).unwrap_err();
        assert_eq!(e.code, "denied", "{action} by a grant without approve");
    }
    // Refused means nothing was erased.
    let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
    assert!(!t["segments"].as_array().unwrap().is_empty());
    // With approve, and as a person (no grant token), both work.
    let approver = grant(&["read", "control", "admin", "approve"]);
    assert!(as_caller(&rt, approver, "pane.timeline_clear", clear.clone()).is_ok());
    assert!(
        as_caller(
            &rt,
            seyal_core::access::Caller::full(),
            "pane.timeline_clear",
            clear
        )
        .is_ok()
    );
    let approver = grant(&["read", "control", "admin", "approve"]);
    assert!(as_caller(&rt, approver, "privacy.delete", delete.clone()).is_ok());
    assert!(
        as_caller(
            &rt,
            seyal_core::access::Caller::full(),
            "privacy.delete",
            delete
        )
        .is_ok()
    );
}

#[test]
fn timeline_settings_are_a_persons_to_change() {
    let rt = Runtime::new();
    let no_approve = grant(&["read", "control"]);
    for key in [
        "timeline.states",
        "timeline.snapshots",
        "timeline.scope",
        "timeline.snapshot_interval_secs",
        "timeline.pane_bytes",
        "timeline.total_bytes",
        "timeline.max_age_mins",
    ] {
        let value = rt.call("settings.get", json!({"key": key})).unwrap()["value"].clone();
        let other = match &value {
            Value::Bool(b) => json!(!b),
            Value::String(_) => json!("all"),
            v => json!(v.as_i64().unwrap() + 1),
        };
        let e = as_caller(
            &rt,
            no_approve.clone(),
            "settings.set",
            json!({"key": key, "value": other}),
        )
        .unwrap_err();
        assert_eq!(e.code, "denied", "{key}");
        assert_eq!(
            rt.call("settings.get", json!({"key": key})).unwrap()["value"],
            value,
            "{key} unchanged"
        );
        // A person sets it, through the same action.
        as_caller(
            &rt,
            seyal_core::access::Caller::full(),
            "settings.set",
            json!({"key": key, "value": other}),
        )
        .unwrap();
        // A grant cannot reset it either.
        let e = as_caller(
            &rt,
            no_approve.clone(),
            "settings.reset",
            json!({"key": key}),
        )
        .unwrap_err();
        assert_eq!(e.code, "denied", "reset {key}");
    }
    let e = as_caller(
        &rt,
        no_approve,
        "settings.reset",
        json!({"section": "timeline", "confirm": true}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied");
    // With approve a grant may.
    let approver = grant(&["read", "control", "approve"]);
    as_caller(
        &rt,
        approver,
        "settings.reset",
        json!({"section": "timeline", "confirm": true}),
    )
    .unwrap();
}

const KEYS: [&str; 7] = [
    "timeline.states",
    "timeline.snapshots",
    "timeline.scope",
    "timeline.snapshot_interval_secs",
    "timeline.pane_bytes",
    "timeline.total_bytes",
    "timeline.max_age_mins",
];

fn flipped(rt: &Arc<Runtime>, key: &str) -> Value {
    let value = rt.call("settings.get", json!({"key": key})).unwrap()["value"].clone();
    match &value {
        Value::Bool(b) => json!(!b),
        Value::String(_) => json!("all"),
        v => json!(v.as_i64().unwrap() + 1),
    }
}

#[test]
fn privacy_delete_settings_cannot_reset_a_consent_key_without_approve() {
    let rt = Runtime::new();
    let person = seyal_core::access::Caller::full();
    for key in KEYS
        .iter()
        .copied()
        .chain(["mcp.grant", "update.auto_check"])
    {
        let v = flipped(&rt, key);
        as_caller(
            &rt,
            person.clone(),
            "settings.set",
            json!({"key": key, "value": v}),
        )
        .unwrap();
    }
    let delete = json!({"what": ["settings"], "confirm": "delete"});
    let admin = grant(&["read", "control", "admin"]);
    let e = as_caller(&rt, admin, "privacy.delete", delete.clone()).unwrap_err();
    assert_eq!(e.code, "denied");
    // Nothing was reset, not even a key that is not a consent key.
    for key in KEYS {
        let now = rt.call("settings.get", json!({"key": key})).unwrap();
        assert_eq!(
            now["source"], "shared",
            "{key} kept its stored value: {now}"
        );
    }
    let approver = grant(&["read", "control", "admin", "approve"]);
    as_caller(&rt, approver, "privacy.delete", delete.clone()).unwrap();
    for key in KEYS {
        let now = rt.call("settings.get", json!({"key": key})).unwrap();
        assert_eq!(now["source"], "default", "{key}");
    }
    // A person can too.
    as_caller(
        &rt,
        person.clone(),
        "settings.set",
        json!({"key": "timeline.snapshots", "value": true}),
    )
    .unwrap();
    as_caller(&rt, person, "privacy.delete", delete).unwrap();
}

#[test]
fn a_refused_timeline_step_deletes_nothing_else_in_the_same_request() {
    let rt = Runtime::new();
    let (pane, _) = pane(&rt, &["/bin/sh", "-c", "sleep 30"]);
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    until("a segment", || {
        let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
        (!t["segments"].as_array().unwrap().is_empty()).then_some(())
    });
    rt.call(
        "settings.set",
        json!({"key": "confirm.pane", "value": false}),
    )
    .unwrap();
    let e = as_caller(
        &rt,
        grant(&["read", "control", "admin"]),
        "privacy.delete",
        json!({"what": ["settings", "timeline"], "confirm": "delete"}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied");
    let s = rt
        .call("settings.get", json!({"key": "confirm.pane"}))
        .unwrap();
    assert_eq!(s["source"], "shared", "the earlier step did not run: {s}");
}

#[test]
fn a_config_reload_by_an_agent_holds_the_timeline_key_and_applies_the_rest() {
    let rt = Runtime::new();
    let before = rt
        .call("settings.get", json!({"key": "confirm.pane"}))
        .unwrap()["value"]
        .clone();
    let other = json!(!before.as_bool().unwrap());
    let dir = std::env::temp_dir().join(format!("seyal-timeline-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.conf");
    std::fs::write(
        &file,
        format!("version = 1\n[confirm]\npane = {other}\n[timeline]\nsnapshots = true\n"),
    )
    .unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    rt.call("files.roots", json!({"set": [dir.to_str().unwrap()]}))
        .unwrap();
    let text = dir.join("config.conf").display().to_string();
    let _ = file;
    // The file asks for a consent setting: held for approval, never applied by the reload. The
    // setting that needs no consent applies.
    as_caller(
        &rt,
        grant(&["read", "control"]),
        "config.reload",
        json!({"path": text}),
    )
    .unwrap();
    assert_eq!(
        rt.call("settings.get", json!({"key": "confirm.pane"}))
            .unwrap()["value"],
        other
    );
    assert_eq!(
        rt.call("settings.get", json!({"key": "timeline.snapshots"}))
            .unwrap()["value"],
        false
    );
    let asks = rt
        .call("request.list", json!({"status": "pending"}))
        .unwrap();
    assert_eq!(asks.as_array().unwrap().len(), 1, "{asks}");
    // A person says yes.
    rt.call(
        "request.answer",
        json!({"id": asks[0]["id"], "approve": true}),
    )
    .unwrap();
    assert_eq!(
        rt.call("settings.get", json!({"key": "timeline.snapshots"}))
            .unwrap()["value"],
        true
    );
}
