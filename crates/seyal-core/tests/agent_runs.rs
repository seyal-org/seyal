//! A run identifies one occupancy even when an alias, session or process id is reused.
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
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
