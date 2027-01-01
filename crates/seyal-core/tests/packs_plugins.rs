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
    set(&r, "on", false).unwrap();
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
    let end = Instant::now() + Duration::from_secs(30);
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
    let end = Instant::now() + Duration::from_secs(30);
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
    let end = Instant::now() + Duration::from_secs(30);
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
    let ok_hook = script(
        &d,
        "s1.sh",
        &format!("#!/bin/sh\necho s1 >> {}\n", out.display()),
    );
    let bad = script(&d, "s0.sh", "#!/bin/sh\nexit 3\n");
    let m = json!({"name": "st", "version": "1",
        "startup": [{"argv": [bad]}, {"argv": [ok_hook]}]});
    // Staged and unapproved: activation is refused and nothing ran.
    let staged = ok(&r, "plugin.stage", json!({"manifest": m}));
    assert_eq!(
        r.call("plugin.activate", json!({"name": "st"}))
            .unwrap_err()
            .code,
        "not_approved"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!out.exists(), "a startup hook ran without approval");
    ok(
        &r,
        "request.answer",
        json!({"id": staged["request"], "approve": true}),
    );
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
    assert!(
        logs["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["status"] == 3)
    );
}

#[test]
fn startup_hooks_do_not_run_with_the_pack_off_and_a_fresh_runtime_starts_none() {
    let (r, d) = runtime("startup-off");
    let out = d.join("started-off");
    let hook = script(
        &d,
        "s.sh",
        &format!("#!/bin/sh\necho x >> {}\n", out.display()),
    );
    let m = json!({"name": "so", "version": "1", "startup": [{"argv": [hook]}]});
    let staged = ok(&r, "plugin.stage", json!({"manifest": m}));
    ok(
        &r,
        "request.answer",
        json!({"id": staged["request"], "approve": true}),
    );
    set(&r, "off", false).unwrap();
    assert_eq!(
        r.call("plugin.activate", json!({"name": "so"}))
            .unwrap_err()
            .code,
        "disabled"
    );
    std::thread::sleep(Duration::from_millis(400));
    assert!(!out.exists(), "a startup hook ran while the pack was off");
    // A runtime that starts with nothing active runs nothing at boot.
    let (r2, _) = runtime("startup-boot");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        ok(&r2, "plugin.list", json!({})).as_array().map(Vec::len),
        Some(0)
    );
    assert!(!out.exists());
}

fn read_only() -> seyal_core::access::Caller {
    seyal_core::access::Caller {
        trust: seyal_core::access::Trust::Managed,
        scopes: vec!["read".into()],
        sessions: None,
        panes: None,
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    }
}

#[test]
fn link_handlers_resolve_as_data_under_the_callers_own_scope() {
    let (r, _d) = runtime("links");
    let m = json!({"name": "lh", "version": "1", "link_handlers": [
        {"pattern": "https://docs.example/*", "action": "plugin.list", "params": {"q": "{url}"}},
        {"pattern": "https://docs.example/*", "action": "pane.new", "params": {"argv": "{url}"}},
        {"pattern": "https://docs.example/*", "action": "no.such_action"},
        {"pattern": "https://other.example/*", "action": "plugin.list"}]});
    let staged = ok(&r, "plugin.stage", json!({"manifest": m}));
    let url = "https://docs.example/a/b";
    // Staged but not approved: nothing resolves.
    assert_eq!(
        ok(&r, "plugin.resolve_link", json!({"url": url}))["matches"],
        json!([])
    );
    ok(
        &r,
        "request.answer",
        json!({"id": staged["request"], "approve": true}),
    );
    ok(&r, "plugin.activate", json!({"name": "lh"}));

    // The embedding application holds every scope: both known actions resolve; the unknown one is refused.
    let full = ok(&r, "plugin.resolve_link", json!({"url": url}));
    let acts: Vec<&str> = full["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["action"].as_str().unwrap())
        .collect();
    assert_eq!(acts, ["plugin.list", "pane.new"]);
    assert_eq!(full["matches"][0]["params"], json!({"q": url}));
    assert_eq!(full["refused"][0]["code"], "unknown_method");

    // A read-only caller is not widened: the control action is refused, the read action resolves.
    let r2 = r.clone();
    let narrow = seyal_core::access::with_caller(Some(read_only()), move || {
        r2.call("plugin.resolve_link", json!({"url": url})).unwrap()
    });
    let acts: Vec<&str> = narrow["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["action"].as_str().unwrap())
        .collect();
    assert_eq!(acts, ["plugin.list"]);
    let refused: Vec<&str> = narrow["refused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["action"].as_str().unwrap())
        .collect();
    assert_eq!(refused, ["pane.new", "no.such_action"]);
    assert_eq!(narrow["refused"][0]["code"], "denied");

    // Nothing else matches, a bad url is refused, and the pack off refuses the lookup.
    assert_eq!(
        ok(&r, "plugin.resolve_link", json!({"url": "ftp://x"}))["matches"],
        json!([])
    );
    assert_eq!(
        r.call("plugin.resolve_link", json!({"url": "a\nb"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    set(&r, "off", false).unwrap();
    assert_eq!(
        r.call("plugin.resolve_link", json!({"url": url}))
            .unwrap_err()
            .code,
        "disabled"
    );
}

fn env_lines(f: &Path, n: usize) -> Vec<String> {
    wait_lines(f, n);
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

const CONTEXT: [&str; 5] = [
    "SEYAL_CONTEXT_WORKSPACE",
    "SEYAL_CONTEXT_TAB",
    "SEYAL_CONTEXT_PANE",
    "SEYAL_CONTEXT_AGENT",
    "SEYAL_CONTEXT_SELECTION",
];

#[test]
fn hooks_actions_and_pane_programs_receive_the_same_bounded_redacted_context() {
    let (r, d) = runtime("context");
    // A secret in the daemon's own environment must not reach a plugin either.
    let dump = |name: &str, out: &Path, tail: &str| {
        script(
            &d,
            name,
            &format!(
                "#!/bin/sh\nenv | grep -E '^SEYAL_(CONTEXT|TOKEN|SOCKET)' | sort > {o}.tmp\nmv {o}.tmp {o}\n{tail}",
                o = out.display()
            ),
        )
    };
    let (hook_out, act_out, pane_out, tab_out) = (
        d.join("hook.env"),
        d.join("act.env"),
        d.join("pane.env"),
        d.join("tab.env"),
    );
    let hook = dump("h.sh", &hook_out, "");
    let act = dump("a.sh", &act_out, "echo '{}'\n");
    let pane = dump("p.sh", &pane_out, "sleep 20\n");
    let tabp = dump("t.sh", &tab_out, "sleep 20\n");
    activate(
        &r,
        json!({"name": "cx", "version": "1",
        "hooks": [{"event": "probe.*", "argv": [hook]}],
        "actions": [{"name": "go", "description": "d", "argv": [act], "scope": "read"}],
        "panes": [{"name": "split", "description": "d", "argv": [pane]},
                  {"name": "tab", "description": "d", "argv": [tabp]}]}),
    );
    let long = "q".repeat(500);
    // Hook: from the event's data. Over-long ids, token-like ids and unknown keys are dropped.
    r.emit(
        "probe.ctx",
        json!({"workspace": "w1", "tab": "t1", "pane": long, "agent": "claude",
        "selection": "token=sekret123 and text", "extra": "x"}),
    );
    let lines = env_lines(&hook_out, 3);
    assert!(
        lines.contains(&"SEYAL_CONTEXT_WORKSPACE=w1".to_string()),
        "{lines:?}"
    );
    assert!(lines.contains(&"SEYAL_CONTEXT_TAB=t1".to_string()));
    assert!(lines.contains(&"SEYAL_CONTEXT_AGENT=claude".to_string()));
    assert!(
        !lines.iter().any(|l| l.starts_with("SEYAL_CONTEXT_PANE")),
        "too long is omitted"
    );
    let sel = lines
        .iter()
        .find(|l| l.starts_with("SEYAL_CONTEXT_SELECTION="))
        .unwrap();
    assert!(!sel.contains("sekret123") && sel.contains("text"), "{sel}");
    assert!(
        lines
            .iter()
            .all(|l| CONTEXT.iter().any(|c| l.starts_with(&format!("{c}=")))),
        "only the documented names: {lines:?}"
    );

    // Action: from the caller's own params; nothing is invented when they carry none.
    ok(
        &r,
        "plugin.cx.go",
        json!({"pane": "p7", "selection": "hello"}),
    );
    let lines = env_lines(&act_out, 2);
    assert_eq!(
        lines,
        ["SEYAL_CONTEXT_PANE=p7", "SEYAL_CONTEXT_SELECTION=hello"]
    );
    std::fs::remove_file(&act_out).unwrap();
    ok(&r, "plugin.cx.go", json!({}));
    assert_eq!(wait_lines(&act_out, 0), 0, "no params, no context");

    // Pane programs: the opener, its tab and workspace.
    let ws = ok(&r, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let tab = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let base = tab["pane"].as_str().unwrap().to_string();
    let want = |lines: &[String]| {
        assert!(
            lines.contains(&format!("SEYAL_CONTEXT_PANE={base}")),
            "{lines:?}"
        );
        assert!(lines.contains(&format!("SEYAL_CONTEXT_WORKSPACE={ws}")));
        assert!(lines.iter().any(|l| l.starts_with("SEYAL_CONTEXT_TAB=")));
        assert!(
            !lines.iter().any(|l| l.starts_with("SEYAL_CONTEXT_AGENT")
                || l.starts_with("SEYAL_CONTEXT_SELECTION")),
            "no agent or selection is invented"
        );
    };
    ok(
        &r,
        "plugin.pane",
        json!({"plugin": "cx", "entry": "split", "pane": base, "placement": "right"}),
    );
    let lines = env_lines(&pane_out, 5);
    want(&lines);
    ok(
        &r,
        "plugin.pane",
        json!({"plugin": "cx", "entry": "tab", "pane": base, "placement": "tab"}),
    );
    want(&env_lines(&tab_out, 4));
}

fn count(r: &Arc<Runtime>, kind: &str) -> usize {
    r.events_after(0, Duration::ZERO)
        .iter()
        .filter(|e| e.kind == kind)
        .count()
}

fn counts(r: &Arc<Runtime>) -> [usize; 6] {
    [
        "plugin.installed",
        "plugin.activated",
        "plugin.deactivated",
        "plugin.removed",
        "plugin.updated",
        "plugin.approval_needed",
    ]
    .map(|k| count(r, k))
}

#[test]
fn every_lifecycle_event_fires_exactly_once_with_its_fields() {
    let (r, d) = runtime("lifecycle");
    let act = script(&d, "a.sh", "#!/bin/sh\necho '{}'\n");
    let src = d.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let write = |extra: &str| {
        std::fs::write(
            src.join("plugin.json"),
            json!({"name": "lc", "version": "1", "actions": [{"name": "x", "description": extra, "argv": [act], "scope": "read"}]}).to_string(),
        )
        .unwrap()
    };
    let approve = |req: &Value| ok(&r, "request.answer", json!({"id": req, "approve": true}));
    // [installed, activated, deactivated, removed, updated, approval_needed]
    assert_eq!(counts(&r), [0; 6]);

    write("one");
    let first = ok(&r, "plugin.install", json!({"dir": src}));
    assert_eq!(
        counts(&r),
        [1, 0, 0, 0, 0, 1],
        "install announces itself and the approval it needs"
    );
    let ev = r.events_after(0, Duration::ZERO);
    let installed = ev.iter().find(|e| e.kind == "plugin.installed").unwrap();
    assert_eq!(
        (
            installed.data["name"].as_str(),
            installed.data["version"].as_str(),
            installed.data["copied"].as_bool()
        ),
        (Some("lc"), Some("1"), Some(true))
    );
    let need = ev
        .iter()
        .find(|e| e.kind == "plugin.approval_needed")
        .unwrap();
    assert_eq!(need.data["request"], first["request"]);

    approve(&first["request"]);
    ok(&r, "plugin.activate", json!({"name": "lc"}));
    ok(&r, "plugin.activate", json!({"name": "lc"}));
    assert_eq!(
        counts(&r),
        [1, 1, 0, 0, 0, 1],
        "asking again while active is not a new activation"
    );

    ok(&r, "plugin.disable", json!({"name": "lc"}));
    ok(&r, "plugin.disable", json!({"name": "lc"}));
    assert_eq!(counts(&r), [1, 1, 1, 0, 0, 1]);
    assert_eq!(count(&r, "plugin.disabled"), 1);
    ok(&r, "plugin.activate", json!({"name": "lc"}));
    assert_eq!(counts(&r), [1, 2, 1, 0, 0, 1]);

    // A changed revision of an active plugin: updated, deactivated, approval needed again, not installed again.
    write("two");
    let second = ok(&r, "plugin.install", json!({"dir": src}));
    assert_eq!(counts(&r), [1, 2, 2, 0, 1, 2]);
    let upd = r
        .events_after(0, Duration::ZERO)
        .into_iter()
        .find(|e| e.kind == "plugin.updated")
        .unwrap();
    assert_eq!(upd.data["from"], first["content_digest"]);
    assert_eq!(upd.data["to"], second["content_digest"]);
    approve(&second["request"]);
    ok(&r, "plugin.activate", json!({"name": "lc"}));
    assert_eq!(counts(&r), [1, 3, 2, 0, 1, 2]);

    // Unlinking an active plugin: deactivated, then removed, once each.
    ok(&r, "plugin.unlink", json!({"name": "lc"}));
    assert_eq!(counts(&r), [1, 3, 3, 1, 1, 2]);
    assert_eq!(count(&r, "plugin.unlinked"), 1);
    assert!(r.call("plugin.unlink", json!({"name": "lc"})).is_err());
    assert_eq!(
        counts(&r),
        [1, 3, 3, 1, 1, 2],
        "a refused unlink announces nothing"
    );

    // A staged plugin removed before it was ever active: removed only.
    let m = json!({"name": "rm", "version": "1", "actions": [{"name": "x", "description": "d", "argv": [act], "scope": "read"}]});
    ok(&r, "plugin.stage", json!({"manifest": m}));
    assert_eq!(counts(&r), [1, 3, 3, 1, 1, 3]);
    ok(&r, "plugin.remove", json!({"name": "rm"}));
    assert_eq!(counts(&r), [1, 3, 3, 2, 1, 3]);
    // An active one removed: deactivated and removed.
    activate(&r, m);
    assert_eq!(counts(&r), [1, 4, 3, 2, 1, 4]);
    ok(&r, "plugin.remove", json!({"name": "rm"}));
    assert_eq!(counts(&r), [1, 4, 4, 3, 1, 4]);
    assert!(r.call("plugin.remove", json!({"name": "rm"})).is_err());
    assert_eq!(counts(&r), [1, 4, 4, 3, 1, 4]);
}

fn focus_state(r: &Arc<Runtime>) -> (Value, Value) {
    let m = ok(r, "layout.get", json!({}))["model"].clone();
    let w = &m["workspaces"][0];
    let tab = w["tabs"][w["active_tab"].as_u64().unwrap() as usize].clone();
    (tab["id"].clone(), tab["focus"].clone())
}

#[test]
fn a_plugin_pane_never_takes_focus_from_the_person_and_its_input_stays_its_own() {
    let (r, d) = runtime("focus");
    let (opener_file, plugin_file) = (d.join("opener.txt"), d.join("plugin.txt"));
    let prog = script(
        &d,
        "tui.sh",
        &format!("#!/bin/sh\ncat > {}\n", plugin_file.display()),
    );
    activate(
        &r,
        json!({"name": "fo", "version": "1", "panes": [{"name": "main", "description": "d", "argv": [prog]}]}),
    );
    let ws = ok(&r, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let first = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", format!("cat > {}", opener_file.display())]}),
    );
    let (base, base_sid) = (
        first["pane"].as_str().unwrap().to_string(),
        first["session"].as_str().unwrap().to_string(),
    );
    // The person is in `base`, with input pending.
    ok(&r, "pane.focus", json!({"pane": base}));
    ok(
        &r,
        "session.send_text",
        json!({"session": base_sid, "text": "pending "}),
    );
    let before = focus_state(&r);
    assert_eq!(before.1, json!(base));

    // Beside the opener: focus stays.
    let opened = ok(
        &r,
        "plugin.pane",
        json!({"plugin": "fo", "entry": "main", "pane": base, "placement": "right"}),
    );
    let (plugin_pane, plugin_sid) = (
        opened["opened"]["pane"].as_str().unwrap().to_string(),
        opened["opened"]["session"].as_str().unwrap().to_string(),
    );
    assert_ne!(plugin_pane, base);
    assert_eq!(
        focus_state(&r),
        before,
        "a plugin pane beside the opener took focus"
    );
    // As a new tab: the person's tab stays active.
    let tab = ok(
        &r,
        "plugin.pane",
        json!({"plugin": "fo", "entry": "main", "pane": base, "placement": "tab"}),
    );
    assert!(tab["opened"]["tab"].is_string());
    assert_eq!(
        focus_state(&r),
        before,
        "a plugin tab switched the person's tab"
    );

    // The person keeps typing into the opener; typing into the plugin pane goes only to it.
    ok(
        &r,
        "session.send_text",
        json!({"session": base_sid, "text": "mine\n"}),
    );
    ok(
        &r,
        "session.send_text",
        json!({"session": plugin_sid, "text": "theirs\n"}),
    );
    let end = Instant::now() + Duration::from_secs(30);
    let read = |f: &Path| std::fs::read_to_string(f).unwrap_or_default();
    while (!read(&opener_file).contains("mine") || !read(&plugin_file).contains("theirs"))
        && Instant::now() < end
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    let (o, p) = (read(&opener_file), read(&plugin_file));
    assert!(
        o.contains("pending") && o.contains("mine") && !o.contains("theirs"),
        "opener got {o:?}"
    );
    assert!(
        p.contains("theirs") && !p.contains("mine") && !p.contains("pending"),
        "plugin got {p:?}"
    );

    // A person who focuses the plugin pane keeps it there (nothing pulls it back).
    ok(&r, "pane.focus", json!({"pane": plugin_pane}));
    assert_eq!(focus_state(&r).1, json!(plugin_pane));
}

#[test]
fn a_refused_plugin_pane_reports_its_grid_without_opening_a_process() {
    use seyal_core::access::{self, Caller};

    let (r, d) = runtime("placement-refusal");
    let marker = d.join("ran");
    let prog = script(
        &d,
        "pane.sh",
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    activate(
        &r,
        json!({"name":"sizing","version":"1","panes":[
            {"name":"main","description":"d","argv":[prog]}
        ]}),
    );
    let first = ok(
        &r,
        "pane.new",
        json!({"argv":["/bin/sh","-c","exec sleep 60"]}),
    );
    ok(
        &r,
        "session.resize",
        json!({"session":first["session"],"cols":80,"rows":24}),
    );
    let before = ok(&r, "layout.get", json!({}));
    let caller = Caller {
        scopes: vec!["control".into()],
        ..Caller::full()
    };
    let result = access::with_caller(Some(caller), || {
        ok(
            &r,
            "plugin.pane",
            json!({"plugin":"sizing","entry":"main","pane":first["pane"],"placement":"right"}),
        )
    });
    assert!(result["opened"].is_null());
    assert_eq!(result["placement"]["reason"], "minimum_size");
    assert!(!marker.exists());
    assert_eq!(ok(&r, "layout.get", json!({})), before);
}
