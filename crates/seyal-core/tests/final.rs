//! Evidence for the core-final requirements: REMOTE-010, SCRIPT-020, SCRIPT-021, WORK-011,
//! WORK-032, SEC-019 and the action-classification/skill checks.
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::{ACTIONS, Runtime};
use sha2::{Digest, Sha256};

static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "sfin{}-{name}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rt() -> (Arc<Runtime>, PathBuf) {
    let d = tmp("rt");
    (Runtime::with_state(Some(d.join("state.json"))), d)
}

fn code(r: Result<Value, seyal_core::proto::ErrorBody>) -> String {
    common::code(r.expect_err("expected an error"))
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn wait_for(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

// ---- REMOTE-010: per-user daemons only ----

#[test]
fn per_user_mode_is_documented_and_cross_user_peers_are_refused() {
    use seyal_core::server::{check_dir, peer_allowed};
    assert!(peer_allowed(Some(501), 501));
    assert!(!peer_allowed(Some(0), 501), "another user is refused");
    assert!(!peer_allowed(None, 501), "an unidentified peer is refused");
    // A socket directory owned by someone else (the root directory) is refused.
    // SAFETY: getuid has no preconditions.
    if unsafe { libc_getuid() } != 0 {
        assert!(check_dir(std::path::Path::new("/seyal-test.sock")).is_err());
    }
    let (rt, _d) = rt();
    let m = rt.call("server.modes", json!({})).unwrap();
    assert_eq!(m["active"], "per-user");
    assert_eq!(m["modes"]["per_user"]["supported"], true);
    assert_eq!(m["modes"]["shared_account"]["supported"], false);
    assert_eq!(m["modes"]["multi_user_daemon"]["supported"], false);
    let i = rt.call("core.info", json!({})).unwrap();
    assert_eq!(i["server_mode"]["mode"], "per-user");
}

unsafe extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

// ---- SEC-019: platform report ----

#[test]
fn core_info_reports_platform_capabilities() {
    let (rt, _d) = rt();
    let p = rt.call("core.info", json!({})).unwrap()["platform"].clone();
    assert_eq!(p["os"], std::env::consts::OS);
    assert!(["verified", "core-verified", "unverified"].contains(&p["tier"].as_str().unwrap()));
    for k in [
        "pty",
        "local_socket",
        "peer_credentials",
        "sandbox",
        "remote_transport",
    ] {
        assert!(p["capabilities"][k]["enabled"].is_boolean(), "{k}");
    }
    assert_eq!(p["capabilities"]["remote_transport"]["enabled"], false);
}

// ---- classification and skill ----

#[test]
fn every_action_declares_targets_or_is_marked_untargeted() {
    use seyal_core::{access, untargeted::UNTARGETED};
    let names: Vec<&str> = ACTIONS.iter().map(|a| a.name).collect();
    let missing: Vec<&&str> = names.iter().filter(|n| !access::is_classified(n)).collect();
    assert!(missing.is_empty(), "unclassified actions: {missing:?}");
    for u in UNTARGETED {
        assert!(names.contains(u), "stale untargeted entry {u}");
        assert!(
            !access::has_target_schema(u),
            "{u} has a schema and is also listed untargeted"
        );
    }
    let mut sorted = UNTARGETED.to_vec();
    sorted.dedup();
    assert_eq!(sorted.len(), UNTARGETED.len(), "duplicates");
}

#[test]
fn skill_lists_every_action() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .arg("skill")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    for a in ACTIONS.iter() {
        assert!(
            text.contains(&format!("`{}`", a.name)),
            "seyalctl skill lacks {}",
            a.name
        );
    }
    // the daemon-side guide covers every action through its topics
    let (rt, _d) = rt();
    let topics = rt.call("skill.topics", json!({})).unwrap()["topics"].clone();
    let mut all = String::new();
    for t in topics.as_array().unwrap() {
        let name = t
            .as_str()
            .or_else(|| t["topic"].as_str())
            .or_else(|| t["name"].as_str())
            .unwrap();
        all += rt
            .call("skill.get", json!({"topic": name}))
            .unwrap()
            .to_string()
            .as_str();
    }
    for a in ACTIONS.iter() {
        assert!(
            all.contains(&format!("`{}`", a.name)),
            "skill topics lack {}",
            a.name
        );
    }
}

// ---- WORK-011 / SCRIPT-021: views and blocks ----

#[test]
fn views_derive_from_raw_text_without_touching_it() {
    let (rt, _d) = rt();
    let raw = "n\tv\na\t1\n";
    let r = rt
        .call("view.from_output", json!({"kind":"table","text":raw}))
        .unwrap();
    assert_eq!(r["view"]["rows"][0][1], "1");
    assert_eq!(r["raw"]["sha256"], sha(raw.as_bytes()));
    assert_eq!(r["raw"]["bytes"], raw.len());
    let d = rt
        .call(
            "view.from_output",
            json!({"kind":"diff","text":"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n"}),
        )
        .unwrap();
    assert_eq!(d["view"]["files"][0]["hunks"][0]["lines"][1]["op"], "+");
    assert_eq!(
        code(rt.call(
            "view.validate",
            json!({"view":{"kind":"html","body":"<script>"}})
        )),
        "invalid_view"
    );
    assert_eq!(
        code(rt.call("view.from_output", json!({"kind":"json","text":"{"}))),
        "invalid_view"
    );
    let big = "x".repeat(2 << 20);
    assert_eq!(
        code(rt.call("view.from_output", json!({"kind":"json","text":big}))),
        "too_large"
    );
    let a = rt
        .call(
            "view.validate",
            json!({"view":{"kind":"artifact","id":"a1","sha256":"AB".repeat(32)}}),
        )
        .unwrap();
    assert_eq!(a["view"]["sha256"], "ab".repeat(32));
}

fn activate(rt: &Arc<Runtime>, staged: &Value, name: &str) {
    rt.call(
        "request.answer",
        json!({"id": staged["request"], "approve": true}),
    )
    .unwrap();
    rt.call("plugin.activate", json!({"name": name})).unwrap();
}

#[test]
fn plugin_blocks_are_validated_data_and_need_an_active_plugin() {
    let (rt, _d) = rt();
    let script = r#"printf '{"blocks":[{"kind":"table","columns":["a"],"rows":[["x"]]},{"kind":"script","code":"1"}]}'"#;
    let man = json!({"name":"blk","version":"1","actions":[{"name":"show","description":"d","argv":["/bin/sh","-c",script],"scope":"read"}]});
    let staged = rt.call("plugin.stage", json!({"manifest": man})).unwrap();
    assert_eq!(
        code(rt.call("block.run", json!({"action":"plugin.blk.show"}))),
        "unknown_method",
        "not active"
    );
    activate(&rt, &staged, "blk");
    let r = rt
        .call("block.run", json!({"action":"plugin.blk.show"}))
        .unwrap();
    assert_eq!(r["blocks"].as_array().unwrap().len(), 1);
    assert_eq!(r["blocks"][0]["rows"][0][0], "x");
    assert_eq!(r["rejected"][0]["index"], 1);
    assert_eq!(r["executes_in_client"], false);
    assert_eq!(
        code(rt.call("block.run", json!({"action":"session.close"}))),
        "invalid_params"
    );
}

// ---- SCRIPT-020: local marketplace ----

fn market(d: &std::path::Path, manifest: &Value) -> (String, String) {
    let m = serde_json::to_vec(manifest).unwrap();
    std::fs::write(d.join("a.json"), &m).unwrap();
    let idx = json!({"entries":[{"name":"mp","version":"1","description":"x","file":"a.json","sha256":sha(&m)}]});
    let b = serde_json::to_vec(&idx).unwrap();
    std::fs::write(d.join("index.json"), &b).unwrap();
    (d.join("index.json").to_string_lossy().into_owned(), sha(&b))
}

#[test]
fn marketplace_verifies_hashes_and_install_needs_approval() {
    let (rt, d) = rt();
    let man = json!({"name":"mp","version":"1","hooks":[{"event":"job.finished","argv":["/usr/bin/true"]}]});
    let (path, h) = market(&d, &man);
    assert_eq!(
        code(rt.call(
            "market.index",
            json!({"path":"https://example.com/i.json","sha256":h})
        )),
        "denied"
    );
    assert_eq!(
        code(rt.call("market.index", json!({"path":path,"sha256":"0".repeat(64)}))),
        "hash_mismatch"
    );
    assert_eq!(
        code(rt.call("market.install", json!({"name":"mp"}))),
        "not_configured"
    );
    rt.call("market.index", json!({"path":path,"sha256":h}))
        .unwrap();
    assert_eq!(
        rt.call("market.list", json!({})).unwrap()["entries"][0]["staged"],
        false
    );
    let r = rt.call("market.install", json!({"name":"mp"})).unwrap();
    assert_eq!(r["active"], false);
    // staged only: not active until approved and activated
    assert_eq!(
        code(rt.call("plugin.activate", json!({"name":"mp"}))),
        "not_approved"
    );
    activate(&rt, &r, "mp");
    // a tampered manifest is refused even though the index is intact
    rt.call("plugin.remove", json!({"name":"mp"})).unwrap();
    std::fs::write(
        d.join("a.json"),
        b"{\"name\":\"mp\",\"version\":\"1\",\"hooks\":[{\"event\":\"x\",\"argv\":[\"/bin/rm\"]}]}",
    )
    .unwrap();
    assert_eq!(
        code(rt.call("market.install", json!({"name":"mp"}))),
        "hash_mismatch"
    );
    // a tampered index no longer matches its pin
    std::fs::write(d.join("index.json"), b"{\"entries\":[]}").unwrap();
    assert_eq!(code(rt.call("market.list", json!({}))), "hash_mismatch");
}

#[test]
fn marketplace_selects_an_explicit_string_version() {
    let (rt, d) = rt();
    let entries: Vec<_> = ["2.0.0", "1.0.0"]
        .into_iter()
        .map(|version| {
            let manifest = json!({
                "name": "mp",
                "version": version,
                "hooks": [{"event": "job.finished", "argv": ["/usr/bin/true"]}]
            });
            let bytes = serde_json::to_vec(&manifest).unwrap();
            let file = format!("{version}.json");
            std::fs::write(d.join(&file), &bytes).unwrap();
            json!({"name":"mp","version":version,"file":file,"sha256":sha(&bytes)})
        })
        .collect();
    let bytes = serde_json::to_vec(&json!({"entries": entries})).unwrap();
    let index = d.join("index.json");
    std::fs::write(&index, &bytes).unwrap();
    rt.call("market.index", json!({"path":index,"sha256":sha(&bytes)}))
        .unwrap();

    let staged = rt
        .call("market.install", json!({"name":"mp","version":"1.0.0"}))
        .unwrap();
    assert_eq!(staged["version"], "1.0.0");
    assert_eq!(staged["active"], false);
    rt.call("plugin.remove", json!({"name":"mp"})).unwrap();

    let missing = rt
        .call("market.install", json!({"name":"mp","version":"0.0.1"}))
        .unwrap_err();
    assert_eq!(missing.code, "not_found");
    assert!(missing.message.contains("0.0.1"));
    assert_eq!(
        code(rt.call("market.install", json!({"name":"mp","version":1}))),
        "invalid_params"
    );

    let staged = rt.call("market.install", json!({"name":"mp"})).unwrap();
    assert_eq!(staged["version"], "2.0.0");

    let schema = rt
        .call("api.schema", json!({"action":"market.install"}))
        .unwrap();
    let version = schema["methods"][0]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["name"] == "version")
        .unwrap();
    assert_eq!(version["type"], "string");
    assert_eq!(version["required"], false);
}

#[test]
fn marketplace_refuses_manifest_paths_that_escape_the_index_directory() {
    let (rt, d) = rt();
    let m = br#"{"name":"mp","version":"1","hooks":[{"event":"x","argv":["/usr/bin/true"]}]}"#;
    std::fs::write(d.join("outside.json"), m).unwrap();
    std::fs::create_dir_all(d.join("sub")).unwrap();
    let idx =
        json!({"entries":[{"name":"mp","version":"1","file":"../outside.json","sha256":sha(m)}]});
    let b = serde_json::to_vec(&idx).unwrap();
    std::fs::write(d.join("sub/index.json"), &b).unwrap();
    rt.call(
        "market.index",
        json!({"path":d.join("sub/index.json").to_str().unwrap(),"sha256":sha(&b)}),
    )
    .unwrap();
    assert_eq!(
        code(rt.call("market.install", json!({"name":"mp"}))),
        "invalid_index"
    );
}

// ---- WORK-032: notifications ----

#[test]
fn notifications_are_opt_in_typed_redacted_and_local() {
    let (rt, d) = rt();
    let out = d.join("notice.json");
    let provider =
        json!({"kind":"command","argv":["/bin/sh","-c",format!("cat > {}", out.display())]});
    assert_eq!(
        code(rt.call("notify.config", json!({"enabled":true}))),
        "invalid_params",
        "needs a provider"
    );
    assert_eq!(
        code(rt.call("notify.config", json!({"types":["keystrokes"]}))),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call(
            "notify.config",
            json!({"provider":{"kind":"webhook","argv":["https://x"]}})
        )),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call(
            "notify.config",
            json!({"provider":{"kind":"command","argv":["sh"]}})
        )),
        "invalid_params"
    );
    rt.call("privacy.config", json!({"redact":["hunter2"]}))
        .unwrap();
    rt.call(
        "notify.config",
        json!({"provider":provider,"types":["approval"]}),
    )
    .unwrap();
    // configured but not enabled: nothing is sent
    rt.call(
        "request.create",
        json!({"kind":"approve","title":"first hunter2"}),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!out.exists(), "off by default");
    rt.call("notify.config", json!({"enabled":true})).unwrap();
    // a type that is not allowed-listed is not sent
    rt.call(
        "request.create",
        json!({"kind":"prompt","title":"a prompt"}),
    )
    .unwrap();
    let id = rt
        .call(
            "request.create",
            json!({"kind":"approve","title":"Deploy hunter2 now","detail":"SECRET-DETAIL"}),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        wait_for(5, || out.exists()
            && std::fs::metadata(&out)
                .map(|m| m.len() > 0)
                .unwrap_or(false)),
        "delivered"
    );
    let n: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(n["type"], "approval");
    assert_eq!(n["id"], id.as_str());
    let text = n.to_string();
    assert!(
        !text.contains("hunter2") && !text.contains("SECRET-DETAIL"),
        "{text}"
    );
    assert!(wait_for(5, || rt
        .call("notify.log", json!({}))
        .unwrap()
        .as_array()
        .is_some_and(|l| l.len() == 1 && l[0]["ok"] == true)));
    let t = rt.call("notify.test", json!({})).unwrap();
    assert_eq!(t["ok"], true);
}
