//! `token.list` says what each grant reaches on saved hosts and Kubernetes contexts (`remote`).
//! It is held against the gate every call goes through: each grant is presented on a connection,
//! and the caller that connection gets is asked about every action on a host or context.
mod common;

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_client::Client;
use seyal_core::{
    access::{Caller, Trust, target_params},
    policy,
    runtime::{ACTIONS, Runtime},
    server,
};

/// A target no list can name: longer than a grant may hold.
fn unlisted() -> String {
    "u".repeat(129)
}

struct Fixture {
    rt: Arc<Runtime>,
    sock: PathBuf,
    dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = common::unique_dir("grant-reach");
        let rt = Runtime::with_state(Some(dir.join("layout.json")));
        let sock = common::unique_socket("grant-reach");
        let (served, at) = (rt.clone(), sock.clone());
        thread::spawn(move || server::serve_with(served, &at, &[]).unwrap());
        common::wait_ready(&sock);
        Self { rt, sock, dir }
    }

    /// Issues a grant; its id and secret. A `profile` is previewed, then confirmed.
    fn issue(&self, label: &str, extra: Value) -> (String, String) {
        let mut params = json!({"label": label, "kind": "agent", "subject": label,
            "scopes": ["read", "input", "control"], "ttl_secs": 3600});
        for (key, value) in extra.as_object().expect("object") {
            params[key] = value.clone();
        }
        let mut said = self.rt.call("token.issue", params.clone()).expect("issue");
        if said["saved"] == false {
            params["confirm"] = json!(true);
            params["digest"] = said["digest"].clone();
            said = self.rt.call("token.issue", params).expect("confirm");
        }
        (
            said["token_id"].as_str().expect("id").to_owned(),
            said["token"].as_str().expect("secret").to_owned(),
        )
    }

    fn listed(&self, id: &str) -> Value {
        let list = self.rt.call("token.list", json!({})).expect("list");
        let found = list.as_array().expect("array").iter();
        let found = found.into_iter().find(|g| g["token_id"] == id);
        found.expect("listed").clone()
    }

    /// The caller a connection that presents `secret` acts as, from the service's own answer.
    fn caller(&self, secret: &str) -> Option<Caller> {
        let mut c = Client::connect(&self.sock).expect("connect");
        let got = c.call("core.auth", json!({"token": secret})).ok()?;
        let list = |key: &str| -> Option<Vec<String>> {
            serde_json::from_value(got[key].clone()).expect("list")
        };
        Some(Caller {
            trust: Trust::Managed,
            scopes: list("scopes").expect("scopes"),
            sessions: list("sessions"),
            panes: list("panes"),
            hosts: list("hosts"),
            kube_contexts: list("kube_contexts"),
            families: list("families"),
            actions: list("actions"),
            token: Some(got["token_id"].as_str().expect("id").to_owned()),
            approved_for: None,
            remote_grant: None,
        })
    }

    /// What the gate lets `caller` do, in the words of `remote`.
    fn enforced(&self, caller: &Caller) -> Value {
        let mut reach = [(false, false), (false, false)];
        let mut families = [BTreeSet::new(), BTreeSet::new()];
        let mut connects = false;
        for spec in ACTIONS.iter() {
            let targets = target_params(spec.name);
            let Some(at) = targets.iter().find_map(|(_, kind)| match *kind {
                "host" => Some(0),
                "kube_context" => Some(1),
                _ => None,
            }) else {
                continue;
            };
            let passes = |unlisted_target: bool| {
                let mut params = json!({});
                for (param, kind) in &targets {
                    let list = match *kind {
                        "host" => &caller.hosts,
                        "kube_context" => &caller.kube_contexts,
                        "pane" => &caller.panes,
                        _ => &caller.sessions,
                    };
                    let target_of_the_reach = matches!(*kind, "host" | "kube_context");
                    let value = match list.as_ref().and_then(|l| l.first()) {
                        Some(first) if !(unlisted_target && target_of_the_reach) => first.clone(),
                        _ => unlisted(),
                    };
                    params[*param] = json!(value);
                }
                // The gate finds a forward's host from the forward; with none open it is
                // asked as the gate then asks, by host.
                if spec.name == "forward.close" {
                    caller.authorize(spec.name, spec.scope, &params).is_ok()
                } else {
                    self.rt.gate(caller, spec.name, &params).is_ok()
                }
            };
            let (other, named) = (passes(true), passes(false));
            reach[at].0 |= other;
            reach[at].1 |= named;
            if other || named {
                if let Some(family) = policy::family_of(spec.name) {
                    families[at].insert(family.to_owned());
                }
                connects |= matches!(
                    spec.name,
                    "host.connect" | "host.disconnect" | "host.check" | "forward.close"
                );
            }
        }
        let word = |(all, listed): (bool, bool)| match (all, listed) {
            (true, _) => "all",
            (false, true) => "listed",
            _ => "none",
        };
        json!({"hosts": word(reach[0]), "kube_contexts": word(reach[1]),
            "host_families": families[0], "kube_families": families[1],
            "host_connects": connects})
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = common::remove_own(&self.dir);
    }
}

/// `remote` with its family lists in name order, to compare as sets.
fn sorted(mut remote: Value) -> Value {
    for key in ["host_families", "kube_families"] {
        if let Some(list) = remote[key].as_array_mut() {
            list.sort_by_key(|f| f.as_str().map(str::to_owned));
        }
    }
    remote
}

fn spread() -> Vec<(&'static str, Value)> {
    let hosts = json!(["h1", "h2"]);
    let contexts = json!(["staging", "prod"]);
    let mut out = vec![
        ("no limits", json!({})),
        ("hosts only", json!({"hosts": hosts})),
        ("contexts only", json!({"kube_contexts": contexts})),
        ("both", json!({"hosts": hosts, "kube_contexts": contexts})),
        ("panes only", json!({"panes": ["p1"]})),
        ("sessions only", json!({"sessions": ["s1"]})),
        ("panes and hosts", json!({"panes": ["p1"], "hosts": hosts})),
        (
            "a destination as host",
            json!({"hosts": ["ops@db.example"]}),
        ),
        ("read scope", json!({"scopes": ["read"]})),
        (
            "read scope, hosts",
            json!({"scopes": ["read"], "hosts": hosts}),
        ),
        ("input scope", json!({"scopes": ["input"]})),
        ("task scope", json!({"scopes": ["task"]})),
        ("protected", json!({"protected": true})),
        ("only protected family", json!({"families": ["protected"]})),
        ("mcp", json!({"profile": "mcp", "scopes": []})),
        (
            "mcp, hosts",
            json!({"profile": "mcp", "scopes": [], "hosts": hosts}),
        ),
        (
            "mcp, contexts",
            json!({"profile": "mcp", "scopes": [], "kube_contexts": contexts}),
        ),
        (
            "plugin profile",
            json!({"profile": "plugin", "scopes": [], "sessions": ["s1"]}),
        ),
        // The only action list `token.issue` takes without a profile.
        (
            "allowlist",
            json!({"actions": ["remote.open_session"], "scopes": ["read", "control"],
            "hosts": hosts, "panes": ["p1"]}),
        ),
    ];
    for (name, family) in [
        ("exec", "exec"),
        ("open_pane", "open_pane"),
        ("forward", "forward"),
        ("copy", "copy"),
        ("kube.read", "kube.read"),
        ("kube.exec", "kube.exec"),
    ] {
        out.push((name, json!({"families": [family]})));
        out.push((
            name,
            json!({"families": [family], "hosts": hosts, "panes": ["p1"],
            "kube_contexts": contexts}),
        ));
    }
    out
}

#[test]
fn every_grant_says_what_the_gate_lets_it_reach() {
    let fx = Fixture::new();
    let mut wrong = Vec::new();
    for (name, extra) in spread() {
        let (id, secret) = fx.issue(name, extra.clone());
        let caller = fx.caller(&secret).expect("authenticates");
        let said = sorted(fx.listed(&id)["remote"].clone());
        let enforced = sorted(fx.enforced(&caller));
        if said != enforced {
            wrong.push(format!("{name} {extra}: said {said}, gate {enforced}"));
        }
        fx.rt.call("token.revoke", json!({"token_id": id})).unwrap();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Some answers as they must read, so that the comparison above cannot agree on nothing.
#[test]
fn the_reach_of_common_grants_is_what_it_should_be() {
    let fx = Fixture::new();
    let remote = |name: &str, extra: Value| {
        let (id, _) = fx.issue(name, extra);
        fx.listed(&id)["remote"].clone()
    };
    let all = remote("all", json!({}));
    assert_eq!(
        (&all["hosts"], &all["kube_contexts"]),
        (&json!("all"), &json!("all"))
    );
    assert_eq!(
        all["host_families"],
        json!(["exec", "open_pane", "forward", "copy"])
    );
    assert_eq!(
        all["kube_families"],
        json!(["open_pane", "kube.read", "kube.exec"])
    );
    let hosts = remote("hosts", json!({"hosts": ["h1"]}));
    assert_eq!(
        (&hosts["hosts"], &hosts["kube_contexts"]),
        (&json!("listed"), &json!("none"))
    );
    let contexts = remote("contexts", json!({"kube_contexts": ["dev"]}));
    assert_eq!(
        (&contexts["hosts"], &contexts["kube_contexts"]),
        (&json!("none"), &json!("listed"))
    );
    let panes = remote("panes", json!({"panes": ["p1"]}));
    assert_eq!(
        (&panes["hosts"], &panes["kube_contexts"]),
        (&json!("none"), &json!("none"))
    );
    let read = remote("read", json!({"scopes": ["read"]}));
    assert_eq!(
        (&read["host_families"], &read["host_connects"]),
        (&json!([]), &json!(false))
    );
    assert_eq!(read["kube_families"], json!(["kube.read"]));
    // Allowed on a context only, it may still check and connect every host.
    let kube_read = remote("kube read", json!({"families": ["kube.read"]}));
    assert_eq!(kube_read["hosts"], "all");
    assert_eq!(
        (&kube_read["host_families"], &kube_read["host_connects"]),
        (&json!([]), &json!(true))
    );
}

/// Revoked and expired grants reach nothing.
#[test]
fn a_grant_that_has_ended_reaches_nothing() {
    let fx = Fixture::new();
    let none = json!({"hosts": "none", "kube_contexts": "none", "host_families": [],
        "kube_families": [], "host_connects": false});
    let (revoked, secret) = fx.issue("revoked", json!({}));
    fx.rt
        .call("token.revoke", json!({"token_id": revoked}))
        .unwrap();
    assert!(fx.caller(&secret).is_none());
    assert_eq!(fx.listed(&revoked)["remote"], none);
    let (expired, secret) = fx.issue("expired", json!({"ttl_secs": 1}));
    let end = Instant::now() + Duration::from_secs(5);
    while fx.listed(&expired)["active"] == true {
        assert!(Instant::now() < end, "never expired");
        thread::sleep(Duration::from_millis(100));
    }
    assert!(fx.caller(&secret).is_none());
    assert_eq!(fx.listed(&expired)["remote"], none);
}

/// As many grants as can be held, each with its full lists, answer at once and inside a frame.
#[test]
fn the_answer_for_every_grant_a_runtime_holds_is_quick_and_fits() {
    let fx = Fixture::new();
    let many: Vec<String> = (0..64).map(|i| format!("h{i}")).collect();
    for i in 0..256 {
        let extra = match i % 3 {
            0 => json!({}),
            1 => json!({"hosts": many}),
            _ => json!({"kube_contexts": many, "families": ["kube.read"]}),
        };
        fx.issue(&format!("g{i}"), extra);
    }
    let mut c = Client::connect(&fx.sock).expect("connect");
    let from = Instant::now();
    let list = c.call("token.list", json!({})).expect("over the socket");
    let took = from.elapsed();
    assert_eq!(list.as_array().map(Vec::len), Some(256));
    assert!(took < Duration::from_secs(2), "{took:?}");
    println!(
        "token.list of 256 grants: {took:?}, {} bytes",
        list.to_string().len()
    );
}
