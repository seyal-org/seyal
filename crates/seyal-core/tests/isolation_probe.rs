//! F09 step 3b: what isolation exists here is probed, reported in machine-readable form and in
//! setup, and never overstated: managed callers are same-user whatever the host offers.
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn core_info_reports_the_sandbox_probe_and_never_claims_managed_callers_are_isolated() {
    let rt = Runtime::new();
    let info = rt.call("core.info", json!({})).unwrap();
    let iso = &info["isolation"];
    // Same-user management is never isolation, on any platform.
    assert_eq!(iso["managed_callers"], "same_uid_not_isolated");
    assert_eq!(iso["os_isolated_callers"], "unsupported");
    assert_eq!(iso["same_uid"]["status"], "not_isolated");
    let sb = &iso["sandbox"];
    let status = sb["status"].as_str().unwrap();
    assert!(
        ["available_for_children", "unsupported", "unverified"].contains(&status),
        "{sb}"
    );
    assert!(sb["applies_to"].as_str().unwrap().contains("isolation.run"));
    assert!(
        sb["managed_callers"]
            .as_str()
            .unwrap()
            .contains("not isolated")
    );
    // It agrees with the action that runs the mechanism.
    let caps = rt.call("isolation.capabilities", json!({})).unwrap();
    assert_eq!(
        status == "available_for_children",
        caps["supported"] == true,
        "{sb} vs {caps}"
    );
    if status != "available_for_children" {
        assert!(
            sb["reason"].is_string(),
            "an unavailable sandbox says why: {sb}"
        );
    }
    if cfg!(target_os = "macos") || cfg!(target_os = "linux") {
        assert_ne!(status, "unverified", "a supported platform is probed");
        assert!(sb["mechanism"].is_string());
    } else {
        assert_eq!(status, "unverified");
        assert!(sb["mechanism"].is_null());
    }
    // A grant's own view says the same.
    let t = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "s", "scopes": ["read"], "ttl_secs": 60}),
        )
        .unwrap();
    let view = rt.call("token.list", json!({})).unwrap();
    assert_eq!(view[0]["isolation"], "same_uid_not_isolated");
    let _ = t;
}

#[test]
fn setup_tells_the_user_the_integrations_are_not_isolated() {
    let rt = Runtime::new();
    let info = rt.call("core.info", json!({})).unwrap();
    let status = info["isolation"]["sandbox"]["status"].as_str().unwrap();
    let mechanism = info["isolation"]["sandbox"]["mechanism"]
        .as_str()
        .unwrap_or("none");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args(["setup", "no-such-agent"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("isolation:")
            && text.contains("not isolated from it")
            && text.contains(&format!(
                "OS sandbox for isolation.run children here: {status} ({mechanism})"
            )),
        "{text}"
    );
}

#[test]
fn isolation_run_confines_child_to_reported_platform_mechanism() {
    let rt = Runtime::new();
    let caps = rt.call("isolation.capabilities", json!({})).unwrap();
    if caps["supported"] != true {
        let before = rt.call("job.list", json!({})).unwrap();
        assert_eq!(
            rt.call("isolation.run", json!({"argv": ["/usr/bin/true"]}))
                .unwrap_err()
                .code,
            "unsupported"
        );
        assert_eq!(rt.call("job.list", json!({})).unwrap(), before);
        return;
    }
    if cfg!(target_os = "linux") {
        let host_net = std::fs::read_link("/proc/self/ns/net").unwrap();
        let run = rt
            .call(
                "isolation.run",
                json!({"argv": ["/bin/readlink", "/proc/self/ns/net"], "network": false}),
            )
            .unwrap();
        assert_eq!(run["isolated"], true);
        assert_eq!(run["mechanism"], caps["mechanism"]);
        let id = run["job"].as_str().unwrap();
        let waited = rt
            .call("job.wait", json!({"job": id, "timeout_ms": 10000}))
            .unwrap();
        assert_eq!(waited["state"], "succeeded", "{waited}");
        let output = rt.call("job.output", json!({"job": id})).unwrap();
        let child_net = output["text"].as_str().unwrap().trim();
        assert!(
            child_net.starts_with("net:[") && child_net.ends_with(']'),
            "{output}"
        );
        assert_ne!(child_net, host_net.to_string_lossy());
    } else if cfg!(target_os = "macos") {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "seyal-isolation-probe-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let ok_dir = root.join("allowed");
        let bad_dir = root.join("forbidden");
        std::fs::create_dir_all(&ok_dir).unwrap();
        std::fs::create_dir_all(&bad_dir).unwrap();
        let ok_dir = std::fs::canonicalize(ok_dir).unwrap();
        let bad_dir = std::fs::canonicalize(bad_dir).unwrap();
        let script = format!(
            "echo a > \"{}\" && ! echo b > \"{}\"",
            ok_dir.join("f").display(),
            bad_dir.join("f").display()
        );
        let run = rt
            .call(
                "isolation.run",
                json!({
                    "argv": ["/bin/sh", "-c", script],
                    "write_paths": [ok_dir.to_str().unwrap()]
                }),
            )
            .unwrap();
        let id = run["job"].as_str().unwrap();
        let waited = rt
            .call("job.wait", json!({"job": id, "timeout_ms": 10000}))
            .unwrap();
        assert_eq!(waited["state"], "succeeded", "{waited}");
        assert!(ok_dir.join("f").exists(), "allowed path is writable");
        assert!(!bad_dir.join("f").exists(), "other paths are not");
        assert!(run["limits"].as_array().unwrap().len() >= 2);
        common::remove_own(&root).unwrap();
    }
}
