//! SCRIPT-001/002/003/004/005/006/007/012: completion, service lifecycle, API schema, socket
//! protocol over a real socket, targeting audit over the whole registry, send/run/job acks, event
//! subscription and config hot reload.
mod common;

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    api_schema,
    client::Client,
    completion,
    events::poll::{self as events, Cursor},
    proto::{self, Frame, Request, read_frame, write_frame},
    runtime::{ACTIONS, ActionSpec, Runtime},
    server, service,
};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sfra-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn rt_dir(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = dir(name);
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn sh(r: &Arc<Runtime>, script: &str) -> String {
    ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script]}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string()
}
fn serve(rt: Arc<Runtime>, name: &str) -> PathBuf {
    server::set_frame_timeout(Duration::from_millis(1500));
    let sock = dir(name).join("c.sock");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

// ---- SCRIPT-001 ------------------------------------------------------------------------------

#[test]
fn completion_is_generated_from_the_registry_for_three_shells() {
    for shell in completion::SHELLS {
        let s = completion::script(shell, &ACTIONS).unwrap();
        for a in ACTIONS.iter() {
            assert!(s.contains(a.name), "{shell} lacks {}", a.name);
        }
        for c in completion::SUBCOMMANDS {
            assert!(s.contains(c), "{shell} lacks subcommand {c}");
        }
    }
    assert!(completion::script("powershell", &ACTIONS).is_err());
    // A name that could carry shell syntax is refused rather than emitted.
    let bad = [ActionSpec {
        name: "x;rm",
        description: "",
        scope: "read",
        params: "{}",
    }];
    assert!(completion::script("bash", &bad).is_err());

    // The CLI prints it, and the usage error is exit 2.
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = Command::new(ctl)
        .args(["completion", "bash"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let bash = String::from_utf8(out.stdout).unwrap();
    assert!(bash.contains("complete -F _seyalctl seyalctl"));
    let out = Command::new(ctl)
        .args(["completion", "tcsh"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    // Real shells: the scripts parse, and bash completes a prefix to registry actions.
    let d = dir("completion");
    for (shell, file) in [("bash", "c.bash"), ("zsh", "c.zsh"), ("fish", "c.fish")] {
        std::fs::write(d.join(file), completion::script(shell, &ACTIONS).unwrap()).unwrap();
        let flag = if shell == "fish" {
            "--no-execute"
        } else {
            "-n"
        };
        match Command::new(shell).arg(flag).arg(d.join(file)).output() {
            Ok(o) => assert!(
                o.status.success(),
                "{shell} rejects the script: {}",
                String::from_utf8_lossy(&o.stderr)
            ),
            Err(_) => common::skipped(&format!("{shell} not installed; syntax check not run")),
        }
    }
    if let Ok(o) = Command::new("bash")
        .arg("-c")
        .arg(format!(
            "source {}; COMP_WORDS=(seyalctl session.re); COMP_CWORD=1; _seyalctl; echo \"${{COMPREPLY[@]}}\"",
            d.join("c.bash").display()
        ))
        .output()
    {
        let got = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(got.contains("session.read"), "bash completion: {got}");
        assert!(got.split_whitespace().all(|w| w.starts_with("session.re")));
    }
}

// ---- SCRIPT-002 / SCRIPT-012 -----------------------------------------------------------------

#[test]
fn service_units_are_generated_safely_and_the_daemon_reloads_and_stops() {
    let sys = service::unit(
        "systemd",
        "/opt/seyal/seyald",
        "/run/user/1/seyal/core.sock",
    )
    .unwrap();
    for want in [
        r#"ExecStart="/opt/seyal/seyald" --supervise"#,
        "ExecReload=",
        "--reload",
        "ExecStop=",
        "--stop --wait",
        "Restart=on-failure",
    ] {
        assert!(sys.contains(want), "systemd unit lacks {want}:\n{sys}");
    }
    let pl = service::unit("launchd", "/opt/a&b/seyald", "/tmp/s.sock").unwrap();
    assert!(
        pl.contains("a&amp;b")
            && pl.contains("<string>--supervise</string>")
            && pl.contains("<key>KeepAlive</key>")
    );
    let label = match seyal_client::channel::DIR {
        "seyal" => "seyald",
        "seyal-beta" => "seyald-beta",
        _ => "seyald-dev",
    };
    assert!(pl.contains(&format!("<key>Label</key><string>{label}</string>")));
    assert!(service::unit("systemd", "relative/seyald", "/s").is_err());
    assert!(service::unit("systemd", "/x\nExecStart=/bin/evil", "/s").is_err());
    assert!(service::unit("systemd", "/x\"y", "/s").is_err());
    assert!(service::unit("rc.d", "/x", "/s").is_err());
    let pct = service::unit("systemd", "/x/100%/seyald", "/s").unwrap();
    assert!(pct.contains("100%%"), "specifier percent escaped");

    // The real binaries: print a unit, run, reload a changed config, stop.
    let daemon = env!("CARGO_BIN_EXE_seyald");
    let o = Command::new(daemon)
        .args(["--print-unit", "systemd", "/tmp/x.sock"])
        .output()
        .unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("ExecReload="));
    let o = Command::new(daemon)
        .args(["--print-unit", "nope"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));

    let d = dir("lifecycle");
    let sock = d.join("c.sock");
    std::fs::create_dir_all(d.join("ext")).unwrap();
    std::fs::write(
        d.join("ext/config.conf"),
        "version = 1\n[term]\nfont_size = 17\n",
    )
    .unwrap();
    let mut child = Command::new(daemon)
        .arg(&sock)
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    common::wait_ready(&sock);
    let r = Command::new(daemon)
        .arg("--reload")
        .arg(&sock)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let v: Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(v["applied"], true);
    let mut c = Client::connect(&sock).unwrap();
    assert_eq!(
        c.call("settings.get", json!({"key": "term.font_size"}))
            .unwrap()["value"],
        17
    );
    // A bad file: reload reports it and keeps the last good value.
    std::fs::write(
        d.join("ext/config.conf"),
        "version = 1\n[term]\nfont_size = 99999\n",
    )
    .unwrap();
    let r = Command::new(daemon)
        .arg("--reload")
        .arg(&sock)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(v["applied"], false);
    assert_eq!(
        c.call("settings.get", json!({"key": "term.font_size"}))
            .unwrap()["value"],
        17
    );
    let stop = Command::new(daemon)
        .arg("--stop")
        .arg(&sock)
        .output()
        .unwrap();
    assert!(stop.status.success());
    let end = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "daemon did not stop");
        thread::sleep(Duration::from_millis(20));
    }
}

fn font(r: &Arc<Runtime>) -> Value {
    ok(r, "settings.get", json!({"key": "term.font_size"}))["value"].clone()
}

#[test]
fn config_hot_reload_watcher_applies_good_files_and_keeps_last_good_on_bad_ones() {
    let (r, d) = rt_dir("watch");
    std::fs::create_dir_all(d.join("ext")).unwrap();
    let cfg = d.join("ext/config.conf");
    // Absent file: nothing to do, not an error.
    let none = ok(&r, "config.reload_if_changed", json!({}));
    assert_eq!(none["missing"], true);
    std::fs::write(&cfg, "version = 1\n[term]\nfont_size = 16\n").unwrap();
    let first = ok(&r, "config.reload_if_changed", json!({}));
    assert_eq!(
        (first["changed"].clone(), first["applied"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(font(&r), 16);
    // Unchanged file: no reload.
    let again = ok(&r, "config.reload_if_changed", json!({}));
    assert_eq!(again["changed"], false);

    r.start_config_watcher(Duration::from_millis(60));
    let wait = |want: Value| {
        let end = Instant::now() + Duration::from_secs(15);
        while font(&r) != want {
            assert!(Instant::now() < end, "watcher did not apply {want}");
            thread::sleep(Duration::from_millis(30));
        }
    };
    // In-place edit.
    std::fs::write(&cfg, "version = 1\n[term]\nfont_size = 18\n").unwrap();
    wait(json!(18));
    // Atomic replace (write temp + rename), as editors and config tools do.
    std::fs::write(d.join("ext/tmp"), "version = 1\n[term]\nfont_size = 20\n").unwrap();
    std::fs::rename(d.join("ext/tmp"), &cfg).unwrap();
    wait(json!(20));
    // A broken file never applies; the last good value stays through several polls.
    std::fs::write(&cfg, "version = 1\n[term]\nfont_size = 99999\nnope = 1\n").unwrap();
    thread::sleep(Duration::from_millis(600));
    assert_eq!(font(&r), 20, "last good settings stay active");
    assert_eq!(
        ok(&r, "config.origin", json!({"key": "term.font_size"}))["origin"]["from"],
        "config"
    );
    // Fixing it applies again, and a config that drops the key resets it to the default.
    std::fs::write(&cfg, "version = 1\n[term]\nfont_size = 22\n").unwrap();
    wait(json!(22));
    std::fs::write(&cfg, "version = 1\n").unwrap();
    wait(json!(14));
    let ev = r.events_after(0, Duration::from_millis(1));
    assert!(ev.iter().filter(|e| e.kind == "config.reloaded").count() >= 4);
}

// ---- SCRIPT-003 ------------------------------------------------------------------------------

#[test]
fn api_schema_covers_every_action_and_its_revision_tracks_the_contract() {
    let s = api_schema::build(&ACTIONS);
    let methods = s["methods"].as_array().unwrap();
    assert_eq!(methods.len(), ACTIONS.len());
    let mut seen = std::collections::HashSet::new();
    for a in ACTIONS.iter() {
        let m = methods
            .iter()
            .find(|m| m["name"] == a.name)
            .unwrap_or_else(|| panic!("no schema for {}", a.name));
        assert!(seen.insert(a.name), "duplicate {}", a.name);
        assert_eq!(m["scope"], a.scope);
        let inputs = m["inputs"].as_array().unwrap();
        for i in inputs {
            let n = i["name"].as_str().unwrap();
            assert!(
                n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{}: {n}",
                a.name
            );
            assert!(i["required"].is_boolean() && i["type"].is_string());
        }
        // A bare `{k}` is required, `{k?}` optional.
        if a.params == "{}" {
            assert!(inputs.is_empty(), "{}", a.name);
        }
        // Declared targets are real inputs.
        for t in m["target"]["params"].as_array().unwrap() {
            assert!(
                inputs.iter().any(|i| i["name"] == t["param"]),
                "{}: target {t} not an input",
                a.name
            );
        }
        assert_eq!(m["mutating"], a.scope != "read");
    }
    let one = api_schema::build(&ACTIONS)["methods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "session.run")
        .cloned()
        .unwrap();
    assert_eq!(
        one["inputs"][0],
        json!({"name": "session", "required": true, "type": "any"})
    );
    assert_eq!(
        one["target"],
        json!({"class": "targeted", "params": [{"param": "session", "kind": "session"}]})
    );
    let opt = api_schema::parse_inputs("{a, b?:[string], c?=3, mode?:'x'|'y', t?|u?}");
    let names: Vec<(&str, bool)> = opt
        .iter()
        .map(|i| {
            (
                i["name"].as_str().unwrap(),
                i["required"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("a", true),
            ("b", false),
            ("c", false),
            ("mode", false),
            ("t", false),
            ("u", false)
        ]
    );
    assert_eq!(opt[1]["type"], "[string]");
    assert_eq!(opt[2]["default"], "3");

    // The revision is stable, and moves with any contract change.
    let rev = s["revision"].as_str().unwrap().to_string();
    assert_eq!(api_schema::build(&ACTIONS)["revision"], rev.as_str());
    let base: Vec<ActionSpec> = ACTIONS.to_vec();
    let rev_of = |f: &dyn Fn(&mut Vec<ActionSpec>)| {
        let mut v = base.clone();
        f(&mut v);
        api_schema::build(&v)["revision"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(rev_of(&|_| {}), rev);
    assert_ne!(rev_of(&|v| v[0].params = "{changed}"), rev, "params change");
    assert_ne!(rev_of(&|v| v[0].scope = "admin"), rev, "scope change");
    assert_ne!(
        rev_of(&|v| v.push(ActionSpec {
            name: "zz.new",
            description: "d",
            scope: "read",
            params: "{}"
        })),
        rev,
        "added action"
    );
    assert_ne!(
        rev_of(&|v| {
            v.pop();
        }),
        rev,
        "removed action"
    );
    assert_eq!(
        rev_of(&|v| v[0].description = "reworded"),
        rev,
        "prose does not change the contract"
    );
}

#[test]
fn remote_read_file_spec_states_the_limit_the_handler_enforces() {
    let spec = ACTIONS
        .iter()
        .find(|a| a.name == "remote.read_file")
        .unwrap();
    let mib = seyal_core::remote::READ_FILE_REPLY_MAX / (1024 * 1024);
    assert!(
        spec.description.contains(&format!("max {mib} MiB")),
        "{}",
        spec.description
    );
    assert!(!spec.description.contains("8 MiB"), "{}", spec.description);
}

/// Every error code literal the text builds: `err("x"`, `fail("x"`, the wire `failure(id, "x"`,
/// `code: "x"`, a JSON `"code": "x"`, `Err(("x", message))` tuples (also split by rustfmt) and the
/// `=> "x"` arms of a `fn code(`.
fn error_codes_in(t: &str, out: &mut std::collections::BTreeSet<String>) {
    // Every place that builds an error from a literal code: `err("x"`, `err(` split by
    // rustfmt, the wire `failure(id, "x"`, `code: "x"`, and the `Err(("x", message))`
    // tuples that `verify`, `plugins` and the token store return.
    for pat in [
        "err(",
        "fail(",
        "failure(req.id, ",
        "code: ",
        "\"code\": ",
        "Err((",
        "Err(\n",
    ] {
        let mut rest = t;
        while let Some(i) = rest.find(pat) {
            rest = rest[i + pat.len()..].trim_start();
            // `Err(\n (` : the tuple's paren on the next line
            if pat == "Err(\n" {
                rest = rest.strip_prefix('(').unwrap_or(rest);
                rest = rest.strip_prefix('(').unwrap_or(rest).trim_start();
            }
            let Some(r) = rest.strip_prefix('"') else {
                continue;
            };
            rest = r;
            let code: String = rest
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '_')
                .collect();
            if !code.is_empty() && rest[code.len()..].starts_with('"') {
                out.insert(code);
            }
        }
    }
    // An enum that names its own code (`Fail::code`): every `=> "code"` arm of a
    // `fn code(` body.
    let mut rest = t;
    while let Some(i) = rest.find("fn code(") {
        rest = &rest[i + 8..];
        let body = &rest[..rest.find("\n    }\n").unwrap_or(rest.len())];
        for arm in body.split("=> \"").skip(1) {
            let code: String = arm
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '_')
                .collect();
            if !code.is_empty() && arm[code.len()..].starts_with('"') {
                out.insert(code);
            }
        }
    }
}

/// Every code the wire contract defines. The match is exhaustive: a new `ErrorCode` variant does
/// not compile until it is listed here, and the test below then requires it in `ERROR_CODES`.
fn protocol_codes() -> Vec<seyal_protocol::ErrorCode> {
    use seyal_protocol::ErrorCode as E;
    let all = vec![
        E::InvalidParams,
        E::UnknownMethod,
        E::TooLarge,
        E::IncompatibleProtocol,
        E::MissingFeature,
        E::Denied,
        E::Busy,
    ];
    for c in &all {
        match c {
            E::InvalidParams | E::UnknownMethod | E::TooLarge | E::IncompatibleProtocol => {}
            E::MissingFeature | E::Denied | E::Busy | E::Other(_) => {}
        }
    }
    all
}

/// `err(<not a literal>, ..)` call sites: (file, first argument). Each is fed by a form the scanner
/// reads (a `Err(("code", ..))` tuple, a `fail("code", ..)` of the work store, a `fn code()` enum,
/// the protocol's `ErrorCode`, or a code that was itself produced by `err`). A new site must be
/// listed here, which is the moment to check what feeds it.
const NON_LITERAL_ERR_SITES: &[(&str, &str)] = &[
    // driver_error maps the closed set of local adapter errors to three literal codes.
    ("agents/acp/managed.rs", "code"),
    ("agents/integ.rs", "&e.code"),
    ("agents/workflow.rs", "&e.code"),
    ("approvals.rs", "&e.code"),
    ("browser.rs", "code"),
    ("hooks.rs", "code"),
    ("pane_env.rs", "&code"),
    ("plugins.rs", "c"),
    ("plugins/compat.rs", "c"),
    ("plugins/directory.rs", "c"),
    ("remote/calls.rs", "&c"),
    ("remote/calls.rs", "e.code.as_str()"),
    ("remote/conn.rs", "fail.code()"),
    ("remote/host_calls.rs", "code"),
    ("remote/hosts.rs", "f.code()"),
    ("runtime/mod.rs", "code: &str"),
    ("runtime/scripting.rs", "&c"),
    ("terminal/tape_calls.rs", "&c"),
    ("work/tools.rs", "&e.code"),
    ("work_api.rs", "e.code"),
];

/// The (file, first argument) of every `err(` call whose code is not a string literal.
fn non_literal_err_sites(
    base: &std::path::Path,
    out: &mut std::collections::BTreeSet<(String, String)>,
) {
    for e in std::fs::read_dir(base).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            non_literal_err_sites(&p, out);
            continue;
        }
        if p.extension().is_none_or(|x| x != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap();
        let rel = p
            .strip_prefix(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let b = text.as_bytes();
        let mut at = 0;
        while let Some(i) = text[at..].find("err(") {
            let start = at + i;
            at = start + 4;
            if start > 0
                && (b[start - 1].is_ascii_alphanumeric()
                    || b[start - 1] == b'_'
                    || b[start - 1] == b'.')
            {
                continue;
            }
            let (mut depth, mut j) = (0, at);
            while j < b.len() {
                match b[j] {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' if depth == 0 => break,
                    b')' | b']' | b'}' => depth -= 1,
                    b',' if depth == 0 => break,
                    _ => {}
                }
                j += 1;
            }
            let arg = text[at..j].split_whitespace().collect::<Vec<_>>().join(" ");
            let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
            let in_comment = text[line_start..start].trim_start().starts_with("//");
            if arg.is_empty() || arg.starts_with('"') || arg.contains('"') || in_comment {
                continue;
            }
            out.insert((rel.clone(), arg));
        }
    }
}

#[test]
fn every_wire_code_and_every_non_literal_err_site_is_accounted_for() {
    for c in protocol_codes() {
        assert!(
            api_schema::ERROR_CODES.contains(&c.as_str()),
            "protocol code {} is not in ERROR_CODES",
            c.as_str()
        );
    }
    let mut sites = std::collections::BTreeSet::new();
    non_literal_err_sites(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut sites,
    );
    let listed: std::collections::BTreeSet<(String, String)> = NON_LITERAL_ERR_SITES
        .iter()
        .map(|(f, a)| (f.to_string(), a.to_string()))
        .collect();
    assert_eq!(
        sites, listed,
        "a call `err(<expression>, ..)` appeared or went away: check what feeds it (it must be a form \
         error_codes_in reads) and update NON_LITERAL_ERR_SITES"
    );
}

#[test]
fn the_error_code_scanner_sees_every_form_a_code_is_built_in() {
    let mut got = std::collections::BTreeSet::new();
    error_codes_in(
        r#"
        return Err(err("a_code", "m"));
        return Err(err(
            "b_code",
            "m",
        ));
        return fail("c_code", "m");
        return Err(("d_code", format!("m")));
        return Err((
            "e_code",
            format!("m"),
        ));
        let bad = |m: &str| Err(("f_code".to_string(), m.to_string()));
        json!({"error": {"code": "g_code"}});
        failure(req.id, "h_code", "m");
        ErrorBody { code: "i_code", message: m };
        impl Fail { pub fn code(self) -> &'static str {
            match self {
                Fail::A => "j_code",
                Fail::B => "k_code",
            }
        }
    }
        "#,
        &mut got,
    );
    let want: Vec<String> = "abcdefghijk".chars().map(|c| format!("{c}_code")).collect();
    assert_eq!(got.into_iter().collect::<Vec<_>>(), want);
}

#[test]
fn api_schema_action_and_error_codes_match_the_source() {
    let (r, _d) = rt_dir("schema");
    let all = ok(&r, "api.schema", json!({}));
    assert_eq!(all["revision"], api_schema::build(&ACTIONS)["revision"]);
    assert_eq!(all["protocol"], proto::VERSION);
    let one = ok(&r, "api.schema", json!({"action": "pane.split"}));
    assert_eq!(one["methods"].as_array().unwrap().len(), 1);
    assert_eq!(
        r.call("api.schema", json!({"action": "pane.splt"}))
            .unwrap_err()
            .code,
        "not_found"
    );
    // Every error code the source can raise is listed, so a new code fails here until declared.
    let mut found = std::collections::BTreeSet::new();
    fn walk(p: &std::path::Path, out: &mut std::collections::BTreeSet<String>) {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && p.file_name().is_some_and(|n| n != "api_schema.rs")
            {
                error_codes_in(&std::fs::read_to_string(&p).unwrap(), out);
            }
        }
    }
    walk(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.len() > 20, "scanner found too little: {found:?}");
    let missing: Vec<&String> = found
        .iter()
        .filter(|c| !api_schema::ERROR_CODES.contains(&c.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "error codes absent from api_schema::ERROR_CODES: {missing:?}"
    );
    // The schema is open to a target-restricted connection (it names no target).
    let sock = serve(r.clone(), "schema-sock");
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "core.restrict",
        json!({"scopes": ["read"], "target": {"sessions": []}}),
    )
    .unwrap();
    assert_eq!(
        c.call("api.schema", json!({"action": "help"})).unwrap()["methods"][0]["name"],
        "help"
    );
}

// ---- SCRIPT-004 ------------------------------------------------------------------------------

fn raw(sock: &PathBuf) -> UnixStream {
    let c = UnixStream::connect(sock).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    c
}
fn req(c: &mut UnixStream, id: u64, method: &str, params: Value) {
    write_frame(
        c,
        &Request {
            id,
            method: method.into(),
            params,
        },
    )
    .unwrap();
}
fn resp(c: &mut UnixStream) -> proto::Response {
    match read_frame(c).unwrap().expect("frame") {
        Frame::Response(r) => r,
        other => panic!("not a response: {other:?}"),
    }
}
fn closed(c: &mut UnixStream) -> bool {
    let mut b = [0u8; 1];
    matches!(c.read(&mut b), Ok(0) | Err(_))
}

#[test]
fn socket_protocol_correlates_ids_bounds_frames_and_times_out_slow_peers() {
    let (r, _d) = rt_dir("proto");
    let sock = serve(r, "proto-sock");

    // Request-id correlation: pipelined requests with arbitrary ids are answered with the same ids.
    let mut c = raw(&sock);
    let ids = [7u64, u64::MAX, 0, 123_456_789_012];
    for id in ids {
        req(&mut c, id, "core.info", json!({}));
    }
    req(&mut c, 99, "no.such", json!({}));
    for id in ids {
        let r = resp(&mut c);
        assert_eq!((r.id, r.ok), (id, true));
    }
    let e = resp(&mut c);
    assert_eq!(
        (e.id, e.ok, e.error.unwrap().code.as_str()),
        (99, false, "unknown_method")
    );

    // An idle connection is not cut by the frame timeout; it keeps working afterwards.
    thread::sleep(Duration::from_millis(2200));
    req(&mut c, 5, "core.info", json!({}));
    assert_eq!(resp(&mut c).id, 5);

    // Oversize header: a typed error, then closed; nothing is allocated for the claimed size.
    let mut o = raw(&sock);
    o.write_all(&((proto::MAX_FRAME as u32) + 1).to_be_bytes())
        .unwrap();
    let r = resp(&mut o);
    assert_eq!(
        (r.id, r.ok, r.error.unwrap().code.as_str()),
        (0, false, "too_large")
    );
    assert!(closed(&mut o));

    // A header that claims a full-size request then sends almost nothing is dropped at the timeout.
    let mut liar = raw(&sock);
    liar.write_all(&(seyal_protocol::limits::CONTROL_FRAME_BYTES as u32).to_be_bytes())
        .unwrap();
    liar.write_all(b"{\"id\":1").unwrap();
    let t = Instant::now();
    assert!(closed(&mut liar));
    assert!(
        t.elapsed() < Duration::from_secs(15),
        "slow sender must be dropped, took {:?}",
        t.elapsed()
    );

    // A peer that stops mid-header is dropped too.
    let mut slow = raw(&sock);
    slow.write_all(&[0, 0]).unwrap();
    assert!(closed(&mut slow));

    // Garbage: valid length, not JSON; and JSON of the wrong shape. Typed error, then closed.
    for body in [
        &b"\xff\xfe not json at all"[..],
        &b"[1,2,3]"[..],
        &b"{\"method\":5}"[..],
    ] {
        let mut g = raw(&sock);
        g.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
        g.write_all(body).unwrap();
        let r = resp(&mut g);
        assert_eq!(
            (r.id, r.error.unwrap().code.as_str()),
            (0, "invalid_params")
        );
        assert!(closed(&mut g));
    }
    // Zero-length frame is garbage as well.
    let mut z = raw(&sock);
    z.write_all(&0u32.to_be_bytes()).unwrap();
    assert_eq!(resp(&mut z).error.unwrap().code, "invalid_params");

    // The daemon is unharmed by all of it, and a client still works through the library.
    let mut cl = Client::connect(&sock).unwrap();
    assert_eq!(cl.call("core.info", json!({})).unwrap()["protocol"], 1);
    // A request exactly at the control limit is accepted and answered.
    let mut big = raw(&sock);
    let shell =
        serde_json::to_vec(&json!({"id": 1, "method": "core.info", "params": {"client": ""}}))
            .unwrap()
            .len();
    let pad = seyal_protocol::limits::CONTROL_FRAME_BYTES - shell;
    req(&mut big, 1, "core.info", json!({"client": "x".repeat(pad)}));
    assert!(resp(&mut big).ok);
}

#[test]
fn socket_auth_narrows_a_connection_and_a_revoked_token_stops_working() {
    let (r, _d) = rt_dir("auth");
    let sock = serve(r.clone(), "auth-sock");
    let mut admin = Client::connect(&sock).unwrap();
    let s1 = admin
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let t = admin
        .call("token.issue", json!({"label":"t","kind":"agent","subject":"a","scopes":["read"],"sessions":[s1],"ttl_secs":600}))
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    assert!(
        c.call("core.auth", json!({"token": "syt_nope"}))
            .unwrap_err()
            .to_string()
            .starts_with("auth_failed")
    );
    let a = c.call("core.auth", json!({"token": t["token"]})).unwrap();
    assert_eq!(a["scopes"], json!(["read"]));
    assert!(
        c.call("session.create", json!({}))
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    assert!(c.call("session.read", json!({"session": s1})).is_ok());
    admin
        .call("token.revoke", json!({"token_id": a["token_id"]}))
        .unwrap();
    let e = c
        .call("session.read", json!({"session": s1}))
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("auth_failed"), "{e}");
}

// ---- SCRIPT-005 ------------------------------------------------------------------------------

#[test]
fn every_targeted_action_requires_its_targets_and_every_other_mutating_action_is_default_deny() {
    let full = |sessions: &[&str], panes: &[&str], hosts: &[&str]| Caller {
        trust: access::Trust::Managed,
        scopes: access::ALL_SCOPES.iter().map(|s| s.to_string()).collect(),
        sessions: Some(sessions.iter().map(|s| s.to_string()).collect()),
        panes: Some(panes.iter().map(|s| s.to_string()).collect()),
        hosts: Some(hosts.iter().map(|s| s.to_string()).collect()),
        kube_contexts: Some(vec!["k1".to_string()]),
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    };
    let caller = full(&["s1"], &["p1"], &["h1"]);
    let good = |kind: &str| match kind {
        "session" => "s1",
        "pane" => "p1",
        "kube_context" => "k1",
        _ => "h1",
    };
    let (mut targeted, mut other_mutating) = (0, 0);
    for a in ACTIONS.iter() {
        let class = access::target_class(a.name);
        let declared = access::target_params(a.name);
        if class == "targeted" {
            targeted += 1;
            let mut p = serde_json::Map::new();
            for (k, kind) in &declared {
                p.insert((*k).into(), json!(good(kind)));
            }
            let p = Value::Object(p);
            if access::BEYOND_TARGET.contains(&a.name) {
                // Reaches beyond its target: refused to a target-restricted caller (HNA-01).
                assert!(caller.authorize(a.name, a.scope, &p).is_err(), "{}", a.name);
                continue;
            }
            assert!(
                caller.authorize(a.name, a.scope, &p).is_ok(),
                "{} refuses its own targets",
                a.name
            );
            for (k, _) in &declared {
                let mut missing = p.clone();
                missing.as_object_mut().unwrap().remove(*k);
                assert!(
                    caller.authorize(a.name, a.scope, &missing).is_err(),
                    "{}: missing {k} accepted",
                    a.name
                );
                let mut other = p.clone();
                other[*k] = json!("someone-else");
                assert!(
                    caller.authorize(a.name, a.scope, &other).is_err(),
                    "{}: foreign {k} accepted",
                    a.name
                );
                let mut wrong_type = p.clone();
                wrong_type[*k] = json!(["s1"]);
                assert!(
                    caller.authorize(a.name, a.scope, &wrong_type).is_err(),
                    "{}: non-string {k} accepted",
                    a.name
                );
            }
            // Holding a different kind of target never helps.
            let no_hosts = full(&["s1"], &["p1"], &[]);
            if declared.iter().any(|(_, k)| *k == "host") {
                assert!(
                    no_hosts.authorize(a.name, a.scope, &p).is_err(),
                    "{}",
                    a.name
                );
            }
        } else if class == "untargeted" && a.scope != "read" {
            other_mutating += 1;
            // Whatever target-looking keys it is handed, a restricted caller is denied.
            let p = json!({"session": "s1", "pane": "p1", "host_id": "h1", "host": "h1", "a": "p1", "b": "p1", "target": "p1"});
            assert!(
                caller.authorize(a.name, a.scope, &p).is_err(),
                "{} is mutating, untargeted and not denied",
                a.name
            );
        }
        // Read-only untargeted actions are denied too, unless open.
        if class == "untargeted" {
            assert!(
                caller.authorize(a.name, a.scope, &json!({})).is_err(),
                "{}",
                a.name
            );
        }
    }
    assert!(
        targeted > 80 && other_mutating > 100,
        "{targeted} {other_mutating}"
    );

    // A mutating or remote action that names a session, pane or host by id must declare it.
    let mut undeclared = vec![];
    for a in ACTIONS.iter() {
        let inputs = api_schema::parse_inputs(a.params);
        let names_target = inputs.iter().any(|i| {
            i["required"] == true
                && matches!(i["name"].as_str(), Some("session" | "pane" | "host_id"))
        });
        if names_target && access::target_class(a.name) != "targeted" {
            undeclared.push(a.name);
        }
    }
    assert!(
        undeclared.is_empty(),
        "actions that take a session/pane/host_id but declare no target: {undeclared:?}"
    );
}

#[test]
fn registry_wide_missing_or_ambiguous_targets_are_rejected_at_runtime() {
    let (r, _d) = rt_dir("targets");
    let mut accepted = vec![];
    for a in ACTIONS.iter() {
        if access::target_class(a.name) != "targeted" || a.name == "core.restrict" {
            continue;
        }
        // No target at all: must be an error, never a silent success.
        // forward.list and forward.rule_list are reads that list everything when unrestricted.
        let lists = matches!(a.name, "forward.list" | "forward.rule_list");
        if !lists && r.call(a.name, json!({})).is_ok() {
            accepted.push(a.name);
        }
    }
    // Reads that list across everything are the only legitimate successes.
    assert!(
        accepted.is_empty(),
        "targeted actions that succeed with no target: {accepted:?}"
    );

    // Ambiguous labels: two panes with the same title never resolve by title.
    for _ in 0..2 {
        let n = ok(
            &r,
            "pane.new",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        );
        ok(
            &r,
            "pane.title",
            json!({"pane": n["pane"], "title": "twin"}),
        );
    }
    let e = r
        .call("target.resolve", json!({"target": "twin"}))
        .unwrap_err();
    assert_eq!(e.code, "ambiguous", "{}", e.message);
    assert!(
        r.call("target.resolve", json!({"target": "nope-not-here"}))
            .is_err()
    );
}

// ---- SCRIPT-006 ------------------------------------------------------------------------------

#[test]
fn raw_send_type_paste_run_and_job_have_distinct_acknowledgements() {
    let (r, _d) = rt_dir("acks");
    let s = sh(&r, "cat");
    let raw_ack = ok(
        &r,
        "session.send_text",
        json!({"session": s, "text": "echo hi\n"}),
    );
    assert_eq!(
        (
            raw_ack["mode"].clone(),
            raw_ack["submitted"].clone(),
            raw_ack["bytes"].clone()
        ),
        (json!("raw"), json!(false), json!(8))
    );
    let ty = ok(
        &r,
        "session.type_text",
        json!({"session": s, "text": "abc"}),
    );
    assert_eq!(
        (
            ty["mode"].clone(),
            ty["submitted"].clone(),
            ty["bytes"].clone()
        ),
        (json!("type"), json!(false), json!(3))
    );
    let paste = ok(
        &r,
        "session.paste",
        json!({"session": s, "text": "one line"}),
    );
    assert_eq!(
        (paste["mode"].clone(), paste["sent"].clone()),
        (json!("paste"), json!(true))
    );
    // None of the raw forms claims a completion or an exit status.
    for a in [&raw_ack, &ty, &paste] {
        assert!(
            a.get("completion").is_none() && a.get("exit").is_none(),
            "{a}"
        );
    }

    // run: submits one line and reports how it ended.
    let sh2 = sh(
        &r,
        r#"while :; do printf '\033]133;A\007$ '; read l || exit; printf '\033]133;C\007'; eval "$l"; printf '\033]133;D;%d\007' $?; done"#,
    );
    thread::sleep(Duration::from_millis(300));
    let run = ok(
        &r,
        "session.run",
        json!({"session": sh2, "command": "echo run-ack; false", "timeout_ms": 15000}),
    );
    assert_eq!(
        (run["mode"].clone(), run["submitted"].clone()),
        (json!("submit"), json!(true))
    );
    assert_eq!(run["completion"], "mark");
    assert_eq!(run["exit"], 1);
    assert!(run["output"].as_str().unwrap().contains("run-ack"));
    // A multi-line command is refused as run; it belongs to paste.
    assert_eq!(
        r.call("session.run", json!({"session": sh2, "command": "a\nb"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );

    // job.start: managed argv, never a shell.
    let j = ok(
        &r,
        "job.start",
        json!({"argv": ["/bin/echo", "a;b $HOME `x`"]}),
    );
    assert_eq!(
        (j["mode"].clone(), j["shell"].clone(), j["started"].clone()),
        (json!("argv"), json!(false), json!(true))
    );
    let id = j["job"].as_str().unwrap().to_string();
    let w = ok(&r, "job.wait", json!({"job": id, "timeout_ms": 15000}));
    assert_eq!(w["exit"], 0, "{w}");
    let out = ok(&r, "job.output", json!({"job": id}));
    assert!(
        out["text"].as_str().unwrap().contains("a;b $HOME `x`"),
        "{out}"
    );
    assert_eq!(
        r.call("job.start", json!({"argv": []})).unwrap_err().code,
        "invalid_params"
    );
}

// ---- SCRIPT-007 ------------------------------------------------------------------------------

#[test]
fn events_are_filtered_by_capability_and_gaps_force_a_resync() {
    let (r, _d) = rt_dir("events");
    let s1 = sh(&r, "sleep 30");
    let s2 = sh(&r, "sleep 30");
    ok(
        &r,
        "settings.set",
        json!({"key": "term.font_size", "value": 15}),
    );
    ok(
        &r,
        "session.rename",
        json!({"session": s2, "name": "other"}),
    );
    let mut only1 = Caller::full();
    only1.sessions = Some(vec![s1.clone()]);
    let res = events::poll_as(&r, &json!({"after": 0}), &only1).unwrap();
    let evs = res["events"].as_array().unwrap();
    assert_eq!(res["filtered"], true);
    assert!(!evs.is_empty());
    for e in evs {
        assert_eq!(e["data"]["session"], s1.as_str(), "leaked {e}");
    }
    let all = events::poll(&r, &json!({"after": 0})).unwrap();
    assert!(
        all["events"].as_array().unwrap().len() > evs.len(),
        "the unfiltered view has more"
    );
    assert!(
        all["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "settings.changed"),
        "untargeted event exists for the owner"
    );
    // A cursor over a filtered stream sees holes in seq without calling them gaps.
    let mut cur = Cursor::default();
    let a = cur.apply(&res);
    assert!(!a.gap && !a.fresh.is_empty());
    // Host-restricted callers see host events, not session ones.
    let mut hosts_only = Caller::full();
    hosts_only.hosts = Some(vec!["h9".into()]);
    let h = events::poll_as(&r, &json!({"after": 0}), &hosts_only).unwrap();
    assert!(
        h["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["data"].get("session").is_none()),
        "a host-restricted caller holds no session"
    );
    assert!(
        !events::visible_to(&only1, &json!({"settings": 1})),
        "untargeted hidden from a restricted caller"
    );
    assert!(events::visible_to(&Caller::full(), &json!({})));
    assert!(!events::visible_to(&only1, &json!({"session": s2})));
    assert!(!events::visible_to(
        &only1,
        &json!({"session": s1, "host_id": "x"})
    ));
    // A caller limited to sessions holds no pane, so an event that also names a pane is withheld,
    // as a call naming that pane would be refused (#441).
    assert!(!events::visible_to(
        &only1,
        &json!({"session": s1, "pane": "p"})
    ));

    // Over a real socket the restricted connection is allowed to poll and is filtered.
    let sock = serve(r.clone(), "events-sock");
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "core.restrict",
        json!({"scopes": ["read"], "target": {"sessions": [s1]}}),
    )
    .unwrap();
    let w = c.poll_events(0, 0).unwrap();
    assert_eq!(w["filtered"], true);
    assert!(
        w["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["data"]["session"] == s1.as_str())
    );
    let mut no_read = Client::connect(&sock).unwrap();
    no_read
        .call("core.restrict", json!({"scopes": ["input"]}))
        .unwrap();
    assert!(
        no_read
            .poll_events(0, 0)
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );

    // Reconnect after a daemon restart: a different boot id is a gap with a resync hint.
    let lost = events::poll(&r, &json!({"after": 3, "boot": "an-older-boot"})).unwrap();
    assert_eq!(
        (lost["gap"].clone(), lost["gap_reason"].clone()),
        (json!(true), json!("restarted"))
    );
    assert!(
        lost["resync"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a == "session.list")
    );
    let (r2, _d2) = rt_dir("events2");
    let mut cur2 = Cursor::default();
    cur2.apply(&events::poll(&r, &json!({"after": 0})).unwrap());
    assert!(
        cur2.apply(&events::poll(&r2, &json!({"after": 0})).unwrap())
            .gap,
        "new boot seen by the cursor"
    );
}

/// #441: a caller limited to panes or hosts holds no session, so a session-only event (such as
/// `session.resumed`, which carries the redacted argv) is withheld from it, like a call naming a
/// session it does not hold.
#[test]
fn target_restricted_callers_do_not_see_events_for_targets_they_do_not_hold() {
    let (r, _d) = rt_dir("events-dims");
    let s = sh(&r, "sleep 30");
    r.emit(
        "session.resumed",
        json!({"session": s, "argv": ["sleep", "30"], "requested": true}),
    );
    let all = events::poll(&r, &json!({"after": 0})).unwrap();
    assert!(
        all["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "session.resumed"),
        "the unrestricted caller sees the event the restricted ones must not"
    );
    let mut pane_only = Caller::full();
    pane_only.panes = Some(vec!["p-elsewhere".into()]);
    let mut host_only = Caller::full();
    host_only.hosts = Some(vec!["h-elsewhere".into()]);
    for (who, caller) in [("pane", &pane_only), ("host", &host_only)] {
        let res = events::poll_as(&r, &json!({"after": 0}), caller).unwrap();
        assert_eq!(res["filtered"], true);
        for e in res["events"].as_array().unwrap() {
            assert!(
                e["data"].get("session").is_none(),
                "{who}-restricted caller received a session event: {e}"
            );
        }
        assert!(!events::visible_to(caller, &json!({"session": s})));
        assert!(!events::visible_to(
            caller,
            &json!({"session": s, "pane": "p-elsewhere"})
        ));
    }
    // A caller that holds the session and its pane still sees the session's events.
    let mut pane_token = Caller::full();
    pane_token.panes = Some(vec!["p1".into()]);
    pane_token.sessions = Some(vec![s.clone()]);
    assert!(events::visible_to(&pane_token, &json!({"session": s})));
    assert!(events::visible_to(
        &pane_token,
        &json!({"session": s, "pane": "p1"})
    ));
    assert!(!events::visible_to(
        &pane_token,
        &json!({"session": s, "pane": "p2"})
    ));
    // Host events remain visible to the host's caller, and other hosts' are not.
    let mut h9 = Caller::full();
    h9.hosts = Some(vec!["h9".into()]);
    assert!(events::visible_to(&h9, &json!({"host_id": "h9"})));
    assert!(!events::visible_to(&h9, &json!({"host": "h8"})));
}

#[test]
fn slow_consumers_cannot_grow_memory_and_learn_they_missed_events() {
    let (r, _d) = rt_dir("slow");
    let mut slow = Cursor::default();
    for i in 0..5 {
        r.emit("test.tick", json!({"session": "s", "i": i}));
    }
    assert!(
        !slow
            .apply(&events::poll(&r, &json!({"after": 0})).unwrap())
            .gap
    );
    let held = slow.last;
    // The consumer stops reading while far more events than the retained window arrive.
    for i in 0..9000 {
        r.emit("test.tick", json!({"i": i}));
    }
    assert!(
        r.events_after(0, Duration::ZERO).len() <= 4096,
        "event log is bounded"
    );
    let res = events::poll(&r, &json!({"after": held, "boot": slow.boot})).unwrap();
    assert_eq!(
        (res["gap"].clone(), res["gap_reason"].clone()),
        (json!(true), json!("evicted"))
    );
    assert_eq!(
        res["events"],
        json!([]),
        "no partial replay that pretends to be complete"
    );
    assert_eq!(res["resync"]["then_poll_after"], res["last_seq"]);
    let a = slow.apply(&res);
    assert!(a.gap, "the cursor tells the consumer to resnapshot");
    // After resync from last_seq it is current again, with no further gap.
    r.emit("test.tick", json!({"i": "after"}));
    let next = slow.apply(&events::poll(&r, &json!({"after": slow.last})).unwrap());
    assert!(!next.gap);
    assert_eq!(next.fresh.len(), 1);
    // Many idle subscribers on a socket do not hold events: they only hold a thread each, capped.
    let sock = serve(r.clone(), "slow-sock");
    let mut clients: Vec<Client> = (0..20).map(|_| Client::connect(&sock).unwrap()).collect();
    for c in clients.iter_mut() {
        assert!(c.poll_events(0, 0).is_ok());
    }
}
