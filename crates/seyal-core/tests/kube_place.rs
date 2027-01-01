//! Where a Kubernetes pane is, and changing it for one pane (G1 to G3 of P15): `kube.pane_set`,
//! a switch made in the shell, the label a context carries and `kube.label_context`. A stand-in
//! kubectl and throwaway kubeconfigs only: no cluster, and never the developer's own files.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

/// Prints the `.view` file beside the first KUBECONFIG entry, as `kubectl config view` would.
const FAKE_KUBECTL: &str = "#!/bin/sh\nfirst=\"${KUBECONFIG%%:*}\"\ncat \"$first.view\"\n";

const VIEW: &str = r#"{"kind":"Config","clusters":[{"name":"c","cluster":{}}],"users":[{"name":"u","user":{}}],
    "contexts":[{"name":"dev","context":{"cluster":"c","user":"u","namespace":"team-a"}},
                {"name":"staging","context":{"cluster":"c","user":"u"}},
                {"name":"live","context":{"cluster":"c","user":"u","namespace":"payments"}}],
    "current-context":"dev"}"#;

fn dir(name: &str) -> PathBuf {
    let d = common::unique_dir(&format!("kube-place-{name}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A runtime with the stand-in kubectl, the contexts above and the given config file text.
fn rt(d: &Path, config: &str) -> Arc<Runtime> {
    std::fs::create_dir_all(d.join("state")).unwrap();
    let fake = d.join("kubectl");
    common::write_program(&fake, FAKE_KUBECTL);
    let cfg = d.join("merged.yaml");
    std::fs::write(&cfg, "not read by the stand-in").unwrap();
    std::fs::write(d.join("merged.yaml.view"), VIEW).unwrap();
    let path = d.join("state").join("config.toml");
    std::fs::write(&path, config).unwrap();
    let r = Runtime::with_state(Some(d.join("state").join("layout.json")));
    ok(&r, "config.reload", json!({"path": path}));
    for (key, value) in [
        ("kube.kubectl_path", fake.to_str().unwrap()),
        ("kube.kubeconfig", cfg.to_str().unwrap()),
    ] {
        ok(&r, "settings.set", json!({"key": key, "value": value}));
    }
    r
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn row(r: &Arc<Runtime>, pane: &Value) -> Value {
    ok(r, "panel.state", json!({}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["pane"] == *pane)
        .cloned()
        .unwrap_or_else(|| panic!("no row for {pane}"))
}

/// Types `cmd` and waits until its output `tag` shows, so the prompt is back.
fn run(r: &Arc<Runtime>, session: &str, cmd: &str, tag: &str) {
    ok(
        r,
        "session.type_text",
        json!({"session": session, "text": format!("{cmd}; echo {tag}''-DONE\n")}),
    );
    wait_for(tag, || {
        let read = ok(r, "session.read", json!({"session": session}));
        read["text"]
            .as_str()
            .is_some_and(|t| t.contains(&format!("{tag}-DONE")))
    });
}

fn open(r: &Arc<Runtime>, context: &str) -> Value {
    let pane = ok(
        r,
        "kube.open_pane",
        json!({"context": context, "tab": true}),
    );
    let session = pane["session"].as_str().unwrap().to_owned();
    run(
        r,
        &session,
        "true",
        &format!("UP{}", context.to_uppercase()),
    );
    pane
}

fn shown(r: &Arc<Runtime>, pane: &Value) -> (Value, Value) {
    let kube = ok(r, "kube.pane_context", json!({"pane": pane["pane"]}));
    (kube["context"].clone(), kube["namespace"].clone())
}

const LABELS: &str = "version = 1\n[environments.prod]\ncontexts = [\"live\"]\n[environments.staging]\ncontexts = [\"staging\"]\n";

#[test]
fn one_pane_moves_and_the_others_and_the_kubeconfig_stay() {
    let d = dir("set");
    let r = rt(&d, LABELS);
    ok(&r, "pane.new", json!({"argv": []}));
    let a = open(&r, "dev");
    let b = open(&r, "dev");
    let user_file = std::fs::read(d.join("merged.yaml")).unwrap();

    let moved = ok(
        &r,
        "kube.pane_set",
        json!({"pane": a["pane"], "context": "live", "namespace": "checkout"}),
    );
    assert_eq!(
        (moved["context"].as_str(), moved["namespace"].as_str()),
        (Some("live"), Some("checkout"))
    );
    assert_eq!(moved["environment"]["name"], "prod");
    assert_eq!(shown(&r, &a), (json!("live"), json!("checkout")));
    assert_eq!(
        row(&r, &a["pane"])["kube"],
        json!({"context": "live", "namespace": "checkout"})
    );
    assert_eq!(row(&r, &a["pane"])["environment"]["name"], "prod");
    assert_eq!(row(&r, &a["pane"])["environment"]["protected"], true);
    // The other pane and the user's own file are untouched.
    assert_eq!(shown(&r, &b), (json!("dev"), json!("team-a")));
    assert_eq!(row(&r, &b["pane"]).get("environment"), None);
    assert_eq!(std::fs::read(d.join("merged.yaml")).unwrap(), user_file);

    // A namespace alone keeps the context.
    ok(
        &r,
        "kube.pane_set",
        json!({"pane": a["pane"], "namespace": "default"}),
    );
    assert_eq!(shown(&r, &a), (json!("live"), json!("default")));
    // A context alone takes that context's own namespace.
    ok(
        &r,
        "kube.pane_set",
        json!({"pane": a["pane"], "context": "dev"}),
    );
    assert_eq!(shown(&r, &a), (json!("dev"), json!("team-a")));
    assert_eq!(row(&r, &a["pane"]).get("environment"), None);

    for bad in [
        json!({"pane": a["pane"]}),
        json!({"pane": a["pane"], "context": "nowhere"}),
        json!({"pane": a["pane"], "namespace": "Not A Name"}),
        json!({"pane": "p-none", "context": "dev"}),
    ] {
        assert!(r.call("kube.pane_set", bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn a_pane_with_a_program_running_is_not_changed_and_says_so() {
    let d = dir("busy");
    let r = rt(&d, LABELS);
    ok(&r, "pane.new", json!({"argv": []}));
    let a = open(&r, "dev");
    let session = a["session"].as_str().unwrap();
    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "sleep 30\n"}),
    );
    wait_for("the program in front", || {
        ok(&r, "kube.pane_context", json!({"pane": a["pane"]}))["source"] == "unknown"
    });
    let e = r
        .call(
            "kube.pane_set",
            json!({"pane": a["pane"], "context": "live"}),
        )
        .unwrap_err();
    assert!(e.message.contains("program is running"), "{}", e.message);
    let front = std::fs::read_to_string(a["kubeconfig_front"].as_str().unwrap()).unwrap();
    assert!(
        front.contains("\"current-context\": \"dev\""),
        "nothing was written: {front}"
    );
    // A pane that no kube.open_pane opened has no file of its own to change.
    let plain = ok(&r, "pane.new", json!({"argv": []}));
    let e = r
        .call(
            "kube.pane_set",
            json!({"pane": plain["pane"], "context": "live"}),
        )
        .unwrap_err();
    assert!(e.message.contains("open a new pane"), "{}", e.message);
}

/// What kubectl leaves after `config use-context` and `set-context --current`.
fn as_kubectl_leaves(context: &str) -> String {
    format!(
        "apiVersion: v1\ncontexts:\n- context:\n    cluster: c\n    namespace: team-a\n    user: u\n  name: dev\ncurrent-context: {context}\nkind: Config\n"
    )
}

#[test]
fn a_switch_in_the_shell_moves_the_name_and_the_label_and_an_unknown_place_is_protected() {
    let d = dir("shell");
    let r = rt(&d, LABELS);
    ok(&r, "pane.new", json!({"argv": []}));
    let a = open(&r, "dev");
    let session = a["session"].as_str().unwrap();
    assert_eq!(row(&r, &a["pane"]).get("environment"), None);

    let front = PathBuf::from(a["kubeconfig_front"].as_str().unwrap());
    std::fs::write(&front, as_kubectl_leaves("live")).unwrap();
    run(&r, session, "true", "SWITCHED");
    wait_for("the new place in the row", || {
        row(&r, &a["pane"])["place"]["context"] == "live"
    });
    let now = row(&r, &a["pane"]);
    assert_eq!(
        now["kube"],
        json!({"changed": true}),
        "the raw record is as it was"
    );
    assert_eq!(now["environment"]["name"], "prod");
    assert_eq!(now["environment"]["protected"], true);
    assert_eq!(now.get("protected_until_known"), None);
    // Back to a context with no label: the label goes with it.
    std::fs::write(&front, as_kubectl_leaves("staging")).unwrap();
    wait_for("staging", || {
        row(&r, &a["pane"])["environment"]["name"] == "staging"
    });

    // The shell leaves the file: no place is known, and the pane counts as protected.
    let before = row(&r, &a["pane"]);
    assert_eq!(before.get("protected_until_known"), None);
    run(
        &r,
        session,
        "KEEP=$KUBECONFIG; export KUBECONFIG=/tmp/seyal-p15-elsewhere",
        "LEFT",
    );
    wait_for("protected until known", || {
        row(&r, &a["pane"])["protected_until_known"] == true
    });
    assert_eq!(row(&r, &a["pane"]).get("place"), None);
    run(&r, session, "export KUBECONFIG=$KEEP", "BACK");
    wait_for("the place again", || {
        row(&r, &a["pane"]).get("protected_until_known").is_none()
            && row(&r, &a["pane"])["place"]["context"] == "staging"
    });
}

#[test]
fn a_context_is_labelled_once_for_every_pane_and_it_survives_a_restart() {
    let d = dir("label");
    // The one config file of this test process (the harness sets it): only this test edits it.
    let file = PathBuf::from(std::env::var_os("SEYAL_CONFIG").expect("common sets SEYAL_CONFIG"));
    let r = rt(&d, "version = 1\n");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "version = 1\n# mine\n").unwrap();
    ok(&r, "config.reload", json!({}));
    ok(&r, "pane.new", json!({"argv": []}));
    let a = open(&r, "dev");
    let b = open(&r, "dev");
    let other = open(&r, "staging");
    assert_eq!(row(&r, &a["pane"]).get("environment"), None);

    let done = ok(
        &r,
        "kube.label_context",
        json!({"context": "dev", "environment": "prod"}),
    );
    assert_eq!(done["environment"]["name"], "prod");
    for pane in [&a, &b] {
        let now = row(&r, &pane["pane"]);
        assert_eq!(
            (
                now["environment"]["name"].as_str(),
                now["environment"]["protected"].as_bool()
            ),
            (Some("prod"), Some(true))
        );
    }
    assert_eq!(
        row(&r, &other["pane"]).get("environment"),
        None,
        "the other context is not labelled"
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("# mine"),
        "the person's own lines stay: {text}"
    );
    assert!(
        text.contains("[environments.prod]") && text.contains("\"dev\""),
        "{text}"
    );

    // A restart reads the same file.
    drop((a, b, other));
    let again = Runtime::with_state(Some(d.join("state").join("layout.json")));
    ok(&again, "config.reload", json!({}));
    let labels = ok(&again, "connections.environments", json!({}));
    let prod = labels["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "prod")
        .unwrap();
    assert_eq!(prod["contexts"], json!(["dev"]));

    // Moving it to another label takes it off the first; null removes it.
    ok(
        &r,
        "kube.label_context",
        json!({"context": "dev", "environment": "staging"}),
    );
    let text = std::fs::read_to_string(&file).unwrap();
    let parsed: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(
        parsed["environments"]["prod"]["contexts"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        parsed["environments"]["staging"]["contexts"][0].as_str(),
        Some("dev")
    );
    let none = ok(
        &r,
        "kube.label_context",
        json!({"context": "dev", "environment": null}),
    );
    assert_eq!(none["environment"], Value::Null);
    assert!(
        r.call(
            "kube.label_context",
            json!({"context": "dev", "environment": "nope"})
        )
        .is_err()
    );
    assert!(
        r.call(
            "kube.label_context",
            json!({"context": "", "environment": "prod"})
        )
        .is_err()
    );
}
