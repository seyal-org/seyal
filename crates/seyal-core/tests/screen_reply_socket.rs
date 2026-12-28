//! End-to-end proof that only the directly launched wrapper can request a frame challenge.
mod common;

use std::{
    fs,
    io::{BufRead, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).expect("control file exists")).unwrap()
}

fn write_json(path: &Path, value: &Value) {
    let temp = path.with_extension("tmp");
    fs::write(&temp, serde_json::to_vec(value).unwrap()).unwrap();
    fs::rename(temp, path).unwrap();
}

fn wait_for(path: &Path) {
    let end = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(
            Instant::now() < end,
            "timed out waiting for {}",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cooperative_wrapper_socket_e2e() {
    let root = common::unique_dir("screen-reply-e2e");
    let home = root.join("home");
    let xdg = root.join("runtime");
    let control = root.join("control.json");
    let locked = root.join("locked");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&xdg).unwrap();
    fs::set_permissions(&xdg, fs::Permissions::from_mode(0o700)).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "fixture_runner", "--nocapture"])
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &xdg)
        .env_remove("SEYAL_SOCKET")
        .env("SEYAL_SCREEN_REPLY_CONTROL", &control)
        .env("SEYAL_SCREEN_REPLY_LOCKED", &locked)
        .status()
        .unwrap();
    assert!(status.success(), "isolated socket fixture failed");
    if locked.exists() {
        return;
    }
}

#[test]
#[ignore]
fn fixture_runner() {
    let control = PathBuf::from(std::env::var_os("SEYAL_SCREEN_REPLY_CONTROL").unwrap());
    let wrapper = std::env::current_exe().unwrap();
    let rt = Runtime::with_state(Some(control.with_extension("layout.json")));
    let socket = seyal_client::socket::default_socket();
    let server_socket = socket.clone();
    let server_rt = Arc::clone(&rt);
    thread::spawn(move || server::serve_with(server_rt, &server_socket, &[]).unwrap());
    common::wait_ready(&socket);

    if let Err(error) = rt.call("settings.set", json!({"key":"packs.teamwork","value":"on"})) {
        if error.code == "locked" {
            let disabled = rt
                .call(
                    "agent.screen_reply_challenge",
                    json!({"agent":"peer","run_id":"run","task":"task"}),
                )
                .unwrap_err();
            assert_eq!(disabled.code, "unavailable");
            fs::write(
                std::env::var_os("SEYAL_SCREEN_REPLY_LOCKED").unwrap(),
                b"locked",
            )
            .unwrap();
            return;
        }
        panic!("enabling isolated Teamwork fixture failed: {error}");
    }

    let manifest = json!({"version":1,"kinds":{"cooperative":{
        "command":[wrapper,"--ignored","--exact","cooperative_wrapper_fixture","--nocapture","--",control],
        "rules":[{"id":"ready","state":"idle","contains":["fixture ready"]}],
        "screen_reply":{"protocol":"seyal-frame-v1"}
    }}});
    rt.call("agent.manifest_load", json!({"json":manifest.to_string()}))
        .unwrap();
    let sent = rt
        .call(
            "agent.task",
            json!({"new":{"name":"peer","kind":"cooperative","placement":"tab","wait_ready":true,"ready_timeout_ms":5000},"task":"Reply with the fixture result.","reply":"turn","access":"read"}),
        )
        .unwrap();
    fs::write(&control, b"go").unwrap();
    let challenged = control.with_extension("challenge.json");
    let challenge_deadline = Instant::now() + Duration::from_secs(10);
    while !challenged.exists() {
        assert!(
            Instant::now() < challenge_deadline,
            "wrapper did not challenge; agent={}; task={}",
            rt.call("agent.get", json!({"agent":"peer"})).unwrap(),
            sent
        );
        thread::sleep(Duration::from_millis(10));
    }
    let challenge: Value = read_json(&challenged);
    assert_eq!(challenge["code"], "ok", "{challenge}");
    assert!(challenge["session"].is_string());
    assert!(challenge["generation"].as_u64().is_some());
    let untrusted = control.with_extension("untrusted.json");
    write_json(
        &untrusted,
        &json!({"agent":"peer","run_id":"not-this-run","task":"t999999"}),
    );
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "unqualified_process_fixture",
            "--nocapture",
            "--",
        ])
        .arg(&untrusted)
        .status()
        .unwrap();
    assert!(status.success(), "unqualified socket peer fixture failed");
    let untrusted_result: Value = read_json(&untrusted.with_extension("result.json"));
    assert_eq!(untrusted_result["code"], "denied", "{untrusted_result}");
    let pending = rt
        .call(
            "agent.await",
            json!({"tasks":[sent["task"]],"timeout_ms":50}),
        )
        .unwrap();
    assert!(
        pending["done"]
            .as_array()
            .is_some_and(|done| done.is_empty()),
        "frame must not settle: {pending}"
    );
    let report = rt
        .call(
            "agent.report",
            json!({
                "agent":"peer",
                "run_id":sent["run_id"],
            "state":"done",
                "seq":2,
                "message":"independent stamped settlement",
                "submission":{"session":challenge["session"],"generation":challenge["generation"]}
            }),
        )
        .unwrap();
    assert_eq!(report["applied"], true, "{report}");
    let settled = rt
        .call(
            "agent.await",
            json!({"tasks":[sent["task"]],"timeout_ms":2000}),
        )
        .unwrap();
    assert_eq!(
        settled["done"][0]["result"]["text"],
        "fixture reply",
        "{settled}; agent={}",
        rt.call("agent.get", json!({"agent":"peer"})).unwrap()
    );
    assert_eq!(
        settled["done"][0]["result"]["source"], "screen",
        "{settled}"
    );
    assert_eq!(settled["done"][0]["result"]["untrusted"], true, "{settled}");
    let stop = control.with_extension("stop");
    fs::write(stop, b"stop").unwrap();
    let _ = rt.call("agent.close", json!({"agent":"peer","confirm":true}));
}

#[test]
#[ignore]
fn unqualified_process_fixture() {
    let args: Vec<_> = std::env::args_os().collect();
    let marker = args.iter().position(|arg| arg == "--").unwrap();
    let path = PathBuf::from(&args[marker + 1]);
    let binding = read_json(&path);
    let mut client = seyal_client::Client::connect_default().unwrap();
    let error = client
        .call_checked("agent.screen_reply_challenge", binding)
        .unwrap()
        .unwrap_err();
    write_json(
        &path.with_extension("result.json"),
        &json!({"code":error.code}),
    );
}

#[test]
#[ignore]
fn cooperative_wrapper_fixture() {
    let args: Vec<_> = std::env::args_os().collect();
    let marker = args.iter().position(|arg| arg == "--").unwrap();
    let control = PathBuf::from(&args[marker + 1]);
    let ready = b"\x1b[2J\x1b[Hfixture ready\r\n> ";
    std::io::stdout().lock().write_all(ready).unwrap();
    std::io::stdout().lock().flush().unwrap();
    wait_for(&control);
    let agent = std::env::var("SEYAL_AGENT_NAME").expect("launch agent identity");
    let run_id = std::env::var("SEYAL_RUN").expect("launch run identity");
    let stdin = std::io::stdin();
    let mut termios = rustix::termios::tcgetattr(&stdin).expect("PTY stdin termios");
    let original = termios.clone();
    termios
        .local_modes
        .remove(rustix::termios::LocalModes::ECHO);
    rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &termios)
        .expect("disable PTY echo");
    let mut task_header = String::new();
    stdin.lock().read_line(&mut task_header).unwrap();
    rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &original)
        .expect("restore PTY echo");
    let task = task_header
        .split_whitespace()
        .find(|word| word.starts_with('t') && word[1..].chars().all(|ch| ch.is_ascii_digit()))
        .expect("delivered task header has an id");
    let binding = json!({"agent":agent,"run_id":run_id,"task":task});
    let mut client = seyal_client::Client::connect_default().unwrap();
    let mut wrong = binding.clone();
    wrong["task"] = json!("t999999");
    assert_eq!(
        client
            .call_checked("agent.screen_reply_challenge", wrong)
            .unwrap()
            .unwrap_err()
            .code,
        "stale_submission"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let challenge = loop {
        match client.call_checked("agent.screen_reply_challenge", binding.clone()) {
            Ok(Ok(challenge)) => break challenge,
            Ok(Err(error))
                if matches!(error.code.as_str(), "stale_submission" | "denied")
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(25));
            }
            result => panic!("challenge was refused: {result:?}"),
        }
    };
    assert_eq!(
        client
            .call_checked("agent.screen_reply_challenge", binding.clone())
            .unwrap()
            .unwrap_err()
            .code,
        "conflict"
    );
    let nonce = challenge["nonce"].as_str().unwrap();
    assert_eq!(nonce.len(), 32);
    let events = client
        .call_checked("events.poll", json!({"after":0,"limit":100}))
        .unwrap()
        .unwrap();
    assert!(
        !serde_json::to_string(&events).unwrap().contains(nonce),
        "nonce must not enter event history"
    );
    let receipt = control.with_extension("challenge.json");
    write_json(
        &receipt,
        &json!({"code":"ok","session":challenge["session"],"generation":challenge["generation"]}),
    );
    let frame =
        format!("[[seyal-reply:v1:{nonce}:13]]\nfixture reply\n[[/seyal-reply:v1:{nonce}]]\n");
    std::io::stdout()
        .lock()
        .write_all(frame.as_bytes())
        .unwrap();
    std::io::stdout().lock().flush().unwrap();
    let stop = control.with_extension("stop");
    let end = Instant::now() + Duration::from_secs(10);
    while !stop.exists() {
        assert!(Instant::now() < end, "fixture wrapper timed out");
        thread::sleep(Duration::from_millis(10));
    }
}
