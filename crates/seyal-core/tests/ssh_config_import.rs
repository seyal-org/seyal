//! #447: importing saved hosts from an OpenSSH client config and exporting them back.
//!
//! Runs the real local `ssh -G` through a wrapper (SEYAL_SSH, set only for a child run of each test) that logs every call and refuses
//! anything but `-G`, so a connection attempt fails the test instead of reaching a network.
//! Fixtures name their includes with absolute paths (`@DIR@`), so ssh never reads the developer's
//! own `~/.ssh`. Skipped (visibly) when no `ssh` is installed.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn real_ssh() -> Option<PathBuf> {
    ["/usr/bin", "/bin", "/usr/local/bin", "/opt/homebrew/bin"]
        .iter()
        .map(|d| Path::new(d).join("ssh"))
        .find(|p| p.exists())
}

/// The wrapper's directory, or `None` (test skipped) without ssh.
fn wrapper() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let ssh = real_ssh()?;
        let d = std::env::temp_dir().join(format!("syimp-{}", std::process::id()));
        let _ = common::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        let body = format!(
            "#!/bin/sh\necho \"$*\" >> \"{log}\"\n[ \"$1\" = \"-G\" ] || {{ echo 'only ssh -G may run in this test' >&2; exit 97; }}\nexec {ssh} \"$@\"\n",
            log = d.join("log").display(),
            ssh = ssh.display()
        );
        let w = d.join("ssh");
        crate::common::write_program(&w, body);
        Some(d)
    })
    .as_deref()
}

/// Runs test `name` again in a child process whose SEYAL_SSH is the wrapper (this process's
/// environment is never changed). Returns the wrapper directory inside that child, `None` in the
/// parent (which has asserted the child passed) or when ssh is missing.
fn under_wrapper(name: &str) -> Option<PathBuf> {
    if let Ok(d) = std::env::var("SYIMP_WRAPPER_DIR") {
        return Some(PathBuf::from(d));
    }
    let Some(d) = wrapper() else {
        common::skipped("ssh is not installed");
        return None;
    };
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env("SEYAL_SSH", d.join("ssh"))
        .env("SYIMP_WRAPPER_DIR", d)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
    None
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ssh_config")
}

/// Copies fixture `name` into a private directory, with `@DIR@` replaced by that directory.
fn stage(name: &str, into: &Path) -> PathBuf {
    let dst = into.join(name);
    copy_tree(&fixtures().join(name), &dst, &dst);
    dst.join("config")
}

fn copy_tree(src: &Path, dst: &Path, root: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap().flatten() {
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &to, root);
        } else {
            let text = std::fs::read(e.path()).unwrap();
            let text = String::from_utf8(text)
                .unwrap()
                .replace("@DIR@", &root.display().to_string());
            std::fs::write(to, text).unwrap();
        }
    }
}

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("syimp-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn by_alias<'a>(v: &'a Value, alias: &str) -> &'a Value {
    v["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["alias"] == alias)
        .unwrap_or_else(|| panic!("no candidate {alias} in {v:#}"))
}

fn statuses(v: &Value) -> Vec<(String, String)> {
    v["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["alias"].as_str().unwrap().to_string(),
                c["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// (fixture, aliases expected to import as new, aliases expected to be reported, patterns skipped)
const CORPUS: &[(&str, &[&str], &[&str], usize)] = &[
    ("01-basic", &["nas", "build", "pi"], &[], 0),
    (
        "02-include-glob",
        &["work-api", "work-db", "laptop"],
        &[],
        0,
    ),
    ("03-include-chain", &["mid", "deep", "top"], &[], 0),
    (
        "04-wildcards",
        &["bastion", "app1.internal", "app2.internal"],
        &[],
        3,
    ),
    ("05-match", &["db"], &[], 0),
    ("06-proxyjump-chain", &["edge", "gw"], &[], 0),
    ("07-multi-identity", &["deploy-target"], &[], 0),
    ("08-quoted", &["quoted"], &[], 0),
    ("09-crlf", &["crlf-one", "crlf-two"], &[], 0),
    ("10-equals", &["eq1", "eq2"], &[], 0),
    ("11-negation", &["web-1", "web-2", "web-legacy"], &[], 2),
    ("12-multiple-per-line", &["alpha", "beta", "gamma"], &[], 0),
    ("13-agent-keepalive", &["trusted", "plain"], &[], 0),
    ("14-proxycommand", &["via-command"], &[], 0),
    (
        "15-unsupported",
        &["good-one"],
        &[
            "this-alias-name-is-much-longer-than-the-sixty-four-characters-a-saved-host-name-allows",
            "odd-target",
        ],
        0,
    ),
    ("16-git-hosting", &["code.example.com", "code-work"], &[], 0),
    ("17-mixed-case-comments", &["mixed"], &[], 0),
];

#[test]
fn the_fixture_corpus_imports_and_reports_the_rest_with_reasons() {
    let Some(w) = under_wrapper("the_fixture_corpus_imports_and_reports_the_rest_with_reasons")
    else {
        return;
    };
    let (r, d) = rt("corpus");
    let (mut concrete, mut imported) = (0, 0);
    assert!(CORPUS.len() >= 15);
    for (name, new, reported, patterns) in CORPUS {
        let path = stage(name, &d);
        let v = ok(&r, "host.import_ssh_config", json!({"path": path}));
        assert_eq!(v["dry_run"], true);
        let mut want: Vec<(String, String)> = new
            .iter()
            .map(|a| (a.to_string(), "new".to_string()))
            .chain(
                reported
                    .iter()
                    .map(|a| (a.to_string(), "skipped".to_string())),
            )
            .collect();
        let mut got = statuses(&v);
        want.sort();
        got.sort();
        assert_eq!(got, want, "{name}: {v:#}");
        for a in *reported {
            let reason = by_alias(&v, a)["reason"].as_str().unwrap_or("");
            assert!(!reason.is_empty(), "{name}/{a} is reported with a reason");
        }
        assert_eq!(
            v["skipped"].as_array().unwrap().len(),
            *patterns,
            "{name}: {v:#}"
        );
        for s in v["skipped"].as_array().unwrap() {
            assert!(!s["reason"].as_str().unwrap().is_empty());
        }
        concrete += new.len() + reported.len();
        imported += new.len();
    }
    assert!(
        imported * 100 >= concrete * 80,
        "{imported} of {concrete} concrete aliases import without edits"
    );
    // Not one call was anything but `ssh -G`, and the ProxyCommand of 14 never ran.
    let log = std::fs::read_to_string(w.join("log")).unwrap();
    assert!(log.lines().all(|l| l.starts_with("-G ")), "{log}");
    assert!(!d.join("14-proxycommand/connected").exists());
    assert_eq!(
        ok(&r, "host.list", json!({})).as_array().unwrap().len(),
        0,
        "a dry run saves nothing"
    );
    assert!(
        !d.join("ext/hosts.json").exists(),
        "a dry run writes nothing"
    );
}

#[test]
fn effective_values_come_from_ssh() {
    if under_wrapper("effective_values_come_from_ssh").is_none() {
        return;
    }
    let (r, d) = rt("effective");
    let v = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": stage("05-match", &d)}),
    );
    let db = &by_alias(&v, "db")["effective"];
    assert_eq!(db["hostname"], "db.corp.example");
    assert_eq!(db["user"], "dbadmin", "Match host is evaluated by ssh");
    assert_eq!(db["port"], 2200);
    assert_eq!(db["server_alive_interval"], 15);
    let v = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": stage("06-proxyjump-chain", &d)}),
    );
    assert_eq!(
        by_alias(&v, "edge")["effective"]["proxy_jump"],
        "ops@gw.example:2222,relay.dc1.example"
    );
    let v = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": stage("07-multi-identity", &d)}),
    );
    let ids = by_alias(&v, "deploy-target")["effective"]["identity_files"].clone();
    assert_eq!(ids.as_array().unwrap().len(), 2, "{ids}");
    assert!(ids[1].as_str().unwrap().contains("old keys/deploy_rsa"));
    let v = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": stage("11-negation", &d)}),
    );
    assert_eq!(
        by_alias(&v, "web-1")["effective"]["hostname"],
        "web-1.cluster.example"
    );
    assert_eq!(by_alias(&v, "web-1")["effective"]["user"], "www");
    assert_ne!(
        by_alias(&v, "web-legacy")["effective"]["user"],
        "www",
        "a negated pattern is honoured"
    );
    let v = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": stage("13-agent-keepalive", &d)}),
    );
    assert_eq!(by_alias(&v, "trusted")["effective"]["forward_agent"], true);
    assert_eq!(by_alias(&v, "plain")["effective"]["forward_agent"], false);
}

#[test]
fn import_with_a_group_puts_every_imported_host_in_it_and_a_dry_run_ignores_it() {
    if under_wrapper("import_with_a_group_puts_every_imported_host_in_it_and_a_dry_run_ignores_it")
        .is_none()
    {
        return;
    }
    let (r, d) = rt("group");
    let path = stage("01-basic", &d);
    let dry = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": path, "group": "bad\ngroup"}),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(ok(&r, "host.list", json!({})), json!([]));
    let mut ask = json!({"path": path, "confirm": true, "select": ["nas", "build"],
        "group": "bad\ngroup"});
    assert_eq!(
        r.call("host.import_ssh_config", ask.clone())
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(ok(&r, "host.list", json!({})), json!([]));
    ask["group"] = json!(" Home lab ");
    let v = ok(&r, "host.import_ssh_config", ask);
    assert_eq!(v["imported"].as_array().unwrap().len(), 2, "{v:#}");
    let hosts = ok(&r, "host.list", json!({}));
    let groups: Vec<&Value> = hosts
        .as_array()
        .unwrap()
        .iter()
        .map(|h| &h["group"])
        .collect();
    assert_eq!(groups, ["Home lab", "Home lab"]);
}

#[test]
fn import_is_explicit_idempotent_and_never_overwrites() {
    if under_wrapper("import_is_explicit_idempotent_and_never_overwrites").is_none() {
        return;
    }
    let (r, d) = rt("idem");
    let path = stage("01-basic", &d);
    // A hand-saved host already uses the name `pi` for another machine.
    let mine = ok(
        &r,
        "host.add",
        json!({"label": "pi", "host": "other-pi.example"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        r.call(
            "host.import_ssh_config",
            json!({"path": path, "confirm": true})
        )
        .unwrap_err()
        .code,
        "invalid_params",
        "confirm needs an explicit selection"
    );
    let v = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": path, "confirm": true, "select": ["nas", "build", "pi", "nope"]}),
    );
    assert_eq!(v["dry_run"], false);
    assert_eq!(v["imported"].as_array().unwrap().len(), 2, "{v:#}");
    let not: Vec<&str> = v["not_imported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["alias"].as_str().unwrap())
        .collect();
    assert_eq!(not, ["pi", "nope"]);
    assert_eq!(v["not_imported"][0]["status"], "conflict");
    let listed = ok(&r, "host.import_ssh_config", json!({"path": path}));
    assert_eq!(by_alias(&listed, "pi")["host_id"], mine.as_str());
    let hosts = ok(&r, "host.list", json!({}));
    let pi = hosts
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["host_id"] == mine.as_str())
        .unwrap();
    assert_eq!(
        pi["host"], "other-pi.example",
        "a conflict is never overwritten"
    );
    let nas = hosts
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["label"] == "nas")
        .unwrap();
    assert_eq!(nas["ssh_alias"], "nas");
    assert_eq!(nas["host"], "nas.home.example");
    assert_eq!(nas["source"], path.display().to_string());
    assert_eq!(nas["user"], Value::Null, "settings stay in the ssh config");
    // Re-importing finds them saved and changes nothing.
    let before = std::fs::read(d.join("ext/hosts.json")).unwrap();
    let again = ok(
        &r,
        "host.import_ssh_config",
        json!({"path": path, "confirm": true, "select": ["nas", "build"]}),
    );
    assert_eq!(again["imported"].as_array().unwrap().len(), 0);
    assert_eq!(again["not_imported"][0]["status"], "already_saved");
    assert_eq!(std::fs::read(d.join("ext/hosts.json")).unwrap(), before);
    // The config moved a host: reported as a conflict, the saved one stays.
    std::fs::write(
        &path,
        std::fs::read_to_string(&path)
            .unwrap()
            .replace("nas.home.example", "nas2.home.example"),
    )
    .unwrap();
    let moved = ok(&r, "host.import_ssh_config", json!({"path": path}));
    assert_eq!(by_alias(&moved, "nas")["status"], "conflict");
    assert!(
        by_alias(&moved, "nas")["reason"]
            .as_str()
            .unwrap()
            .contains("nas2.home.example")
    );
}

#[test]
fn export_round_trips_into_an_empty_set() {
    if under_wrapper("export_round_trips_into_an_empty_set").is_none() {
        return;
    }
    let (a, d) = rt("export-a");
    let hosts = [
        json!({"label": "build box", "host": "build.example", "user": "ci", "port": 2222,
            "identity_file": "/keys/with space", "proxy_jump": "j@jump.example:2200,k.example",
            "keepalive_secs": 30}),
        json!({"label": "agent", "host": "agent.example", "forward_agent": true, "keepalive_secs": null}),
        json!({"label": "plain", "host": "10.0.0.7"}),
    ];
    for h in &hosts {
        ok(&a, "host.add", h.clone());
    }
    let text = ok(&a, "host.export_ssh_config", json!({}));
    assert_eq!(text["exported"], 3);
    let out = d.join("exported.conf");
    let w = ok(&a, "host.export_ssh_config", json!({"path": out}));
    assert_eq!(w["exported"], 3);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), text["text"]);
    assert!(text["text"].as_str().unwrap().contains("# Saved host h1"));
    assert_eq!(
        a.call("host.export_ssh_config", json!({"path": out}))
            .unwrap_err()
            .code,
        "conflict",
        "an existing file is never overwritten"
    );
    // Import into an empty set: every host comes back with the same connection settings.
    let (b, _) = rt("export-b");
    let v = ok(&b, "host.import_ssh_config", json!({"path": out}));
    let e = &by_alias(&v, "build-box")["effective"];
    assert_eq!(
        (&e["hostname"], &e["user"], &e["port"]),
        (&json!("build.example"), &json!("ci"), &json!(2222))
    );
    assert_eq!(e["identity_files"], json!(["/keys/with space"]));
    assert_eq!(e["proxy_jump"], "j@jump.example:2200,k.example");
    assert_eq!(e["server_alive_interval"], 30);
    assert_eq!(e["forward_agent"], false);
    assert_eq!(by_alias(&v, "agent")["effective"]["forward_agent"], true);
    assert_eq!(by_alias(&v, "plain")["effective"]["hostname"], "10.0.0.7");
    let all: Vec<String> = statuses(&v).into_iter().map(|x| x.0).collect();
    let v = ok(
        &b,
        "host.import_ssh_config",
        json!({"path": out, "confirm": true, "select": all}),
    );
    assert_eq!(v["imported"].as_array().unwrap().len(), 3);
    // Exported again, the hosts name the same machines.
    let again = ok(&b, "host.export_ssh_config", json!({}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    for host in ["build.example", "agent.example", "10.0.0.7"] {
        assert!(again.contains(&format!("HostName {host}")), "{again}");
    }
}

#[test]
fn export_never_writes_the_users_ssh_config() {
    let (r, _) = rt("export-refuse");
    ok(&r, "host.add", json!({"label": "x", "host": "x.example"}));
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    for p in [
        home.join(".ssh/config").display().to_string(),
        "~/.ssh/config".to_string(),
    ] {
        assert_eq!(
            r.call("host.export_ssh_config", json!({"path": p}))
                .unwrap_err()
                .code,
            "refused",
            "{p}"
        );
    }
    assert_eq!(
        r.call("host.export_ssh_config", json!({"path": "relative.conf"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
}

#[test]
fn the_saved_host_limit_is_256_and_an_import_past_it_saves_nothing() {
    if under_wrapper("the_saved_host_limit_is_256_and_an_import_past_it_saves_nothing").is_none() {
        return;
    }
    let (r, d) = rt("limit");
    for i in 0..254 {
        ok(
            &r,
            "host.add",
            json!({"label": format!("h{i}"), "host": format!("h{i}.example")}),
        );
    }
    let path = stage("01-basic", &d);
    let e = r
        .call(
            "host.import_ssh_config",
            json!({"path": path, "confirm": true, "select": ["nas", "build", "pi"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "limit");
    assert!(e.message.contains("256"), "{}", e.message);
    assert_eq!(
        ok(&r, "host.list", json!({})).as_array().unwrap().len(),
        254
    );
    ok(
        &r,
        "host.import_ssh_config",
        json!({"path": path, "confirm": true, "select": ["nas", "build"]}),
    );
    assert_eq!(
        ok(&r, "host.list", json!({})).as_array().unwrap().len(),
        256
    );
    assert_eq!(
        r.call(
            "host.add",
            json!({"label": "one more", "host": "m.example"})
        )
        .unwrap_err()
        .code,
        "busy"
    );
}

#[test]
fn includes_resolve_under_the_home_ssh_directory() {
    // Parser only: a relative Include is under <home>/.ssh, `~/` is the home directory.
    let d = std::env::temp_dir().join(format!("syimp-{}-relinc", std::process::id()));
    let _ = common::remove_own(&d);
    let home = d.join("home");
    std::fs::create_dir_all(home.join(".ssh/conf.d")).unwrap();
    std::fs::write(home.join(".ssh/conf.d/a"), "Host rel-a\n").unwrap();
    std::fs::write(home.join(".ssh/conf.d/.hidden"), "Host hidden\n").unwrap();
    std::fs::write(home.join("extra"), "Host tilde\n").unwrap();
    let cfg = d.join("config");
    std::fs::write(
        &cfg,
        "Include conf.d/*\nInclude ~/extra missing-file\nHost top\n",
    )
    .unwrap();
    let l = seyal_core::remote::ssh_config::list_aliases(&cfg, &home).unwrap();
    let names: Vec<&str> = l.aliases.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["rel-a", "tilde", "top"]);
    // An include loop stops at the depth limit and says so.
    std::fs::write(
        d.join("loop"),
        format!("Include {}\n", d.join("loop").display()),
    )
    .unwrap();
    let l = seyal_core::remote::ssh_config::list_aliases(&d.join("loop"), &home).unwrap();
    assert!(
        l.problems.iter().any(|p| p.contains("deeper")),
        "{:?}",
        l.problems
    );
}

#[test]
fn imported_hosts_export_with_the_settings_ssh_reports_and_round_trip() {
    if under_wrapper("imported_hosts_export_with_the_settings_ssh_reports_and_round_trip").is_none()
    {
        return;
    }
    let (a, d) = rt("alias-export-a");
    let path = stage("06-proxyjump-chain", &d);
    let first = ok(&a, "host.import_ssh_config", json!({"path": path}));
    ok(
        &a,
        "host.import_ssh_config",
        json!({"path": path, "confirm": true, "select": ["edge", "gw"]}),
    );
    let text = ok(&a, "host.export_ssh_config", json!({}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("settings ssh -G reports"), "{text}");
    let out = d.join("alias-export.conf");
    std::fs::write(&out, &text).unwrap();
    let (b, _) = rt("alias-export-b");
    let again = ok(&b, "host.import_ssh_config", json!({"path": out}));
    for alias in ["edge", "gw"] {
        assert_eq!(
            by_alias(&again, alias)["effective"],
            by_alias(&first, alias)["effective"],
            "{alias} connects the same way after export and import"
        );
    }
}

#[test]
fn only_a_person_may_write_the_export_to_a_file() {
    let (r, d) = rt("export-person");
    ok(&r, "host.add", json!({"label": "x", "host": "x.example"}));
    let mut agent = seyal_core::access::Caller::full();
    agent.scopes = vec!["read".into(), "control".into()];
    let out = d.join("agent.conf");
    let denied = seyal_core::access::with_caller(Some(agent.clone()), || {
        r.call("host.export_ssh_config", json!({"path": out}))
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    assert!(!out.exists());
    let text = seyal_core::access::with_caller(Some(agent), || {
        r.call("host.export_ssh_config", json!({}))
    })
    .unwrap();
    assert!(text["text"].as_str().unwrap().contains("Host x"));
}

/// 1,000 aliases and some over every limit, read a page at a time: every page fits one frame and
/// together they name each alias once.
#[test]
fn a_compact_dry_run_pages_a_thousand_aliases_into_frames() {
    let Some(_) = under_wrapper("a_compact_dry_run_pages_a_thousand_aliases_into_frames") else {
        return;
    };
    let (r, d) = rt("compact");
    let long_alias = "a".repeat(600);
    let widest = "w".repeat(255);
    let mut config = format!(
        "Host {long_alias}\n  HostName long.example\nHost deep\n  HostName {}\nHost {widest}\n  User {}\n",
        "h".repeat(9000),
        "u".repeat(9000),
    );
    // Host names near the limit: the page's bytes end it before the row count does.
    let pad = "p".repeat(230);
    for n in 0..1000 {
        config.push_str(&format!(
            "Host n{n:04}\n  HostName n{n:04}.{pad}.example\n  Port 2200\n  User ops\n"
        ));
    }
    let path = d.join("config");
    std::fs::write(&path, config).unwrap();
    let path = path.to_str().unwrap();
    let mut after = Value::Null;
    let mut seen: Vec<Value> = Vec::new();
    let mut pages = 0;
    loop {
        let mut p = json!({"path": path, "compact": true, "limit": 256});
        if !after.is_null() {
            p["after"] = after.clone();
        }
        let page = ok(&r, "host.import_ssh_config", p);
        assert!(
            page.to_string().len() < 60 * 1024,
            "{}",
            page.to_string().len()
        );
        assert_eq!(page["path"], path);
        assert_eq!(page["total"], 1002);
        // The alias no host could be saved under is counted, not listed.
        assert_eq!(page["skipped_patterns"], 1);
        seen.extend(page["candidates"].as_array().unwrap().clone());
        pages += 1;
        after = page["next"].clone();
        if after.is_null() {
            break;
        }
        assert!(pages < 1002);
    }
    assert!(pages > 8, "{pages}");
    assert_eq!(seen.len(), 1002);
    let row = &seen[2 + 7];
    assert_eq!(
        *row,
        json!({"alias": "n0007", "status": "new", "effective":
            {"hostname": format!("n0007.{pad}.example"), "user": "ops", "port": 2200, "proxy_jump": null}})
    );
    // Over a limit: said, not passed on as if it were whole.
    for over in &seen[..2] {
        assert_eq!(over["status"], "skipped", "{over}");
        assert!(over["reason"].is_string() && over.get("effective").is_none());
    }
    let refused = r
        .call(
            "host.import_ssh_config",
            json!({"path": path, "compact": true, "confirm": true, "select": ["n0001"]}),
        )
        .unwrap_err();
    assert_eq!(refused.code, "invalid_params");
}

/// A config with `n` aliases, each with a long host name and user.
fn many_aliases(d: &Path, n: usize) -> PathBuf {
    let pad = "x".repeat(200);
    let config = d.join("many");
    let text: String = (0..n)
        .map(|i| format!("Host m{i:04}\n  HostName m{i:04}.{pad}.example\n  User ops\n"))
        .collect();
    std::fs::write(&config, text).unwrap();
    config
}

#[test]
fn a_confirmed_import_answers_with_its_result_only() {
    let Some(_) = under_wrapper("a_confirmed_import_answers_with_its_result_only") else {
        return;
    };
    let (r, d) = rt("confirm-reply");
    let path = many_aliases(&d, 300);
    let select: Vec<String> = (0..300).map(|i| format!("m{i:04}")).collect();
    // Over the saved-host limit nothing is imported; up to it everything selected is.
    let p = json!({"path": path, "confirm": true, "select": select});
    assert_eq!(
        common::code(r.call("host.import_ssh_config", p).unwrap_err()),
        "limit"
    );
    let p = json!({"path": path, "confirm": true, "select": &select[..250]});
    let got = ok(&r, "host.import_ssh_config", p);
    let mut keys: Vec<&str> = got
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["dry_run", "imported", "limit", "not_imported"]);
    assert_eq!(got["imported"].as_array().unwrap().len(), 250);
    // Nothing imported, every name refused: still a reply that fits one frame.
    let p = json!({"path": path, "confirm": true, "select": &select[..250]});
    let again = ok(&r, "host.import_ssh_config", p);
    assert_eq!(again["not_imported"].as_array().unwrap().len(), 250);
    assert!(again.to_string().len() < 128 * 1024);
    // More names than a config can list are refused before anything is read.
    let names: Vec<String> = (0..1025).map(|i| format!("n{i}")).collect();
    let p = json!({"path": path, "confirm": true, "select": names});
    let e = r.call("host.import_ssh_config", p).unwrap_err();
    assert_eq!(e.code, "invalid_params");
}

#[test]
fn a_dry_run_with_select_reads_those_aliases_only() {
    let Some(w) = under_wrapper("a_dry_run_with_select_reads_those_aliases_only") else {
        return;
    };
    let (r, d) = rt("one-alias");
    let path = many_aliases(&d, 300);
    let p = json!({"path": path, "select": ["m0123"]});
    let got = ok(&r, "host.import_ssh_config", p);
    assert_eq!(statuses(&got), [("m0123".to_string(), "new".to_string())]);
    assert_eq!(by_alias(&got, "m0123")["effective"]["user"], "ops");
    assert!(by_alias(&got, "m0123")["effective"]["identity_files"].is_array());
    // ssh read that file for that alias alone.
    let log = std::fs::read_to_string(w.join("log")).unwrap();
    let file = path.display().to_string();
    let read: Vec<&str> = log.lines().filter(|l| l.contains(&file)).collect();
    assert_eq!(read, [format!("-G -F {file} -- m0123")]);
    let p = json!({"path": path, "compact": true, "select": ["m0299", "absent"]});
    let got = ok(&r, "host.import_ssh_config", p);
    assert_eq!(statuses(&got), [("m0299".to_string(), "new".to_string())]);
    assert_eq!(got["total"], 1);
    assert_eq!(got["next"], Value::Null);
}

/// Both replies are over a control frame and are listings, so they travel as metadata.
#[test]
fn large_import_replies_fit_their_frame_class() {
    let Some(_) = under_wrapper("large_import_replies_fit_their_frame_class") else {
        return;
    };
    let (r, d) = rt("frames");
    let path = many_aliases(&d, 300);
    let call = |p: Value| {
        r.call_within_class("host.import_ssh_config", p)
            .unwrap_or_else(|e| panic!("{} {}", e.code, e.message))
    };
    let listed = call(json!({"path": path}));
    assert_eq!(listed["candidates"].as_array().unwrap().len(), 300);
    let mut select: Vec<String> = (0..999).map(|i| format!("{}{i}", "n".repeat(40))).collect();
    select.push("m0000".into());
    let got = call(json!({"path": path, "confirm": true, "select": select}));
    assert_eq!(got["imported"].as_array().unwrap().len(), 1);
    assert_eq!(got["not_imported"].as_array().unwrap().len(), 999);
}

#[test]
fn names_only_lists_what_is_written_and_starts_nothing() {
    let Some(w) = under_wrapper("names_only_lists_what_is_written_and_starts_nothing") else {
        return;
    };
    let (r, d) = rt("names");
    let config = d.join("names");
    std::fs::write(
        &config,
        "Host one two\n  HostName one.example\n  User ops\n  User later\n  Port 2222\n  \
         ProxyJump me@jump.example\nHost three\n  HostName %h.example\n  User $WHO\n  \
         ProxyJump none\nHost wide *.example\n  User wildcard\nHost *\n  User everyone\n\
         Match host x\n  User matched\nHost last\n  Port 22\n",
    )
    .unwrap();
    let path = config.display().to_string();
    ok(
        &r,
        "host.add",
        json!({"label": "kept", "host": "unrelated.example"}),
    );
    let p = json!({"path": path, "confirm": true, "select": ["last"]});
    ok(&r, "host.import_ssh_config", p);
    // The log is shared by the tests of this binary: only the runs that name this file count.
    let file = path.clone();
    let runs = || {
        let log = std::fs::read_to_string(w.join("log")).unwrap_or_default();
        log.lines().filter(|l| l.contains(&file)).count()
    };
    let before = runs();
    let got = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": path}),
    );
    assert_eq!(runs(), before, "a process was started");
    let row = |alias: &str, status: &str, written: Value| json!({"alias": alias, "file": path, "status": status, "written": written});
    let full = json!({"hostname": "one.example", "user": "ops", "port": 2222,
        "proxy_jump": "me@jump.example"});
    assert_eq!(
        got["candidates"],
        json!([
            row("one", "new", full.clone()),
            row("two", "new", full),
            row("three", "new", json!({})),
            row("wide", "new", json!({})),
            row("last", "saved", json!({"port": 22})),
        ])
    );
    assert_eq!(got["names_only"], true);
    assert_eq!(got["total"], 5);
    assert_eq!(got["next"], Value::Null);
    assert_eq!(got["match_blocks"], 1);
    let page = |after: &str, stamp: &Value| {
        let p =
            json!({"names_only": true, "path": path, "after": after, "stamp": stamp, "limit": 2});
        ok(&r, "host.import_ssh_config", p)
    };
    let second = page("one", &got["stamp"]);
    assert_eq!(second["next"], "three");
    assert_eq!(second["candidates"][0]["alias"], "two");
    ok(
        &r,
        "host.import_ssh_config",
        json!({"path": path, "confirm": true, "select": ["two"]}),
    );
    let changed = page("one", &got["stamp"]);
    assert_eq!(changed["changed"], true, "a saved alias changed: {changed}");
    let first = ok(
        &r,
        "host.import_ssh_config",
        json!({
            "names_only": true, "path": path, "limit": 1
        }),
    );
    let second = page("one", &first["stamp"]);
    assert_eq!(second["candidates"][0]["status"], "saved");
    // The first alias goes: what was read so far no longer holds.
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("Host one two", "Host two")).unwrap();
    let changed = page("two", &second["stamp"]);
    assert_eq!(changed["changed"], true, "{changed}");
    assert_eq!(changed["candidates"], json!([]));
    assert_eq!(changed["next"], Value::Null);
    let p = json!({"names_only": true, "path": path, "after": "two"});
    let e = r.call("host.import_ssh_config", p).unwrap_err();
    assert_eq!(common::code(e), "invalid_params");
    for bad in [
        json!({"confirm": true, "select": ["one"]}),
        json!({"select": ["one"]}),
        json!({"compact": true}),
        json!({"group": "g"}),
    ] {
        let mut p = json!({"names_only": true, "path": path});
        p.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        let e = r.call("host.import_ssh_config", p).unwrap_err();
        assert_eq!(common::code(e), "invalid_params", "{bad}");
    }
}

#[test]
fn changing_an_included_file_invalidates_an_alias_page() {
    let (r, d) = rt("names-include-change");
    let config = d.join("config");
    let include = d.join("include");
    std::fs::write(
        &config,
        format!("Host first\nInclude {}\n", include.display()),
    )
    .unwrap();
    std::fs::write(&include, "Host second\n").unwrap();
    let first = ok(
        &r,
        "host.import_ssh_config",
        json!({
            "names_only": true, "path": config, "limit": 1
        }),
    );
    assert_eq!(first["next"], "first");
    std::fs::write(&include, "Host second third\n").unwrap();
    let changed = ok(
        &r,
        "host.import_ssh_config",
        json!({
            "names_only": true, "path": config, "after": first["next"],
            "stamp": first["stamp"], "limit": 1
        }),
    );
    assert_eq!(changed["changed"], true);
    assert_eq!(changed["candidates"], json!([]));
}

#[test]
fn losing_an_include_read_error_invalidates_an_alias_page() {
    let (r, d) = rt("names-include-error-change");
    let config = d.join("config");
    let include = d.join("include");
    std::fs::write(
        &config,
        format!(
            "Include {}\nHost first\nHost second\n  Port 2222\n",
            include.display()
        ),
    )
    .unwrap();
    std::fs::write(&include, vec![b' '; 2 << 20]).unwrap();
    let first = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": config, "limit": 1}),
    );
    assert_eq!(first["next"], "first");
    assert_eq!(first["problems"], 1);
    std::fs::remove_file(include).unwrap();
    let changed = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": config, "after": first["next"],
               "stamp": first["stamp"], "limit": 1}),
    );
    assert_eq!(changed["changed"], true);
    assert_eq!(changed["candidates"], json!([]));
    let restarted = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": config}),
    );
    assert_eq!(restarted["problems"], 0);
    assert_eq!(
        by_alias(&restarted, "second")["written"],
        json!({"port": 2222})
    );
}

/// What an earlier wildcard or `Match` block, or an `Include` in the block, could set is not
/// shown as the alias's own; a huge file is read at once.
#[test]
fn names_only_shows_only_what_nothing_earlier_could_set_and_is_quick() {
    let Some(_) =
        under_wrapper("names_only_shows_only_what_nothing_earlier_could_set_and_is_quick")
    else {
        return;
    };
    let (r, d) = rt("names-taint");
    let included = d.join("included");
    std::fs::write(&included, "Port 1\nHost deep\n  User deep-user\n").unwrap();
    let config = d.join("taint");
    let text = format!(
        "Host web-* !x\n  User broad\nMatch host q\n  Port 9\nHost 'a' \"b\"\n  HostName a.example\n  \
         User mine\n  Port 2\n  ProxyJump j.example\nHost c\n  HostName c.example\n  \
         Include {}\n  ProxyJump late.example\n",
        included.display()
    );
    std::fs::write(&config, text).unwrap();
    let got = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": config}),
    );
    let written = |alias: &str| by_alias(&got, alias)["written"].clone();
    let own = json!({"hostname": "a.example", "proxy_jump": "j.example"});
    assert_eq!((written("a"), written("b")), (own.clone(), own));
    assert_eq!(written("c"), json!({"hostname": "c.example"}));
    assert_eq!(written("deep"), json!({}));

    let mut big = String::from("Host");
    for i in 0..100_000 {
        big.push_str(&format!(" a{i:x}"));
    }
    big.push('\n');
    while big.len() < (1 << 20) - 10 {
        big.push_str("Port 1\n");
    }
    let many = d.join("big");
    std::fs::write(&many, big).unwrap();
    let from = std::time::Instant::now();
    let got = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": many, "limit": 1}),
    );
    assert!(
        from.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        from.elapsed()
    );
    assert_eq!(got["total"], 1024);
    assert_eq!(got["candidates"][0]["written"], json!({"port": 1}));
}

#[test]
fn names_only_keeps_first_routes_even_when_the_first_value_is_omitted() {
    let Some(wrapper) =
        under_wrapper("names_only_keeps_first_routes_even_when_the_first_value_is_omitted")
    else {
        return;
    };
    let (r, d) = rt("names-first-route");
    let included = d.join("first-route-include");
    std::fs::write(&included, "HostName included.invalid\n").unwrap();
    let config = d.join("first-route-config");
    std::fs::write(
        &config,
        format!(
            "Host literal repeated\n  HostName %h.example.invalid\n  ProxyJump none\n  \
             Port 2222\n  HostName fallback.invalid\n  ProxyJump fallback.invalid\n\
             Host repeated\n  HostName later.invalid\n  ProxyJump later.invalid\n  Port 2223\n  User ops\n\
             Host via-command\n  ProxyCommand none\n  ProxyJump unused.invalid\n\
             Host via-jump\n  ProxyJump first.invalid\n  ProxyCommand none\n\
             Host with-include\n  Port 2200\n  Include {}\n\
             Host with-include\n  HostName later.invalid\n\
             Host independent\n  HostName independent.invalid\n",
            included.display(),
        ),
    )
    .unwrap();
    let got = ok(
        &r,
        "host.import_ssh_config",
        json!({"names_only": true, "path": config}),
    );
    let written = |alias: &str| by_alias(&got, alias)["written"].clone();
    assert_eq!(written("literal"), json!({"port": 2222}));
    assert_eq!(written("repeated"), json!({"port": 2222, "user": "ops"}));
    assert_eq!(written("via-command"), json!({}));
    assert_eq!(written("via-jump"), json!({"proxy_jump": "first.invalid"}));
    assert_eq!(written("with-include"), json!({"port": 2200}));
    assert_eq!(
        written("independent"),
        json!({"hostname": "independent.invalid"})
    );

    for (name, scope) in [
        ("global", ""),
        ("broad", "Host *\n"),
        ("match", "Match host sample\n"),
    ] {
        let config = d.join(name);
        let earlier = if name == "global" {
            "  ProxyCommand none\n".to_owned()
        } else {
            format!("  Include {}\n", included.display())
        };
        std::fs::write(
            &config,
            format!(
                "{scope}{earlier}Host sample\n  HostName later.invalid\n  ProxyJump via.invalid\n"
            ),
        )
        .unwrap();
        let got = ok(
            &r,
            "host.import_ssh_config",
            json!({"names_only": true, "path": config}),
        );
        let expected = if name == "global" {
            json!({"hostname": "later.invalid"})
        } else {
            json!({})
        };
        assert_eq!(by_alias(&got, "sample")["written"], expected, "{name}");
    }

    assert!(
        std::fs::read_to_string(wrapper.join("log"))
            .unwrap_or_default()
            .lines()
            .all(|line| !line.contains(&d.display().to_string())),
        "names-only listing started SSH on this fixture",
    );
}

#[test]
fn an_uncertain_global_include_cannot_give_later_fields_precedence() {
    let Some(_) = under_wrapper("an_uncertain_global_include_cannot_give_later_fields_precedence")
    else {
        return;
    };
    let (r, d) = rt("names-global-include");
    let config = d.join("config");
    let known = d.join("aliases-a");
    std::fs::write(&known, "Host sample\n  HostName from-file.invalid\n").unwrap();
    let oversized = d.join("oversized");
    std::fs::write(&oversized, vec![b' '; 2 << 20]).unwrap();
    for unknown in [
        "${UNRESOLVED_CONFIG_PATH}/aliases-a".to_owned(),
        d.join("aliases-[ab]").display().to_string(),
        oversized.display().to_string(),
    ] {
        for literal_first in [false, true] {
            let prefix = if literal_first {
                format!("Include {}\n", known.display())
            } else {
                String::new()
            };
            std::fs::write(
                &config,
                format!(
                    "{prefix}Include {unknown}\nHost sample\n  HostName later.invalid\n  Port 2200\n"
                ),
            )
            .unwrap();
            let got = ok(
                &r,
                "host.import_ssh_config",
                json!({"names_only": true, "path": config}),
            );
            assert_eq!(
                got["problems"], 1,
                "an unresolved include must mark the alias listing incomplete"
            );
            let expected = if literal_first {
                json!({"hostname": "from-file.invalid"})
            } else {
                json!({})
            };
            assert_eq!(by_alias(&got, "sample")["written"], expected);
        }
    }
}
