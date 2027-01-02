//! Pod actions (CONN-009, #454): `kube.pods`, `kube.exec_pane`, `kube.logs_pane` and
//! `kube.port_forward` against a logging fake kubectl, in a private state directory. No cluster
//! and never the developer's kubeconfig. The one test that needs a real cluster is reported as
//! skipped when none is reachable.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

const CANARY: &str = "CANARY-9d41e7";

/// A kubectl stand-in. Every run is logged (arguments and KUBECONFIG). `config view` and
/// `get pods` print fixtures; `exec`, `logs` and `port-forward` write their pid and then stay
/// alive like the real ones, so a test can see them end.
const FAKE_KUBECTL: &str = r#"#!/bin/sh
D="$(dirname "$0")"
echo "$* | KUBECONFIG=$KUBECONFIG" >> "$D/kubectl.log"
case " $* " in
  *" config view "*)
    cat "$D/view.json";;
  *" get pods "*)
    if [ -f "$D/pods.error" ]; then
      cat "$D/pods.error" >&2
      exit 1
    fi
    cat "$D/pods.json";;
  *" get namespaces "*)
    if [ -f "$D/namespaces.error" ]; then
      cat "$D/namespaces.error" >&2
      exit 1
    fi
    printf 'KUBERC=%s\n' "$KUBERC" >> "$D/namespaces.env"
    cat "$D/namespaces.json";;
  *" exec "*|*" logs "*|*" port-forward "*)
    for a in "$@"; do case "$a" in exec|logs|port-forward) verb=$a;; esac; done
    echo $$ >> "$D/pid.$verb"
    exec sleep 300;;
esac
"#;

const VIEW: &str = r#"{"kind":"Config","current-context":"dev","contexts":[
 {"name":"dev","context":{"cluster":"c-dev","user":"u-dev","namespace":"team-a"}},
 {"name":"prod","context":{"cluster":"c-prod","user":"u-prod","namespace":"payments"}}]}"#;

fn pods_json() -> String {
    format!(
        r#"{{"items":[
 {{"metadata":{{"name":"web-0","creationTimestamp":"2026-12-01T10:00:00Z"}},
   "spec":{{"nodeName":"n1","containers":[{{"name":"app","env":[{{"name":"TOKEN","value":"{CANARY}"}}]}}]}},
   "status":{{"phase":"Running","containerStatuses":[{{"ready":true,"restartCount":0,"state":{{"running":{{}}}}}}]}}}},
 {{"metadata":{{"name":"db-0"}},"spec":{{"containers":[{{"name":"pg"}}]}},
   "status":{{"phase":"Pending","containerStatuses":[{{"ready":false,"restartCount":4,"state":{{"waiting":{{"reason":"ImagePullBackOff"}}}}}}]}}}}]}}"#
    )
}

struct Env {
    rt: Arc<Runtime>,
    dir: PathBuf,
}

fn write_exec(path: &Path, body: &str) {
    common::write_program(path, body);
}

fn env(name: &str) -> Env {
    let dir = common::unique_dir(&format!("kubepods-{name}"));
    std::fs::create_dir_all(dir.join("state")).unwrap();
    write_exec(&dir.join("kubectl"), FAKE_KUBECTL);
    std::fs::write(dir.join("view.json"), VIEW).unwrap();
    std::fs::write(dir.join("pods.json"), pods_json()).unwrap();
    std::fs::write(dir.join("kubeconfig"), "unread").unwrap();
    let rt = Runtime::with_state(Some(dir.join("state").join("layout.json")));
    set(
        &rt,
        "kube.kubectl_path",
        dir.join("kubectl").to_str().unwrap(),
    );
    set(
        &rt,
        "kube.kubeconfig",
        dir.join("kubeconfig").to_str().unwrap(),
    );
    Env { rt, dir }
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn set(r: &Arc<Runtime>, key: &str, value: &str) {
    ok(r, "settings.set", json!({"key": key, "value": value}));
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn log(e: &Env) -> Vec<String> {
    std::fs::read_to_string(e.dir.join("kubectl.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The runs of the fake kubectl that are not `config view`.
fn runs(e: &Env) -> Vec<String> {
    log(e)
        .into_iter()
        .filter(|l| !l.starts_with("config view "))
        .map(|l| l.split(" | ").next().unwrap().to_owned())
        .collect()
}

fn pids(e: &Env, verb: &str) -> Vec<i32> {
    std::fs::read_to_string(e.dir.join(format!("pid.{verb}")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

fn alive(pid: i32) -> bool {
    // `kill -0` only asks whether the process exists.
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn wait_gone(what: &str, pid: i32) {
    wait_for(what, || !alive(pid));
}

fn activity(e: &Env) -> Vec<Value> {
    ok(&e.rt, "activity.remote_list", json!({}))["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn namespaces_keep_only_bounded_names_on_the_requested_context() {
    let e = env("namespace-list");
    let mut items = vec![
        json!({"metadata": {"name": "team-b", "annotations": {"private": CANARY}}}),
        json!({"metadata": {"name": "--invalid"}}),
    ];
    items.extend((0..301).map(|n| json!({"metadata": {"name": format!("team-{n}")}})));
    std::fs::write(
        e.dir.join("namespaces.json"),
        json!({"items": items}).to_string(),
    )
    .unwrap();
    let listed = ok(&e.rt, "kube.namespaces", json!({"context": "dev"}));
    assert_eq!(listed["context"], "dev");
    assert_eq!(listed["namespaces"][0], "team-b");
    assert_eq!(listed["namespaces"].as_array().unwrap().len(), 300);
    assert_eq!(listed["omitted"], 3);
    assert!(!listed.to_string().contains(CANARY));
    let command = "--context dev get namespaces -o json --request-timeout=15s";
    assert_eq!(runs(&e), [command]);
    assert!(log(&e).contains(&format!(
        "{command} | KUBECONFIG={}",
        e.dir.join("kubeconfig").display()
    )));
    assert_eq!(
        std::fs::read_to_string(e.dir.join("namespaces.env")).unwrap(),
        "KUBERC=off\n"
    );
    let recorded = activity(&e);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0]["action"], "kube.namespaces");
    assert!(!recorded[0].to_string().contains(CANARY));
    let _ = common::remove_own(&e.dir);
}

#[test]
fn namespaces_denial_has_a_clear_message_and_no_stderr() {
    let e = env("namespace-denial");
    std::fs::write(
        e.dir.join("namespaces.error"),
        format!("Error from server (Forbidden): namespaces is forbidden: User \"{CANARY}\" cannot list resource \"namespaces\" in API group \"\" at the cluster scope"),
    )
    .unwrap();
    let denied =
        e.rt.call("kube.namespaces", json!({"context": "dev"}))
            .unwrap_err();
    assert_eq!(denied.code, "namespaces_forbidden");
    assert_eq!(denied.message, "Not allowed to list namespaces.");
    assert!(!activity(&e)[0].to_string().contains(CANARY));
    let _ = common::remove_own(&e.dir);
}

#[test]
fn namespace_helper_failure_has_a_fixed_message_and_no_stderr() {
    let e = env("namespace-helper-failure");
    std::fs::write(
        e.dir.join("namespaces.error"),
        format!("credential helper: {CANARY}"),
    )
    .unwrap();
    let failed =
        e.rt.call("kube.namespaces", json!({"context": "dev"}))
            .unwrap_err();
    assert_eq!(failed.code, "remote_failed");
    assert_eq!(failed.message, "Could not list namespaces.");
    assert!(!activity(&e)[0].to_string().contains(CANARY));
    let _ = common::remove_own(&e.dir);
}

#[test]
fn a_failed_pod_list_has_a_fixed_message_and_no_stderr() {
    let e = env("pods-failure");
    std::fs::write(
        e.dir.join("pods.error"),
        format!("credential helper: {CANARY}"),
    )
    .unwrap();
    let failed =
        e.rt.call("kube.pods", json!({"context": "dev"}))
            .unwrap_err();
    assert_eq!(failed.code, "remote_failed");
    assert_eq!(failed.message, "Could not list pods.");
    assert!(!failed.message.contains(CANARY));
    assert!(!activity(&e).iter().any(|a| a.to_string().contains(CANARY)));
    let _ = common::remove_own(&e.dir);
}

#[test]
fn namespaces_cannot_bypass_context_family_or_protection_limits() {
    use seyal_core::access::{Caller, with_caller};

    let e = env("namespace-rules");
    let config = e.dir.join("state").join("config.toml");
    std::fs::write(
        &config,
        "version = 1\n[environments.prod]\ncontexts = [\"prod\"]\n",
    )
    .unwrap();
    ok(&e.rt, "config.reload", json!({"path": config}));
    let base = Caller {
        remote_grant: Some("test-grant".into()),
        families: Some(vec!["kube.read".into()]),
        ..Caller::full()
    };
    let denied = |caller, action, context| {
        with_caller(Some(caller), || {
            e.rt.call(action, json!({"context": context}))
        })
        .unwrap_err()
        .code
    };
    assert_eq!(
        denied(base.clone(), "kube.namespaces", "prod"),
        "protected_target"
    );
    let wrong_context = Caller {
        kube_contexts: Some(vec!["somewhere-else".into()]),
        ..base.clone()
    };
    let wrong_family = Caller {
        families: Some(vec!["kube.exec".into()]),
        ..base
    };
    for caller in [wrong_context, wrong_family] {
        assert_eq!(
            denied(caller.clone(), "kube.namespaces", "dev"),
            denied(caller, "kube.pods", "dev"),
        );
    }
    assert!(runs(&e).is_empty(), "{:?}", runs(&e));
    let _ = common::remove_own(&e.dir);
}

#[test]
fn nothing_runs_until_a_pod_action_is_called_and_each_call_runs_exactly_its_command() {
    let e = env("argv");
    // Ordinary use, a pane and a read of contexts run no cluster call.
    ok(
        &e.rt,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    ok(&e.rt, "kube.contexts", json!({}));
    assert!(
        runs(&e).is_empty(),
        "only `config view` may run before a pod action: {:?}",
        log(&e)
    );

    let pods = ok(&e.rt, "kube.pods", json!({"context": "dev"}));
    assert_eq!(runs(&e).len(), 1, "{:?}", runs(&e));
    assert_eq!(
        runs(&e)[0],
        "--context dev --namespace team-a get pods -o json --request-timeout=15s"
    );
    assert_eq!(pods["namespace"], "team-a");
    assert_eq!(pods["pods"][0]["name"], "web-0");
    assert_eq!(pods["pods"][0]["status"], "Running");
    assert_eq!(pods["pods"][0]["ready"], "1/1");
    assert_eq!(pods["pods"][1]["status"], "ImagePullBackOff");
    assert_eq!(pods["pods"][1]["restarts"], 4);
    assert!(
        !pods.to_string().contains(CANARY),
        "environment values are never kept"
    );
    assert!(
        log(&e)
            .iter()
            .filter(|l| l.contains(" get pods "))
            .all(|l| l.ends_with(&format!(
                "KUBECONFIG={}",
                e.dir.join("kubeconfig").display()
            ))),
        "{:?}",
        log(&e)
    );

    ok(
        &e.rt,
        "kube.pods",
        json!({"context": "prod", "namespace": "other", "selector": "app=web"}),
    );
    assert_eq!(
        runs(&e)[1],
        "--context prod --namespace other get pods -o json --request-timeout=15s --selector=app=web"
    );

    let listed = activity(&e);
    let rec = listed
        .iter()
        .find(|r| {
            r["command"]
                .as_str()
                .is_some_and(|c| c.contains("--selector=app=web"))
        })
        .expect("the record of the selector call shows the selector");
    assert!(
        rec["command"]
            .as_str()
            .unwrap()
            .contains("--request-timeout=15s"),
        "{rec}"
    );
    let exec = ok(
        &e.rt,
        "kube.exec_pane",
        json!({"context": "dev", "pod": "web-0", "container": "app"}),
    );
    let logs = ok(
        &e.rt,
        "kube.logs_pane",
        json!({"context": "dev", "selector": "app=web", "follow": true, "tab": true}),
    );
    let fwd = ok(
        &e.rt,
        "kube.port_forward",
        json!({"context": "prod", "namespace": "payments", "target": "svc/db", "ports": ["5433:5432"]}),
    );
    wait_for("the three panes' kubectl", || {
        pids(&e, "exec").len() + pids(&e, "logs").len() + pids(&e, "port-forward").len() == 3
    });
    let r = runs(&e);
    assert_eq!(
        r[2..].iter().cloned().collect::<std::collections::BTreeSet<_>>(),
        [
            "--context dev --namespace team-a exec -it pod/web-0 -c app -- sh",
            "--context dev --namespace team-a logs --follow --tail=200 --selector=app=web",
            "--context prod --namespace payments port-forward --address=127.0.0.1 service/db 5433:5432",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    );
    assert_eq!(exec["kind"], "exec");
    assert_eq!(logs["kind"], "logs");
    assert_eq!(fwd["kind"], "port_forward");
    assert_eq!(fwd["listen"], json!(["127.0.0.1:5433"]));

    // Each call wrote one record, with the context, the namespace and the exact command.
    let records = activity(&e);
    let by = |action: &str| -> Vec<&Value> {
        records.iter().filter(|r| r["action"] == action).collect()
    };
    assert_eq!(records.len(), 5, "{records:#?}");
    assert_eq!(by("kube.pods").len(), 2);
    let rec = by("kube.port_forward")[0];
    assert_eq!(rec["context"], "prod");
    assert_eq!(rec["namespace"], "payments");
    assert_eq!(
        rec["command"],
        "kubectl --context prod --namespace payments port-forward --address=127.0.0.1 service/db 5433:5432"
            .replace("kubectl", e.dir.join("kubectl").to_str().unwrap())
    );
    assert_eq!(rec["outcome"]["ok"], true, "{rec}");
    let _ = common::remove_own(&e.dir);
}

#[test]
fn a_refused_call_starts_nothing_and_is_still_recorded() {
    let e = env("refused");
    for (m, p) in [
        ("kube.exec_pane", json!({"context": "dev", "pod": "-x"})),
        (
            "kube.exec_pane",
            json!({"context": "dev", "pod": "web-0", "container": "A B"}),
        ),
        ("kube.logs_pane", json!({"context": "dev"})),
        (
            "kube.logs_pane",
            json!({"context": "dev", "pod": "a", "selector": "b=c"}),
        ),
        (
            "kube.port_forward",
            json!({"context": "dev", "target": "web-0", "ports": []}),
        ),
        (
            "kube.port_forward",
            json!({"context": "nowhere", "target": "web-0", "ports": ["80"]}),
        ),
        (
            "kube.pods",
            json!({"context": "dev", "namespace": "Bad Name"}),
        ),
        ("kube.pods", json!({"context": "dev", "selector": "--all"})),
    ] {
        let err = e.rt.call(m, p.clone()).unwrap_err();
        assert!(
            err.code == "invalid_params" || err.code == "not_found",
            "{m} {p}: {} {}",
            err.code,
            err.message
        );
    }
    assert!(runs(&e).is_empty(), "nothing ran: {:?}", runs(&e));
    assert!(pids(&e, "exec").is_empty() && pids(&e, "port-forward").is_empty());
    let records = activity(&e);
    assert_eq!(records.len(), 8, "one record per call");
    assert!(
        records.iter().all(|r| r["outcome"]["error"].is_string()),
        "{records:#?}"
    );
    let _ = common::remove_own(&e.dir);
}

#[test]
fn a_forward_lives_exactly_as_long_as_its_pane() {
    let e = env("lifetime");
    let a = ok(
        &e.rt,
        "kube.port_forward",
        json!({"context": "dev", "target": "pod/web-0", "ports": [8080]}),
    );
    let b = ok(
        &e.rt,
        "kube.port_forward",
        json!({"context": "dev", "target": "web-1", "ports": ["9090:90"], "tab": true}),
    );
    wait_for("both forwards", || pids(&e, "port-forward").len() == 2);
    let both = pids(&e, "port-forward");
    // Listed beside the ssh forwards, from the panes' records.
    let list = ok(&e.rt, "forward.list", json!({}));
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    let first = list
        .iter()
        .find(|f| f["forward_id"] == a["forward_id"])
        .unwrap();
    assert_eq!(first["kind"], "kube");
    assert_eq!(first["owner"], "pane");
    assert_eq!(first["listen"], "127.0.0.1:8080");
    assert_eq!(first["opened_by"], "person");
    assert_eq!(first["pane"], a["pane"]);
    assert_eq!(first["exposed"], false);
    // A list for one ssh host leaves them out.
    assert_eq!(
        ok(&e.rt, "forward.list", json!({"host_id": "h1"})),
        json!([])
    );

    // Close on request: forward.close ends the pane and its kubectl.
    ok(
        &e.rt,
        "forward.close",
        json!({"forward_id": a["forward_id"]}),
    );
    let a_pid = both[0];
    wait_gone("the first kubectl to end", a_pid);
    let list = ok(&e.rt, "forward.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["forward_id"], b["forward_id"]);
    let missing =
        e.rt.call("forward.close", json!({"forward_id": a["forward_id"]}))
            .unwrap_err();
    assert_eq!(missing.code, "not_found");

    // Pane teardown: closing the pane is the end of the forward.
    ok(
        &e.rt,
        "pane.close",
        json!({"pane": b["pane"], "confirm": true}),
    );
    wait_gone("the second kubectl to end", both[1]);
    assert_eq!(ok(&e.rt, "forward.list", json!({})), json!([]));
    assert!(both.iter().all(|p| !alive(*p)), "no kubectl is left");
    let _ = common::remove_own(&e.dir);
}

#[test]
fn pane_rows_say_which_context_a_pod_pane_is_on() {
    let e = env("rows");
    let config = e.dir.join("state").join("config.toml");
    std::fs::write(
        &config,
        "version = 1\n[environments.prod]\ncontexts = [\"prod\"]\n",
    )
    .unwrap();
    ok(&e.rt, "config.reload", json!({"path": config}));
    let made = ok(
        &e.rt,
        "kube.logs_pane",
        json!({"context": "prod", "pod": "db-0"}),
    );
    assert_eq!(made["environment"], "prod");
    let rows = ok(&e.rt, "panel.state", json!({"processes": false}));
    let row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pane"] == made["pane"])
        .unwrap();
    assert_eq!(
        row["kube"],
        json!({"context": "prod", "namespace": "payments"})
    );
    assert_eq!(row["kube_job"], "logs");
    assert_eq!(row["environment"]["protected"], true, "{row}");
    let _ = common::remove_own(&e.dir);
}

fn start_daemon(e: &Env) -> PathBuf {
    let sock = e.dir.join("tok.sock");
    let (r, s) = (e.rt.clone(), sock.clone());
    thread::spawn(move || server::serve(r, &s).unwrap());
    common::wait_ready(&sock);
    sock
}

fn issue(admin: &mut Client, sock: &Path, protected: bool) -> (Client, Value) {
    let t = admin
        .call(
            "token.issue",
            json!({"label":"kube","kind":"agent","subject":"kube","scopes":["read","control"],
                   "ttl_secs":600,"protected":protected}),
        )
        .unwrap();
    let mut agent = Client::connect(sock).unwrap();
    agent
        .call("core.auth", json!({"token": t["token"]}))
        .unwrap();
    (agent, t)
}

#[test]
fn a_protected_context_needs_a_grant_that_includes_protected_targets_and_revoking_ends_its_panes() {
    let e = env("grant");
    let config = e.dir.join("state").join("config.toml");
    std::fs::write(
        &config,
        "version = 1\n[environments.prod]\ncontexts = [\"prod\"]\n",
    )
    .unwrap();
    ok(&e.rt, "config.reload", json!({"path": config}));
    let sock = start_daemon(&e);
    let mut admin = Client::connect(&sock).unwrap();

    // A grant without protected targets: dev works, prod is refused before anything runs.
    let (mut agent, _t) = issue(&mut admin, &sock, false);
    agent.call("kube.pods", json!({"context": "dev"})).unwrap();
    for (m, p) in [
        ("kube.pods", json!({"context": "prod"})),
        ("kube.exec_pane", json!({"context": "prod", "pod": "web-0"})),
        ("kube.logs_pane", json!({"context": "prod", "pod": "web-0"})),
        (
            "kube.port_forward",
            json!({"context": "prod", "target": "web-0", "ports": ["80"]}),
        ),
    ] {
        let err = agent.call(m, p).unwrap_err().to_string();
        assert!(err.starts_with("protected_target"), "{m}: {err}");
    }
    assert_eq!(
        runs(&e).len(),
        1,
        "only the dev pod list ran: {:?}",
        runs(&e)
    );
    // A person is never refused.
    ok(&e.rt, "kube.pods", json!({"context": "prod"}));

    // A grant that includes protected targets may open a forward on prod, and revoking it ends
    // the forward's pane and process. The person's own forward stays.
    let mine = ok(
        &e.rt,
        "kube.port_forward",
        json!({"context": "dev", "target": "db", "ports": ["7000"]}),
    );
    let (mut trusted, t2) = issue(&mut admin, &sock, true);
    let theirs = trusted
        .call(
            "kube.port_forward",
            json!({"context": "prod", "target": "svc/db", "ports": ["7001:5432"]}),
        )
        .unwrap();
    wait_for("both forwards", || pids(&e, "port-forward").len() == 2);
    let listed = admin.call("forward.list", json!({})).unwrap();
    let opened_by = |id: &Value| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["forward_id"] == *id)
            .unwrap()["opened_by"]
            .clone()
    };
    assert_eq!(opened_by(&theirs["forward_id"]), t2["token_id"]);
    assert_eq!(opened_by(&mine["forward_id"]), "person");
    let records = activity(&e);
    let rec = records
        .iter()
        .find(|r| r["action"] == "kube.port_forward" && r["context"] == "prod")
        .unwrap();
    assert_eq!(
        rec["caller"]["grant"], t2["token_id"],
        "the record names the grant that asked"
    );

    let pid_of_theirs = pids(&e, "port-forward")[1];
    admin
        .call("token.revoke", json!({"token_id": t2["token_id"]}))
        .unwrap();
    wait_gone("the revoked grant's kubectl to end", pid_of_theirs);
    let left = admin.call("forward.list", json!({})).unwrap();
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(left[0]["forward_id"], mine["forward_id"]);
    assert!(
        alive(pids(&e, "port-forward")[0]),
        "the person's forward stays"
    );
    let _ = common::remove_own(&e.dir);
}

/// The one test that needs a real cluster: a pod list through the user's own kubectl against a
/// disposable local cluster, named by `SEYAL_TEST_KUBE_CONTEXT` (and a kubeconfig the test
/// owns). Reported as skipped, never silently passed, when there is none.
#[test]
fn a_disposable_local_cluster_lists_its_pods() {
    let Some(context) = std::env::var("SEYAL_TEST_KUBE_CONTEXT")
        .ok()
        .filter(|c| !c.is_empty())
    else {
        common::skipped(
            "SEYAL_TEST_KUBE_CONTEXT names no disposable cluster (kind, minikube, k3d): a_disposable_local_cluster_lists_its_pods verified nothing",
        );
        return;
    };
    let dir = common::unique_dir("kubepods-live");
    std::fs::create_dir_all(dir.join("state")).unwrap();
    let rt = Runtime::with_state(Some(dir.join("state").join("layout.json")));
    if let Ok(kc) = std::env::var("SEYAL_TEST_KUBECONFIG") {
        set(&rt, "kube.kubeconfig", &kc);
    }
    let pods = ok(
        &rt,
        "kube.pods",
        json!({"context": context, "namespace": "kube-system"}),
    );
    assert!(
        pods["pods"].as_array().is_some_and(|p| !p.is_empty()),
        "kube-system of a live cluster has pods: {pods}"
    );
    let _ = common::remove_own(&dir);
}

/// The live cluster the pane tests need, or a reported skip.
fn live_context(test: &str) -> Option<String> {
    let c = std::env::var("SEYAL_TEST_KUBE_CONTEXT")
        .ok()
        .filter(|c| !c.is_empty());
    if c.is_none() {
        common::skipped(&format!(
            "SEYAL_TEST_KUBE_CONTEXT names no disposable cluster: {test} verified nothing"
        ));
    }
    c
}

fn live_runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    let dir = common::unique_dir(name);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    let rt = Runtime::with_state(Some(dir.join("state").join("layout.json")));
    if let Ok(kc) = std::env::var("SEYAL_TEST_KUBECONFIG") {
        set(&rt, "kube.kubeconfig", &kc);
    }
    (rt, dir)
}

fn pane_text(rt: &Arc<Runtime>, session: &str) -> String {
    ok(rt, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Against a real cluster: the shell, logs and forward panes run the real kubectl with the
/// argument lists Seyal builds. `SEYAL_TEST_KUBE_POD` names a running pod of `kube-system` that
/// listens on `SEYAL_TEST_KUBE_PORT`; without them (or a cluster) the test is reported skipped.
#[test]
fn a_disposable_local_cluster_runs_the_shell_logs_and_forward_panes() {
    let Some(context) =
        live_context("a_disposable_local_cluster_runs_the_shell_logs_and_forward_panes")
    else {
        return;
    };
    let (Ok(pod), Ok(port)) = (
        std::env::var("SEYAL_TEST_KUBE_POD"),
        std::env::var("SEYAL_TEST_KUBE_PORT"),
    ) else {
        common::skipped(
            "SEYAL_TEST_KUBE_POD and SEYAL_TEST_KUBE_PORT name no pod: the live pane test verified nothing",
        );
        return;
    };
    let (rt, dir) = live_runtime("kubepods-live-panes");
    let ns = "kube-system";
    let shell = ok(
        &rt,
        "kube.exec_pane",
        json!({"context": context, "namespace": ns, "pod": pod,
        "command": ["sh", "-c", "echo seyal-live-$((6*7)); sleep 30"]}),
    );
    let logs = ok(
        &rt,
        "kube.logs_pane",
        json!({"context": context, "namespace": ns, "pod": pod, "tail": 5}),
    );
    let local: u16 = 38_000 + (std::process::id() % 1000) as u16;
    let fwd = ok(
        &rt,
        "kube.port_forward",
        json!({"context": context, "namespace": ns,
        "target": format!("pod/{pod}"), "ports": [format!("{local}:{port}")]}),
    );
    wait_for("the shell's answer", || {
        pane_text(&rt, shell["session"].as_str().unwrap()).contains("seyal-live-42")
    });
    wait_for("log output", || {
        !pane_text(&rt, logs["session"].as_str().unwrap())
            .trim()
            .is_empty()
    });
    wait_for("the forward's local port", || {
        std::net::TcpStream::connect(("127.0.0.1", local)).is_ok()
    });
    ok(
        &rt,
        "forward.close",
        json!({"forward_id": fwd["forward_id"]}),
    );
    wait_for("the forward to stop listening", || {
        std::net::TcpStream::connect(("127.0.0.1", local)).is_err()
    });
    let _ = common::remove_own(&dir);
}

/// The four actions that open a pane, on the context `dev`.
fn pane_calls(tab: bool) -> [(&'static str, Value); 4] {
    [
        ("kube.open_pane", json!({"context": "dev", "tab": tab})),
        (
            "kube.exec_pane",
            json!({"context": "dev", "pod": "web-0", "tab": tab}),
        ),
        (
            "kube.logs_pane",
            json!({"context": "dev", "pod": "web-0", "tab": tab}),
        ),
        (
            "kube.port_forward",
            json!({"context": "dev", "target": "web-0", "ports": [8080], "tab": tab}),
        ),
    ]
}

fn sessions(e: &Env) -> usize {
    ok(&e.rt, "session.list", json!({}))
        .as_array()
        .unwrap()
        .len()
}

fn started(e: &Env) -> usize {
    pids(e, "exec").len() + pids(e, "logs").len() + pids(e, "port-forward").len()
}

fn connect(sock: &Path, admin: &mut Client, mut ask: Value) -> (Client, Value) {
    if !ask["profile"].is_null() {
        let preview = admin.call("token.issue", ask.clone()).unwrap();
        ask["confirm"] = json!(true);
        ask["digest"] = preview["digest"].clone();
    }
    let t = admin.call("token.issue", ask).unwrap();
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": t["token"]})).unwrap();
    (c, t)
}

fn dev_grant(extra: Value) -> Value {
    let mut ask = json!({"label": "k", "kind": "agent", "subject": "k",
        "scopes": ["read", "control"], "ttl_secs": 600, "kube_contexts": ["dev"]});
    for (k, v) in extra.as_object().into_iter().flatten() {
        ask[k] = v.clone();
    }
    ask
}

/// A grant whose action list leaves out pane creation stays refused when a pane action would
/// create the pane for it: nothing is started, for every action and placement.
#[test]
fn a_grant_that_may_not_create_panes_gets_none_from_a_kube_action() {
    for (name, with_pane) in [("noactions-pane", true), ("noactions-empty", false)] {
        let e = env(name);
        if with_pane {
            ok(
                &e.rt,
                "pane.new",
                json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
            );
        }
        let sock = start_daemon(&e);
        let mut admin = Client::connect(&sock).unwrap();
        let (mut agent, _) = connect(&sock, &mut admin, dev_grant(json!({"profile": "mcp"})));
        let before = sessions(&e);
        for tab in [false, true] {
            for (m, p) in pane_calls(tab) {
                let got = agent.call(m, p).map_err(|e| e.to_string());
                assert!(
                    got.as_ref().is_err_and(|e| e.starts_with("denied")),
                    "{name} {m} tab={tab}: {got:?}"
                );
            }
        }
        assert_eq!(sessions(&e), before);
        assert_eq!(started(&e), 0, "{:?}", runs(&e));
        let left = std::fs::read_dir(e.dir.join("state").join("kube"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0, "no front file is left");
        let _ = common::remove_own(&e.dir);
    }
}

/// A limit to particular panes is not lifted by also naming a context, and an expired grant
/// opens nothing.
#[test]
fn a_pane_limit_and_an_expiry_still_apply_to_kube_actions() {
    let e = env("limits");
    ok(
        &e.rt,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let sock = start_daemon(&e);
    let mut admin = Client::connect(&sock).unwrap();
    let (mut agent, _) = connect(
        &sock,
        &mut admin,
        dev_grant(json!({"panes": ["not-this-one"]})),
    );
    for (m, p) in pane_calls(false) {
        let err = agent.call(m, p).unwrap_err().to_string();
        assert!(err.starts_with("denied"), "{m}: {err}");
    }
    let (mut short, _) = connect(&sock, &mut admin, dev_grant(json!({"ttl_secs": 1})));
    thread::sleep(Duration::from_millis(2500));
    for (m, p) in pane_calls(false) {
        assert!(short.call(m, p).is_err(), "{m} after expiry");
    }
    assert_eq!(sessions(&e), 1);
    assert_eq!(started(&e), 0);
    let _ = common::remove_own(&e.dir);
}

/// A person's approval of one call on a context the grant lacks opens that pane.
#[test]
fn a_person_approved_kube_call_opens_its_pane() {
    let e = env("approved");
    ok(
        &e.rt,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let sock = start_daemon(&e);
    let mut admin = Client::connect(&sock).unwrap();
    let (mut agent, _) = connect(
        &sock,
        &mut admin,
        json!({"label": "k", "kind": "agent", "subject": "k",
            "scopes": ["read", "control"], "ttl_secs": 600}),
    );
    let params = json!({"context": "prod", "pod": "web-0"});
    let r = agent
        .call(
            "approval.request",
            json!({"action": "kube.exec_pane", "params": params}),
        )
        .unwrap();
    admin
        .call(
            "request.answer",
            json!({"id": r["request"], "approve": true}),
        )
        .unwrap();
    let ran = agent
        .call(
            "approval.run",
            json!({"approval": r["approval"], "nonce": r["nonce"],
                "action": "kube.exec_pane", "params": params}),
        )
        .unwrap();
    assert!(ran.to_string().contains("\"pane\""), "{ran}");
    wait_for("the program", || pids(&e, "exec").len() == 1);
    let _ = common::remove_own(&e.dir);
}

#[test]
fn a_kube_size_refusal_preserves_the_exact_approval() {
    let e = env("approved-sizing");
    let first = ok(
        &e.rt,
        "pane.new",
        json!({"argv":["/bin/sh", "-c", "sleep 30"]}),
    );
    let sock = start_daemon(&e);
    let mut admin = Client::connect(&sock).unwrap();
    let (mut agent, _) = connect(
        &sock,
        &mut admin,
        json!({"label":"sizing","kind":"agent","subject":"sizing",
            "scopes":["read","control"],"ttl_secs":600}),
    );
    let resize = |admin: &mut Client, cols| {
        admin
            .call(
                "session.resize",
                json!({"session":first["session"],"cols":cols,"rows":24}),
            )
            .unwrap();
    };
    resize(&mut admin, 80);
    for (action, params) in [
        ("kube.open_pane", json!({"context":"prod"})),
        ("kube.exec_pane", json!({"context":"prod","pod":"web-0"})),
    ] {
        let approval = agent
            .call("approval.request", json!({"action":action,"params":params}))
            .unwrap();
        admin
            .call(
                "request.answer",
                json!({"id":approval["request"],"approve":true}),
            )
            .unwrap();
        let run = json!({"approval":approval["approval"],"nonce":approval["nonce"],"action":action,"params":params});
        let refused = agent.call("approval.run", run.clone()).unwrap();
        assert_eq!(refused["spent"], false, "{refused}");
        assert_eq!(
            refused["result"]["placement"],
            json!({"reason":"minimum_size","needed":{"columns":50,"lines":10},
                "available":{"columns":40,"lines":24},"placed":{"kind":"unplaced"}})
        );
        assert_eq!(sessions(&e), 1);
        assert_eq!(started(&e), 0);
        assert!(std::fs::read_dir(e.dir.join("state/kube")).is_ok_and(|d| d.count() == 0));

        resize(&mut admin, 160);
        let ran = agent.call("approval.run", run.clone()).unwrap();
        assert_eq!(ran["spent"], true, "{ran}");
        assert!(ran["result"]["pane"].is_string(), "{ran}");
        if action == "kube.exec_pane" {
            wait_for("the program", || pids(&e, "exec").len() == 1);
        }
        assert!(
            agent
                .call("approval.run", run)
                .unwrap_err()
                .to_string()
                .starts_with("replay")
        );
        admin
            .call(
                "pane.terminate",
                json!({"pane":ran["result"]["pane"],"confirm":true}),
            )
            .unwrap();
        resize(&mut admin, 80);
    }
    let _ = common::remove_own(&e.dir);
}

#[test]
fn only_the_person_opening_a_context_makes_it_recent() {
    let e = env("recent-person");
    let sock = start_daemon(&e);
    let mut admin = Client::connect(&sock).unwrap();
    let (mut agent, _t) = issue(&mut admin, &sock, false);
    let listed = || ok(&e.rt, "kube.contexts", json!({}))["recent"].clone();
    ok(
        &e.rt,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    agent
        .call("kube.logs_pane", json!({"context": "dev", "pod": "web-0"}))
        .unwrap();
    let opened = agent.call("kube.open_pane", json!({"context": "dev", "tab": true}));
    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!(listed(), json!([]));
    ok(
        &e.rt,
        "kube.open_pane",
        json!({"context": "dev", "tab": true}),
    );
    assert_eq!(listed()[0]["context"], "dev");
    let _ = common::remove_own(&e.dir);
}
