//! Tools in a managed pane follow its service even when the default socket is also live (#528).
mod common;

use std::{
    io::ErrorKind,
    os::unix::net::UnixListener,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::client::Client;

fn wait_until<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "pane tool did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cli_and_mcp_follow_the_panes_custom_socket_without_touching_the_default() {
    let root = common::unique_dir("pane-route");
    let custom = root.join("custom.sock");
    let standard = seyal_core::server::default_socket();
    // A listening decoy catches even a connect-only probe, before it could send a token.
    let decoy = UnixListener::bind(&standard).unwrap();
    decoy.set_nonblocking(true).unwrap();

    let mut daemon = start_daemon(&root, &custom);
    let mut owner = Client::connect(&custom).unwrap();
    let script = r#"
set -eu
cd "$4"
test -z "${SEYAL_SOCKET:-}"
test -n "${SEYAL_PANE_ROUTE:-}"
"$1" --json agent report working 'routed report' > cli.json
mkfifo requests
"$2" <requests >mcp.json &
exec 3>requests
printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"seyal_session_read\",\"arguments\":{\"session\":\"$SEYAL_SESSION\"}}}" >&3
# Even an explicit override may not send this pane's credential to a different service.
SEYAL_SOCKET="$3" "$1" --json agent report done > wrong.out 2>&1 || printf '%s\n' "$?" > wrong.code
read -r hold
"#;
    let pane = owner
        .call(
            "pane.new",
            json!({"argv": ["/bin/sh", "-c", script, "pane-route",
                env!("CARGO_BIN_EXE_seyalctl"), env!("CARGO_BIN_EXE_seyal-mcp"), standard, root],
                "dir": "right"}),
        )
        .unwrap();
    owner.call("files.roots", json!({"set": [&root]})).unwrap();
    let ordinary = root.join("ordinary.txt");
    std::fs::write(&ordinary, "ordinary file").unwrap();
    owner
        .call("files.preview", json!({"path": ordinary}))
        .unwrap();
    let descriptor = root.join("pane-service.json");
    let contents = std::fs::read(&descriptor).unwrap();
    let mut assert_store_refusal = |path: &Path| {
        let preview = owner
            .call("files.preview", json!({"path": path}))
            .unwrap_err();
        assert_eq!(preview.kind(), Some(seyal_protocol::ErrorCode::Denied));
        assert!(
            preview.to_string().contains("Seyal's own stores"),
            "{preview}"
        );
        let capture = owner
            .call(
                "capture.start",
                json!({"session": pane["session"], "path": path, "overwrite": true}),
            )
            .unwrap_err();
        assert_eq!(
            capture.kind(),
            Some(seyal_protocol::ErrorCode::Denied),
            "{capture:?}"
        );
        assert!(
            capture.to_string().contains("Seyal's own stores"),
            "{capture}"
        );
    };
    assert_store_refusal(&descriptor);
    let alternate_name = root.join("route-file-link.json");
    std::fs::hard_link(&descriptor, &alternate_name).unwrap();
    assert_store_refusal(&alternate_name);
    assert_eq!(std::fs::read(descriptor).unwrap(), contents);

    let cli = wait_until(|| value(&root.join("cli.json")));
    assert_eq!(cli["applied"], true, "{cli}");
    let mcp = wait_until(|| value(&root.join("mcp.json")));
    assert_eq!(mcp["id"], 1, "{mcp}");
    assert_ne!(mcp["result"]["isError"], true, "{mcp}");
    assert!(mcp["result"]["content"][0]["text"].is_string(), "{mcp}");
    let refusal = wait_until(|| {
        std::fs::read_to_string(root.join("wrong.out"))
            .ok()
            .filter(|s| !s.is_empty())
    });
    assert!(refusal.contains("different service"), "{refusal}");
    let observed = owner
        .call("agent.get", json!({"agent": cli["agent"]}))
        .unwrap();
    assert_eq!(observed["pane"], pane["pane"], "{observed}");
    assert_eq!(observed["reported_message"], "routed report", "{observed}");
    assert!(matches!(
        decoy.accept(),
        Err(error) if error.kind() == ErrorKind::WouldBlock
    ));

    owner.call("core.stop", json!({})).unwrap();
    assert!(daemon.wait().unwrap().success());
}

fn value(path: &Path) -> Option<serde_json::Value> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn start_daemon(root: &Path, custom: &Path) -> common::Daemon {
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(custom)
        .env("SEYAL_STATE_DIR", root)
        .current_dir(root)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let daemon = common::Daemon {
        child,
        extra: vec![],
    };
    common::wait_ready(custom);
    daemon
}

#[test]
fn resumed_session_reads_its_own_custom_service_with_the_default_also_live() {
    let root = common::unique_dir("resume-route");
    let custom = root.join("named.sock");
    // The runner sets an explicit socket, but pane children discover the implicit candidates.
    let explicit = seyal_core::server::default_socket();
    let standard = seyal_client::socket::candidates()
        .into_iter()
        .find(|socket| *socket != explicit)
        .unwrap();
    let directory = standard.parent().unwrap();
    std::fs::create_dir_all(directory).unwrap();
    common::restrict(directory);
    let decoy = UnixListener::bind(&standard).unwrap();
    decoy.set_nonblocking(true).unwrap();

    let session = {
        let mut daemon = start_daemon(&root, &custom);
        let mut owner = Client::connect(&custom).unwrap();
        let pane = owner
            .call(
                "pane.new",
                json!({"argv": ["/bin/sh", "-c", "read -r hold"]}),
            )
            .unwrap();
        owner.call("core.stop", json!({})).unwrap();
        assert!(daemon.wait().unwrap().success());
        pane["session"].clone()
    };

    let mut daemon = start_daemon(&root, &custom);
    let mut owner = Client::connect(&custom).unwrap();
    let report = root.join("resumed.json");
    let script = r#"
set -eu
test -n "${SEYAL_SESSION:-}"
test -z "${SEYAL_PANE_TOKEN:-}${SEYAL_PANE:-}${SEYAL_SOCKET:-}"
echo resumed-on-this-service
params=$(printf '{"session":"%s","contains":"resumed-on-this-service","timeout_ms":10000}' "$SEYAL_SESSION")
"$1" --json session.wait "$params" > "$2"
read -r hold
"#;
    let resumed = owner
        .call(
            "session.resume",
            json!({"session": session, "argv": ["/bin/sh", "-c", script, "resume-route",
            env!("CARGO_BIN_EXE_seyalctl"), report]}),
        )
        .unwrap();
    assert_eq!(resumed["origin"], "resumed", "{resumed}");
    let output = wait_until(|| {
        let screen = owner
            .call("session.read", json!({"session": session}))
            .unwrap();
        assert_ne!(
            screen["exited"], true,
            "the resumed program exited: {screen}"
        );
        assert!(
            matches!(decoy.accept(), Err(error) if error.kind() == ErrorKind::WouldBlock),
            "the resumed session's CLI contacted the default service",
        );
        value(&report)
    });
    assert_eq!(output["matched"], true, "{output}");

    owner.call("core.stop", json!({})).unwrap();
    assert!(daemon.wait().unwrap().success());
}
