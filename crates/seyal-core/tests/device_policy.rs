//! Administrator device policy: restrict-only, fail closed, `locked` refusal, `policy.status`.
//! Files are owned by the test user, so the trust rules name that user as the administrator
//! (production trusts uid 0 only).

mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::{
    device_policy::{self, PolicySources, Source, TrustRules, lockable_keys},
    proto::ErrorBody,
    runtime::Runtime,
};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sydp-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    // The directory is canonical (no symbolic link in it) and not writable by others.
    let d = d.canonicalize().unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
    d
}

fn me() -> u32 {
    use std::os::unix::fs::MetadataExt;
    // A directory this test user just made is owned by this user.
    // One directory per call: tests run in parallel threads of one process, and a shared name
    // would be removed by one test while another reads it.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::fs::metadata(dir(&format!("uid{n}"))).unwrap().uid()
}

fn write(d: &Path, file: &str, text: &str, mode: u32) -> PathBuf {
    let p = d.join(file);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p
}

fn sources(paths: &[(&str, &Path)], admin: u32) -> PolicySources {
    PolicySources {
        sources: paths
            .iter()
            .map(|(l, p)| Source {
                label: (*l).into(),
                path: p.to_path_buf(),
            })
            .collect(),
        trust: TrustRules {
            admin_uids: vec![admin],
        },
    }
}

fn runtime(d: &Path, s: PolicySources) -> Arc<Runtime> {
    Runtime::with_state_and_policy(Some(d.join("layout.json")), s)
}

fn status(r: &Arc<Runtime>) -> Value {
    r.call("policy.status", json!({})).unwrap()
}

fn locked_keys(r: &Arc<Runtime>) -> Vec<String> {
    status(r)["locked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["key"].as_str().unwrap().to_owned())
        .collect()
}

const GOOD: &str = r#"{"version":1,"organisation":"Example Ltd","lock":{"packs.browser":"off"}}"#;

fn assert_locked(e: &ErrorBody, key: &str) {
    assert_eq!(e.code, "locked", "{}", e.message);
    let d = device_policy::refusal_detail(e).expect("detail");
    assert_eq!(d["key"], key);
    assert!(
        d["policy"].as_str().unwrap().ends_with("policy.json"),
        "{d}"
    );
    assert!(d["reason"].is_string());
}

#[test]
fn a_valid_policy_locks_the_pack_on_every_path_and_the_person_cannot_switch_it() {
    let d = dir("valid");
    let p = write(&d, "policy.json", GOOD, 0o644);
    let r = runtime(&d, sources(&[("system", &p)], me()));
    // Every action of the pack refuses with `locked` (CLI, MCP and agents all go through call).
    for (m, args) in [
        ("browser.list", json!({})),
        ("browser.open", json!({"bogus": 1})),
    ] {
        let e = r.call(m, args).unwrap_err();
        assert_locked(&e, "packs.browser");
        assert_eq!(
            device_policy::refusal_detail(&e).unwrap()["organisation"],
            "Example Ltd"
        );
    }
    // The person cannot switch it, set or reset.
    for v in ["on", "off"] {
        let e = r
            .call("settings.set", json!({"key": "packs.browser", "value": v}))
            .unwrap_err();
        assert_locked(&e, "packs.browser");
    }
    let e = r
        .call("settings.reset", json!({"key": "packs.browser"}))
        .unwrap_err();
    assert_locked(&e, "packs.browser");
    // It reads as off, from the policy; the other packs and core are untouched.
    let row = r
        .call("settings.get", json!({"key": "packs.browser"}))
        .unwrap();
    assert_eq!(
        (row["value"].as_str(), row["source"].as_str()),
        (Some("off"), Some("policy"))
    );
    r.call("job.list", json!({})).unwrap();
    r.call(
        "settings.set",
        json!({"key": "packs.remote", "value": "off"}),
    )
    .unwrap();
    let list = r.call("packs.list", json!({})).unwrap();
    let b = list["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "browser")
        .unwrap();
    assert_eq!(
        (b["state"].as_str(), b["locked"].as_bool()),
        (Some("off"), Some(true))
    );
    // actions.search says why.
    let s = r
        .call(
            "actions.search",
            json!({"query": "browser open", "limit": 50}),
        )
        .unwrap();
    assert!(s.to_string().contains("\"locked\""), "{s}");
}

#[test]
fn a_locked_pack_is_hidden_from_mcp_and_a_direct_call_answers_locked() {
    let d = dir("mcp");
    let p = write(&d, "policy.json", GOOD, 0o644);
    let r = runtime(&d, sources(&[("system", &p)], me()));
    let reply = seyal_core::mcp::handle(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        &mut |m, p| r.call(m, p).map_err(|e| e.to_string()),
    )
    .unwrap();
    let names: Vec<&str> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        !names.iter().any(|n| n.starts_with("seyal_browser_")),
        "{names:?}"
    );
    assert!(!names.is_empty());
    assert_eq!(
        r.call("browser.open", json!({})).unwrap_err().code,
        "locked"
    );
}

#[test]
fn the_person_keeps_their_own_value_and_it_returns_when_the_policy_goes() {
    let d = dir("restore");
    let p = write(&d, "policy.json", GOOD, 0o644);
    let none = || runtime(&d, PolicySources::none());
    // The person turned the Browser pack off themselves earlier.
    none()
        .call(
            "settings.set",
            json!({"key": "packs.browser", "value": "off"}),
        )
        .unwrap();
    let r = runtime(&d, sources(&[("system", &p)], me()));
    assert_eq!(
        r.call("browser.list", json!({})).unwrap_err().code,
        "locked"
    );
    std::fs::remove_file(&p).unwrap();
    let r = runtime(&d, sources(&[("system", &p)], me()));
    // Their own choice stands, unchanged by the policy.
    assert_eq!(
        r.call("browser.list", json!({})).unwrap_err().code,
        "disabled"
    );
    assert_eq!(status(&r)["sources"][0]["status"], "absent");
}

#[test]
fn consent_keys_lock_to_their_safe_value_and_reset_all_skips_them() {
    let d = dir("consent");
    let p = write(
        &d,
        "policy.json",
        r#"{"version":1,"lock":{"mcp.grant":false,"update.auto_check":false}}"#,
        0o644,
    );
    let r = runtime(&d, sources(&[("system", &p)], me()));
    assert_eq!(
        r.call("settings.get", json!({"key": "mcp.grant"})).unwrap()["value"],
        false
    );
    let e = r
        .call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap_err();
    assert_locked(&e, "mcp.grant");
    let e = r
        .call(
            "settings.set",
            json!({"key": "update.auto_check", "value": true}),
        )
        .unwrap_err();
    assert_locked(&e, "update.auto_check");
    // `settings.reset all` leaves locked keys alone.
    r.call("settings.reset", json!({"all": true, "confirm": true}))
        .unwrap();
    assert_eq!(
        r.call("settings.get", json!({"key": "mcp.grant"})).unwrap()["source"],
        "policy"
    );
    // Other consent keys are unaffected.
    r.call(
        "settings.set",
        json!({"key": "timeline.snapshots", "value": true}),
    )
    .unwrap();
}

#[test]
fn the_strictest_of_several_sources_wins() {
    let d = dir("strict");
    let a = write(&d, "a.json", GOOD, 0o644);
    let b = write(
        &d,
        "b.json",
        r#"{"version":1,"lock":{"packs.browser":"off","packs.remote":"off"}}"#,
        0o644,
    );
    let r = runtime(&d, sources(&[("one", &a), ("two", &b)], me()));
    let mut k = locked_keys(&r);
    k.sort();
    assert_eq!(k, ["packs.browser", "packs.remote"]);
    let s = status(&r);
    let by = &s["locked"][0]["by"];
    assert_eq!(by, &json!(["one", "two"]), "{s}");
    assert_eq!(r.call("host.list", json!({})).unwrap_err().code, "locked");
}

#[test]
fn a_policy_that_is_not_trusted_locks_everything_it_could_restrict() {
    let all = {
        let mut v = lockable_keys();
        v.sort();
        v
    };
    type Make = Box<dyn Fn(&Path) -> PathBuf>;
    let cases: Vec<(&str, Make, u32)> = vec![
        (
            "writable",
            Box::new(|d| write(d, "policy.json", GOOD, 0o666)),
            me(),
        ),
        (
            "group",
            Box::new(|d| write(d, "policy.json", GOOD, 0o664)),
            me(),
        ),
        (
            "owner",
            Box::new(|d| write(d, "policy.json", GOOD, 0o644)),
            me() + 1,
        ),
        (
            "malformed",
            Box::new(|d| write(d, "policy.json", "{not json", 0o644)),
            me(),
        ),
        (
            "nover",
            Box::new(|d| write(d, "policy.json", r#"{"lock":{}}"#, 0o644)),
            me(),
        ),
        (
            "wrongtype",
            Box::new(|d| {
                write(
                    d,
                    "policy.json",
                    r#"{"version":1,"lock":{"packs.browser":true}}"#,
                    0o644,
                )
            }),
            me(),
        ),
        (
            "grants",
            Box::new(|d| {
                write(
                    d,
                    "policy.json",
                    r#"{"version":1,"lock":{"packs.browser":"on"}}"#,
                    0o644,
                )
            }),
            me(),
        ),
        (
            "orgtype",
            Box::new(|d| write(d, "policy.json", r#"{"version":1,"organisation":3}"#, 0o644)),
            me(),
        ),
        (
            "huge",
            Box::new(|d| {
                write(
                    d,
                    "policy.json",
                    &format!("{{\"version\":1,\"x\":\"{}\"}}", "a".repeat(70_000)),
                    0o644,
                )
            }),
            me(),
        ),
        (
            "symlink",
            Box::new(|d| {
                let real = write(d, "real.json", GOOD, 0o644);
                let link = d.join("policy.json");
                std::os::unix::fs::symlink(real, &link).unwrap();
                link
            }),
            me(),
        ),
        (
            "dirwritable",
            Box::new(|d| {
                let p = write(d, "policy.json", GOOD, 0o644);
                std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o777)).unwrap();
                p
            }),
            me(),
        ),
    ];
    for (name, make, admin) in cases {
        let d = dir(&format!("bad-{name}"));
        let p = make(&d);
        let r = runtime(&d, sources(&[("system", &p)], admin));
        let mut k = locked_keys(&r);
        k.sort();
        assert_eq!(k, all, "{name}");
        let s = status(&r);
        assert_eq!(s["sources"][0]["status"], "untrusted", "{name}: {s}");
        assert!(s["sources"][0]["reason"].is_string(), "{name}");
        assert_eq!(s["untrusted"], true, "{name}");
        // Every pack refuses, the consent keys cannot be set.
        for call in ["browser.list", "host.list", "plugin.list", "job.list"] {
            assert_eq!(
                r.call(call, json!({})).unwrap_err().code,
                "locked",
                "{name} {call}"
            );
        }
        let e = r
            .call("settings.set", json!({"key": "mcp.grant", "value": true}))
            .unwrap_err();
        assert_locked(&e, "mcp.grant");
        // Core still works.
        r.call("session.list", json!({})).unwrap();
        // Leave the directory removable.
        let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn an_unknown_key_is_ignored_with_a_warning_and_the_known_ones_still_apply() {
    let d = dir("unknown");
    let p = write(
        &d,
        "policy.json",
        r#"{"version":1,"future":1,"lock":{"packs.browser":"off","net.listen":"off"}}"#,
        0o644,
    );
    let r = runtime(&d, sources(&[("system", &p)], me()));
    assert_eq!(locked_keys(&r), ["packs.browser"]);
    let w = status(&r)["sources"][0]["warnings"].to_string();
    assert!(w.contains("future") && w.contains("net.listen"), "{w}");
}

#[test]
fn policy_status_reports_the_active_policy_its_source_and_what_is_locked() {
    let d = dir("status");
    let p = write(&d, "policy.json", GOOD, 0o644);
    let r = runtime(&d, sources(&[("system", &p)], me()));
    let s = status(&r);
    assert_eq!(s["active"], true);
    assert_eq!(s["untrusted"], false);
    assert_eq!(s["organisation"], "Example Ltd");
    assert_eq!(s["sources"][0]["status"], "valid");
    assert_eq!(s["sources"][0]["path"], p.display().to_string());
    assert_eq!(s["sources"][0]["locks"], json!(["packs.browser"]));
    assert_eq!(s["locked"][0]["key"], "packs.browser");
    assert_eq!(s["locked"][0]["value"], "off");
    assert!(s["lockable"].as_array().unwrap().len() >= 8);
    // Any caller that may read can ask; the action is read-only.
    let spec = seyal_core::runtime::ACTIONS
        .iter()
        .find(|a| a.name == "policy.status")
        .unwrap();
    assert_eq!(spec.scope, "read");
}

#[test]
fn without_a_policy_file_nothing_changes() {
    let d = dir("none");
    let absent = d.join("policy.json");
    let r = runtime(&d, sources(&[("system", &absent)], me()));
    let s = status(&r);
    assert_eq!(s["active"], false);
    assert_eq!(s["sources"][0]["status"], "absent");
    assert_eq!(s["locked"], json!([]));
    r.call(
        "settings.set",
        json!({"key": "packs.browser", "value": "off"}),
    )
    .unwrap();
    assert_eq!(
        r.call("browser.list", json!({})).unwrap_err().code,
        "disabled"
    );
    let row = r
        .call("settings.get", json!({"key": "packs.browser"}))
        .unwrap();
    assert_eq!(row["source"], "shared");
    let list = r.call("packs.list", json!({})).unwrap();
    assert!(
        list["packs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["locked"] == false && p.get("locked_by").is_none())
    );
    // The ordinary constructor reads the system location, absent on a test machine.
    let plain = Runtime::with_state(Some(d.join("layout2.json")));
    assert_eq!(
        plain.call("policy.status", json!({})).unwrap()["active"],
        false
    );
}

#[test]
fn a_locked_pack_refuses_with_locked_for_every_converted_pack_and_stops_its_background_work() {
    let d = dir("allpacks");
    let policy = r#"{"version":1,"lock":{"packs.plugins":"off","packs.automation":"off","packs.remote":"off","packs.browser":"off","packs.review":"off"}}"#;
    let p = write(&d, "policy.json", policy, 0o644);
    let r = runtime(&d, sources(&[("system", &p)], me()));
    for (m, key) in [
        ("plugin.list", "packs.plugins"),
        ("secret.job", "packs.automation"),
        ("host.list", "packs.remote"),
        ("browser.list", "packs.browser"),
        ("work.list", "packs.review"),
    ] {
        let e = r.call(m, json!({})).unwrap_err();
        assert_locked(&e, key);
    }
    // Core actions still work.
    assert!(r.call("policy.status", json!({})).is_ok());
}
