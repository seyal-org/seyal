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

fn wait_until<T>(check: impl Fn() -> Option<T>) -> T {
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

    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&custom)
        .env("SEYAL_STATE_DIR", &root)
        .current_dir(&root)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let mut daemon = common::Daemon {
        child,
        extra: vec![],
    };
    common::wait_ready(&custom);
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
