//! Kubernetes contexts (CONN-008, #453): `kube.contexts`, `kube.open_pane` and
//! `kube.pane_context` against fixture kubeconfigs in a private directory. Never the developer's
//! own kubeconfig, and never a cluster: the tests that need kubectl use the installed one only for
//! `kubectl config ...`, which reads local files, and are reported as skipped without it.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const CANARY: &str = "CANARY-7f3a9c";
/// `CANARY-7f3a9c-CA` in base64, as certificate data must be.
const CANARY_B64: &str = "Q0FOQVJZLTdmM2E5Yy1DQQ==";

/// A kubectl stand-in: logs every run (arguments and KUBECONFIG), then prints the file named
/// by the first KUBECONFIG entry plus `.view`, or fails like kubectl on a broken file.
const FAKE_KUBECTL: &str = r#"#!/bin/sh
D="$(dirname "$0")"
echo "$* | KUBECONFIG=$KUBECONFIG" >> "$D/kubectl.log"
first="${KUBECONFIG%%:*}"
case "$first" in
  *broken*) echo "error: error loading config file \"$first\": yaml: line 3: did not find expected key" >&2; exit 1;;
esac
cat "$first.view"
"#;

fn dir(name: &str) -> PathBuf {
    let d = common::unique_dir(&format!("kube-{name}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rt_in(d: &Path) -> Arc<Runtime> {
    std::fs::create_dir_all(d.join("state")).unwrap();
    Runtime::with_state(Some(d.join("state").join("layout.json")))
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn set(r: &Arc<Runtime>, key: &str, value: &str) {
    ok(r, "settings.set", json!({"key": key, "value": value}));
}

fn write_exec(path: &Path, body: &str) {
    common::write_program(path, body);
}

fn real_kubectl() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("kubectl"))
        .find(|p| p.is_file())
}

/// Fixture kubeconfigs: two files whose contexts merge, a token user, an exec-auth user whose
/// plugin would leave a marker if anything ran it, and a broken file. Every secret is a canary.
struct Fixtures {
    a: PathBuf,
    b: PathBuf,
    missing: PathBuf,
    bad: PathBuf,
    marker: PathBuf,
}

fn fixtures(d: &Path) -> Fixtures {
    let marker = d.join("exec-plugin-ran");
    let plugin = d.join("auth-plugin.sh");
    write_exec(
        &plugin,
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    let a = d.join("a.yaml");
    std::fs::write(
        &a,
        format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: dev\nclusters:\n- name: c-dev\n  cluster: {{server: \"https://127.0.0.1:1\", certificate-authority-data: {CANARY_B64}}}\nusers:\n- name: u-dev\n  user: {{token: {CANARY}-TOKEN, password: {CANARY}-PW}}\ncontexts:\n- name: dev\n  context: {{cluster: c-dev, user: u-dev, namespace: team-a}}\n"
        ),
    )
    .unwrap();
    let b = d.join("b.yaml");
    std::fs::write(
        &b,
        format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: prod\nclusters:\n- name: c-prod\n  cluster: {{server: \"https://127.0.0.1:2\"}}\nusers:\n- name: u-exec\n  user:\n    exec:\n      apiVersion: client.authentication.k8s.io/v1\n      command: {}\n      args: [\"{CANARY}-ARG\"]\n      env: [{{name: SECRET, value: {CANARY}-ENV}}]\ncontexts:\n- name: prod\n  context: {{cluster: c-prod, user: u-exec}}\n- name: dev\n  context: {{cluster: c-prod, user: u-exec, namespace: shadowed}}\n",
            plugin.display()
        ),
    )
    .unwrap();
    let bad = d.join("bad.yaml");
    std::fs::write(
        &bad,
        format!("apiVersion: v1\nkind: Config\ncontexts: [ {{name: x {CANARY}-BAD\n"),
    )
    .unwrap();
    Fixtures {
        a,
        b,
        missing: d.join("missing.yaml"),
        bad,
        marker,
    }
}

fn joined(paths: &[&Path]) -> String {
    paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

/// Every file under `root`, as text where it is text.
fn all_text(root: &Path) -> String {
    let mut out = String::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
                stack.push(e.path());
            }
        } else if let Ok(bytes) = std::fs::read(&p) {
            out.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    out
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs `cmd` in the pane's shell and returns what it printed between two markers. The markers
/// are typed with an empty quote inside, so only the shell's output ever spells them: the echoed
/// command line cannot be mistaken for it, wherever the prompt's width makes that line wrap.
fn run_in(r: &Arc<Runtime>, session: &str, cmd: &str, tag: &str) -> String {
    ok(
        r,
        "session.type_text",
        json!({"session": session, "text": format!("echo {tag}''-BEGIN; {cmd}; echo {tag}''-END\n")}),
    );
    let end = Instant::now() + Duration::from_secs(20);
    let text = loop {
        let read = ok(r, "session.read", json!({"session": session}));
        let text = read["text"].as_str().unwrap_or_default();
        if text.contains(&format!("{tag}-END")) {
            break text.to_owned();
        }
        // The screen says why: the text was not typed, or the command has not ended.
        assert!(
            Instant::now() < end,
            "timed out waiting for {tag} output; the pane shows:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let start = text.rfind(&format!("{tag}-BEGIN\n")).unwrap() + tag.len() + 7;
    let end = text.rfind(&format!("{tag}-END")).unwrap();
    text[start..end].trim().to_owned()
}

#[test]
fn contexts_come_from_kubectl_names_only_and_nothing_runs_until_asked() {
    let d = dir("fake");
    let fake = d.join("kubectl");
    write_exec(&fake, FAKE_KUBECTL);
    let r = rt_in(&d);
    set(&r, "kube.kubectl_path", fake.to_str().unwrap());
    let cfg = d.join("merged.yaml");
    let missing = d.join("missing.yaml");
    std::fs::write(&cfg, "not read by the fake").unwrap();
    std::fs::write(
        d.join("merged.yaml.view"),
        format!(
            r#"{{"kind":"Config","clusters":[{{"name":"c","cluster":{{"server":"https://x","certificate-authority-data":"{CANARY}"}}}}],
            "users":[{{"name":"u","user":{{"token":"{CANARY}","exec":{{"command":"x","args":["{CANARY}"],"env":[{{"name":"S","value":"{CANARY}"}}]}}}}}}],
            "contexts":[{{"name":"dev","context":{{"cluster":"c","user":"u","namespace":"a"}}}},{{"name":"bare","context":{{}}}}],
            "current-context":"dev"}}"#
        ),
    )
    .unwrap();
    set(&r, "kube.kubeconfig", &joined(&[&cfg, &missing]));
    // Ordinary use, including a pane, runs no kubectl.
    ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    ok(&r, "settings.list", json!({}));
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !d.join("kubectl.log").exists(),
        "no kubectl run without a kube action"
    );

    let out = ok(&r, "kube.contexts", json!({}));
    assert_eq!(out["current_context"], "dev");
    assert_eq!(
        out["contexts"],
        json!([
            {"name": "dev", "cluster": "c", "user": "u", "namespace": "a", "current": true},
            {"name": "bare", "cluster": null, "user": null, "namespace": null, "current": false},
        ])
    );
    assert_eq!(out["kubeconfig_source"], "setting");
    assert_eq!(out["missing"], json!([missing]));
    assert!(!out.to_string().contains(CANARY), "{out}");
    let log = std::fs::read_to_string(d.join("kubectl.log")).unwrap();
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        [format!(
            "config view -o json | KUBECONFIG={}",
            joined(&[&cfg, &missing])
        )],
        "exactly one local read: no cluster command"
    );

    // kubectl's own complaint is passed on, typed; a missing kubectl says how to fix it.
    set(
        &r,
        "kube.kubeconfig",
        d.join("broken.yaml").to_str().unwrap(),
    );
    let e = r.call("kube.contexts", json!({})).unwrap_err();
    assert_eq!(e.code, "invalid_state");
    assert!(e.message.contains("yaml: line 3"), "{}", e.message);
    set(
        &r,
        "kube.kubectl_path",
        d.join("no-such-kubectl").to_str().unwrap(),
    );
    let e = r.call("kube.contexts", json!({})).unwrap_err();
    assert_eq!(e.code, "unavailable");
    assert!(e.message.contains("kube.kubectl_path"), "{}", e.message);

    // Parameters are checked before anything runs.
    for bad in [
        json!({}),
        json!({"context": ""}),
        json!({"context": "dev", "namespace": "Not_A_Namespace"}),
        json!({"context": "dev", "dir": "left"}),
        json!({"context": "dev", "extra": 1}),
    ] {
        assert_eq!(
            r.call("kube.open_pane", bad.clone()).unwrap_err().code,
            "invalid_params",
            "{bad}"
        );
    }
    assert_eq!(
        r.call("kube.pane_context", json!({"pane": "nope"}))
            .unwrap_err()
            .code,
        "not_found"
    );
    let _ = common::remove_own(&d);
}

/// A fake kubectl whose listing is `contexts`, and a runtime that uses it.
fn recent_rt(d: &Path, contexts: &[&str]) -> Arc<Runtime> {
    let fake = d.join("kubectl");
    write_exec(&fake, FAKE_KUBECTL);
    std::fs::write(d.join("cfg.yaml"), "not read by the fake").unwrap();
    list_contexts(d, contexts);
    let r = rt_in(d);
    set(&r, "kube.kubectl_path", fake.to_str().unwrap());
    set(&r, "kube.kubeconfig", d.join("cfg.yaml").to_str().unwrap());
    ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    r
}

fn list_contexts(d: &Path, names: &[&str]) {
    let contexts: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "context": {"cluster": "c", "user": "u", "namespace": "own"}}))
        .collect();
    std::fs::write(
        d.join("cfg.yaml.view"),
        json!({"contexts": contexts}).to_string(),
    )
    .unwrap();
}

/// `(context, namespace)` of `recent`, in order.
fn recent(r: &Arc<Runtime>) -> Vec<(String, Value)> {
    ok(r, "kube.contexts", json!({}))["recent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            assert!(i["last_ms"].as_u64().is_some_and(|t| t > 0), "{i}");
            (
                i["context"].as_str().unwrap().to_owned(),
                i["namespace"].clone(),
            )
        })
        .collect()
}

fn open(r: &Arc<Runtime>, context: &str, namespace: Option<&str>) {
    let mut p = json!({"context": context, "tab": true});
    if let Some(ns) = namespace {
        p["namespace"] = json!(ns);
    }
    ok(r, "kube.open_pane", p);
    // Two opens never share a millisecond.
    std::thread::sleep(Duration::from_millis(3));
}

#[test]
fn opening_a_context_stamps_it_and_contexts_lists_it_newest_first() {
    let d = dir("recent-order");
    let r = recent_rt(&d, &["dev", "prod"]);
    assert_eq!(recent(&r), []);
    open(&r, "dev", None);
    open(&r, "prod", None);
    assert_eq!(
        recent(&r),
        [("prod".into(), Value::Null), ("dev".into(), Value::Null)]
    );
    open(&r, "dev", None);
    assert_eq!(recent(&r)[0].0, "dev");
    assert_eq!(recent(&r).len(), 2);
    let _ = common::remove_own(&d);
}

#[test]
fn a_namespace_is_remembered_per_context() {
    let d = dir("recent-ns");
    let r = recent_rt(&d, &["dev", "prod"]);
    open(&r, "dev", Some("web"));
    open(&r, "prod", Some("web"));
    open(&r, "dev", Some("payments"));
    assert_eq!(
        recent(&r),
        [
            ("dev".into(), json!("payments")),
            ("prod".into(), json!("web")),
            ("dev".into(), json!("web")),
        ]
    );
    let _ = common::remove_own(&d);
}

#[test]
fn a_failed_or_refused_open_stamps_nothing() {
    let d = dir("recent-failed");
    let r = recent_rt(&d, &["dev"]);
    for (p, code) in [
        (json!({"context": "nope"}), "not_found"),
        (
            json!({"context": "dev", "namespace": "Bad_NS"}),
            "invalid_params",
        ),
        (json!({"context": "dev", "dir": "left"}), "invalid_params"),
    ] {
        let e = r.call("kube.open_pane", p.clone()).unwrap_err();
        assert_eq!(common::code(e), code, "{p}");
    }
    let mut caller = seyal_core::access::Caller::full();
    caller.kube_contexts = Some(vec!["other".into()]);
    let e = seyal_core::access::with_caller(Some(caller), || {
        r.call("kube.open_pane", json!({"context": "dev"}))
    })
    .unwrap_err();
    assert_eq!(e.code, "missing_scope", "{}", e.message);
    assert_eq!(recent(&r), []);
    assert!(!all_text(&d.join("state")).contains("last_ms"));
    let _ = common::remove_own(&d);
}

#[test]
fn a_context_that_left_the_kubeconfig_is_not_returned() {
    let d = dir("recent-gone");
    let r = recent_rt(&d, &["dev", "prod"]);
    open(&r, "dev", None);
    open(&r, "prod", None);
    list_contexts(&d, &["prod"]);
    assert_eq!(recent(&r), [("prod".into(), Value::Null)]);
    list_contexts(&d, &["dev", "prod"]);
    assert_eq!(recent(&r).len(), 2, "kept, only not returned");
    let _ = common::remove_own(&d);
}

#[test]
fn real_kubectl_lists_merged_fixtures_and_never_touches_credentials() {
    let Some(kubectl) = real_kubectl() else {
        common::skipped("kubectl is not installed");
        return;
    };
    let d = dir("real");
    let f = fixtures(&d);
    let r = rt_in(&d);
    set(&r, "kube.kubectl_path", kubectl.to_str().unwrap());
    set(&r, "kube.kubeconfig", &joined(&[&f.a, &f.missing, &f.b]));
    let out = ok(&r, "kube.contexts", json!({}));
    // kubectl's merge: the first file's current context and the first file's entry for a name.
    assert_eq!(out["current_context"], "dev");
    assert_eq!(
        out["contexts"],
        json!([
            {"name": "dev", "cluster": "c-dev", "user": "u-dev", "namespace": "team-a", "current": true},
            {"name": "prod", "cluster": "c-prod", "user": "u-exec", "namespace": null, "current": false},
        ])
    );
    assert_eq!(out["missing"], json!([f.missing]));
    assert!(!out.to_string().contains(CANARY), "{out}");

    set(&r, "kube.kubeconfig", &joined(&[&f.a, &f.bad]));
    let e = r.call("kube.contexts", json!({})).unwrap_err();
    assert_eq!(e.code, "invalid_state");
    assert!(!e.message.contains(CANARY), "{}", e.message);

    assert!(!f.marker.exists(), "no auth plugin ran");
    let state = all_text(&d.join("state"));
    assert!(!state.contains(CANARY) && !state.contains(CANARY_B64));
    let _ = common::remove_own(&d);
}

#[test]
fn two_panes_on_two_contexts_leave_the_global_kubeconfig_alone() {
    let Some(kubectl) = real_kubectl() else {
        common::skipped("kubectl is not installed");
        return;
    };
    let d = dir("panes");
    let f = fixtures(&d);
    let r = rt_in(&d);
    set(&r, "kube.kubectl_path", kubectl.to_str().unwrap());
    set(&r, "kube.kubeconfig", &joined(&[&f.a, &f.b]));
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.undo_close_secs", "value": 0}),
    );
    let before = (std::fs::read(&f.a).unwrap(), std::fs::read(&f.b).unwrap());
    ok(&r, "pane.new", json!({"argv": []}));
    // CONN-004: a context listed under an environment label gives its pane that label.
    let config = d.join("state").join("config.toml");
    std::fs::write(
        &config,
        "version = 1\n[environments.prod]\ncontexts = [\"prod\"]\n",
    )
    .unwrap();
    ok(&r, "config.reload", json!({"path": config}));
    let _ = std::fs::remove_file(&config);

    let dev = ok(&r, "kube.open_pane", json!({"context": "dev"}));
    let prod = ok(
        &r,
        "kube.open_pane",
        json!({"context": "prod", "namespace": "payments", "tab": true}),
    );
    assert_eq!(dev["namespace"], "team-a");
    assert_eq!(prod["namespace"], "payments");
    assert_eq!(dev["environment"], Value::Null);
    assert_eq!(prod["environment"], "prod");
    let rows = ok(&r, "panel.state", json!({"processes": false}));
    let prod_row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == prod["pane"])
        .unwrap();
    assert_eq!(prod_row["environment"]["protected"], true, "{prod_row}");
    let front = PathBuf::from(prod["kubeconfig_front"].as_str().unwrap());
    assert_eq!(
        std::fs::metadata(&front).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let written = std::fs::read_to_string(&front).unwrap();
    assert!(
        !written.contains(CANARY) && !written.contains("server"),
        "{written}"
    );

    // Both at once, each on its own context, as kubectl itself sees it.
    let k = kubectl.display();
    let query = format!(
        "{k} config current-context; {k} config view --minify -o jsonpath='{{..namespace}}'; echo"
    );
    let dev_seen = run_in(&r, dev["session"].as_str().unwrap(), &query, "DEV");
    let prod_seen = run_in(&r, prod["session"].as_str().unwrap(), &query, "PROD");
    assert_eq!(
        dev_seen.split_whitespace().collect::<Vec<_>>(),
        ["dev", "team-a"]
    );
    assert_eq!(
        prod_seen.split_whitespace().collect::<Vec<_>>(),
        ["prod", "payments"]
    );
    for (opened, context, ns) in [(&dev, "dev", "team-a"), (&prod, "prod", "payments")] {
        wait_for("the pane's prompt", || {
            ok(&r, "kube.pane_context", json!({"pane": opened["pane"]}))["source"] == "open_pane"
        });
        let pc = ok(&r, "kube.pane_context", json!({"pane": opened["pane"]}));
        assert_eq!(pc["source"], "open_pane", "{pc}");
        assert_eq!(pc["context"], context);
        // The namespace the pane uses: the chosen one, else the context's own default.
        assert_eq!(pc["namespace"], ns);
    }
    // The pane rows a window draws carry the same record, so two panes wear two badges at once.
    let row = |pane: &Value| {
        ok(&r, "panel.state", json!({}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == *pane)
            .cloned()
            .unwrap_or_else(|| panic!("no row for {pane}"))
    };
    assert_eq!(
        row(&dev["pane"])["kube"],
        json!({"context": "dev", "namespace": "team-a"})
    );
    assert_eq!(
        row(&prod["pane"])["kube"],
        json!({"context": "prod", "namespace": "payments"})
    );
    assert_eq!(
        row(&dev["pane"]).get("kube_tool"),
        None,
        "a shell is no tool"
    );
    // A live handoff's successor would not know the front files: it is refused meanwhile.
    let e = r.call("handoff.live", json!({})).unwrap_err();
    assert_eq!(e.code, "busy");
    assert!(e.message.contains("Kubernetes"), "{}", e.message);
    let plain = ok(&r, "pane.new", json!({"argv": []}));
    let pc = ok(&r, "kube.pane_context", json!({"pane": plain["pane"]}));
    assert_eq!(pc["source"], "unknown", "{pc}");
    assert_eq!(pc["context"], Value::Null);
    assert_eq!(
        row(&plain["pane"]).get("kube"),
        None,
        "{}",
        row(&plain["pane"])
    );
    // Switching context inside the pane rewrites its front file: the launch record is no longer
    // where the pane is, so Seyal says unknown instead of the context it opened on.
    run_in(
        &r,
        dev["session"].as_str().unwrap(),
        &format!("{k} config use-context prod >/dev/null; echo switched"),
        "SWITCH",
    );
    assert_eq!(row(&dev["pane"])["kube"], json!({"changed": true}));
    let pc = ok(&r, "kube.pane_context", json!({"pane": dev["pane"]}));
    assert_eq!(pc["source"], "unknown", "{pc}");
    assert_eq!(
        row(&prod["pane"])["kube"],
        json!({"context": "prod", "namespace": "payments"}),
        "the other pane is untouched"
    );
    // The same for a namespace change, in a pane opened without choosing one: kubectl writes it
    // into the pane's own file, so the badge stops vouching and the user's files stay as they are.
    let third = ok(&r, "kube.open_pane", json!({"context": "dev", "tab": true}));
    wait_for("the third pane's prompt", || {
        row(&third["pane"])["kube"]["context"] == "dev"
    });
    assert_eq!(
        row(&third["pane"])["kube"],
        json!({"context": "dev", "namespace": "team-a"})
    );
    run_in(
        &r,
        third["session"].as_str().unwrap(),
        &format!("{k} config set-context --current --namespace=x >/dev/null"),
        "NS",
    );
    assert_eq!(row(&third["pane"])["kube"], json!({"changed": true}));

    assert_eq!(
        (std::fs::read(&f.a).unwrap(), std::fs::read(&f.b).unwrap()),
        before,
        "the user's kubeconfig files are byte for byte unchanged"
    );
    let global = run_in(
        &r,
        plain["session"].as_str().unwrap(),
        &format!(
            "KUBECONFIG='{}' {k} config current-context",
            joined(&[&f.a, &f.b])
        ),
        "GLOBAL",
    );
    assert_eq!(global, "dev");

    // Closing the pane ends its session and takes the front file with it.
    ok(
        &r,
        "pane.close",
        json!({"pane": prod["pane"], "confirm": true}),
    );
    wait_for("the front file to go", || !front.exists());
    assert!(!f.marker.exists(), "no auth plugin ran");
    assert!(!all_text(&d.join("state")).contains(CANARY));
    let _ = common::remove_own(&d);
}

/// Started in a pane by the test below as a stand-in Kubernetes tool (run alone it returns).
#[test]
#[ignore = "helper process for a_kube_tool_in_front_is_read_from_its_environment"]
fn kube_tool_stand_in() {
    if std::env::var_os("SEYAL_KUBE_STAND_IN").is_some() {
        std::thread::sleep(Duration::from_secs(30));
    }
}

#[test]
fn a_kube_tool_in_front_is_read_from_its_environment() {
    let Some(kubectl) = real_kubectl() else {
        common::skipped("kubectl is not installed");
        return;
    };
    let d = dir("fg");
    let f = fixtures(&d);
    let r = rt_in(&d);
    set(&r, "kube.kubectl_path", kubectl.to_str().unwrap());
    // The test program stands in for a cluster tool (a system program would hide its
    // environment on macOS); `kube.tools` names it, as a user names their own tools.
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_str().unwrap().to_owned();
    set(&r, "kube.tools", &format!("kubectl,{name}"));
    set(&r, "kube.context_env", "SEYAL_TEST_CONTEXT");
    let pane = ok(&r, "pane.new", json!({"argv": []}));
    let session = pane["session"].as_str().unwrap();
    let ask = || ok(&r, "kube.pane_context", json!({"pane": pane["pane"]}));
    assert_eq!(ask()["source"], "unknown");

    let start = |env: &str| {
        ok(
            &r,
            "session.type_text",
            json!({"session": session, "text": format!(
                "SEYAL_KUBE_STAND_IN=1 {env} '{}' --ignored --exact kube_tool_stand_in >/dev/null 2>&1\n",
                exe.display())}),
        );
    };
    start(&format!("KUBECONFIG='{}'", joined(&[&f.b, &f.a])));
    let mut seen: Value;
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        seen = ask();
        if seen["source"] == "process_environment" {
            break;
        }
        assert!(Instant::now() < end, "the stand-in was not read: {seen}");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(seen["context"], "prod", "{seen}");
    assert_eq!(seen["basis"], "current-context");
    assert_eq!(seen["program"], name.as_str());
    // The pane's row says a tool is in front, which is when a window asks the question above.
    let tool_in_front = || {
        ok(&r, "panel.state", json!({}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == pane["pane"])
            .is_some_and(|row| row["kube_tool"] == true)
    };
    assert!(tool_in_front());
    ok(
        &r,
        "session.send_key",
        json!({"session": session, "key": "c", "ctrl": true}),
    );
    wait_for("the stand-in to stop", || ask()["source"] == "unknown");
    assert!(!tool_in_front(), "the mark goes when the tool does");

    // A configured context variable names the context; its namespace comes from the files.
    start(&format!(
        "SEYAL_TEST_CONTEXT=dev KUBECONFIG='{}'",
        joined(&[&f.a, &f.b])
    ));
    wait_for("the variable to be read", || {
        seen = ask();
        seen["source"] == "process_environment"
    });
    assert_eq!(seen["context"], "dev", "{seen}");
    assert_eq!(seen["namespace"], "team-a");
    assert_eq!(seen["basis"], "SEYAL_TEST_CONTEXT");
    ok(
        &r,
        "session.send_key",
        json!({"session": session, "key": "c", "ctrl": true}),
    );
    assert!(!f.marker.exists(), "no auth plugin ran");
    let _ = common::remove_own(&d);
}

/// `tab.create {env}` (which `kube.open_pane` uses for a tab) is refused to a pane token, as the
/// environment of `pane.split` is.
#[test]
fn a_pane_token_cannot_set_a_new_tabs_environment() {
    let d = dir("token");
    let r = rt_in(&d);
    let made = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let (pane, session) = (
        made["pane"].as_str().unwrap().to_owned(),
        made["session"].as_str().unwrap().to_owned(),
    );
    let workspace = ok(&r, "workspace.list", json!({}))[0]["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut caller = seyal_core::access::Caller::full();
    caller.scopes = vec!["read".into(), "input".into(), "spawn".into()];
    caller.panes = Some(vec![pane]);
    caller.sessions = Some(vec![session]);
    let e = seyal_core::access::with_caller(Some(caller), || {
        r.call(
            "tab.create",
            json!({"workspace": workspace, "env": {"KUBECONFIG": "/tmp/x"}}),
        )
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    assert!(e.message.contains("environment"), "{}", e.message);
    let _ = common::remove_own(&d);
}

/// A pane opened on a context says so only while its shell still has that KUBECONFIG and is
/// the program in front: an `export` in the pane, or another shell started in it, makes it
/// unknown rather than leaving the old context on screen.
#[test]
fn a_kube_pane_does_not_keep_its_context_after_its_shell_leaves_it() {
    let d = dir("stale");
    let fake = d.join("kubectl");
    write_exec(&fake, FAKE_KUBECTL);
    let r = rt_in(&d);
    set(&r, "kube.kubectl_path", fake.to_str().unwrap());
    let cfg = d.join("merged.yaml");
    std::fs::write(&cfg, "not read by the fake").unwrap();
    std::fs::write(
        d.join("merged.yaml.view"),
        r#"{"kind":"Config","clusters":[{"name":"c","cluster":{}}],"users":[{"name":"u","user":{}}],
            "contexts":[{"name":"dev","context":{"cluster":"c","user":"u"}}],"current-context":"dev"}"#,
    )
    .unwrap();
    set(&r, "kube.kubeconfig", cfg.to_str().unwrap());
    ok(&r, "pane.new", json!({"argv": []}));
    let pane = ok(&r, "kube.open_pane", json!({"context": "dev"}));
    let session = pane["session"].as_str().unwrap();
    let context = || ok(&r, "kube.pane_context", json!({"pane": pane["pane"]}));
    let badge = || {
        ok(&r, "panel.state", json!({}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == pane["pane"])
            .unwrap()["kube"]
            .clone()
    };
    run_in(&r, session, "KEEP=$KUBECONFIG; true", "READY");
    wait_for("the pane's context", || context()["source"] == "open_pane");
    assert_eq!(badge()["context"], "dev");

    let finished = || {
        ok(&r, "session.screen", json!({"session": session}))["commands_finished"]
            .as_u64()
            .unwrap_or(0)
    };
    let before = finished();
    run_in(&r, session, "export KUBECONFIG=/tmp/somewhere-else", "LEFT");
    // The context is unknown while any command runs: look only once the prompt is back.
    wait_for("the prompt after export", || finished() > before);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(context()["source"], "unknown");
    assert_eq!(badge(), json!({"changed": true}));

    run_in(&r, session, "export KUBECONFIG=$KEEP", "BACK");
    wait_for("the context again", || context()["source"] == "open_pane");

    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "sh\n"}),
    );
    wait_for("unknown under another shell", || {
        context()["source"] == "unknown"
    });
    assert_eq!(badge(), json!({"changed": true}));
    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "exit\n"}),
    );
    wait_for("the context after that shell exits", || {
        context()["source"] == "open_pane"
    });

    // A program that is neither the shell nor a Kubernetes tool: not known, also for a caller
    // that asks for rows without processes.
    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "sleep 30\n"}),
    );
    wait_for("unknown under another program", || {
        context()["source"] == "unknown"
    });
    let rows = ok(&r, "panel.state", json!({"processes": false}));
    let row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["pane"] == pane["pane"])
        .unwrap()
        .clone();
    assert_eq!(row["kube"], json!({"changed": true}));
    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "\u{3}"}),
    );
    wait_for("the context after it ends", || {
        context()["source"] == "open_pane"
    });

    // A program that takes the shell's place reports nothing, so the old report must not hold.
    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "exec sleep 30\n"}),
    );
    wait_for("unknown after exec", || context()["source"] == "unknown");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(context()["source"], "unknown");
}

/// After a pane leaves the context it was opened on, a plain label goes (it may no longer be
/// true) and comes back with the context; a protected one stays, so a switch never drops a lock.
/// A program in front of an unchanged shell drops nothing.
#[test]
fn a_label_goes_when_the_pane_leaves_its_context_and_a_protected_one_stays() {
    let d = dir("label-left");
    let fake = d.join("kubectl");
    write_exec(&fake, FAKE_KUBECTL);
    let r = rt_in(&d);
    let config = d.join("state").join("config.toml");
    std::fs::write(
        &config,
        "version = 1\n[environments.prod]\ncontexts = [\"live\"]\n[environments.staging]\ncontexts = [\"trial\"]\n",
    )
    .unwrap();
    ok(&r, "config.reload", json!({"path": config}));
    set(&r, "kube.kubectl_path", fake.to_str().unwrap());
    let cfg = d.join("merged.yaml");
    std::fs::write(&cfg, "not read by the fake").unwrap();
    std::fs::write(
        d.join("merged.yaml.view"),
        r#"{"kind":"Config","clusters":[{"name":"c","cluster":{}}],"users":[{"name":"u","user":{}}],
            "contexts":[{"name":"live","context":{"cluster":"c","user":"u"}},{"name":"trial","context":{"cluster":"c","user":"u"}}],"current-context":"trial"}"#,
    )
    .unwrap();
    set(&r, "kube.kubeconfig", cfg.to_str().unwrap());
    ok(&r, "pane.new", json!({"argv": []}));
    for (context, label, protected) in [("trial", "staging", false), ("live", "prod", true)] {
        let pane = ok(&r, "kube.open_pane", json!({"context": context}));
        let session = pane["session"].as_str().unwrap();
        let shown = || {
            ok(&r, "panel.state", json!({}))["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["pane"] == pane["pane"])
                .unwrap()["environment"]["name"]
                .clone()
        };
        let source =
            || ok(&r, "kube.pane_context", json!({"pane": pane["pane"]}))["source"].clone();
        assert_eq!(shown(), label);
        run_in(&r, session, "KEEP=$KUBECONFIG; true", "READY");
        wait_for("the pane's context", || source() == "open_pane");
        assert_eq!(shown(), label);

        let text = |text: &str| {
            ok(
                &r,
                "session.type_text",
                json!({"session": session, "text": text}),
            );
        };
        text("sleep 30\n");
        wait_for("another program in front", || source() == "unknown");
        assert_eq!(shown(), label, "a program in front changes no label");
        text("\u{3}");
        wait_for("the prompt again", || source() == "open_pane");

        run_in(&r, session, "export KUBECONFIG=/tmp/somewhere-else", "LEFT");
        if protected {
            wait_for("the badge to say so", || source() == "unknown");
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(shown(), label, "a protected label stays");
        } else {
            wait_for("the label to go", || shown().is_null());
        }
        run_in(&r, session, "export KUBECONFIG=$KEEP", "BACK");
        wait_for("the label with its context", || {
            source() == "open_pane" && shown() == label
        });
    }
}

#[test]
fn a_context_with_a_name_over_the_limit_is_listed_unusable_and_refused() {
    let d = dir("over-limit");
    let r = recent_rt(&d, &[]);
    let long = "x".repeat(254);
    let entry = |name: &str, cluster: &str, user: &str, namespace: &str| json!({"name": name, "context": {"cluster": cluster, "user": user, "namespace": namespace}});
    let listing = json!({"contexts": [
        entry("fine", "c", "u", "own"),
        entry("ns", "c", "u", &long),
        entry("cl", &long, "u", "own"),
        entry("us", "c", &long, "own"),
        entry(&long, "c", "u", "own"),
    ]});
    std::fs::write(d.join("cfg.yaml.view"), listing.to_string()).unwrap();
    let v = ok(&r, "kube.contexts", json!({}));
    let rows = v["contexts"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{v}");
    assert_eq!((&v["unusable"], &v["omitted"]), (&json!(4), &json!(0)));
    assert!(rows[0].get("unusable").is_none(), "{v}");
    for (row, word) in rows[1..]
        .iter()
        .zip(["namespace", "cluster", "user", "name"])
    {
        let why = row["unusable"].as_str().unwrap_or_default();
        assert!(why.contains(word) && why.contains("253"), "{row}");
    }
    let shown = rows[4]["name"].as_str().unwrap();
    assert!(shown.len() <= 253 && shown.ends_with('\u{2026}'), "{shown}");
    let panes = |r: &Arc<Runtime>| ok(r, "session.list", json!({})).as_array().unwrap().len();
    let before = panes(&r);
    for name in ["ns", "cl", "us", shown, &long] {
        for (action, p) in [
            ("kube.open_pane", json!({"context": name})),
            (
                "kube.open_pane",
                json!({"context": name, "namespace": "given"}),
            ),
            ("kube.pods", json!({"context": name})),
            ("kube.exec_pane", json!({"context": name, "pod": "web-0"})),
            ("kube.logs_pane", json!({"context": name, "pod": "web-0"})),
            (
                "kube.port_forward",
                json!({"context": name, "target": "pod/web-0", "ports": ["8080:80"]}),
            ),
        ] {
            let e = r.call(action, p).unwrap_err();
            assert_eq!(e.code, "invalid_params", "{action} {name}: {}", e.message);
            assert!(e.message.contains("253"), "{action}: {}", e.message);
        }
    }
    assert_eq!(panes(&r), before, "nothing was started");
    let log = std::fs::read_to_string(d.join("kubectl.log")).unwrap();
    assert!(!log.contains("get pods"), "{log}");
}
