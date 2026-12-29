//! Agent lifecycle end to end: open (tab/split/auto), arrange, close, hand over, and starting an
//! agent from inside an agent's pane with the pane's own token. Stand-in agents are plain shell
//! loops; the daemon socket and the real `seyalctl` binary carry the calls a pane tool would make.
mod common;

use std::{
    path::PathBuf,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}
fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(25);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn screen(r: &Arc<Runtime>, agent: &str) -> String {
    // `agent.get` masks tokens in the screen text; a test that needs the raw text asks to read it.
    r.call("agent.read", json!({"agent": agent, "redact": false}))
        .map(|v| s(&v["text"]))
        .unwrap_or_default()
}
fn tmp_sock(rt: Arc<Runtime>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sal{}-{:x}", std::process::id(), rand_tag()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt, sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}
fn rand_tag() -> u64 {
    common::unique_id()
}

/// A stand-in agent: prints its identity and token, then echoes every line it is given, showing a prompt whenever it waits.
const STANDIN: &str = "printf 'ID=%s\\nTOK=%s\\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";
/// One that always looks busy.
const BUSY: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn standin() -> Value {
    json!(["/bin/sh", "-c", STANDIN])
}
fn token_of(r: &Arc<Runtime>, agent: &str) -> String {
    until("token printed", || {
        let t = screen(r, agent);
        t.split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    })
}
fn ready(r: &Arc<Runtime>, agent: &str) {
    until("agent idle", || {
        (screen(r, agent).contains("standin-ready")
            && ok(r, "agent.get", json!({"agent": agent}))["state"] == "idle")
            .then_some(())
    });
}
fn active_tab(r: &Arc<Runtime>) -> String {
    let m = ok(r, "layout.get", json!({}));
    let m = &m["model"];
    let w = &m["workspaces"][m["active_workspace"].as_u64().unwrap() as usize];
    s(&w["tabs"][w["active_tab"].as_u64().unwrap() as usize]["id"])
}

/// Runs `seyalctl <args>` as the tool inside `pane` would: its token, nothing else.
fn pane_ctl(sock: &PathBuf, pane: &str, token: &str, args: &[&str]) -> (bool, Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env("SEYAL_PANE_TOKEN", token)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    (
        out.status.success(),
        v,
        format!("{stdout}{}", String::from_utf8_lossy(&out.stderr)),
    )
}

/// Speaks MCP to the real `seyal-mcp` binary with a pane's own token, as a tool in that pane would.
fn mcp_request_in_pane(sock: &PathBuf, pane: &str, token: &str, msg: Value) -> Value {
    use std::io::{BufRead, BufReader, Write};
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyal-mcp"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env("SEYAL_PANE_TOKEN", token)
        .env_remove("SEYAL_TOKEN")
        .env_remove("SEYAL_SCOPES")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    writeln!(stdin, "{msg}").unwrap();
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    drop(stdin);
    let _ = child.wait();
    serde_json::from_str(&line).unwrap()
}

fn mcp_in_pane(sock: &PathBuf, pane: &str, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let r = mcp_request_in_pane(
        sock,
        pane,
        token,
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":args}}),
    );
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (
        r["result"]["isError"] == true,
        serde_json::from_str(&text).unwrap_or(json!(text)),
    )
}

#[test]
fn an_agent_opens_a_tab_hands_over_work_and_the_result_returns() {
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);
    let sock = tmp_sock(rt.clone());
    // A person starts agent `a` in its own tab.
    let a = ok(
        &rt,
        "agent.start",
        json!({"name": "a", "kind": "standin", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    assert_eq!(a["tab"]["name"], "a", "the tab is named after the agent");
    ready(&rt, "a");
    let (pa, ta) = (s(&a["pane"]), token_of(&rt, "a"));
    let first_tab = active_tab(&rt);

    // From inside a's pane: start another agent in a new tab, with a first prompt.
    let (done, b, log) = pane_ctl(
        &sock,
        &pa,
        &ta,
        &[
            "agent", "start", "--kind", "standin", "--tab", "--prompt", "hello-b", "--", "/bin/sh",
            "-c", STANDIN,
        ],
    );
    assert!(done, "{log}");
    let bname = s(&b["agent"]);
    assert_eq!(bname, "standin", "name defaults to the kind");
    assert_eq!(
        b["parent"], "a",
        "an agent started from a pane is its child"
    );
    assert_eq!(b["tab"]["name"], "standin");
    assert_ne!(b["tab"]["id"], json!(first_tab));
    assert_eq!(
        active_tab(&rt),
        first_tab,
        "an agent asking for a tab does not steal the view"
    );
    ready(&rt, &bname);
    until("first prompt delivered when idle", || {
        screen(&rt, &bname).contains("got: hello-b").then_some(())
    });
    let tb = token_of(&rt, &bname);
    let pb = s(&b["pane"]);

    // Built at run time so no secret-looking literal sits in the repository.
    let secret = ["sk-abcdefghijklmnop", "0123456789"].concat();
    // Hand a task over from a to b: scrubbed notes, no secrets, delivered once b is idle.
    let (done, h, log) = pane_ctl(
        &sock,
        &pa,
        &ta,
        &[
            "agent",
            "handover",
            "--to",
            &bname,
            "--task",
            "summarise the repo",
            "--notes",
            &format!("use the main branch; api_key={secret}"),
        ],
    );
    assert!(done, "{log}");
    let task = s(&h["task"]);
    assert_eq!(h["from"], "a");
    until("handover delivered", || {
        let r = ok(&rt, "agent.handovers", json!({"task": task}));
        (r["delivery"] == "delivered").then_some(())
    });
    until("handover text on b's screen", || {
        screen(&rt, &bname)
            .contains("got: Handover from a")
            .then_some(())
    });
    let on_b = screen(&rt, &bname);
    assert!(!on_b.contains(&secret), "secret scrubbed");
    assert_eq!(
        ok(&rt, "agent.handovers", json!({"task": task}))["status"],
        "running"
    );

    // b reports back with its own pane identity; the sender sees it.
    let (done, _, log) = pane_ctl(
        &sock,
        &pb,
        &tb,
        &["agent", "result", "--task", &task, "all done"],
    );
    assert!(done, "{log}");
    let row = ok(&rt, "agent.handovers", json!({"task": task}));
    assert_eq!(row["status"], "result_ready");
    assert_eq!(row["result"]["text"], "all done");

    // From inside the panes: the sender awaits its own task; the receiver may not await it.
    let await_args = json!({"tasks": [task], "timeout_ms": 2000}).to_string();
    let (done, v, log) = pane_ctl(&sock, &pa, &ta, &["agent.await", &await_args]);
    assert!(done, "{log}");
    assert_eq!(v["done"][0]["status"], "done");
    assert_eq!(v["done"][0]["result"]["text"], "all done");
    let (done, _, _) = pane_ctl(&sock, &pb, &tb, &["agent.await", &await_args]);
    assert!(!done, "the receiver must not await the sender's task");
    let mail = ok(&rt, "agent.mail_read", json!({"agent": "a"}));
    assert!(mail.to_string().contains("all done"), "{mail}");

    // Least privilege: b cannot touch a, start under a, or use a workspace.
    for args in [
        vec!["agent", "close", "a", "--yes"],
        vec!["agent", "start", "--kind", "x", "--parent", "a", "--tab"],
        vec!["agent", "handover", "--to", "a", "--task", "x"],
        vec!["agent", "prompt", "a", "hi"],
    ] {
        let (done, _, log) = pane_ctl(&sock, &pb, &tb, &args);
        assert!(!done && log.contains("denied"), "{args:?}: {log}");
    }
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": tb})).unwrap();
    for (m, p) in [
        ("pane.close", json!({"pane": pa, "confirm": true})),
        (
            "agent.start",
            json!({"kind": "x", "argv": ["/bin/sh"], "workspace": ws}),
        ),
    ] {
        let e = c.call(m, p).expect_err(m).to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }
    // A listing shows only the pane's own agent and what it started: b sees itself, not a.
    let own = c.call("agent.list", json!({})).unwrap();
    let rows = own.as_array().unwrap();
    assert!(rows.iter().all(|r| r["agent"] != "a"), "{own}");
    assert_eq!(rows.len(), 1, "exactly what this pane started: {own}");
    assert_eq!(rows[0]["parent"], "a", "{own}");

    let tools = mcp_request_in_pane(
        &sock,
        &pa,
        &ta,
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
    );
    let tools = tools["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "seyal_agent_task"));
    assert!(!tools.iter().any(|tool| tool["name"] == "seyal_pane_zoom"));
    let (err, v) = mcp_in_pane(
        &sock,
        &pb,
        &tb,
        "seyal_agent_task",
        json!({"to":"a","task":"outside the worker's tree"}),
    );
    assert!(err && v.to_string().contains("denied"), "{v}");

    // The MCP tool does the same with the same pane token.
    let (err, v) = mcp_in_pane(
        &sock,
        &pa,
        &ta,
        "seyal_agent_start",
        json!({"name": "viamcp", "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN], "placement": "tab"}),
    );
    assert!(!err, "{v}");
    assert_eq!(v["parent"], "a");
    let (err, v) = mcp_in_pane(
        &sock,
        &pa,
        &ta,
        "seyal_agent_close",
        json!({"agent": "a", "confirm": true}),
    );
    assert!(err && v.to_string().contains("denied"), "{v}");
    ok(&rt, "agent.close", json!({"agent": "viamcp"}));

    // Closing b: asks nothing when idle, ends the record and its pane, reports orphans.
    let impact = ok(&rt, "agent.close_impact", json!({"agent": bname}));
    assert_eq!(impact["running"], false);
    let r = ok(&rt, "agent.close", json!({"agent": bname}));
    assert_eq!(r["mode"], "close");
    assert!(code(&rt, "agent.get", json!({"agent": bname})) == "not_found");
    assert!(
        !ok(&rt, "layout.get", json!({}))
            .to_string()
            .contains(&format!("\"{pb}\"")),
        "the pane is gone"
    );
    // The result already delivered stays; nothing is left half open.
    assert_eq!(
        ok(&rt, "agent.handovers", json!({"task": task}))["status"],
        "result_ready"
    );
    pane_tool_limits(&rt, &sock, &ws);
}

fn pane_tool_limits(rt: &Arc<Runtime>, sock: &PathBuf, ws: &str) {
    ok(
        rt,
        "settings.set",
        json!({"key": "agents.spawn_max_children", "value": 1}),
    );
    let a = ok(
        rt,
        "agent.start",
        json!({"name": "lim", "kind": "standin", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    ready(rt, "lim");
    let (pa, ta) = (s(&a["pane"]), token_of(rt, "lim"));
    let start = |name: &str| {
        pane_ctl(
            sock,
            &pa,
            &ta,
            &[
                "agent", "start", name, "--kind", "standin", "--tab", "--", "/bin/sh", "-c",
                STANDIN,
            ],
        )
    };
    assert!(start("one").0);
    let (done, _, log) = start("two");
    assert!(!done && log.contains("approval_required"), "{log}");
    assert!(
        log.contains("then retry the same call"),
        "the way forward is named: {log}"
    );
    // Ask: a person approves exactly those params; the pane redeems it once.
    let params = json!({"name": "two", "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN], "placement": "tab", "parent": "lim", "focus": false});
    let (done, req, log) = pane_ctl(
        sock,
        &pa,
        &ta,
        &[
            "approval.request",
            &json!({"action": "agent.start", "params": params}).to_string(),
        ],
    );
    assert!(done, "{log}");
    let (id, nonce) = (s(&req["approval"]), s(&req["nonce"]));
    let request = s(&req["request"]);
    ok(
        rt,
        "request.answer",
        json!({"id": request, "approve": true}),
    );
    let (done, ran, log) = pane_ctl(
        sock,
        &pa,
        &ta,
        &[
            "approval.run",
            &json!({"approval": id, "nonce": nonce, "action": "agent.start", "params": params})
                .to_string(),
        ],
    );
    assert!(done, "{log}");
    assert_eq!(ran["result"]["parent"], "lim");
    assert_eq!(
        code(
            rt,
            "agent.start",
            json!({"name": "two", "kind": "x", "argv": ["/bin/sh"]})
        ),
        "conflict"
    );
}

#[test]
fn auto_placement_builds_a_grid_then_a_new_tab_and_closing_keeps_states_right() {
    let rt = Runtime::new();
    ok(
        &rt,
        "settings.set",
        json!({"key": "mux.undo_close_secs", "value": 0}),
    );
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);
    let a = ok(
        &rt,
        "agent.start",
        json!({"name": "lead", "kind": "standin", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    let tab = s(&a["tab"]["id"]);
    for i in 0..3 {
        let r = ok(
            &rt,
            "agent.start",
            json!({"name": format!("w{i}"), "kind": "standin", "argv": standin(), "placement": "auto", "anchor": a["pane"]}),
        );
        assert_eq!(r["tab"]["id"], json!(tab), "worker {i} shares the tab");
    }
    let rects = ok(
        &rt,
        "layout.rects",
        json!({"tab": tab, "cols": 160, "rows": 50}),
    );
    let rs = rects.as_array().unwrap();
    assert_eq!(rs.len(), 4);
    for r in rs {
        let rc = &r["rect"];
        let (w, h) = (rc[2].as_f64().unwrap(), rc[3].as_f64().unwrap());
        assert!(
            w > 0.4 && w < 0.6 && h > 0.4 && h < 0.6,
            "a 2x2 grid with equal shares: {rects}"
        );
    }
    // The cap is a setting: the fifth agent gets a tab of its own.
    let fifth = ok(
        &rt,
        "agent.start",
        json!({"name": "w3", "kind": "standin", "argv": standin(), "placement": "auto", "anchor": a["pane"]}),
    );
    assert_ne!(fifth["tab"]["id"], json!(tab));
    ok(
        &rt,
        "settings.set",
        json!({"key": "agents.auto_tab_cap", "value": 0}),
    );
    let sixth = ok(
        &rt,
        "agent.start",
        json!({"name": "w4", "kind": "standin", "argv": standin(), "placement": "auto", "anchor": a["pane"]}),
    );
    assert_eq!(sixth["tab"]["id"], json!(tab), "cap 0 means no limit");
    // Zoom, move and swap keep every agent attached to its pane.
    let w1 = ok(&rt, "agent.get", json!({"agent": "w1"}));
    ok(&rt, "pane.zoom", json!({"pane": w1["pane"], "on": true}));
    ok(&rt, "pane.zoom", json!({"pane": w1["pane"], "on": false}));
    ok(&rt, "pane.swap", json!({"a": w1["pane"], "b": a["pane"]}));
    for n in ["lead", "w0", "w1", "w2", "w3", "w4"] {
        let v = ok(&rt, "agent.get", json!({"agent": n}));
        assert!(v["tab"].is_object(), "{n} still sits in a tab: {v}");
    }
    // Closing a pane ends that agent's record; the others are untouched.
    ok(
        &rt,
        "pane.close",
        json!({"pane": w1["pane"], "confirm": true}),
    );
    until("record ended with its pane", || {
        (code(&rt, "agent.get", json!({"agent": "w1"})) == "not_found").then_some(())
    });
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent": "w0"}))["tab"]["panes"],
        4
    );
    // Closing a tab ends every agent on it.
    ok(
        &rt,
        "tab.close",
        json!({"tab": s(&fifth["tab"]["id"]), "confirm": true}),
    );
    until("tab agents ended", || {
        (code(&rt, "agent.get", json!({"agent": "w3"})) == "not_found").then_some(())
    });
}

#[test]
fn closing_a_working_agent_asks_and_detach_keeps_the_process() {
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);
    let parent = ok(
        &rt,
        "agent.start",
        json!({"name": "boss", "kind": "standin", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name": "busy", "kind": "busy", "argv": ["/bin/sh", "-c", BUSY], "placement": "split", "anchor": parent["pane"], "parent": "boss"}),
    );
    until("busy looks busy", || {
        (ok(&rt, "agent.get", json!({"agent": "busy"}))["state"] == "working").then_some(())
    });
    assert_eq!(
        code(&rt, "agent.close", json!({"agent": "busy"})),
        "confirmation_required"
    );
    let impact = ok(&rt, "agent.close_impact", json!({"agent": "boss"}));
    assert_eq!(impact["running"], false);
    // Detach: not an agent any more, still a running pane.
    let d = ok(&rt, "agent.close", json!({"agent": "busy", "detach": true}));
    assert_eq!(d["mode"], "detach");
    assert_eq!(
        code(&rt, "agent.get", json!({"agent": "busy"})),
        "not_found"
    );
    let live = ok(&rt, "layout.get", json!({})).to_string();
    assert!(live.contains(&s(&d["pane"])), "the pane is still there");
    // Closing the parent reports what it leaves behind.
    ok(
        &rt,
        "agent.start",
        json!({"name": "kid", "kind": "standin", "argv": standin(), "placement": "tab", "parent": "boss"}),
    );
    let t = ok(
        &rt,
        "agent.handover",
        json!({"from": "boss", "to": "kid", "task": "x"}),
    );
    let r = ok(&rt, "agent.close", json!({"agent": "boss"}));
    assert_eq!(r["detached_children"], json!(["kid"]));
    assert_eq!(r["orphaned_tasks"]["parent_closed"][0]["task"], t["task"]);
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent": "kid"}))["parent"],
        Value::Null
    );
}

#[test]
fn a_task_cancel_does_not_target_a_later_submission_in_the_same_session() {
    let rt = Runtime::new();
    for agent in ["lead-stale-cancel", "worker-stale-cancel"] {
        ok(
            &rt,
            "agent.start",
            json!({"name":agent,"kind":"standin","argv":standin(),"placement":"tab"}),
        );
        ready(&rt, agent);
    }
    let worker = "worker-stale-cancel";
    let task = ok(
        &rt,
        "agent.task",
        json!({"from":"lead-stale-cancel","to":worker,"task":"first turn"}),
    );
    let id = &task["task"];
    until("the first task delivered", || {
        let tasks = ok(&rt, "agent.await", json!({"tasks":[id],"timeout_ms":1}));
        let view = &tasks["pending"][0];
        (view["delivery"] == "delivered" && screen(&rt, worker).contains("got: first turn"))
            .then_some(())
    });
    ok(
        &rt,
        "agent.prompt",
        json!({"agent":worker,"text":"second turn"}),
    );
    until("the second turn reached the worker", || {
        screen(&rt, worker)
            .contains("got: second turn")
            .then_some(())
    });
    until("earlier assignment was orphaned", || {
        let view = ok(&rt, "agent.await", json!({"tasks":[id],"timeout_ms":10}));
        (view["done"][0]["status"] == "orphaned").then_some(())
    });
    let cancel = ok(&rt, "agent.task_cancel", json!({"task":id}));
    assert_eq!(cancel["changed"], false, "{cancel}");
    assert_eq!(cancel["order"][0]["code"], "turn_replaced", "{cancel}");
}

#[test]
fn a_scoped_caller_cannot_detach_an_unresolved_approval_then_send_input() {
    let rt = Runtime::new();
    let started = ok(
        &rt,
        "agent.start",
        json!({"name": "approval-owner", "kind": "standin", "argv": standin(), "placement": "tab"}),
    );
    let pane = s(&started["pane"]);
    let session = s(&started["session"]);
    ready(&rt, "approval-owner");
    ok(
        &rt,
        "pane.report",
        json!({"pane": pane, "state": "blocked", "wait": {"kind": "approval"}}),
    );
    assert_eq!(
        ok(
            &rt,
            "agent.close_impact",
            json!({"agent": "approval-owner"})
        )["running"],
        true,
        "an unresolved approval remains a live close impact"
    );

    let mut scoped = seyal_core::access::Caller::full();
    scoped.scopes = vec!["control".into(), "input".into()];
    scoped.actions = Some(vec![
        "agent.close".into(),
        "agent.prompt".into(),
        "session.send_text".into(),
    ]);
    let detached = seyal_core::access::with_caller(Some(scoped.clone()), || {
        rt.call(
            "agent.close",
            json!({"agent": "approval-owner", "detach": true}),
        )
    })
    .expect_err("detach cannot discard an unresolved approval guard");
    assert_eq!(detached.code, "approval_pending");
    let closed = seyal_core::access::with_caller(Some(scoped.clone()), || {
        rt.call(
            "agent.close",
            json!({"agent": "approval-owner", "confirm": true}),
        )
    })
    .expect_err("confirming agent.close cannot remove the guard before pane teardown");
    assert_eq!(closed.code, "approval_pending");

    let submitted = seyal_core::access::with_caller(Some(scoped.clone()), || {
        rt.call(
            "agent.prompt",
            json!({"agent": "approval-owner", "text": "must-not-be-sent"}),
        )
    })
    .expect_err("the unresolved approval still blocks scoped managed input");
    assert_eq!(submitted.code, "blocked");
    let raw = seyal_core::access::with_caller(Some(scoped), || {
        rt.call(
            "session.send_text",
            json!({"session": session, "text": "raw-must-not-be-sent\n"}),
        )
    })
    .expect_err("the unresolved approval also blocks scoped raw PTY input");
    assert_eq!(raw.code, "blocked");
    assert!(
        !screen(&rt, "approval-owner").contains("must-not-be-sent"),
        "the rejected input never reaches the PTY"
    );

    ok(
        &rt,
        "pane.terminate",
        json!({"pane": pane, "confirm": true}),
    );
    assert_eq!(
        code(&rt, "agent.get", json!({"agent": "approval-owner"})),
        "not_found",
        "authorized real pane teardown ends the guarded agent"
    );
}

#[test]
fn a_handover_waits_for_an_idle_target_and_never_types_over_a_person() {
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);
    ok(
        &rt,
        "agent.start",
        json!({"name": "from", "kind": "standin", "argv": standin(), "workspace": ws}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name": "slow", "kind": "busy", "argv": ["/bin/sh", "-c", "echo 'esc to interrupt'; sleep 2; clear; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done"], "workspace": ws}),
    );
    let h = ok(
        &rt,
        "agent.handover",
        json!({"from": "from", "to": "slow", "access": "read", "task": "later", "context": {"notes": "n"}}),
    );
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        ok(&rt, "agent.handovers", json!({"task": h["task"]}))["delivery"],
        "queued",
        "not while the target is working"
    );
    until("delivered once idle", || {
        (ok(&rt, "agent.handovers", json!({"task": h["task"]}))["delivery"] == "delivered")
            .then_some(())
    });
    until("the handover text is on the target's screen", || {
        screen(&rt, "slow")
            .contains("Handover from from")
            .then_some(())
    });
    // A target that never goes idle ends undelivered, visibly.
    ok(
        &rt,
        "agent.start",
        json!({"name": "stuck", "kind": "busy", "argv": ["/bin/sh", "-c", BUSY], "workspace": ws}),
    );
    let h2 = ok(
        &rt,
        "agent.handover",
        json!({"from": "from", "to": "stuck", "access": "read", "task": "never", "delivery_timeout_secs": 1}),
    );
    until("undelivered", || {
        (ok(&rt, "agent.handovers", json!({"task": h2["task"]}))["status"] == "undelivered")
            .then_some(())
    });
    // A bad request starts nothing.
    let e = rt
        .call("agent.handover", json!({"from": "from", "new": {"kind": "ghost", "argv": ["/no/such/prog"]}, "access": "read", "task": "x"}))
        .unwrap_err();
    assert_eq!(e.code, "not_installed", "{}", e.message);
    assert_eq!(
        code(&rt, "agent.handover", json!({"from": "from", "task": "x"})),
        "invalid_params"
    );
}

#[test]
fn pane_tokens_spawn_only_in_their_own_tree_through_core_and_mcp() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "source"}))["workspace"]);
    let root = ok(
        &rt,
        "agent.start",
        json!({"name": "source", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    let outside_ws = s(&ok(
        &rt,
        "workspace.create",
        json!({"name": "outside", "focus": true}),
    )["workspace"]);
    let outside = ok(
        &rt,
        "tab.create",
        json!({"workspace": outside_ws, "argv": standin()}),
    );
    let foreign_approval = ok(
        &rt,
        "approval.request",
        json!({"action":"agent.start","params":{"argv":standin()}}),
    );
    let pane = s(&root["pane"]);
    let token = token_of(&rt, "source");
    let connect = |token: &str| {
        let mut client = Client::connect(&sock).unwrap();
        client.call("core.auth", json!({"token": token})).unwrap();
        client
    };
    let mut c = connect(&token);
    for (method, args) in [
        (
            "pane.split",
            json!({"pane": outside["pane"], "dir":"right"}),
        ),
        (
            "pane.close",
            json!({"pane": outside["pane"], "confirm":true}),
        ),
        ("tab.create", json!({"workspace": outside_ws})),
        ("session.read", json!({"session": outside["session"]})),
        (
            "session.send_text",
            json!({"session": outside["session"], "text": "unexpected"}),
        ),
        (
            "settings.set",
            json!({"key":"agents.spawn_max_children","value":64}),
        ),
        (
            "request.answer",
            json!({"id": foreign_approval["request"], "approve":true}),
        ),
        (
            "approval.status",
            json!({"approval": foreign_approval["approval"]}),
        ),
        (
            "approval.request",
            json!({"action":"agent.start","params":{"workspace":outside_ws}}),
        ),
        (
            "approval.request",
            json!({"action":"settings.set","params":{}}),
        ),
        ("context.pack", json!({"notes":"unexpected"})),
        ("integration.hook_install", json!({})),
        ("agent.handovers", json!({})),
        (
            "agent.start",
            json!({"argv":standin(),"cwd":"/","worktree":"denied"}),
        ),
        ("worktree.list", json!({"repo":"/"})),
    ] {
        let e = c.call(method, args).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{method}: {e}");
    }

    let (failed, made) = mcp_in_pane(
        &sock,
        &pane,
        &token,
        "seyal_pane_new",
        json!({"argv": "[\"/bin/sh\",\"-c\",\"printf hi-from-pane\"]", "dir":"right"}),
    );
    assert!(!failed, "{made}");
    let output = c
        .call(
            "session.wait",
            json!({"session":made["session"],"contains":"hi-from-pane","timeout_ms":3000}),
        )
        .unwrap();
    assert_ne!(output["timed_out"], true, "{output}");
    let layout = ok(&rt, "layout.get", json!({}));
    let original_tab = s(&root["tab"]["id"]);
    let rects = layout["rects"][original_tab].as_array().unwrap();
    assert!(rects.iter().any(|r| r["pane"] == made["pane"]), "{rects:?}");

    let (failed, ran) = mcp_in_pane(
        &sock,
        &pane,
        &token,
        "seyal_run_command",
        json!({"command":"printf hi-from-command; exit 7","tab":true}),
    );
    assert!(!failed, "{ran}");
    assert_eq!(ran["exit_code"], 7);
    assert!(s(&ran["output"]).contains("hi-from-command"), "{ran}");

    let child = c
        .call(
            "pane.split",
            json!({"pane":pane,"dir":"down","argv":standin()}),
        )
        .unwrap();
    let child_token = until("child token", || {
        let text = ok(&rt, "session.read", json!({"session":child["session"]}));
        text["text"]
            .as_str()?
            .split("TOK=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .filter(|token| token.starts_with("syt_"))
            .map(str::to_owned)
    });
    let mut child_c = connect(&child_token);
    let detached = child_c
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c",r#"printf 'child-output\nTOK=%s\n' "$SEYAL_PANE_TOKEN""#]}),
        )
        .unwrap();
    c.call(
        "session.wait",
        json!({"session":detached["session"],"until_exit":true,"timeout_ms":3000}),
    )
    .unwrap();
    let text = c
        .call("session.read", json!({"session":detached["session"]}))
        .unwrap();
    assert!(s(&text["text"]).contains("child-output"), "{text}");
    let detached_token = s(&text["text"])
        .lines()
        .find_map(|line| line.strip_prefix("TOK="))
        .expect("detached child got a token")
        .trim()
        .to_owned();
    let mut detached_c = connect(&detached_token);
    detached_c
        .call("session.read", json!({"session":detached["session"]}))
        .unwrap();
    assert!(
        detached_c
            .call("session.read", json!({"session":outside["session"]}))
            .is_err()
    );
    assert!(detached_c.call("pane.new", json!({})).is_err());
    let mut narrow = connect(&token);
    narrow
        .call("core.restrict", json!({"scopes":["read","input"]}))
        .unwrap();
    assert!(
        narrow
            .call("session.read", json!({"session":detached["session"]}))
            .is_err()
    );
    assert!(narrow.call("pane.new", json!({})).is_err());
    assert!(
        child_c
            .call("session.read", json!({"session":made["session"]}))
            .is_err()
    );

    let args = json!({"workspace":ws, "name":"needs approval", "argv":standin()});
    let request_of = |error: &str| {
        assert!(
            error.contains("a pane token") && error.contains("up to 4 panes"),
            "{error}"
        );
        error
            .split_once("(request ")
            .unwrap()
            .1
            .split(')')
            .next()
            .unwrap()
            .to_owned()
    };
    let denied = c.call("tab.create", args.clone()).unwrap_err().to_string();
    let request = request_of(&denied);
    let from_child = child_c
        .call("tab.create", args.clone())
        .unwrap_err()
        .to_string();
    assert_ne!(
        request,
        request_of(&from_child),
        "approval is bound to the requesting pane"
    );
    let retry = c.call("tab.create", args.clone()).unwrap_err().to_string();
    assert_eq!(
        request,
        request_of(&retry),
        "pending retries reuse the request"
    );
    ok(&rt, "request.answer", json!({"id":request,"approve":true}));
    let mut changed = args.clone();
    changed["name"] = json!("different");
    let changed_error = c.call("tab.create", changed.clone()).unwrap_err();
    let changed_request = request_of(&changed_error.to_string());
    ok(
        &rt,
        "request.answer",
        json!({"id":changed_request,"approve":false}),
    );
    let denial = c.call("tab.create", changed).unwrap_err().to_string();
    assert!(
        denial.contains(&changed_request) && denial.contains("was denied"),
        "{denial}"
    );
    let approved = c.call("tab.create", args.clone()).unwrap();
    assert_ne!(
        request,
        request_of(&c.call("tab.create", args).unwrap_err().to_string())
    );
    c.call(
        "pane.close",
        json!({"pane":approved["pane"],"confirm":true}),
    )
    .unwrap();
    c.call("session.close", json!({"session":detached["session"]}))
        .unwrap();

    // Two authenticated connections racing for one slot cannot both launch.
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name":"race", "argv":standin(), "placement":"tab","workspace":ws}),
    );
    let race_token = token_of(&rt, "race");
    let mut first = connect(&race_token);
    let mut second = connect(&race_token);
    let results = thread::scope(|scope| {
        let first = scope.spawn(|| first.call("session.create", json!({"argv":standin()})));
        let second = second.call("session.create", json!({"argv":standin()}));
        [first.join().unwrap(), second]
    });
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    assert!(results.iter().any(|r| {
        r.as_ref()
            .is_err_and(|e| e.to_string().starts_with("approval_required:"))
    }));
}

#[test]
fn replacing_a_child_name_does_not_transfer_a_handover() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let workspace = ok(&rt, "workspace.create", json!({"name":"handover"}))["workspace"].clone();
    ok(
        &rt,
        "agent.start",
        json!({
            "name":"sender","argv":standin(),"placement":"tab","workspace":workspace
        }),
    );
    ready(&rt, "sender");
    let mut sender = Client::connect(&sock).unwrap();
    sender
        .call("core.auth", json!({"token":token_of(&rt,"sender")}))
        .unwrap();
    sender
        .call(
            "agent.start",
            json!({
                "name":"recipient", "kind":"standin", "argv":["/bin/sh","-c",BUSY]
            }),
        )
        .unwrap();
    until("child busy", || {
        (ok(&rt, "agent.get", json!({"agent":"recipient"}))["state"] == "working").then_some(())
    });
    let handover = sender
        .call(
            "agent.handover",
            json!({
                "to":"recipient","task":"private handover","delivery_timeout_secs":5,"access":"read"
            }),
        )
        .unwrap();
    ok(
        &rt,
        "agent.close",
        json!({"agent":"recipient","confirm":true}),
    );
    ok(
        &rt,
        "agent.start",
        json!({
            "name":"recipient","argv":standin(),"placement":"tab","workspace":workspace
        }),
    );
    ready(&rt, "recipient");
    let task = &handover["task"];
    // Once close returns, the original queued handover has a final delivery receipt.
    let value = sender
        .call("agent.handovers", json!({"task":task}))
        .unwrap();
    assert_eq!(value["delivery"], "agent_gone", "{value}");
    let result = sender
        .call("agent.delegation", json!({"task":task}))
        .unwrap();
    assert!(result["child_state"].is_null(), "{result}");
    assert!(!screen(&rt, "recipient").contains("private handover"));
    let mut replacement = Client::connect(&sock).unwrap();
    replacement
        .call("core.auth", json!({"token":token_of(&rt,"recipient")}))
        .unwrap();
    assert!(
        replacement
            .call("agent.handovers", json!({"task":task}))
            .is_err()
    );
}

#[test]
fn agent_read_reply_recovers_long_output() {
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);

    // Start an agent
    let _ = ok(
        &rt,
        "agent.start",
        json!({"name": "reply-test", "kind": "standin", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    ready(&rt, "reply-test");

    // Send a long reply
    let long_text = "Line 1\nLine 2\nLine 3\nLong response content";
    ok(
        &rt,
        "agent.prompt",
        json!({"agent": "reply-test", "text": long_text, "wait": false}),
    );
    thread::sleep(Duration::from_millis(200));

    // Read the reply back
    let result = ok(
        &rt,
        "agent.read_reply",
        json!({"agent": "reply-test", "max_lines": 100, "unwrap": true}),
    );
    assert_eq!(result["truncated"], false, "should not be truncated");
    assert!(
        result["text"]
            .as_str()
            .unwrap_or("")
            .contains("Long response"),
        "should contain the sent text"
    );
}

#[test]
fn agent_wait_regex_matches_patterns_in_output() {
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);

    // Start an agent
    let _ = ok(
        &rt,
        "agent.start",
        json!({"name": "regex-test", "kind": "standin", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    ready(&rt, "regex-test");

    // Send some output to match against
    ok(
        &rt,
        "agent.prompt",
        json!({"agent": "regex-test", "text": "PASS: all tests passed", "wait": false}),
    );
    thread::sleep(Duration::from_millis(200));

    // Wait for PASS pattern
    let result = ok(
        &rt,
        "agent.wait_regex",
        json!({"agent": "regex-test", "pattern": "PASS.*passed", "timeout_ms": 2000}),
    );
    assert_eq!(result["matched"], true, "should match PASS pattern");

    // Try a pattern that doesn't match
    let result = ok(
        &rt,
        "agent.wait_regex",
        json!({"agent": "regex-test", "pattern": "FAIL.*error", "timeout_ms": 500}),
    );
    assert_eq!(result["matched"], false, "should not match FAIL pattern");
    assert_eq!(result["timed_out"], true, "should timeout");
}

#[test]
fn prompt_wait_does_not_match_stale_reports() {
    let rt = Runtime::new();
    let a = ok(
        &rt,
        "agent.start",
        json!({
            "name": "test-stale",
            "argv": ["/bin/sh", "-c", "stty echo; echo standin-ready; printf '> '; read -r ignored; read -r ignored"]
        }),
    );
    ready(&rt, "test-stale");
    common::report_ok(
        &rt,
        json!({"agent": "test-stale", "state": "done", "seq": 1}),
    );
    let after_report = ok(&rt, "agent.get", json!({"agent": "test-stale"}));
    assert_eq!(after_report["state"], "done", "agent reported done");

    let prompt_result = ok(
        &rt,
        "agent.prompt",
        json!({"agent": "test-stale", "text": "What does (y/n) mean?", "wait": true, "timeout_ms": 900}),
    );
    assert_eq!(prompt_result["sent"], true, "prompt was sent");
    assert_eq!(prompt_result["started"], false, "{prompt_result}");
    assert_eq!(prompt_result["outcome"], "uncertain_no_activity_seen");
    let read = ok(&rt, "session.read", json!({"session": a["session"]}));
    assert_eq!(read["exited"], false);
    assert!(
        s(&read["text"]).contains("What does (y/n) mean?"),
        "PTY echoed the input"
    );

    ok(
        &rt,
        "agent.close",
        json!({"agent": "test-stale", "confirm": true}),
    );
    let dying = ok(
        &rt,
        "agent.start",
        json!({"name": "dying", "argv": ["/bin/sh", "-c", "echo standin-ready; printf '> '; read -r ignored; exit 7"]}),
    );
    ready(&rt, "dying");
    let exit = ok(
        &rt,
        "agent.prompt",
        json!({"agent": "dying", "text": "exit", "wait": true, "timeout_ms": 3000}),
    );
    assert_eq!(exit["outcome"], "exited", "{exit}");
    let read = ok(&rt, "session.read", json!({"session": dying["session"]}));
    assert_eq!(read["exited"], true);
    assert_eq!(read["exit_code"], 7);
    ok(
        &rt,
        "agent.close",
        json!({"agent": "dying", "confirm": true}),
    );
}

#[test]
fn quiet_setup_screens_refuse_task_input() {
    let rt = Runtime::new();
    for (name, message) in [
        ("auth", "Sign in to continue"),
        ("password", "Enter your password"),
        ("verification", "Enter your 2FA code"),
        ("key", "Enter your API_KEY"),
        ("setup", "Choose a theme"),
    ] {
        let a = ok(
            &rt,
            "agent.start",
            json!({
                "name": name,
                "argv": ["/bin/sh", "-c", "printf '%s\\n' \"$1\"; read -r response; printf 'got:%s\\n' \"$response\"", "fixture", message],
                "wait_ready": true,
                "ready_timeout_ms": 3000,
                "prompt": "queued-task"
            }),
        );
        assert_eq!(a["ready"]["ready"], false, "{a}");
        assert_eq!(a["ready"]["reason"], "blocked", "{a}");
        assert_eq!(
            code(&rt, "agent.prompt", json!({"agent": name, "text": "task"})),
            "blocked"
        );
        let read = ok(&rt, "session.read", json!({"session": a["session"]}));
        assert_eq!(read["exited"], false);
        assert!(s(&read["text"]).contains(message));
        assert!(!s(&read["text"]).contains("task"));
        ok(&rt, "agent.close", json!({"agent": name, "confirm": true}));
    }

    let a = ok(
        &rt,
        "agent.start",
        json!({
            "name": "ready",
            "argv": ["/bin/sh", "-c", "printf '/status - show current session configuration\\n> '; read -r input"],
            "wait_ready": true,
            "ready_timeout_ms": 3000
        }),
    );
    assert_eq!(a["ready"]["ready"], true, "{a}");
    ok(
        &rt,
        "agent.close",
        json!({"agent": "ready", "confirm": true}),
    );
}

#[test]
fn a_pane_token_cannot_close_a_workspace_through_pane_close() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "source"}))["workspace"]);
    ok(
        &rt,
        "workspace.create",
        json!({"name": "other", "focus": true}),
    );
    let root = ok(
        &rt,
        "agent.start",
        json!({"name": "source", "argv": standin(), "placement": "tab", "workspace": ws}),
    );
    let token = token_of(&rt, "source");
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    let child = c
        .call(
            "pane.split",
            json!({"pane": root["pane"], "dir": "right", "argv": ["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let e = c
        .call(
            "pane.close",
            json!({"pane": child["pane"], "confirm": true, "close_empty_workspace": true}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
    // The same call without the flag still works for the token's own child.
    c.call(
        "pane.close",
        json!({"pane": child["pane"], "confirm": true}),
    )
    .unwrap();
}
