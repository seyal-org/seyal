use super::*;

pub(super) fn run() {
    let (rt, dir) = fixture();
    let parent = call(
        &rt,
        "agent.start",
        json!({
            "name":"pane_parent",
            "kind":"fixture",
            "cwd":dir,
            "argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 60"],
            "placement":"tab",
            "focus":false
        }),
    );
    let session = parent["session"].as_str().expect("pane session");
    let end = Instant::now() + Duration::from_secs(10);
    let token = loop {
        let view = call(&rt, "session.read", json!({"session":session}));
        if let Some(token) = view["text"]
            .as_str()
            .and_then(|text| text.split("TOK=").nth(1))
            .and_then(|text| text.split_whitespace().next())
            .filter(|token| token.starts_with("syt_"))
        {
            break token.to_owned();
        }
        assert!(Instant::now() < end, "pane token did not appear: {view}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let socket = dir.join("pane-task.sock");
    let (server_rt, server_socket) = (rt.clone(), socket.clone());
    std::thread::spawn(move || server::serve_with(server_rt, &server_socket, &[]).unwrap());
    common::wait_ready(&socket);
    let mut pane = Client::connect(&socket).unwrap();
    let auth = pane.call("core.auth", json!({"token":token})).unwrap();
    pane.call("core.restrict", json!({"profile":"mcp"}))
        .unwrap();

    let spoof = pane.call(
        "agent.task",
        json!({
            "from":"pane_parent",
            "new":{"name":"spoofed_child","kind":"fixture","cwd":dir,"driver":"acp","from":"other"},
            "task":"inspect fixture",
            "request_id":"pane-acp-spoof"
        }),
    );
    let spoof_error = spoof.unwrap_err().to_string();
    assert!(
        spoof_error.starts_with("denied"),
        "the public `new.from` field must stay unsupported: {spoof_error}"
    );
    assert_eq!(
        rt.call("agent.get", json!({"agent":"spoofed_child"}))
            .unwrap_err()
            .code,
        "not_found"
    );

    let malformed = json!({
        "from":"pane_parent",
        "new":{"name":"pane_acp_child","kind":"fixture","cwd":7,"driver":"acp"},
        "task":"inspect fixture",
        "request_id":"pane-acp-task-one"
    });
    let refused = pane.call("agent.task", malformed).unwrap_err();
    assert!(
        refused.to_string().starts_with("invalid_params"),
        "{refused:?}"
    );
    let malformed_context = json!({
        "from":"pane_parent",
        "new":{"name":"pane_acp_child","kind":"fixture","cwd":dir,"driver":"acp"},
        "task":"inspect fixture",
        "request_id":"pane-acp-task-one",
        "context":{"recap":1}
    });
    assert!(
        pane.call("agent.task", malformed_context)
            .unwrap_err()
            .to_string()
            .starts_with("invalid_params")
    );
    assert_eq!(
        rt.call("agent.get", json!({"agent":"pane_acp_child"}))
            .unwrap_err()
            .code,
        "not_found",
        "invalid calls must not reserve or publish a child"
    );

    let task = pane
        .call(
            "agent.task",
            json!({
                "from":"pane_parent",
                "new":{"name":"pane_acp_child","kind":"fixture","cwd":dir,"driver":"acp"},
                "task":"inspect fixture",
                "request_id":"pane-acp-task-one",
                "reply":"turn"
            }),
        )
        .unwrap_or_else(|error| panic!("pane agent.task failed: {error}"));
    let retried = pane
        .call(
            "agent.task",
            json!({
                "from":"pane_parent",
                "new":{"name":"pane_acp_child","kind":"fixture","cwd":dir,"driver":"acp"},
                "task":"inspect fixture",
                "request_id":"pane-acp-task-one",
                "reply":"turn"
            }),
        )
        .unwrap_or_else(|error| panic!("pane agent.task retry failed: {error}"));
    assert_eq!(retried["task"], task["task"]);
    assert_eq!(task["driver"], "acp", "{task}");
    let child = call(&rt, "agent.get", json!({"agent":"pane_acp_child"}));
    assert_eq!(child["driver"], "acp", "{child}");
    assert_eq!(child["parent_run_id"], parent["run_id"], "{child}");
    let awaited = pane
        .call(
            "agent.await",
            json!({"tasks":[task["task"]],"timeout_ms":8000}),
        )
        .unwrap_or_else(|error| panic!("pane agent.await failed: {error}"));
    assert_eq!(awaited["done"][0]["status"], "done", "{awaited}");
    assert_eq!(awaited["done"][0]["result"]["source"], "acp", "{awaited}");
    assert_eq!(count(&dir, "prompt"), 1);
    assert!(
        rt.call("run.takeover", json!({"run_id":child["run_id"]}))
            .is_err()
    );
    assert_eq!(count(&dir, "close"), 0);
    assert_eq!(count(&dir, "takeover"), 0);
    call(
        &rt,
        "agent.close",
        json!({"agent":"pane_acp_child","confirm":true}),
    );
    wait_saved(&rt, &child["run_id"]);
    let recovered = call(&rt, "run.takeover", json!({"run_id":child["run_id"]}));
    assert_eq!(recovered["driver"], "pty", "{recovered}");
    assert_eq!(recovered["run_id"], child["run_id"], "{recovered}");
    assert!(
        pane.call(
            "session.write",
            json!({"session":recovered["session"],"text":"old grant must not reach recovered PTY"}),
        )
        .is_err(),
        "the original pane grant cannot use the fresh owner PTY"
    );
    let revoked = call(&rt, "token.revoke", json!({"token_id":auth["token_id"]}));
    assert!(
        !revoked["stopped"].to_string().contains("pane_acp_child"),
        "{revoked}"
    );
    let owner_view = call(&rt, "agent.get", json!({"agent":"pane_acp_child"}));
    assert_eq!(owner_view["run_id"], child["run_id"], "{owner_view}");
    assert_eq!(owner_view["session"], recovered["session"], "{owner_view}");
    assert_eq!(owner_view["pane"], recovered["pane"], "{owner_view}");
    call(
        &rt,
        "agent.close",
        json!({"agent":"pane_acp_child","confirm":true}),
    );
    close_named(&rt, "pane_parent");
    rt.shutdown(Duration::from_secs(2));
}
