mod common;

use std::{
    io::Write,
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    client::Client,
    proto::ErrorBody,
    runtime::{ActionSpec, Runtime},
    server,
};

const SCREENSHOT: ActionSpec = ActionSpec {
    name: "ui.screenshot",
    description: "Save a screenshot",
    scope: "read",
    params: "{path:string}",
};

#[test]
fn extensions_are_instance_owned_and_release_the_registry_before_dispatch() {
    let rt = Runtime::new();
    let other = Runtime::new();
    let args = json!({"path": "shot.png"});
    let weak = Arc::downgrade(&rt);
    rt.register_untargeted_action(SCREENSHOT, move |p| {
        let rt = weak.upgrade().unwrap();
        rt.call("actions.describe", json!({"action": SCREENSHOT.name}))?;
        Ok(p)
    })
    .unwrap();
    assert_eq!(
        other
            .gate(&Caller::full(), SCREENSHOT.name, &args)
            .unwrap_err()
            .code,
        "unknown_method"
    );
    assert_eq!(
        other.call(SCREENSHOT.name, args.clone()).unwrap_err().code,
        "unknown_method"
    );
    let mut denied = Caller::full();
    denied.scopes.retain(|scope| scope != "read");
    assert_eq!(
        with_caller(Some(denied), || rt.call(SCREENSHOT.name, args.clone()))
            .unwrap_err()
            .code,
        "denied"
    );
    rt.register_untargeted_action(
        ActionSpec {
            name: "ui.screenshot_extra",
            ..SCREENSHOT
        },
        Ok,
    )
    .unwrap();
    for name in [
        SCREENSHOT.name,
        "session.list",
        "ui_screenshot.extra",
        "plugin.app.capture",
    ] {
        let spec = ActionSpec { name, ..SCREENSHOT };
        assert_eq!(
            rt.register_untargeted_action(spec, Ok).unwrap_err().code,
            "conflict"
        );
    }
    let invalid = ActionSpec {
        scope: "unknown",
        ..SCREENSHOT
    };
    assert_eq!(
        rt.register_untargeted_action(invalid, Ok).unwrap_err().code,
        "invalid_params"
    );

    let (send, recv) = mpsc::channel();
    let sent_args = args.clone();
    thread::spawn(move || send.send(rt.call(SCREENSHOT.name, sent_args)).unwrap());
    assert_eq!(
        recv.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(),
        args
    );
}

#[test]
fn live_extension_is_discoverable_and_callable_over_cli_and_mcp() {
    let rt = Runtime::new();
    let dir = std::env::temp_dir().join(format!(
        "sext-{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    let socket = dir.join("s");
    let (ready_tx, ready_rx) = mpsc::channel();
    let server_rt = rt.clone();
    let server_socket = socket.clone();
    thread::spawn(move || {
        server::serve_takeover(
            server_rt,
            &server_socket,
            || {
                ready_tx.send(()).unwrap();
                Ok(())
            },
            |_| {},
        )
        .unwrap()
    });
    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let mut client = Client::connect(&socket).unwrap();
    let args = json!({"path": "shot.png"});
    let before = client.call("api.schema", json!({})).unwrap();
    assert!(
        client
            .call(SCREENSHOT.name, args.clone())
            .unwrap_err()
            .to_string()
            .starts_with("unknown_method:")
    );
    rt.register_untargeted_action(SCREENSHOT, |p| {
        let path = p["path"].as_str().ok_or_else(|| ErrorBody {
            code: "invalid_params".into(),
            message: "path must be a string".into(),
        })?;
        Ok(json!({"path": path}))
    })
    .unwrap();

    let after = client
        .call("api.schema", json!({"action": SCREENSHOT.name}))
        .unwrap();
    assert_ne!(before["revision"], after["revision"]);
    let method = &after["methods"][0];
    assert_eq!(method["scope"], "read");
    assert_eq!(
        method["inputs"],
        json!([{"name":"path","required":true,"type":"string"}])
    );
    assert_eq!(method["target"], json!({"class":"untargeted","params":[]}));

    client
        .call("core.restrict", json!({"scopes":["read"]}))
        .unwrap();
    assert_eq!(client.call(SCREENSHOT.name, args.clone()).unwrap(), args);
    client
        .call("core.restrict", json!({"target":{"panes":["p1"]}}))
        .unwrap();
    assert!(
        client
            .call(SCREENSHOT.name, json!({"pane":"p1","path":"shot.png"}))
            .unwrap_err()
            .to_string()
            .starts_with("denied:")
    );

    let mut no_read = Client::connect(&socket).unwrap();
    no_read
        .call("core.restrict", json!({"scopes":["input"]}))
        .unwrap();
    assert!(
        no_read
            .call(SCREENSHOT.name, args.clone())
            .unwrap_err()
            .to_string()
            .starts_with("denied:")
    );

    let cli = |args: &[&str]| -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("SEYAL_SOCKET", &socket)
            .env_remove("SEYAL_STANDALONE")
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert!(
        cli(&["actions.list"])
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == SCREENSHOT.name)
    );
    assert_eq!(cli(&["help", SCREENSHOT.name])["params"], SCREENSHOT.params);
    assert_eq!(cli(&[SCREENSHOT.name, &args.to_string()]), args);

    // The MCP adapter holds nothing until a person opts in (F09).
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let mut mcp = Command::new(env!("CARGO_BIN_EXE_seyal-mcp"))
        .env("SEYAL_MCP_PROFILE", "full")
        .env("SEYAL_SOCKET", &socket)
        .env("SEYAL_SCOPES", "read")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_ui_screenshot","arguments":args}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seyal_ui_screenshot","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"seyal_ui_gone"}}),
    ] {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let out = mcp.wait_with_output().unwrap();
    assert!(out.status.success(), "{:?}", out);
    let mut replies: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    // Requests run side by side, so replies may arrive in any order: match them by id.
    replies.sort_by_key(|reply| reply["id"].as_u64());
    assert!(
        replies[0]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "seyal_ui_screenshot")
    );
    assert_eq!(replies[1]["result"]["isError"], false);
    assert_eq!(
        serde_json::from_str::<Value>(replies[1]["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap(),
        args
    );
    assert_eq!(replies[2]["result"]["isError"], true);
    assert_eq!(replies[3]["error"]["code"], -32602);
    common::remove_own(dir).unwrap();
}
