//! `token.list` says what each grant reaches on saved hosts, ssh destinations and Kubernetes
//! contexts (`remote`). It is held against real calls: each grant is presented on a connection,
//! and a phrase the Agent Access page prints from the answer is true exactly when a call of it is
//! let through.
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
use seyal_core::{runtime::Runtime, server};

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

    /// Whether a connection that presents `secret` is let in.
    fn authenticates(&self, secret: &str) -> bool {
        let mut c = Client::connect(&self.sock).expect("connect");
        c.call("core.auth", json!({"token": secret})).is_ok()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = common::remove_own(&self.dir);
    }
}

/// Some answers as they must read, so that the oracle below cannot agree on nothing.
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
        all["host_can"],
        json!(["exec", "forward", "copy", "connect", "edit"])
    );
    assert_eq!(
        all["kube_can"],
        json!([
            "pods",
            "namespaces",
            "logs",
            "exec",
            "port_forward",
            "open_pane"
        ])
    );
    assert_eq!(
        all["destination_can"],
        json!(["exec", "open_pane", "files"])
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
    // Limited to a context, a grant cannot make the pane the other actions open.
    assert_eq!(contexts["kube_can"], json!(["pods", "namespaces"]));
    let read = remote("read", json!({"scopes": ["read"]}));
    assert_eq!(
        (&read["host_can"], &read["kube_can"]),
        (&json!([]), &json!(["pods", "namespaces"]))
    );
    // Allowed on a context only, it may still check and connect every host.
    let kube_read = remote("kube read", json!({"families": ["kube.read"]}));
    assert_eq!(kube_read["hosts"], "all");
    assert_eq!(kube_read["host_can"], json!(["connect"]));
}

/// Revoked and expired grants reach nothing.
#[test]
fn a_grant_that_has_ended_reaches_nothing() {
    let fx = Fixture::new();
    let none = json!({"hosts": "none", "kube_contexts": "none", "host_can": [], "kube_can": [],
        "destination_can": [], "destinations": []});
    let (revoked, secret) = fx.issue("revoked", json!({}));
    fx.rt
        .call("token.revoke", json!({"token_id": revoked}))
        .unwrap();
    assert!(!fx.authenticates(&secret));
    assert_eq!(fx.listed(&revoked)["remote"], none);
    let (expired, secret) = fx.issue("expired", json!({"ttl_secs": 1}));
    let end = Instant::now() + Duration::from_secs(5);
    while fx.listed(&expired)["active"] == true {
        assert!(Instant::now() < end, "never expired");
        thread::sleep(Duration::from_millis(100));
    }
    assert!(!fx.authenticates(&secret));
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

// ---------------------------------------------------------------- the oracle

/// The codes that mean a call was not let through.
const REFUSED: [&str; 4] = ["denied", "missing_scope", "protected_target", "unsupported"];

fn write_exec(path: &std::path::Path, script: &str) {
    common::write_program(path, script);
}

/// A daemon with stand-ins for ssh and kubectl: saved hosts `h1`, `h2` and the protected `h3`,
/// contexts `dev`, `qa` and the protected `prod-eu`, two panes, and a folder files may use.
struct World {
    fx: Fixture,
    panes: [String; 2],
}

impl World {
    fn new() -> Self {
        static SSH: std::sync::Once = std::sync::Once::new();
        let bin = common::root().join("oracle-bin");
        SSH.call_once(|| {
            std::fs::create_dir_all(&bin).unwrap();
            // `-G` is how an import asks for an alias's settings.
            write_exec(
                &bin.join("ssh"),
                "#!/bin/sh\ncase \" $* \" in *\" -G \"*) printf 'hostname db.example\\nuser ops\\nport 22\\n' ;; esac\nexit 0\n",
            );
            write_exec(
                &bin.join("kubectl"),
                "#!/bin/sh\ncase \" $* \" in\n  *\" config view \"*) echo '{\"contexts\":[\
                 {\"name\":\"dev\",\"context\":{\"cluster\":\"c\",\"user\":\"u\"}},\
                 {\"name\":\"qa\",\"context\":{\"cluster\":\"c\",\"user\":\"u\"}},\
                 {\"name\":\"prod-eu\",\"context\":{\"cluster\":\"c\",\"user\":\"u\"}}]}' ;;\n  \
                 *) echo '{\"items\":[]}' ;;\nesac\n",
            );
            common::use_ssh(&bin.join("ssh"));
        });
        let fx = Fixture::new();
        let rt = &fx.rt;
        let ok = |method: &str, params: Value| {
            rt.call(method, params)
                .unwrap_or_else(|e| panic!("{method}: {} {}", e.code, e.message))
        };
        let kubectl = bin.join("kubectl");
        ok(
            "settings.set",
            json!({"key": "kube.kubectl_path", "value": kubectl}),
        );
        std::fs::write(fx.dir.join("kubeconfig"), "unread").unwrap();
        ok(
            "settings.set",
            json!({"key": "kube.kubeconfig", "value": fx.dir.join("kubeconfig")}),
        );
        let config = fx.dir.join("config.toml");
        std::fs::write(
            &config,
            "version = 1\n[environments.prod]\ncontexts = [\"prod-eu\"]\n",
        )
        .unwrap();
        ok("config.reload", json!({"path": config}));
        for (label, host, label_of) in [
            ("one", "one.example", None),
            ("two", "two.example", None),
            ("three", "three.example", Some("prod")),
        ] {
            let mut params = json!({"label": label, "host": host, "user": "ops",
                "managed_control": false});
            if let Some(environment) = label_of {
                params["environment"] = json!(environment);
            }
            ok("host.add", params);
        }
        std::fs::create_dir_all(fx.dir.join("files")).unwrap();
        std::fs::write(fx.dir.join("files/up"), "x").unwrap();
        ok("files.roots", json!({"set": [fx.dir.join("files")]}));
        let workspace =
            ok("workspace.create", json!({"name": "w2", "focus": true}))["workspace"].clone();
        let tab = ok(
            "tab.create",
            json!({"workspace": workspace, "argv": ["/bin/cat"]}),
        );
        let first = tab["pane"].as_str().unwrap().to_owned();
        let split = ok(
            "pane.split",
            json!({"pane": first, "dir": "right", "argv": ["/bin/cat"]}),
        );
        let second = split["pane"].as_str().unwrap().to_owned();
        Self {
            fx,
            panes: [first, second],
        }
    }

    /// One call as the grant's connection makes it, from the listed pane; true unless refused.
    /// Panes the call opened are closed again.
    fn lets(&self, c: &mut Client, method: &str, params: Value) -> bool {
        let rt = &self.fx.rt;
        rt.call("pane.reveal", json!({"pane": self.panes[0]}))
            .unwrap();
        let panes = || -> BTreeSet<String> {
            let tree = rt.call("layout.get", json!({})).unwrap().to_string();
            tree.split('"')
                .filter(|w| {
                    w.len() > 1 && w.starts_with('p') && w[1..].bytes().all(|b| b.is_ascii_digit())
                })
                .map(str::to_owned)
                .collect()
        };
        let before = panes();
        let said = c.call(method, params);
        let opened: Vec<String> = panes().difference(&before).cloned().collect();
        for pane in &opened {
            let _ = rt.call("pane.terminate", json!({"pane": pane}));
        }
        let ran = match said {
            Ok(_) => true,
            Err(seyal_client::ClientError::Service(e)) => !REFUSED.contains(&e.code.as_str()),
            Err(e) => panic!("{method}: {e}"),
        };
        assert!(
            ran || opened.is_empty(),
            "{method} was refused and opened a pane"
        );
        ran
    }

    /// Whether the grant's connection can do the thing a phrase of the page names, on `target`
    /// (a saved host id, a context, or an ssh destination).
    fn does(&self, secret: &str, phrase: &str, target: &str) -> bool {
        let mut c = Client::connect(&self.fx.sock).expect("connect");
        c.call("core.auth", json!({"token": secret})).expect("auth");
        let pane = &self.panes[0];
        let up = self.fx.dir.join("files/up");
        let down = self
            .fx
            .dir
            .join(format!("files/down-{}", common::unique_id()));
        let host = json!({"host_id": target});
        let with = |extra: Value| {
            let mut all = host.clone();
            for (key, value) in extra.as_object().unwrap() {
                all[key] = value.clone();
            }
            all
        };
        // A pane action opens a split of the listed pane, or a tab.
        let placed = |params: Value| {
            let mut split = params.clone();
            split["dir"] = json!("right");
            let mut tab = params;
            tab["tab"] = json!(true);
            [split, tab]
        };
        let calls: Vec<(&str, Value)> = match phrase {
            "host: run commands" => vec![
                ("host.exec", with(json!({"command": "true"}))),
                ("host.api", with(json!({"method": "core.info"}))),
            ],
            "host: open panes" => vec![(
                "remote.open_session",
                with(json!({"pane": pane, "placement": "split"})),
            )],
            "host: use forwards" => vec![
                (
                    "forward.open",
                    with(json!({"direction": "local", "listen_port": 47311, "target_port": 80})),
                ),
                (
                    "forward.socket",
                    with(json!({"remote_socket": "/tmp/s.sock"})),
                ),
            ],
            "host: copy files" => vec![
                (
                    "host.copy_to",
                    with(json!({"local_path": up, "remote_path": "/tmp/x"})),
                ),
                (
                    "host.copy_from",
                    with(json!({"remote_path": "/tmp/x", "local_path": down})),
                ),
            ],
            "host: connect" => vec![("host.connect", host.clone()), ("host.check", host.clone())],
            "host: change or remove" => vec![
                ("host.edit", with(json!({"tags": ["t"]}))),
                ("host.remove", with(json!({"not_a_parameter": true}))),
            ],
            "context: list pods" => vec![("kube.pods", json!({"context": target}))],
            "context: list namespaces" => vec![("kube.namespaces", json!({"context": target}))],
            "context: look at logs" => placed(json!({"context": target, "pod": "p"}))
                .map(|p| ("kube.logs_pane", p))
                .to_vec(),
            "context: run commands" => placed(json!({"context": target, "pod": "p"}))
                .map(|p| ("kube.exec_pane", p))
                .to_vec(),
            "context: forward ports" => {
                placed(json!({"context": target, "target": "pod/p", "ports": ["8080:80"]}))
                    .map(|p| ("kube.port_forward", p))
                    .to_vec()
            }
            "context: open panes" => placed(json!({"context": target}))
                .map(|p| ("kube.open_pane", p))
                .to_vec(),
            "destination: run commands" => {
                vec![("remote.exec", json!({"host": target, "command": "true"}))]
            }
            "destination: open sessions" => vec![("remote.session", json!({"host": target}))],
            "destination: read and write files" => vec![
                (
                    "remote.read_file",
                    json!({"host": target, "path": "/tmp/x"}),
                ),
                (
                    "remote.write_file",
                    json!({"host": target, "path": "/tmp/x", "text": "x"}),
                ),
            ],
            other => panic!("no phrase {other}"),
        };
        // Every one is made: a phrase is true when any way of doing it runs.
        let let_through: Vec<bool> = calls
            .into_iter()
            .map(|(method, params)| self.lets(&mut c, method, params))
            .collect();
        let_through.contains(&true)
    }
}

const HOST_PHRASES: [&str; 6] = [
    "host: run commands",
    "host: open panes",
    "host: use forwards",
    "host: copy files",
    "host: connect",
    "host: change or remove",
];
const CONTEXT_PHRASES: [&str; 6] = [
    "context: list pods",
    "context: list namespaces",
    "context: look at logs",
    "context: run commands",
    "context: forward ports",
    "context: open panes",
];
const DESTINATION_PHRASES: [&str; 3] = [
    "destination: run commands",
    "destination: open sessions",
    "destination: read and write files",
];

/// The phrases the page prints from `remote`.
fn claimed(remote: &Value) -> BTreeSet<&'static str> {
    let has = |key: &str, word: &str| {
        remote[key]
            .as_array()
            .is_some_and(|all| all.iter().any(|w| w == word))
    };
    let table: [(&str, &str, &str); 15] = [
        ("host_can", "exec", "host: run commands"),
        ("host_can", "open_pane", "host: open panes"),
        ("host_can", "forward", "host: use forwards"),
        ("host_can", "copy", "host: copy files"),
        ("host_can", "connect", "host: connect"),
        ("host_can", "edit", "host: change or remove"),
        ("kube_can", "pods", "context: list pods"),
        ("kube_can", "namespaces", "context: list namespaces"),
        ("kube_can", "logs", "context: look at logs"),
        ("kube_can", "exec", "context: run commands"),
        ("kube_can", "port_forward", "context: forward ports"),
        ("kube_can", "open_pane", "context: open panes"),
        ("destination_can", "exec", "destination: run commands"),
        ("destination_can", "open_pane", "destination: open sessions"),
        (
            "destination_can",
            "files",
            "destination: read and write files",
        ),
    ];
    table
        .iter()
        .filter(|(key, word, _)| has(key, word))
        .map(|(.., phrase)| *phrase)
        .collect()
}

fn oracle_spread(panes: &[String; 2]) -> Vec<(String, Value)> {
    let hosts = json!(["h1"]);
    let contexts = json!(["dev"]);
    let dest = "ops@db.example";
    let pane = json!([panes[0]]);
    let mut out: Vec<(&str, Value)> = vec![
        ("no limits", json!({})),
        ("hosts only", json!({"hosts": hosts})),
        ("contexts only", json!({"kube_contexts": contexts})),
        ("hosts and panes", json!({"hosts": hosts, "panes": pane})),
        (
            "contexts and panes",
            json!({"kube_contexts": contexts, "panes": pane}),
        ),
        ("a destination", json!({"hosts": [dest]})),
        ("both", json!({"hosts": hosts, "kube_contexts": contexts})),
        ("panes only", json!({"panes": pane})),
        ("sessions only", json!({"sessions": ["s1"]})),
        ("an id never used", json!({"hosts": ["h42"]})),
        ("a removed id", json!({"hosts": ["h4"]})),
        (
            "an id never used, mcp",
            json!({"profile": "mcp", "scopes": [], "hosts": ["h42"]}),
        ),
        ("input scope", json!({"scopes": ["input"]})),
        ("task scope", json!({"scopes": ["task"]})),
        ("only protected family", json!({"families": ["protected"]})),
        (
            "plugin profile",
            json!({"profile": "plugin", "scopes": [], "sessions": ["s1"]}),
        ),
        ("read scope", json!({"scopes": ["read"]})),
        ("protected", json!({"protected": true})),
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
            "one action",
            json!({"actions": ["remote.open_session"], "scopes": ["read", "control"],
                "hosts": hosts, "panes": pane}),
        ),
    ];
    for family in [
        "exec",
        "open_pane",
        "forward",
        "copy",
        "kube.read",
        "kube.exec",
    ] {
        out.push((family, json!({"families": [family]})));
        out.push((
            family,
            json!({"families": [family], "hosts": ["h1", dest], "kube_contexts": contexts,
                "panes": pane}),
        ));
    }
    out.into_iter()
        .map(|(name, extra)| (format!("{name} {extra}"), extra))
        .collect()
}

/// A phrase is on the page exactly when the service lets such a call through, on the target the
/// grant names and on another one.
#[test]
fn every_phrase_is_what_the_service_lets_the_grant_do() {
    let world = World::new();
    // `h4` is saved, then removed.
    let gone = json!({"label": "gone", "host": "gone.example", "managed_control": false});
    world.fx.rt.call("host.add", gone).unwrap();
    let gone = json!({"host_id": "h4"});
    world.fx.rt.call("host.remove", gone).unwrap();
    let mut wrong = Vec::new();
    for (name, extra) in oracle_spread(&world.panes) {
        let (id, secret) = world
            .fx
            .issue(&format!("g{}", common::unique_id()), extra.clone());
        let remote = world.fx.listed(&id)["remote"].clone();
        let claims = claimed(&remote);
        let named = |list: &str| -> Vec<String> {
            extra[list]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        };
        // Each kind of target: its reach, the phrases, a target the grant names (or any, when
        // it reaches all) and one it does not.
        let saved: Vec<String> = named("hosts")
            .into_iter()
            .filter(|h| h.starts_with('h'))
            .collect();
        let destinations: Vec<String> = named("hosts")
            .into_iter()
            .filter(|h| h.contains('@') || h.starts_with('h'))
            .collect();
        // What reaches a destination says which, an id-shaped name as the literal it is.
        let listed_literal = remote["destinations"].as_array().is_some_and(|all| {
            all.iter()
                .any(|d| d["literal"] == true && saved.iter().any(|h| d["to"] == h.as_str()))
        });
        let reaches = !remote["destination_can"].as_array().unwrap().is_empty();
        if !saved.is_empty() && listed_literal != reaches {
            wrong.push(format!("{name}: literal {listed_literal}: {remote}"));
        }
        let all = remote["hosts"] == "all";
        let kube_all = remote["kube_contexts"] == "all";
        let kinds: [(&[&str], Vec<String>, bool, &str); 3] = [
            (&HOST_PHRASES, saved, all, "h2"),
            (&CONTEXT_PHRASES, named("kube_contexts"), kube_all, "qa"),
            (&DESTINATION_PHRASES, destinations, all, "ops@other.example"),
        ];
        for (phrases, listed, every, other) in kinds {
            for phrase in phrases {
                let claim = claims.contains(phrase);
                let mut targets = Vec::new();
                // On a named target (or any, under "all") a phrase is true exactly when it runs.
                match listed.first() {
                    Some(first) => targets.push((first.clone(), claim)),
                    None if every => targets.push((other.to_owned(), claim)),
                    None => targets.push((other.to_owned(), false)),
                }
                if !listed.is_empty() {
                    targets.push((other.to_owned(), claim && every));
                }
                for (target, want) in targets {
                    if world.does(&secret, phrase, &target) != want {
                        wrong.push(format!("{name}: \"{phrase}\" on {target}: said {want}"));
                    }
                }
            }
        }
        world
            .fx
            .rt
            .call("token.revoke", json!({"token_id": id}))
            .unwrap();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The words for protected targets: what is refused there to a grant without them.
#[test]
fn the_words_for_protected_targets_are_what_is_refused_there() {
    let world = World::new();
    let (_, secret) = world.fx.issue("plain", json!({}));
    let runs = |method: &str, params: Value| {
        let mut c = Client::connect(&world.fx.sock).expect("connect");
        c.call("core.auth", json!({"token": secret})).expect("auth");
        world.lets(&mut c, method, params)
    };
    // "commands" and "uploads" not on Protected; downloads, panes and forwards are.
    assert!(!world.does(&secret, "host: run commands", "h3"));
    let up = world.fx.dir.join("files/up");
    let down = world.fx.dir.join("files/down-protected");
    assert!(!runs(
        "host.copy_to",
        json!({"host_id": "h3", "local_path": up, "remote_path": "/t"})
    ));
    assert!(runs(
        "host.copy_from",
        json!({"host_id": "h3", "remote_path": "/t", "local_path": down})
    ));
    assert!(world.does(&secret, "host: use forwards", "h3"));
    // "pods" not on Protected: every pod action, but not a pane on the context.
    for phrase in CONTEXT_PHRASES {
        let want = phrase == "context: open panes";
        assert_eq!(world.does(&secret, phrase, "prod-eu"), want, "{phrase}");
    }
    // A destination that is the protected host: no commands, no writing; reading runs.
    let to = "ops@three.example";
    assert!(!world.does(&secret, "destination: run commands", to));
    assert!(!runs(
        "remote.write_file",
        json!({"host": to, "path": "/t", "text": "x"})
    ));
    assert!(runs("remote.read_file", json!({"host": to, "path": "/t"})));
}

/// A destination says which saved hosts are on the machine it names (`host_ids`), which of those
/// it names as they are saved (`own_ids`), and whether it is protected now: exactly then it is
/// refused commands and writing, whoever the user and however the machine is written.
#[test]
fn a_destination_says_whether_it_is_protected() {
    let world = World::new();
    let ok = |method: &str, params: Value| {
        world
            .fx
            .rt
            .call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e:?}"))
    };
    // `h4` is saved without a user; `h5` is an imported alias of db.example, user ops.
    ok(
        "host.add",
        json!({"label": "plain", "host": "plain.example", "managed_control": false}),
    );
    let config = world.fx.dir.join("ssh_config");
    std::fs::write(&config, "Host prod-db\n  HostName db.example\n  User ops\n").unwrap();
    ok(
        "host.import_ssh_config",
        json!({"path": config, "select": ["prod-db"], "confirm": true}),
    );
    // The destination, its saved hosts, those it names as saved, and whether it is protected.
    let cases: [(&str, &[&str], &[&str], bool); 13] = [
        ("ops@plain.example", &["h4"], &[], false),
        // An imported alias saves no user: its ssh config has it.
        ("ops@db.example", &["h5"], &[], false),
        ("ops@prod-db", &["h5"], &[], false),
        ("db.example", &["h5"], &["h5"], false),
        ("prod-db", &["h5"], &["h5"], false),
        ("root@one.example", &["h1"], &[], false),
        ("root@three.example", &["h3"], &[], true),
        ("ops@one.example", &["h1"], &["h1"], false),
        ("other@three.example", &["h3"], &[], true),
        ("three.example", &["h3"], &["h3"], true),
        ("OPS@THREE.example.", &["h3"], &[], true),
        ("ops@three.example", &["h3"], &["h3"], true),
        // No saved host's machine.
        ("ops@build.example", &[], &[], false),
    ];
    let all: Vec<&str> = cases.iter().map(|c| c.0).collect();
    let (id, secret) = world.fx.issue("to", json!({"hosts": all}));
    let listed = || -> Vec<Value> {
        let remote = world.fx.listed(&id)["remote"].clone();
        remote["destinations"].as_array().expect("listed").clone()
    };
    let said = listed();
    assert_eq!(said.len(), cases.len(), "{said:?}");
    for (to, hosts, own, protected) in cases {
        let found = said.iter().find(|d| d["to"] == to).expect(to);
        assert_eq!(
            found,
            &json!({"to": to, "host_ids": hosts, "own_ids": own, "protected": protected}),
        );
        let mut c = Client::connect(&world.fx.sock).expect("connect");
        c.call("core.auth", json!({"token": secret})).expect("auth");
        let commands = world.does(&secret, "destination: run commands", to);
        let write = json!({"host": to, "path": "/t", "text": "x"});
        let writes = world.lets(&mut c, "remote.write_file", write);
        let read = world.lets(
            &mut c,
            "remote.read_file",
            json!({"host": to, "path": "/t"}),
        );
        assert_eq!(
            (commands, writes, read),
            (!protected, !protected, true),
            "{to}"
        );
    }
    // The switch off: nothing is protected, and it says so.
    ok(
        "settings.set",
        json!({"key": "connections.protection", "value": false}),
    );
    assert!(
        listed().iter().all(|d| d["protected"] == false),
        "{:?}",
        listed()
    );
}

/// Every saved host on a machine is one its destination is on.
#[test]
fn a_destination_is_on_every_saved_host_of_its_machine() {
    let world = World::new();
    world
        .fx
        .rt
        .call(
            "host.add",
            json!({"label": "one again", "host": "One.Example", "user": "root",
                "managed_control": false}),
        )
        .expect("added");
    let (id, _) = world.fx.issue("to", json!({"hosts": ["root@one.example"]}));
    let found = world.fx.listed(&id)["remote"]["destinations"][0].clone();
    assert_eq!(
        (&found["host_ids"], &found["own_ids"]),
        (&json!(["h1", "h4"]), &json!([]))
    );
}

/// The answer for as many grants as can be held, each with destinations of a real size.
#[test]
fn destinations_for_every_grant_are_quick_and_fit() {
    let world = World::new();
    for i in 0..250 {
        let to: Vec<String> = (0..8)
            .map(|n| format!("deploy@build-{i}-{n}.internal.example.com"))
            .collect();
        world.fx.issue(&format!("g{i}"), json!({"hosts": to}));
    }
    let mut c = Client::connect(&world.fx.sock).expect("connect");
    let from = Instant::now();
    let list = c.call("token.list", json!({})).expect("over the socket");
    let took = from.elapsed();
    // Beside them are the panes' own credentials.
    let grants = list.as_array().expect("list").iter();
    let named = grants
        .filter(|g| g["remote"]["destinations"].as_array().map(Vec::len) == Some(8))
        .count();
    assert_eq!(named, 250);
    assert!(took < Duration::from_secs(2), "{took:?}");
    println!(
        "token.list with destinations: {took:?}, {} bytes",
        list.to_string().len()
    );
}
