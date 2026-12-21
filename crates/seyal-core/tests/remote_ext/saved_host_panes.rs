use super::*;

#[test]
fn saved_host_open_commits_route_location_and_events_with_placement() {
    let (r, d) = rt_in("saved-open");
    let host = add(
        &r,
        "build box",
        "saved-open.example",
        json!({"port": 2244, "identity_file": "/tmp/test-key"}),
    );
    let created = ok(
        &r,
        "pane.new",
        json!({"argv":["/bin/sh", "-c", "sleep 60"]}),
    );
    let anchor = created["pane"].as_str().unwrap().to_string();
    let ordinary = ok(
        &r,
        "token.issue",
        json!({"label":"ordinary token","kind":"agent","subject":"ordinary-saved-host-test",
            "scopes":["read","control"],"panes":[anchor.clone()],"hosts":[host.clone()],"ttl_secs":600}),
    );
    let mut caller = seyal_core::access::Caller::full();
    caller.scopes = vec!["read".into(), "control".into()];
    caller.panes = Some(vec![anchor.clone()]);
    caller.hosts = Some(vec![host.clone()]);
    caller.actions = Some(vec!["remote.open_session".into()]);
    caller.token = Some(ordinary["token_id"].as_str().unwrap().to_owned());
    let denied = seyal_core::access::with_caller(Some(caller), || {
        r.call(
            "remote.open_session",
            json!({"host_id":host,"pane":anchor,"placement":"split"}),
        )
    })
    .unwrap_err();
    assert_eq!(
        denied.code, "denied",
        "a generic token cannot be promoted by its caller allowlist"
    );
    let before_sessions = ok(&r, "session.list", json!({})).as_array().unwrap().len();
    assert_eq!(
        code(
            &r,
            "remote.open_session",
            json!({"host_id":host,"pane":"missing-pane","placement":"split"}),
        ),
        "not_found"
    );
    assert_eq!(
        code(
            &r,
            "remote.open_session",
            json!({"host_id":host,"pane":anchor,"placement":"new_tab","dir":"right"}),
        ),
        "invalid_params"
    );
    assert_eq!(
        ok(&r, "session.list", json!({})).as_array().unwrap().len(),
        before_sessions,
        "rejected targets start no child"
    );
    let opened = ok(
        &r,
        "remote.open_session",
        json!({"host_id":host,"pane":anchor,"placement":"split","dir":"down"}),
    );
    let pane = opened["pane"].as_str().unwrap();
    let session = opened["session"].as_str().unwrap();
    assert_eq!(opened["label"], "build box");
    let titles = ok(&r, "pane.titles", json!({}));
    let title = titles
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .unwrap();
    assert_eq!(title["saved_host"]["id"], host);
    assert_eq!(title["saved_host"]["label"], "build box");
    assert_eq!(title["saved_host"]["endpoint"], "me@saved-open.example");
    let rows = ok(&r, "panel.state", json!({"processes":false}));
    let row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .unwrap();
    assert_eq!(row["host"], "me@saved-open.example");
    assert_eq!(row["saved_host"]["label"], "build box");
    let listed = ok(&r, "session.list", json!({}));
    let route = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["session"] == session)
        .unwrap();
    assert_eq!(route["saved_host_id"], host);
    assert_eq!(route["saved_host_label"], "build box");
    assert!(
        route["saved_host_route"]
            .as_str()
            .unwrap()
            .contains("saved-open.example")
    );
    ok(
        &r,
        "pane.multifocus",
        json!({"pane":anchor,"selected":true}),
    );
    ok(&r, "pane.multifocus", json!({"pane":pane,"selected":true}));
    let broadcast = ok(&r, "pane.broadcast_text", json!({"text":"probe"}));
    assert_eq!(broadcast["needs_confirm"], true);
    assert!(
        broadcast["hosts"].as_array().unwrap().iter().any(|host| {
            host.as_str().is_some_and(|host| {
                host.contains("build box") && host.contains("saved-open.example")
            })
        }),
        "confirmation names the saved label and launch route: {broadcast}"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(fake_dir().join("env-log"))
        .unwrap_or_default()
        .lines()
        .any(|line| line.starts_with("ENV host=saved-open.example "))
        && std::time::Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(20));
    }
    let child_log = log_lines("saved-open.example");
    let env_log = std::fs::read_to_string(fake_dir().join("env-log")).unwrap_or_default();
    let argv = child_log
        .iter()
        .find(|line| line.contains("-tt"))
        .expect("saved-host child logged its interactive argv");
    assert!(argv.contains("-p 2244 -i /tmp/test-key"), "{argv}");
    assert!(argv.contains("-- me@saved-open.example"), "{argv}");
    assert!(
        env_log
            .lines()
            .any(|line| line == "ENV host=saved-open.example token_present= pane_present= session_present= cli_present="),
        "the saved-host child inherited no Seyal runtime context: {env_log:?}"
    );
    let events = ok(&r, "events.poll", json!({})).as_array().unwrap().clone();
    let created_at = events
        .iter()
        .position(|e| e["kind"] == "session.created" && e["data"]["session"] == session)
        .unwrap();
    let layout_at = events
        .iter()
        .position(|e| e["kind"] == "layout.changed" && e["data"]["action"] == "remote.open_session")
        .unwrap();
    assert!(
        created_at < layout_at,
        "creation publishes before layout notification"
    );
    let detached = ok(&r, "pane.detach", json!({"pane":pane}));
    assert_eq!(detached["session"], session);
    let attached = ok(
        &r,
        "pane.attach",
        json!({"session":session,"pane":anchor,"dir":"right"}),
    );
    let attached_pane = attached["pane"].as_str().unwrap();
    let attached_title = ok(&r, "pane.titles", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["pane"] == attached_pane)
        .unwrap()
        .clone();
    assert_eq!(attached_title["saved_host"]["id"], host);
    assert_eq!(attached_title["saved_host"]["label"], "build box");
    drop(r);
    let restored = Runtime::with_state(Some(d.join("layout.json")));
    let titles = ok(&restored, "pane.titles", json!({}));
    let historical = titles
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == attached_pane)
        .unwrap();
    assert_eq!(historical["saved_host"]["label"], "build box");
    let rows = ok(&restored, "panel.state", json!({"processes":false}));
    let row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == attached_pane)
        .unwrap();
    assert!(
        row["host"].is_null(),
        "restored shell execution stays local"
    );
    assert_eq!(row["saved_host"]["label"], "build box");
}

#[test]
fn only_a_single_purpose_custom_grant_can_open_saved_hosts_over_real_mcp_stdio() {
    use std::io::{BufRead, BufReader, Write};

    let (r, d) = rt_in("saved-mcp");
    let host = add(&r, "MCP host", "saved-mcp.example", json!({}));
    let anchor_info = ok(
        &r,
        "pane.new",
        json!({"argv":["/bin/sh", "-c", "sleep 60"]}),
    );
    let anchor = anchor_info["pane"].as_str().unwrap().to_string();
    let anchor_session = anchor_info["session"].as_str().unwrap().to_string();
    let sock = d.join("mcp.sock");
    let (server_rt, server_sock) = (r.clone(), sock.clone());
    thread::spawn(move || server::serve(server_rt, &server_sock).unwrap());
    wait_for_socket(&sock);

    let normal = std::process::Command::new(env!("CARGO_BIN_EXE_seyal-mcp"))
        .env("SEYAL_SOCKET", &sock)
        .env_remove("SEYAL_TOKEN")
        .env_remove("SEYAL_PANE_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut normal = normal.unwrap();
    let mut stdin = normal.stdin.take().unwrap();
    let mut stdout = BufReader::new(normal.stdout.take().unwrap());
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
    )
    .unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let normal_list: Value = serde_json::from_str(&line).unwrap();
    assert!(
        !normal_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "seyal_remote_open_session")
    );
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_remote_open_session","arguments":{"host_id":host,"pane":anchor,"placement":"split"}}})).unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    let denied: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        denied["result"]["isError"], true,
        "shared MCP profile cannot open saved hosts: {denied}"
    );
    drop(stdin);
    let _ = normal.wait();

    let request = json!({"label":"saved host opener","kind":"agent","subject":"saved-host-mcp-test",
        "scopes":["read","control"],"sessions":[anchor_session],"panes":[anchor.clone()],"hosts":[host.clone()],"actions":["remote.open_session"],"ttl_secs":600});
    let preview = ok(&r, "token.issue", request.clone());
    assert_eq!(preview["actions"], json!(["remote.open_session"]));
    let mut confirmed = request;
    confirmed["confirm"] = json!(true);
    confirmed["digest"] = preview["digest"].clone();
    let issued = ok(&r, "token.issue", confirmed);
    let token = issued["token"].as_str().unwrap();

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_seyal-mcp"));
    cmd.env("SEYAL_SOCKET", &sock)
        .env("SEYAL_TOKEN", token)
        .env("SEYAL_MCP_PROFILE", "full")
        .env_remove("SEYAL_SCOPES")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
    )
    .unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    let custom_list: Value = serde_json::from_str(&line).unwrap();
    assert!(
        custom_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "seyal_remote_open_session"),
        "full MCP mode discovers the custom grant action"
    );
    assert!(
        !custom_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "seyal_session_read")
    );
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_remote_open_session","arguments":{"host_id":host,"pane":anchor,"placement":"new_tab"}}})).unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    let allowed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        allowed["result"]["isError"], false,
        "explicit grant works over MCP stdio: {allowed}"
    );
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seyal_session_read","arguments":{"session":anchor_session}}})).unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    let denied_read: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        denied_read["result"]["isError"], true,
        "single-action grant cannot read sessions"
    );
    drop(stdin);
    let _ = child.wait();

    let host_profile_request = json!({"label":"host profile","kind":"agent","subject":"saved-host-profile-test",
        "profile":"mcp","scopes":["read","control"],"panes":[anchor.clone()],"hosts":[host.clone()],"ttl_secs":600});
    let preview = ok(&r, "token.issue", host_profile_request.clone());
    let mut confirmed = host_profile_request;
    confirmed["confirm"] = json!(true);
    confirmed["digest"] = preview["digest"].clone();
    let profile_token = ok(&r, "token.issue", confirmed)["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut scoped = std::process::Command::new(env!("CARGO_BIN_EXE_seyal-mcp"));
    scoped
        .env("SEYAL_SOCKET", &sock)
        .env("SEYAL_TOKEN", profile_token)
        .env("SEYAL_MCP_PROFILE", "full")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut scoped = scoped.spawn().unwrap();
    let mut stdin = scoped.stdin.take().unwrap();
    let mut stdout = BufReader::new(scoped.stdout.take().unwrap());
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
    )
    .unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    let scoped_list: Value = serde_json::from_str(&line).unwrap();
    assert!(
        !scoped_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "seyal_remote_open_session")
    );
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_remote_open_session","arguments":{"host_id":host,"pane":anchor,"placement":"split"}}})).unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    let scoped_call: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        scoped_call["result"]["isError"], true,
        "host-scoped MCP profile cannot open saved hosts: {scoped_call}"
    );
    drop(stdin);
    let _ = scoped.wait();
}
