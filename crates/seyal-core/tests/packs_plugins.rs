//! The Plugins pack: on behaves as before, off refuses and runs no hook, turning it off with a
//! plugin process running needs confirm and kills it, and a plugin survives off then on.

mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("sypackp-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn script(d: &Path, name: &str, body: &str) -> String {
    let p = d.join(name);
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_str().unwrap().to_string()
}

fn activate(r: &Arc<Runtime>, manifest: Value) {
    let name = manifest["name"].as_str().unwrap().to_string();
    let st = ok(r, "plugin.stage", json!({"manifest": manifest}));
    ok(
        r,
        "request.answer",
        json!({"id": st["request"], "approve": true}),
    );
    ok(r, "plugin.activate", json!({"name": name}));
}

fn pack(r: &Arc<Runtime>) -> Value {
    ok(r, "packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "plugins")
        .cloned()
        .unwrap()
}

fn set(r: &Arc<Runtime>, v: &str, confirm: bool) -> Result<Value, seyal_core::proto::ErrorBody> {
    r.call(
        "settings.set",
        json!({"key": "packs.plugins", "value": v, "confirm": confirm}),
    )
}

#[test]
fn on_works_off_refuses_and_a_plugin_survives_off_then_on() {
    let (r, d) = runtime("cycle");
    assert_eq!(pack(&r)["state"], "idle");
    let out = d.join("hook-ran");
    let hook = script(
        &d,
        "hook.sh",
        &format!("#!/bin/sh\necho x >> {}\n", out.display()),
    );
    let act = script(&d, "act.sh", "#!/bin/sh\necho '{\"hi\":1}'\n");
    activate(
        &r,
        json!({"name": "p", "version": "1",
        "hooks": [{"event": "probe.*", "argv": [hook]}],
        "actions": [{"name": "hi", "description": "d", "argv": [act], "scope": "read"}]}),
    );
    assert_eq!(ok(&r, "plugin.p.hi", json!({}))["result"], json!({"hi": 1}));

    set(&r, "off", false).unwrap();
    assert_eq!(pack(&r)["state"], "off");
    for m in ["plugin.list", "plugin.p.hi"] {
        let e = r.call(m, json!({})).unwrap_err();
        assert_eq!(e.code, "disabled", "{m}: {}", e.message);
    }
    // The scope still resolves, so the gate refuses through the pack and not as unknown.
    assert!(r.policy_of("plugin.p.hi").is_some());
    // An event while off runs no hook.
    r.emit("probe.one", json!({}));
    std::thread::sleep(Duration::from_millis(500));
    assert!(!out.exists(), "a hook ran while the pack was off");

    set(&r, "on", false).unwrap();
    assert_eq!(ok(&r, "plugin.list", json!({}))[0]["active"], true);
    assert_eq!(ok(&r, "plugin.p.hi", json!({}))["result"], json!({"hi": 1}));
    r.emit("probe.two", json!({}));
    let end = Instant::now() + Duration::from_secs(5);
    while !out.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(out.exists(), "the hook did not run with the pack on");
}

#[test]
fn turning_it_off_with_a_plugin_process_running_needs_confirm_and_kills_it() {
    let (r, d) = runtime("live");
    let slow = script(&d, "slow.sh", "#!/bin/sh\nsleep 30\n");
    activate(
        &r,
        json!({"name": "s", "version": "1",
        "actions": [{"name": "wait", "description": "d", "argv": [slow], "scope": "read",
        "timeout_ms": 60000}]}),
    );
    let r2 = r.clone();
    let t0 = Instant::now();
    let h = std::thread::spawn(move || r2.call("plugin.s.wait", json!({})));
    let end = Instant::now() + Duration::from_secs(5);
    while pack(&r)["live_objects"] == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(pack(&r)["state"], "running");
    let e = set(&r, "off", false).unwrap_err();
    assert_eq!(e.code, "confirm_required", "{}", e.message);
    set(&r, "off", true).unwrap();
    let res = h.join().unwrap();
    assert!(
        t0.elapsed() < Duration::from_secs(20),
        "the process was not killed"
    );
    assert!(res.is_err(), "a killed action does not succeed");
    assert_eq!(pack(&r)["state"], "off");
}

fn wait_lines(f: &Path, n: usize) -> usize {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        let c = std::fs::read_to_string(f).map_or(0, |t| t.lines().count());
        if c >= n || Instant::now() >= end {
            return c;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn a_startup_hook_runs_once_per_activation_after_approval_and_a_failure_blocks_nothing() {
    let (r, d) = runtime("startup");
    let out = d.join("started");
    let ok_hook = script(&d, "s1.sh", &format!("#!/bin/sh\necho s1 >> {}\n", out.display()));
    let bad = script(&d, "s0.sh", "#!/bin/sh\nexit 3\n");
    let m = json!({"name": "st", "version": "1",
        "startup": [{"argv": [bad]}, {"argv": [ok_hook]}]});
    // Staged and unapproved: activation is refused and nothing ran.
    let staged = ok(&r, "plugin.stage", json!({"manifest": m}));
    assert_eq!(
        r.call("plugin.activate", json!({"name": "st"})).unwrap_err().code,
        "not_approved"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!out.exists(), "a startup hook ran without approval");
    ok(&r, "request.answer", json!({"id": staged["request"], "approve": true}));
    // The first one exits 3; activation still succeeds and the second runs.
    ok(&r, "plugin.activate", json!({"name": "st"}));
    assert_eq!(wait_lines(&out, 1), 1);
    // Asking again while active is not a new activation.
    ok(&r, "plugin.activate", json!({"name": "st"}));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(wait_lines(&out, 1), 1, "ran again without a new activation");
    // Deactivate and activate: a new activation runs it once more.
    ok(&r, "plugin.disable", json!({"name": "st"}));
    ok(&r, "plugin.activate", json!({"name": "st"}));
    assert_eq!(wait_lines(&out, 2), 2);
    let logs = ok(&r, "plugin.logs", json!({"name": "st"}));
    let kinds: Vec<&str> = logs["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.iter().all(|k| *k == "startup"), "{kinds:?}");
    assert!(logs["entries"].as_array().unwrap().iter().any(|e| e["status"] == 3));
}

#[test]
fn startup_hooks_do_not_run_with_the_pack_off_and_a_fresh_runtime_starts_none() {
    let (r, d) = runtime("startup-off");
    let out = d.join("started-off");
    let hook = script(&d, "s.sh", &format!("#!/bin/sh\necho x >> {}\n", out.display()));
    let m = json!({"name": "so", "version": "1", "startup": [{"argv": [hook]}]});
    let staged = ok(&r, "plugin.stage", json!({"manifest": m}));
    ok(&r, "request.answer", json!({"id": staged["request"], "approve": true}));
    set(&r, "off", false).unwrap();
    assert_eq!(
        r.call("plugin.activate", json!({"name": "so"})).unwrap_err().code,
        "disabled"
    );
    std::thread::sleep(Duration::from_millis(400));
    assert!(!out.exists(), "a startup hook ran while the pack was off");
    // A runtime that starts with nothing active runs nothing at boot.
    let (r2, _) = runtime("startup-boot");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ok(&r2, "plugin.list", json!({})).as_array().map(Vec::len), Some(0));
    assert!(!out.exists());
}
